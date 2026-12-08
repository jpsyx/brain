//! `brain sync setup`.
//!
//! Check rclone, collect the B2 bucket + credentials into the brain-env
//! `sync` block, verify the remote workspace identity, bind the workspace to
//! the new sync engine, and create or join its store.
//!
//! Interactive on /dev/tty; only the input validation is pure and unit-tested.

use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anyhow::{Result, bail};

use crate::sync::config::SyncConfig;
use crate::theme::Theme;
use crate::workspace::{WorkspaceId, WorkspaceName};

mod intro;
mod sync_block;
mod values;
pub use intro::setup_intro;
use sync_block::{bind_v2, sync_block};

/// Whether setup has enough authority to adopt a nonempty manifestless target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdoptionAuthorization {
    NeedsInteractiveConfirmation,
    Authorized,
}

/// Validate the dedicated noninteractive adoption flag against the selected
/// workspace identity. Absence deliberately requires a separate human prompt.
pub fn adoption_authorization(
    local_workspace_id: WorkspaceId,
    provided_workspace_id: Option<&str>,
) -> Result<AdoptionAuthorization> {
    let Some(provided_workspace_id) = provided_workspace_id else {
        return Ok(AdoptionAuthorization::NeedsInteractiveConfirmation);
    };
    let provided = WorkspaceId::parse(provided_workspace_id)
        .map_err(|_| anyhow::anyhow!("--adopt-workspace-id must be a valid workspace UUID"))?;
    if provided != local_workspace_id {
        bail!(
            "--adopt-workspace-id {provided} does not match selected workspace UUID {local_workspace_id}"
        );
    }
    Ok(AdoptionAuthorization::Authorized)
}

/// Render the selected local identity and the configured target's observed
/// ownership state before setup asks for any adoption confirmation.
#[must_use]
pub fn format_identity_summary(
    local_name: &WorkspaceName,
    local_workspace_id: WorkspaceId,
    remote_target: &str,
    observed: &crate::sync::identity::RemoteIdentityObservation,
    theme: Theme,
) -> String {
    use crate::sync::identity::RemoteIdentityObservation;

    let status = match observed {
        RemoteIdentityObservation::Empty => theme.info("empty, no workspace manifest"),
        RemoteIdentityObservation::ManifestlessNonempty => {
            theme.warning("nonempty, no workspace manifest")
        }
        RemoteIdentityObservation::CompatibleManifest { .. } => {
            theme.success("compatible workspace manifest")
        }
        RemoteIdentityObservation::InvalidManifest { error } => theme.error(&format!(
            "invalid or incompatible workspace manifest ({error})"
        )),
        RemoteIdentityObservation::UnreadableManifest { message } => theme.error(&format!(
            "workspace manifest is present but unreadable ({message})"
        )),
    };
    let mut summary = format!(
        "{}\n  {} {}\n  {} {}\n  {} {}\n  {} {}",
        theme.heading("Workspace identity"),
        theme.muted("Local workspace:"),
        theme.value(local_name.as_str()),
        theme.muted("Local UUID:"),
        theme.value(&local_workspace_id.to_string()),
        theme.muted("Remote target:"),
        theme.value(remote_target),
        theme.muted("Remote status:"),
        status,
    );
    if let RemoteIdentityObservation::CompatibleManifest { workspace_id } = observed {
        write!(
            &mut summary,
            "\n  {} {}",
            theme.muted("Remote UUID:"),
            theme.value(&workspace_id.to_string())
        )
        .expect("writing to a String cannot fail");
    }
    summary
}

fn adoption_for_observation(
    local_workspace_id: WorkspaceId,
    authorization: AdoptionAuthorization,
    observed: &crate::sync::identity::RemoteIdentityObservation,
    confirm: impl FnOnce() -> Result<bool>,
) -> Result<crate::sync::identity::ManifestlessRemoteAdoption> {
    use crate::sync::identity::{ManifestlessRemoteAdoption, RemoteIdentityObservation};

    if observed != &RemoteIdentityObservation::ManifestlessNonempty {
        return Ok(ManifestlessRemoteAdoption::Refuse);
    }
    match authorization {
        AdoptionAuthorization::Authorized => {
            Ok(ManifestlessRemoteAdoption::Authorized(local_workspace_id))
        }
        AdoptionAuthorization::NeedsInteractiveConfirmation if confirm()? => {
            Ok(ManifestlessRemoteAdoption::Authorized(local_workspace_id))
        }
        AdoptionAuthorization::NeedsInteractiveConfirmation => {
            bail!("remote workspace adoption was not confirmed; no changes were made")
        }
    }
}

