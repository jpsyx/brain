//! Command bootstrap policy and selected workspace construction.

use std::io::{BufRead, BufReader, IsTerminal, Write};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};

use super::bootstrap_policy::{RegistryOnlyPromptOrder, registry_only_prompt_order};
use super::{
    BootstrapPolicy, InteractionMode, Invocation, ReadinessAction, ReadinessField, RegistryStore,
    WorkspaceContext, WorkspaceManifest, bootstrap_policy, invocation_for,
    readiness_action_with_users,
};

/// One ready selected workspace plus the machine registry capability.
#[derive(Debug, Clone)]
pub struct CommandContext {
    pub workspace: Arc<WorkspaceContext>,
    pub actor: crate::actor::ActorContext,
    pub registry_store: RegistryStore,
}

impl CommandContext {
    /// Bind one immutable local actor to an ordinary command request.
    pub fn new(workspace: Arc<WorkspaceContext>, registry_store: RegistryStore) -> Result<Self> {
        let actor = crate::actor::local_actor(&workspace)?;
        Ok(Self {
            workspace,
            actor,
            registry_store,
        })
    }

    pub(super) fn new_read_only(
        workspace: Arc<WorkspaceContext>,
        registry_store: RegistryStore,
    ) -> Result<Self> {
        let actor = crate::actor::local_actor_read_only(&workspace)?;
        Ok(Self {
            workspace,
            actor,
            registry_store,
        })
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        workspace: Arc<WorkspaceContext>,
        registry_store: RegistryStore,
        actor_id: &str,
    ) -> Self {
        Self {
            workspace,
            actor: crate::actor::test_actor(actor_id),
            registry_store,
        }
    }
}

/// Bootstrap capability returned to top-level dispatch.
#[derive(Debug, Clone)]
pub enum BootstrapContext {
    None,
    RegistryOnly(RegistryStore),
    Ready(CommandContext),
}

/// Bootstrap one real process invocation.
pub fn bootstrap(cli: &mut crate::cli::Cli) -> Result<BootstrapContext> {
    if crate::skills::repair::is_requested(cli) {
        anyhow::ensure!(
            cli.workspace_selector.is_none(),
            "--workspace conflicts with --all-workspaces"
        );
        return Ok(BootstrapContext::RegistryOnly(RegistryStore::real()));
    }
    let policy = bootstrap_policy(invocation_for(cli));
    if matches!(
        policy,
        BootstrapPolicy::None | BootstrapPolicy::InternalNoPrompt
    ) {
        return Ok(BootstrapContext::None);
    }
    // Strict mode is checked against what the *command line* said, before any
    // inheritance or discovery fills the selector in — its whole job is to catch
    // a Brain-built command that forgot `-w`.
    enforce_strict_selector(cli)?;
    let store = RegistryStore::real();
    // Resolved once, before anything reads the selector, so selection,
    // readiness, `is_some()` scope checks, and suggested commands all see one
    // answer.
    let current_dir = std::env::current_dir().context("read current directory")?;
    resolve_workspace_selector(cli, &store, &current_dir);
    if policy == BootstrapPolicy::ReadOnlyWorkspace {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| anyhow!("HOME is not set"))?;
        return super::read_only::bootstrap(cli, &store, &home, &current_dir);
    }
    if policy == BootstrapPolicy::RegistryOnly {
        let access_store = store.clone();
        return registry_only_bootstrap_with(
            cli,
            store,
            crate::workspace::command::preflight_registry_only,
            |prepared| registry_only_after_preflight(prepared, &access_store),
        );
    }

    if !crate::env::registry_is_current()? {
        crate::env::migrate_checked()?;
    }
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| anyhow!("HOME is not set"))?;
    let removal_json = crate::command::tasks::removal_mode(cli).unwrap_or(false);
    let interaction = if std::io::stdin().is_terminal() && !removal_json {
        InteractionMode::Interactive
    } else {
        InteractionMode::NonInteractive
    };
    let context = if interaction == InteractionMode::Interactive {
        let tty = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .context("open /dev/tty for workspace readiness")?;
        let mut writer = tty.try_clone().context("clone readiness terminal")?;
        let mut reader = BufReader::new(tty);
        bootstrap_with_io(
            cli,
            store,
            &home,
            &current_dir,
            interaction,
            &mut reader,
            &mut writer,
        )?
    } else {
        bootstrap_with_io(
            cli,
            store,
            &home,
            &current_dir,
            interaction,
            &mut std::io::empty(),
            &mut std::io::sink(),
        )?
    };
    // Mandatory managed-skill compatibility ran before bootstrap.
    if let BootstrapContext::Ready(command_context) = &context {
        validate_expected_workspace_id(
            std::env::var_os("BRAIN_WORKSPACE_ID").as_deref(),
            command_context.workspace.id(),
        )?;
        // A member brain knows nothing about is a gap it should close the next
        // time it sees them, on whatever command they happened to run. Only the
        // person at *this* machine is asked; other members' gaps are reported by
        // `brain workspace status`, never prompted for here.
        if !removal_json
            && crate::personalization::onboarding::prompts_for_missing_persona(invocation_for(cli))
        {
            crate::personalization::onboarding::prompt_for_missing_local_persona(
                &command_context.workspace,
            );
        }
    }
    Ok(context)
}

