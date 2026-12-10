//! Installer-only target rendering, ownership preflight and publication.
mod package;
mod recovery;
mod replacement;
mod replica;
mod sources;
mod target;
use crate::{
    cli::{RefreshPhase, RefreshWorkspaceSkillsArgs},
    skills::{
        install_transaction::{InstallIdentity, InstallVersion, LockedInstall, RenderedInstall},
        receipt::WorkspaceStamp,
    },
    workspace::{MachineRegistry, RegistryStore, WorkspaceContext, WorkspaceName, WorkspaceRecord},
};
use anyhow::{Context, Result, ensure};
use std::{fs, path::Path};
use target::{Profile, Target};

#[cfg(test)]
pub(super) const fn current_profile_schema() -> u32 {
    Profile::Current.schema()
}

/// Refresh every available registered workspace with the actual target's output.
/// This route deliberately runs before ordinary startup or selected bootstrap.
pub fn refresh_workspace_skills(args: &RefreshWorkspaceSkillsArgs) -> Result<()> {
    let home = super::home_dir()?;
    // A sync runner holds the shared startup lock like any Brain process.
    super::sync_engine::stop_runners(&home)?;
    let coordinator_version = super::version::Version::parse(env!("CARGO_PKG_VERSION"))?;
    let target_version = super::version::Version::parse(&args.target_version)?;
    let from_version = args
        .from_version
        .as_deref()
        .map(super::version::Version::parse)
        .transpose()?;
    let direction =
        super::compat::install_direction(from_version, coordinator_version, target_version);
    let installation = match direction {
        super::compat::InstallDirection::Downgrade => {
            super::invocation::Guard::exclusive_downgrade()?
        }
        super::compat::InstallDirection::FreshOrUpgrade => {
            super::invocation::Guard::exclusive_startup(super::invocation::DEFAULT_EXCLUSIVE_WAIT)?
        }
    };

    let existing_pending = super::pending::read_pending_migration(&home)?;
    let required_epoch = super::compat::RUNTIME_COMPAT_EPOCH;
    let effective_required_epoch = existing_pending
        .as_ref()
        .map_or(required_epoch, |pending| {
            pending.required_epoch.max(required_epoch)
        });

    let needs_idle_server_stop = direction == super::compat::InstallDirection::Downgrade
        || effective_required_epoch > 1;
    if needs_idle_server_stop {
        let live_before = super::live::scan_live_instances(&home)?;
        let has_incompatible_tui = live_before.iter().any(|instance| {
            instance.kind == super::live::LiveKind::Tui
                && (direction == super::compat::InstallDirection::Downgrade
                    || !super::compat::instance_compatible_with(
                        instance.compat_epoch,
                        effective_required_epoch,
                    ))
        });
        if !has_incompatible_tui {
            let _ = super::live::stop_idle_background_server(
                &home,
                std::time::Duration::from_secs(3),
            )?;
        }
    }

    let live = super::live::scan_live_instances(&home)?;
    let subjects: Vec<_> = live
        .iter()
        .map(super::live::LiveInstance::as_compat_subject)
        .collect();
    let pending_tuple = existing_pending.as_ref().map(|pending| {
        (
            pending.from_version.clone(),
            pending.to_version.clone(),
            pending.required_epoch,
        )
    });
    let plan = super::compat::decide_install_plan(
        direction,
        required_epoch,
        &subjects,
        pending_tuple,
    );

    match plan {
        super::compat::InstallPlan::RefuseDowngrade { reason } => anyhow::bail!("{reason}"),
        super::compat::InstallPlan::DeferMigrationsAndPublish { blocking } => {
            let target = Target::validate(args)?;
            if args.phase != RefreshPhase::Apply {
                crate::logging::log(format!(
                    "startup migration: installer phase={:?} deferred due to incompatible live processes",
                    args.phase
                ));
                return Ok(());
            }
            let replacement = replacement::Replacement::prepare(args, &target)?;
            let from_str = args.from_version.as_deref().unwrap_or(&target.version);
            let from_epoch = blocking.iter().map(|b| b.compat_epoch).min().unwrap_or(1);
            let pending = super::pending::build_pending_record(
                existing_pending.as_ref(),
                from_str,
                &target.version,
                from_epoch,
                effective_required_epoch,
                target.digest(),
                &chrono::Utc::now().to_rfc3339(),
            );
            super::pending::write_pending_migration(&home, &pending)?;
            if let Some(replacement) = replacement {
                replacement.publish(&home, &target, required_epoch, installation)?;
            }
            let labels: Vec<&str> = blocking.iter().map(|b| b.label.as_str()).collect();
            eprintln!(
                "{}",
                crate::theme::Theme::active().warning(&format!(
                    "Installed brain {}; breaking migrations deferred until open Brain TUIs restart ({}).",
                    target.version,
                    labels.join(", ")
                ))
            );
            Ok(())
        }
        super::compat::InstallPlan::ApplyNow => {
            let target = Target::validate(args)?;
            let replacement = replacement::Replacement::prepare(args, &target)?;
            if replacement.is_some() {
                let effective_from = existing_pending
                    .as_ref()
                    .map(|pending| pending.from_version.as_str())
                    .or(args.from_version.as_deref())
                    .unwrap_or(&target.version);
                super::run_explicit(effective_from, &target.version)?;
            }
            refresh_target(args, &target)?;
            if args.phase == RefreshPhase::Apply {
                super::pending::remove_pending_migration(&home)?;
            }
            if let Some(replacement) = replacement {
                replacement.publish(&home, &target, required_epoch, installation)?;
            }
            Ok(())
        }
    }
}