/// Parse a yes/no answer. Yes-ish (`y`/`yes`, case-insensitive) is `true`;
/// anything else, including empty, is `false` — so the safe default is "no
/// bucket yet", which shows the walkthrough.
#[must_use]
pub fn parse_yes_no(input: &str) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// The step-by-step Backblaze bucket + application-key walkthrough shown when
/// the user doesn't have a bucket yet. Pure static text, so a unit test guards
/// that it keeps covering every critical setting.
#[must_use]
pub fn bucket_walkthrough() -> String {
    "\
No problem — we'll walk you through it (about 2 minutes):

  1. Sign in at https://www.backblaze.com (a free account is fine to start).

  2. B2 Cloud Storage -> Buckets -> \"Create a Bucket\":
       - Bucket Unique Name:  a globally-unique name (e.g. \"yourname-brain\")
       - Files in Bucket are: Private
       - Default Encryption:  Enable  (Backblaze-managed; nothing for you to hold)
       - Object Lock:         Disable (sync must be able to update and delete files)

  3. Account -> Application Keys -> \"Add a New Application Key\":
       - Name:            brain-sync
       - Allow access to: the bucket you just created (scope it to only that one)
       - Leave the file-name prefix and duration blank.
       - Create it, then COPY both values right away:
           * keyID
           * applicationKey  (shown ONLY once -- copy it before you leave the page)

  Backblaze manages the encryption key, so there is nothing you can lose that
  would lock you out, and your notes also stay on this machine.
"
    .to_owned()
}

/// Validate collected setup inputs before writing them to env. Pure.
pub fn validate(bucket: &str, key_id: &str, app_key: &str) -> Result<()> {
    if bucket.trim().is_empty() {
        bail!("bucket name is required");
    }
    if key_id.trim().is_empty() || app_key.trim().is_empty() {
        bail!("both a B2 key ID and application key are required");
    }
    Ok(())
}

/// `brain sync setup`.
///
/// Verifies the remote workspace identity, binds the workspace's `sync`
/// block to the new engine, and has the runner create or join the store
/// (plan unit M5.9). Values missing from `credentials` are asked for on a
/// terminal, or taken from the existing block without one.
pub fn run(
    command: &crate::workspace::CommandContext,
    adopt_workspace_id: Option<&str>,
    credentials: &crate::cli::SetupCredentials,
) -> Result<()> {
    let theme = Theme::active();
    crate::logging::log(format!(
        "sync setup: starting for {} adopt={}",
        command.workspace.name().as_str(),
        adopt_workspace_id.is_some()
    ));
    if !crate::sync::run::rclone_present() {
        crate::logging::log("sync setup: rclone is not installed; showing install guidance");
        eprintln!(
            "{}",
            crate::sync::run::missing_rclone_guidance(theme, "brain sync setup")
        );
        return Ok(());
    }
    println!("{}", theme.heading("Brain sync setup"));
    println!("{}", setup_intro(theme));

    let interactive = std::io::stdin().is_terminal();
    let name = command.workspace.name();
    let existing = SyncConfig::load(command);
    let previous = crate::env::get_raw(command, "sync");
    let values = if interactive {
        values::on_terminal(credentials, &existing, theme)
    } else {
        values::without_terminal(credentials, &existing, name.as_str())
    }
    .inspect_err(|error| {
        crate::logging::log(format!(
            "sync setup: collecting the setup values failed: {error:#}"
        ));
    })?;
    // The values themselves (bucket, key ID, application key) are never logged.
    validate(&values.bucket, &values.key_id, &values.app_key).inspect_err(|error| {
        crate::logging::log(format!("sync setup: validation failed: {error:#}"));
    })?;

    let mut block = sync_block(&values.bucket, &values.key_id, &values.app_key, &previous);
    bind_v2(&mut block);
    let candidate: SyncConfig = serde_json::from_value(block.clone())?;
    let remote = crate::sync::remote::build_remote(&candidate);
    let root = command.workspace.root();
    let local_id = command.workspace.id();
    let adoption = adoption_authorization(local_id, adopt_workspace_id)?;
    let identity = || {
        println!("{}", theme.info("Validating the local workspace manifest…"));
        println!("{}", theme.info("Probing the remote workspace identity…"));
        crate::sync::identity::ensure_remote_identity_for_setup_with_authorization(
            root,
            local_id,
            &remote,
            |observed| {
                println!();
                println!(
                    "{}",
                    format_identity_summary(name, local_id, &remote.arg, observed, theme)
                );
                adoption_for_observation(local_id, adoption, observed, || {
                    if !interactive {
                        bail!(
                            "the remote holds files but no workspace manifest; adopt it for this workspace with `brain sync setup -w {} --adopt-workspace-id {local_id}`",
                            name.as_str()
                        );
                    }
                    confirm_manifestless_adoption(theme, name, local_id)
                })
            },
        )
        .map(|_| ())
    };
    // The runner reads the block from the registry, so the new engine's
    // baseline writes it first and puts the previous one back on failure.
    let baseline = || {
        println!("{}", theme.info("Creating or joining the sync store…"));
        crate::sync::v2::command::setup::establish_for(command, previous.as_ref(), block.clone())
            .map(|()| crate::sync::verify::Outcome::Clean)
    };
    let paths = command.workspace.paths();
    let staged = if crate::sync::v2::quiet::needs_quiet_for(&existing) {
        crate::logging::log("sync setup: running the stages under the sync lock");
        run_setup_stages(paths, identity, || Ok(()), baseline)
    } else {
        crate::logging::log("sync setup: running the stages without the sync lock");
        run_unlocked_setup_stages(paths, identity, || Ok(()), baseline)
    };
    if let Err(error) = staged {
        crate::logging::log(format!("sync setup: a setup stage failed: {error:#}"));
        return Err(error);
    }
    crate::logging::log(format!(
        "sync setup: configured {}",
        command.workspace.name().as_str()
    ));
    println!("{}", theme.success("✓ sync configured."));
    Ok(())
}

pub fn prepare_current_schema_for_setup_with_transport(
    paths: &crate::workspace::WorkspacePaths,
    root: &std::path::Path,
    remote_schema: Option<&str>,
    remote_csvs: crate::sync::csv_merge::RemoteCsvState,
    publish: impl FnMut(&str, &[u8]) -> bool,
) -> Result<bool> {
    let local = crate::tasks::schema::inspect_inactive(root)?;
    if !local.current {
        return Ok(false);
    }
    let remote = crate::sync::csv_merge::remote_schema_status(remote_schema)?;
    if remote == crate::sync::csv_merge::SchemaStatus::Current {
        return Ok(false);
    }
    // Whether the remote holds legacy *rows*, not whether CSV files exist. Mere
    // existence had blocked initialization of a remote whose CSVs were already
    // current, leaving neither `brain sync` nor `brain sync setup` able to run.
    if remote_csvs == crate::sync::csv_merge::RemoteCsvState::Legacy {
        bail!(
            "current local task schema cannot overwrite legacy remote task rows; run `{}` to reconcile the remote workspace first",
            crate::workspace::suggest("workspace migrate")
        );
    }
    crate::migration::publish_task_schema_transition_with_transport(
        paths,
        root,
        remote_schema,
        publish,
    )?;
    Ok(true)
}

/// The setup stages of a workspace still on the legacy engine: under its
/// sync lock, so no legacy sync runs while the workspace is rebound.
fn run_setup_stages(
    paths: &crate::workspace::WorkspacePaths,
    identity: impl FnOnce() -> Result<()>,
    persist_credentials: impl FnOnce() -> Result<()>,
    baseline: impl FnOnce() -> Result<crate::sync::verify::Outcome>,
) -> Result<()> {
    let _guard = crate::sync::lock::try_acquire(&paths.sync_lock()).ok_or_else(|| {
        anyhow::anyhow!("another sync owns this workspace; retry setup after it finishes")
    })?;
    run_unlocked_setup_stages(paths, identity, persist_credentials, baseline)
}

/// The setup stages in order: no migration in progress, the remote
/// identity, the baseline, then the credentials once the baseline is clean.
/// A workspace on the new engine takes no sync lock (design 4.12).
fn run_unlocked_setup_stages(
    paths: &crate::workspace::WorkspacePaths,
    identity: impl FnOnce() -> Result<()>,
    persist_credentials: impl FnOnce() -> Result<()>,
    baseline: impl FnOnce() -> Result<crate::sync::verify::Outcome>,
) -> Result<()> {
    crate::migration::require_no_active_rollout(paths)?;
    identity()?;
    match baseline()? {
        crate::sync::verify::Outcome::Clean => persist_credentials(),
        crate::sync::verify::Outcome::NeedsAttention(message)
        | crate::sync::verify::Outcome::Aborted(message) => {
            bail!("initial sync baseline was not clean: {message}")
        }
    }
}

mod prompt;

pub(crate) use prompt::prompt;
use prompt::{ask_has_bucket, confirm_manifestless_adoption};

#[cfg(test)]
mod tests;
