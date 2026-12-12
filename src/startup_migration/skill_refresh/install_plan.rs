//! Install-direction, idle-server cleanup, compatibility planning, and deferred publication.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;

use crate::cli::{RefreshPhase, RefreshWorkspaceSkillsArgs};
use crate::startup_migration::{compat, invocation, live, pending, version::Version};

use super::replacement::Replacement;
use super::target::Target;

pub(super) fn install_direction_from_args(
    args: &RefreshWorkspaceSkillsArgs,
) -> Result<compat::InstallDirection> {
    let coordinator_version = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let target_version = Version::parse(&args.target_version)?;
    let from_version = args
        .from_version
        .as_deref()
        .map(Version::parse)
        .transpose()?;
    Ok(compat::install_direction(
        from_version,
        coordinator_version,
        target_version,
    ))
}

pub(super) fn acquire_install_guard(
    direction: compat::InstallDirection,
) -> Result<invocation::ExclusiveGuard> {
    match direction {
        compat::InstallDirection::Downgrade => invocation::Guard::exclusive_downgrade(),
        compat::InstallDirection::FreshOrUpgrade => {
            invocation::Guard::exclusive_startup(invocation::DEFAULT_EXCLUSIVE_WAIT)
        }
    }
}

pub(super) fn stop_idle_server_if_needed(
    home: &Path,
    direction: compat::InstallDirection,
    effective_required_epoch: u32,
) -> Result<()> {
    let needs_idle_server_stop =
        direction == compat::InstallDirection::Downgrade || effective_required_epoch > 1;
    if !needs_idle_server_stop {
        return Ok(());
    }
    let live_before = live::scan_live_instances(home)?;
    let has_incompatible_tui = live_before.iter().any(|instance| {
        instance.kind == live::LiveKind::Tui
            && (direction == compat::InstallDirection::Downgrade
                || !compat::instance_compatible_with(
                    instance.compat_epoch,
                    effective_required_epoch,
                ))
    });
    if !has_incompatible_tui {
        let _ = live::stop_idle_background_server(home, Duration::from_secs(3))?;
    }
    Ok(())
}

pub(super) fn plan_install(
    home: &Path,
    direction: compat::InstallDirection,
    required_epoch: u32,
    existing_pending: Option<&pending::PendingMigration>,
) -> Result<compat::InstallPlan> {
    let live = live::scan_live_instances(home)?;
    let subjects: Vec<_> = live
        .iter()
        .map(live::LiveInstance::as_compat_subject)
        .collect();
    let pending_tuple = existing_pending.map(|record| {
        (
            record.from_version.clone(),
            record.to_version.clone(),
            record.required_epoch,
        )
    });
    Ok(compat::decide_install_plan(
        direction,
        required_epoch,
        &subjects,
        pending_tuple,
    ))
}

pub(super) fn defer_migrations_and_publish(
    home: &Path,
    args: &RefreshWorkspaceSkillsArgs,
    existing_pending: Option<&pending::PendingMigration>,
    blocking: &[compat::CompatSubject],
    required_epoch: u32,
    effective_required_epoch: u32,
    installation: invocation::ExclusiveGuard,
) -> Result<()> {
    let target = Target::validate(args)?;
    if args.phase != RefreshPhase::Apply {
        crate::logging::log(format!(
            "startup migration: installer phase={:?} deferred due to incompatible live processes",
            args.phase
        ));
        return Ok(());
    }
    let replacement = Replacement::prepare(args, &target)?;
    let from_str = args.from_version.as_deref().unwrap_or(&target.version);
    let from_epoch = blocking
        .iter()
        .map(|blocker| blocker.compat_epoch)
        .min()
        .unwrap_or(1);
    let record = pending::build_pending_record(
        existing_pending,
        from_str,
        &target.version,
        from_epoch,
        effective_required_epoch,
        target.digest(),
        &chrono::Utc::now().to_rfc3339(),
    );
    pending::write_pending_migration(home, &record)?;
    if let Some(replacement) = replacement {
        replacement.publish(home, &target, required_epoch, installation)?;
    }
    print_deferred_warning(&target.version, blocking);
    Ok(())
}

fn print_deferred_warning(target_version: &str, blocking: &[compat::CompatSubject]) {
    let labels: Vec<&str> = blocking
        .iter()
        .map(|blocker| blocker.label.as_str())
        .collect();
    eprintln!(
        "{}",
        crate::theme::Theme::active().warning(&format!(
            "Installed brain {target_version}; breaking migrations deferred until open Brain TUIs restart ({}).",
            labels.join(", ")
        ))
    );
}