fn refresh_target(args: &RefreshWorkspaceSkillsArgs, target: &Target) -> Result<()> {
    let home = super::home_dir()?;
    let store = RegistryStore::real();
    match fs::symlink_metadata(store.path()) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        other => {
            other.context("inspect workspace registry")?;
        }
    }
    let registry = RegistryStore::load_readable(store.path()).context("read workspace registry")?;
    if target.profile != Profile::Current {
        for (name, record) in &registry.workspaces {
            ensure!(
                fs::metadata(&record.root).is_ok(),
                "{name}: pending_unavailable; every registered root must be available before downgrade"
            );
        }
    }
    if args.phase == RefreshPhase::Prepare {
        return recovery::prepare(&home, &store, &registry, args.recovery_binary.as_deref());
    }
    let mut core = None;
    let mut failures = false;
    eprintln!(
        "{}",
        crate::theme::Theme::active()
            .info("Preparing private temporary copies of workspace skill sources")
    );
    for (name, record) in &registry.workspaces {
        match fs::metadata(&record.root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("{name}: pending_unavailable ({})", record.root.display());
                continue;
            }
            _ => {}
        }
        match refresh(
            &home, &store, &registry, name, record, target, &mut core, args.phase,
        ) {
            Ok(()) => eprintln!(
                "{name}: {}",
                if args.phase == RefreshPhase::Apply {
                    "updated"
                } else {
                    "ready"
                }
            ),
            Err(error) => {
                failures = true;
                let diagnostic = crate::skills::diagnostic::Diagnostic::from_error(
                    &error,
                    "target_refresh",
                    None,
                );
                eprintln!(
                    "{name}: pending_failed ({}): {diagnostic}",
                    record.workspace_id
                );
            }
        }
    }
    ensure!(!failures, "workspace skill refresh has pending failures");
    Ok(())
}
#[allow(clippy::too_many_arguments)] // Explicit immutable registry/target bindings, no hidden process state.
fn refresh(
    home: &Path,
    store: &RegistryStore,
    registry: &MachineRegistry,
    name: &WorkspaceName,
    record: &WorkspaceRecord,
    target: &Target,
    core: &mut Option<RenderedInstall>,
    phase: RefreshPhase,
) -> Result<()> {
    let workspace = WorkspaceContext::new(
        home,
        record.workspace_id,
        name.clone(),
        &record.root,
        &record.local_user_id,
        home,
    )?;
    let identity = InstallIdentity::registered_record(record, workspace.paths().cache_dir())
        .context("validate workspace identity")?;
    identity.prepare_cache()?;
    let _sync = identity.acquire_sync()?;
    ensure!(
        identity.receive_phase()?.is_none(),
        crate::skills::diagnostic::Diagnostic::new(
            crate::skills::diagnostic::Category::ReceivePending,
            "target_refresh",
            None,
        )
    );
    let sources = sources::Sources::read(registry, name, record, &target.version)
        .context("validate target workspace inputs")?;
    validate_schema(
        sources.files.get("tasks/SCHEMA.json"),
        target.profile.task_schema(),
    )
    .context("target task schema is incompatible")?;
    let _operations = crate::tasks::removal::prepare_downgrade(&workspace)
        .context("settle local removal recovery before target refresh")?;
    let mut stamp = WorkspaceStamp::selected(&workspace);
    let mut locked = LockedInstall::acquire(&identity)?;
    locked.recover(&mut stamp)?;
    let machine = crate::access::MachineCapabilityEnvironment::for_skill_ownership(
        record.workspace_id,
        &record.env,
    )?;
    crate::access::preflight_bundled_skill_ownership(&machine)?;
    let provenance = locked.retained_packages()?;
    let package = package::Package::prepare(&locked, &sources, target)?;
    let projected = package.projected_sources(&sources)?;
    if core.is_none() {
        *core = Some(
            replica::render(target, name, record, &sources, false)
                .context("render target core inventory")?,
        );
    }
    let package = replica::render_package(
        target,
        name,
        record,
        &projected,
        core.as_ref().expect("core rendered"),
        package,
    )
    .context("validate complete target package")?;
    let current =
        RegistryStore::load_readable(store.path()).context("revalidate workspace registry")?;
    ensure!(
        current == *registry,
        "workspace registry changed during refresh"
    );
    ensure!(
        sources::Sources::read(&current, name, record, &target.version)? == sources,
        "workspace skill sources changed during refresh"
    );
    ensure!(
        locked.retained_packages()? == provenance,
        "package provenance changed during target rendering"
    );
    target.verify()?;
    let version = InstallVersion {
        binary_version: target.version.clone(),
        compatibility_revision: target.profile.revision(),
    };
    package
        .preflight(&locked, &version)
        .context("validate managed ownership")?;
    if phase == RefreshPhase::Apply {
        package
            .install(&mut locked, &version, &mut stamp)
            .context("publish actual target package")?;
        ensure!(
            locked
                .manifest()?
                .is_some_and(|manifest| manifest.schema_version == target.profile.schema()),
            "target package schema mismatch"
        );
    }
    Ok(())
}
fn validate_schema(bytes: Option<&Vec<u8>>, maximum: u64) -> Result<()> {
    if let Some(bytes) = bytes {
        let schema: serde_json::Value = serde_json::from_slice(bytes)?;
        ensure!(schema.is_object(), "invalid task schema");
        if let Some(version) = schema.get("task_schema_version") {
            ensure!(
                version.as_u64().is_some_and(|v| v <= maximum),
                "unsupported task schema version"
            );
        }
    }
    Ok(())
}