/// Resolve only an already registered identity for interrupted-receive routing.
pub(crate) fn recovery_record(cli: &mut crate::cli::Cli) -> Result<Option<super::WorkspaceRecord>> {
    enforce_strict_selector(cli)?;
    let store = RegistryStore::real();
    let Ok(registry) = RegistryStore::load_readable(store.path()) else {
        // Ordinary startup retains registry migration and diagnostic ownership.
        return Ok(None);
    };
    resolve_workspace_selector(cli, &store, &std::env::current_dir()?);
    let selected = registry.select(cli.workspace_selector.as_deref())?;
    validate_expected_workspace_id(
        std::env::var_os("BRAIN_WORKSPACE_ID").as_deref(),
        selected.record().workspace_id,
    )?;
    Ok(Some(selected.record().clone()))
}

mod selection;

use selection::{enforce_strict_selector, resolve_workspace_selector};

pub(super) fn validate_expected_workspace_id(
    raw_expected: Option<&std::ffi::OsStr>,
    selected: super::WorkspaceId,
) -> Result<()> {
    let Some(raw_expected) = raw_expected else {
        return Ok(());
    };
    let expected = raw_expected
        .to_str()
        .ok_or_else(|| anyhow!("BRAIN_WORKSPACE_ID is not valid UTF-8"))?;
    let expected = super::WorkspaceId::parse(expected)
        .map_err(|error| anyhow!("BRAIN_WORKSPACE_ID is invalid: {error}"))?;
    if expected != selected {
        anyhow::bail!(
            "BRAIN_WORKSPACE_ID {expected} does not match selected workspace UUID {selected}"
        );
    }
    Ok(())
}

/// Bootstrap against injected paths and terminal IO.
pub fn bootstrap_with_io(
    cli: &mut crate::cli::Cli,
    store: RegistryStore,
    home: &Path,
    current_dir: &Path,
    interaction: InteractionMode,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
) -> Result<BootstrapContext> {
    if crate::skills::repair::is_requested(cli) {
        anyhow::ensure!(
            cli.workspace_selector.is_none(),
            "--workspace conflicts with --all-workspaces"
        );
        return Ok(BootstrapContext::RegistryOnly(store));
    }
    if bootstrap_policy(invocation_for(cli)) == BootstrapPolicy::ReadOnlyWorkspace {
        return super::read_only::bootstrap(cli, &store, home, current_dir);
    }
    if bootstrap_policy(invocation_for(cli)) == BootstrapPolicy::RegistryOnly {
        crate::workspace::command::preflight_registry_only_with_io(
            cli,
            reader,
            writer,
            crate::theme::Theme::active(),
        )?;
        return Ok(BootstrapContext::RegistryOnly(store));
    }
    bootstrap_with_io_and_hook(
        cli,
        store,
        (home, current_dir),
        interaction,
        reader,
        writer,
        || Ok(()),
    )
}

