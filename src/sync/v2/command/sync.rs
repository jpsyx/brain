//! `brain sync`, `--push`, `--pull` and `--if-idle` under protocol 2 (plan
//! unit M5.2): submit a request, then follow it with phase lines on stderr.
//! Interrupting the command stops the following, never the sync: the runner
//! is another process.

use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use brain_sync::client::{RequestArgs, RequestId, RequestKind, RequestOutcome};

use super::narrate::{Narrator, summary};
use crate::cli::SyncArgs;
use crate::command::tasks::RenderedExit;
use crate::sync::v2::client;
use crate::theme::Theme;
use crate::workspace::WorkspaceContext;

/// How long a terminal follows a request: until it is done, in practice.
pub(super) const FOLLOW_LIMIT: Duration = Duration::from_secs(24 * 60 * 60);

/// The request a `brain sync` invocation makes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub kind: RequestKind,
    pub args: RequestArgs,
}

impl Ask {
    /// `Sync`, or `Publish` for `--push`, or `Discover` for `--pull`.
    ///
    /// # Errors
    ///
    /// When both `--push` and `--pull` are given.
    pub fn from_flags(args: &SyncArgs) -> Result<Self> {
        let kind = match (args.push, args.pull) {
            (true, true) => bail!("--push and --pull are mutually exclusive"),
            (true, false) => RequestKind::Publish,
            (false, true) => RequestKind::Discover,
            (false, false) => RequestKind::Sync,
        };
        Ok(Self {
            kind,
            args: RequestArgs {
                confirm_deletes: args.confirm_deletes,
                ..RequestArgs::default()
            },
        })
    }
}

/// Submits `ask` and follows it, or with `if_idle` returns once it is
/// recorded.
///
/// # Errors
///
/// When the request cannot be recorded, or it fails: then the error is
/// printed and the exit status is 1.
pub fn run(workspace: &WorkspaceContext, ask: &Ask, if_idle: bool) -> Result<()> {
    let theme = Theme::active();
    let name = workspace.name().as_str();
    crate::logging::log(format!(
        "sync v2 {} if_idle={if_idle} confirm_deletes={}",
        ask.kind.as_str(),
        ask.args.confirm_deletes
    ));
    let mut narrator = Narrator::new(ask.kind);
    if if_idle {
        client::submit(workspace, ask.kind, &ask.args)?;
        eprintln!(
            "{}",
            theme.info(&format!(
                "Queued a {} of {name}; the sync runner carries it out in the background.",
                noun(ask.kind)
            ))
        );
        return Ok(());
    }
    let was_awaiting = crate::sync::v2::contact::awaiting(workspace);
    eprintln!("{}", theme.info(&narrator.start(name)));
    let id = client::submit(workspace, ask.kind, &ask.args)?;
    finish(workspace, id, ask.kind, &mut narrator)?;
    if was_awaiting
        && !crate::sync::v2::contact::awaiting(workspace)
        && let Err(error) =
            crate::startup_migration::install_missing_workspace_hooks(workspace.root())
    {
        crate::logging::log(format!(
            "sync v2: installing missing lifecycle hooks after first contact failed: {error:#}"
        ));
    }
    let served = client::served_counts(workspace, id)?;
    let status = client::status(workspace)?;
    eprintln!("{}", theme.success(&summary(ask.kind, served, &status)));
    hints(workspace, &status, theme);
    Ok(())
}

/// Follows request `id` with `narrator`. Returns once it is done; a failed
/// request is printed and becomes exit status 1.
///
/// # Errors
///
/// When the ledger cannot be read, or the request failed.
pub fn finish(
    workspace: &WorkspaceContext,
    id: RequestId,
    kind: RequestKind,
    narrator: &mut Narrator,
) -> Result<()> {
    let theme = Theme::active();
    let outcome = client::follow(workspace, id, FOLLOW_LIMIT, &mut |status| {
        for line in narrator.observe(status, Instant::now()) {
            eprintln!("{}", theme.info(&line));
        }
    })?;
    let error = match outcome {
        RequestOutcome::Done => {
            crate::logging::log(format!(
                "sync v2 {} request {} done for {}",
                kind.as_str(),
                id.0,
                workspace.name().as_str()
            ));
            return Ok(());
        }
        RequestOutcome::Failed(error) => {
            crate::logging::log(format!(
                "sync v2 {} request {} failed for {}: {error}",
                kind.as_str(),
                id.0,
                workspace.name().as_str()
            ));
            error
        }
        RequestOutcome::TimedOut => {
            crate::logging::log(format!(
                "sync v2 {} request {} still running for {} at the follow limit",
                kind.as_str(),
                id.0,
                workspace.name().as_str()
            ));
            "it is still running".to_owned()
        }
    };
    let noun = noun(kind);
    let mut chars = noun.chars();
    let capital = chars
        .next()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or_default();
    eprintln!(
        "{}",
        theme.error(&format!("{capital}{} failed: {error}", chars.as_str()))
    );
    eprintln!(
        "{}",
        theme.muted(&format!(
            "The sync runner keeps retrying in the background; `brain sync status -w {}` shows how it goes.",
            workspace.name().as_str()
        ))
    );
    Err(RenderedExit(1).into())
}

/// What the request is called in messages.
const fn noun(kind: RequestKind) -> &'static str {
    match kind {
        RequestKind::Publish => "push",
        RequestKind::Discover => "pull",
        RequestKind::Repair => "repair",
        _ => "sync",
    }
}

/// Points at the commands that show what is not syncing and the conflicts.
fn hints(workspace: &WorkspaceContext, status: &brain_sync::client::Status, theme: Theme) {
    let name = workspace.name().as_str();
    if !status.pending.is_empty() {
        eprintln!(
            "{}",
            theme.muted(&format!(
                "`brain sync status -w {name}` lists the paths that are not syncing and why."
            ))
        );
    }
    if status.conflicts > 0 {
        eprintln!(
            "{}",
            theme.muted(&format!(
                "`brain sync conflicts -w {name}` lists the conflicts to review."
            ))
        );
    }
}