/// Validate setup without migrating the registry or creating workspace state.
pub(crate) fn prepare_setup_request(cli: &mut crate::cli::Cli) -> Result<()> {
    enforce_strict_selector(cli)?;
    let store = RegistryStore::real();
    let current_dir = std::env::current_dir().context("read current directory")?;
    resolve_workspace_selector(cli, &store, &current_dir);
    crate::workspace::command::preflight_registry_only(cli)
}

/// Apply the same registry-only bootstrap after the request was prepared once.
pub(crate) fn prepared_setup_store(cli: &crate::cli::Cli) -> Result<RegistryStore> {
    let store = RegistryStore::real();
    registry_only_after_preflight(cli, &store)?;
    Ok(store)
}

fn registry_only_after_preflight(prepared: &crate::cli::Cli, store: &RegistryStore) -> Result<()> {
    let invocation = invocation_for(prepared);
    debug_assert_eq!(
        registry_only_prompt_order(invocation),
        Some(RegistryOnlyPromptOrder::BeforeMigration)
    );
    let should_migrate = match invocation {
        Invocation::WorkspaceCreate | Invocation::WorkspaceAttach => {
            crate::env::registry_setup_needs_migration()?
        }
        Invocation::WorkspaceRemove | Invocation::WorkspaceRepair => {
            !crate::env::registry_is_current()?
        }
        Invocation::User => !crate::env::registry_is_current()?,
        _ => false,
    };
    if should_migrate {
        crate::env::migrate_checked()?;
    }
    if !matches!(
        invocation,
        Invocation::WorkspaceCreate | Invocation::WorkspaceAttach
    ) {
        ensure_selected_registry_access_mode(store, prepared.workspace_selector.as_deref())?;
    }
    Ok(())
}

fn registry_only_bootstrap_with(
    cli: &mut crate::cli::Cli,
    store: RegistryStore,
    preflight: impl FnOnce(&mut crate::cli::Cli) -> Result<()>,
    after_preflight: impl FnOnce(&crate::cli::Cli) -> Result<()>,
) -> Result<BootstrapContext> {
    preflight(cli)?;
    after_preflight(cli)?;
    Ok(BootstrapContext::RegistryOnly(store))
}

fn bootstrap_with_io_and_hook(
    cli: &crate::cli::Cli,
    store: RegistryStore,
    paths: (&Path, &Path),
    interaction: InteractionMode,
    reader: &mut impl BufRead,
    writer: &mut impl Write,
    after_readiness: impl FnOnce() -> Result<()>,
) -> Result<BootstrapContext> {
    let (home, current_dir) = paths;
    let policy = bootstrap_policy(invocation_for(cli));
    match policy {
        BootstrapPolicy::None | BootstrapPolicy::InternalNoPrompt => {
            return Ok(BootstrapContext::None);
        }
        BootstrapPolicy::RegistryOnly => return Ok(BootstrapContext::RegistryOnly(store)),
        BootstrapPolicy::ReadOnlyWorkspace => {
            return super::read_only::bootstrap(cli, &store, home, current_dir);
        }
        BootstrapPolicy::ReadyWorkspace => {}
    }

    let registry = RegistryStore::load_from(store.path()).inspect_err(|error| {
        crate::logging::log(format!(
            "workspace: loading the registry {} failed: {error}",
            store.path().display()
        ));
    })?;
    let selected = registry
        .select(cli.workspace_selector.as_deref())
        .inspect_err(|error| {
            crate::logging::log(format!(
                "workspace: selecting {:?} failed: {error}",
                cli.workspace_selector
            ));
        })?;
    crate::logging::log(format!(
        "workspace: selected {} ({}) at {} interaction={interaction:?}",
        selected.canonical_name(),
        selected.record().workspace_id,
        selected.record().root.display()
    ));
    let canonical_name = selected.canonical_name().clone();
    let workspace_id = selected.record().workspace_id;
    let record = selected.record().clone();
    // Every command Brain suggests from here on names this workspace.
    super::selector::remember_selected(&canonical_name);
    let provisional = WorkspaceContext::new(
        home,
        record.workspace_id,
        canonical_name.clone(),
        &record.root,
        record.local_user_id.clone(),
        current_dir,
    )?;
    if invocation_for(cli) == Invocation::WorkspaceMigrate {
        anyhow::ensure!(
            selected.record().root.is_dir(),
            "workspace root {} is unavailable; restore it or detach the workspace",
            selected.record().root.display()
        );
        after_readiness()?;
        return context_from_record(&store, canonical_name, &record, home, current_dir);
    }
    // Set the machine up rather than reporting what it lacks: create the root
    // when this machine has never had it, fill it from the configured sync, and
    // seed PARA when there is nothing to pull. Migration is excluded above —
    // it is a transactional rewrite of an existing workspace, not a setup path.
    super::initialize::initialize_workspace_directory(
        &provisional,
        &store,
        super::initialize::performs_setup_sync(invocation_for(cli)),
    )?;
    let access_mode = if selected.canonical_name() == &registry.default_workspace {
        crate::access::AccessMode::Unrestricted
    } else {
        crate::access::AccessMode::WorkspaceOnly
    };
    // A root on the new engine takes the remote's access mode first (C16).
    if !crate::sync::v2::contact::awaiting(&provisional) {
        crate::access::ensure_portable_access_mode(&selected.record().root, access_mode)
            .map_err(|error| anyhow!("validate portable workspace access mode: {error:#}"))?;
    }
    let manifest = WorkspaceManifest::load(&selected.record().root, env!("CARGO_PKG_VERSION"));
    let users = crate::users::UsersStore::load(&provisional);
    let action = readiness_action_with_users(
        selected.canonical_name(),
        selected.record(),
        manifest,
        users,
        interaction,
    )?;
    crate::logging::log(format!(
        "workspace: readiness for {} is {action:?}",
        selected.canonical_name()
    ));
    match action {
        ReadinessAction::Ready(_) => {
            after_readiness()?;
            context_from_record(&store, canonical_name, &record, home, current_dir)
        }
        ReadinessAction::AdoptLocalUser(user_id) => {
            crate::logging::log(format!(
                "workspace: adopting the sole portable user {user_id} as the local actor of {}",
                canonical_name.as_str()
            ));
            adopt_local_user(&store, canonical_name.as_str(), workspace_id, &user_id).inspect_err(
                |error| {
                    crate::logging::log(format!(
                        "workspace: adopting the local user failed: {error:#}"
                    ));
                },
            )?;
            after_readiness()?;
            repaired_context(&store, &canonical_name, workspace_id, home, current_dir)
        }
        ReadinessAction::Prompt(fields) => {
            crate::logging::log(format!(
                "workspace: repairing {} interactively (fields: {fields:?})",
                canonical_name.as_str()
            ));
            repair_interactively(
                &store,
                canonical_name.as_str(),
                workspace_id,
                &fields,
                reader,
                writer,
            )?;
            after_readiness()?;
            repaired_context(&store, &canonical_name, workspace_id, home, current_dir)
        }
    }
}

/// Adopt the sole portable user as this machine's local actor. Runs with no
/// prompt for both interactive and headless commands, so any command against a
/// single-user workspace self-heals instead of failing with a follow-up command
/// to run. A themed note (stderr) reports the one-time link.
mod bootstrap_helpers;
use bootstrap_helpers::{
    adopt_local_user, context_from_record, ensure_selected_registry_access_mode,
    repair_interactively, repaired_context,
};
#[cfg(test)]
#[path = "bootstrap/tests.rs"]
mod tests;
