//! Sync command grammar.

use clap::{Args, Subcommand};

#[derive(Args, Debug)]
pub struct SyncArgs {
    #[command(subcommand)]
    pub action: Option<SyncAction>,
    /// Bias this run to the local side (local wins same-file conflicts).
    #[arg(long, global = true)]
    pub push: bool,
    /// Bias this run to the remote side (remote wins same-file conflicts).
    #[arg(long, global = true)]
    pub pull: bool,
    /// Internal: run only if no sync is already in progress, otherwise exit
    /// silently (coalesce). Used by the detached background triggers so they
    /// never stack up; a user-run `brain sync` omits it and instead follows an
    /// in-flight sync.
    #[arg(long, global = true, hide = true)]
    pub if_idle: bool,
    /// Publish the deletions the delete guard held back (protocol 2 only).
    #[arg(long, global = true)]
    pub confirm_deletes: bool,
}

#[derive(Subcommand, Debug)]
pub enum SyncAction {
    /// Configure the B2 bucket credentials and establish the baseline: bind
    /// the workspace to the new sync engine and create or join its store.
    /// Values not given as flags are asked for on a terminal.
    Setup {
        /// Adopt a nonempty manifestless remote only when this exactly matches
        /// the selected workspace UUID.
        #[arg(long, value_name = "WORKSPACE_UUID")]
        adopt_workspace_id: Option<String>,
        #[command(flatten)]
        credentials: SetupCredentials,
    },
    /// Repair sync metadata by recreating the marker and baseline.
    Repair,
    /// Deprecated alias for `repair`; kept hidden for old docs/scripts.
    #[command(hide = true)]
    Init,
    /// Show the last run, pending changes, and open conflicts.
    Status,
    /// List open conflicts. With `--json`, emit structured JSON (legacy: one
    /// object per original, with its copies + filesystem metadata; protocol
    /// 2: a versioned document with each conflict's current and restorable
    /// versions) instead of the themed human-readable list. With `--dismiss`
    /// (protocol 2), keep the current versions and close the conflicts.
    Conflicts {
        /// Emit structured JSON instead of the themed human-readable list.
        #[arg(long, conflicts_with = "dismiss")]
        json: bool,
        /// Keep the current version of the named conflicts, on every Mac
        /// (protocol 2). With no path and no `--all`, pick interactively.
        #[arg(long)]
        dismiss: bool,
        /// With `--dismiss`: every open conflict.
        #[arg(long, requires = "dismiss", conflicts_with = "path")]
        all: bool,
        /// Only the conflicts of this path, relative to the workspace root
        /// (protocol 2).
        path: Option<String>,
        #[command(flatten)]
        cell: ConflictCell,
        /// With `--dismiss` of one conflict: the current version you reviewed
        /// (its revision id or a unique prefix). Nothing changes unless it is
        /// still current.
        #[arg(long, value_name = "ID", requires = "dismiss")]
        winner: Option<String>,
        /// With `--dismiss` of one conflict: another version you reviewed
        /// (its revision id or a unique prefix); repeat it for each one.
        /// Nothing changes unless they are still exactly the other versions.
        #[arg(long = "loser", value_name = "ID", requires = "dismiss")]
        losers: Vec<String>,
    },
    /// Make a version that lost a conflict current again, on every Mac
    /// (protocol 2). With values missing on a terminal, pick interactively.
    Restore {
        /// The conflicted path, relative to the workspace root.
        path: Option<String>,
        /// The version to restore: its revision id, or a unique prefix.
        /// May be omitted when the conflict has one restorable version.
        #[arg(long, value_name = "ID")]
        revision: Option<String>,
        #[command(flatten)]
        cell: ConflictCell,
        /// The current version you reviewed (its revision id or a unique
        /// prefix). Nothing changes unless it is still current.
        #[arg(long, value_name = "ID")]
        winner: Option<String>,
        /// Another version you reviewed (its revision id or a unique
        /// prefix); repeat it for each one. Nothing changes unless they are
        /// still exactly the other versions.
        #[arg(long = "loser", value_name = "ID")]
        losers: Vec<String>,
    },
    /// Delete the resolved conflict copies for one or more canonical originals
    /// (after you have merged into them). With no argument, pick interactively.
    /// Under protocol 2 it walks each conflict, offering restore or dismiss;
    /// with paths, it dismisses their conflicts.
    Resolve {
        /// Canonical original path(s) to resolve (relative to the brain root).
        originals: Vec<String>,
    },
    /// Keep sync from replacing a file while you edit it (protocol 2). Its
    /// own edits still sync; incoming changes wait until it is unprotected.
    /// With no path on a terminal, asks for one.
    Protect {
        /// The file, relative to the workspace root (or absolute inside it).
        path: Option<String>,
        /// Protect it only while this process runs (an editor), instead of
        /// until `unprotect`.
        #[arg(long, value_name = "PID")]
        owner_pid: Option<u32>,
    },
    /// End the protection `protect` gave a file; a change that waited for it
    /// applies now (protocol 2). With no path on a terminal, asks for one.
    Unprotect {
        /// The file, relative to the workspace root (or absolute inside it).
        path: Option<String>,
    },
    /// Internal: serve this workspace's v2 sync runner, or exit silently
    /// when another process already does.
    #[command(name = "__runner", hide = true)]
    Runner,
}

/// The environment variable `brain sync setup` reads the B2 application key
/// from when `--b2-app-key` is not given, which keeps the key out of the
/// process list.
pub const B2_APP_KEY_ENV: &str = "BRAIN_B2_APP_KEY";

/// The Backblaze values `brain sync setup` writes. Each one not given is
/// asked for on a terminal, or taken from the existing `sync` block.
#[derive(Args, Debug, Clone, Default, PartialEq, Eq)]
pub struct SetupCredentials {
    /// The private B2 bucket to sync with.
    #[arg(long, value_name = "NAME")]
    pub b2_bucket: Option<String>,
    /// The B2 application key's keyID.
    #[arg(long, value_name = "ID")]
    pub b2_key_id: Option<String>,
    /// The B2 application key itself. Prefer `BRAIN_B2_APP_KEY` in the
    /// environment: a flag's value shows in the process list.
    #[arg(long, value_name = "KEY", env = B2_APP_KEY_ENV, hide_env_values = true)]
    pub b2_app_key: Option<String>,
}

/// Which cell of a table or metadata document a conflict command means
/// (protocol 2). A path alone means every conflict of that path.
#[derive(Args, Debug, Clone, Default, PartialEq, Eq)]
pub struct ConflictCell {
    /// A table row, by its key (`task_uuid`).
    #[arg(long, value_name = "KEY")]
    pub row: Option<String>,
    /// A field of that row.
    #[arg(long, value_name = "NAME", requires = "row")]
    pub field: Option<String>,
    /// A metadata document's top-level key.
    #[arg(long = "key", value_name = "NAME", conflicts_with = "row")]
    pub meta_key: Option<String>,
}

impl ConflictCell {
    /// True when no cell value was given.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.row.is_none() && self.field.is_none() && self.meta_key.is_none()
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::{SyncAction, SyncArgs};
    use crate::cli::Cli;

    #[test]
    fn sync_help_retains_setup_repair_and_resolve_guidance() {
        let help = Cli::try_parse_from(["brain", "sync", "--help"])
            .unwrap_err()
            .to_string();

        assert!(help.contains("credentials and establish the baseline"));
        assert!(help.contains("recreating the marker and baseline"));
        assert!(help.contains("With no argument, pick interactively"));
        assert!(help.contains("one object per original"));
        assert!(help.contains("--confirm-deletes"));
    }

    #[test]
    fn the_app_key_can_come_from_the_environment_and_never_shows_in_help() {
        use clap::CommandFactory as _;
        let mut cli = Cli::command();
        let setup = cli
            .find_subcommand_mut("sync")
            .and_then(|sync| sync.find_subcommand_mut("setup"))
            .expect("brain sync setup");
        let key = setup
            .get_arguments()
            .find(|arg| arg.get_id() == "b2_app_key")
            .expect("--b2-app-key");

        assert_eq!(
            key.get_env().and_then(|name| name.to_str()),
            Some(super::B2_APP_KEY_ENV)
        );
        assert!(key.is_hide_env_values_set());
    }

    fn action(argv: &[&str]) -> SyncAction {
        let cli = Cli::try_parse_from(argv).expect("parsed");
        let Some(crate::cli::Cmd::Sync(SyncArgs {
            action: Some(action),
            ..
        })) = cli.command
        else {
            panic!("expected a sync action");
        };
        action
    }

    #[test]
    fn restore_and_dismiss_take_every_value_as_a_flag() {
        let SyncAction::Restore {
            path,
            revision,
            cell,
            ..
        } = action(&[
            "brain",
            "sync",
            "restore",
            "tasks/tasks.csv",
            "--revision",
            "ab12",
            "--row",
            "r1",
            "--field",
            "priority",
        ])
        else {
            panic!("expected restore");
        };
        assert_eq!(path.as_deref(), Some("tasks/tasks.csv"));
        assert_eq!(revision.as_deref(), Some("ab12"));
        assert_eq!(cell.row.as_deref(), Some("r1"));
        assert_eq!(cell.field.as_deref(), Some("priority"));

        let SyncAction::Conflicts {
            dismiss, all, path, ..
        } = action(&["brain", "sync", "conflicts", "--dismiss", "--all"])
        else {
            panic!("expected conflicts");
        };
        assert!(dismiss && all && path.is_none());
        let SyncAction::Conflicts { cell, .. } = action(&[
            "brain",
            "sync",
            "conflicts",
            "--dismiss",
            "p.json",
            "--key",
            "title",
        ]) else {
            panic!("expected conflicts");
        };
        assert_eq!(cell.meta_key.as_deref(), Some("title"));
        for argv in [
            &[
                "brain", "sync", "restore", "a.md", "--winner", "aa", "--loser", "11", "--loser",
                "12",
            ][..],
            &[
                "brain",
                "sync",
                "conflicts",
                "--dismiss",
                "a.md",
                "--winner",
                "aa",
                "--loser",
                "11",
                "--loser",
                "12",
            ],
        ] {
            let (SyncAction::Restore { winner, losers, .. }
            | SyncAction::Conflicts { winner, losers, .. }) = action(argv)
            else {
                panic!("expected restore or conflicts");
            };
            assert_eq!(winner.as_deref(), Some("aa"));
            assert_eq!(losers, ["11", "12"]);
        }

        for refused in [
            &["brain", "sync", "conflicts", "--all"][..],
            &["brain", "sync", "conflicts", "--loser", "11"],
            &["brain", "sync", "conflicts", "--json", "--dismiss"],
            &["brain", "sync", "conflicts", "--dismiss", "--all", "a.md"],
            &["brain", "sync", "restore", "t.csv", "--field", "f"],
            &[
                "brain", "sync", "restore", "t.csv", "--row", "r", "--key", "k",
            ],
        ] {
            assert!(
                Cli::try_parse_from(refused).is_err(),
                "accepted {refused:?}"
            );
        }
    }

    #[test]
    fn protect_and_unprotect_take_every_value_as_a_flag() {
        let SyncAction::Protect { path, owner_pid } = action(&[
            "brain",
            "sync",
            "protect",
            "--owner-pid",
            "4242",
            "notes/a.md",
        ]) else {
            panic!("expected protect");
        };
        assert_eq!(path.as_deref(), Some("notes/a.md"));
        assert_eq!(owner_pid, Some(4242));
        let SyncAction::Protect { path, owner_pid } = action(&["brain", "sync", "protect"]) else {
            panic!("expected protect");
        };
        assert!(path.is_none() && owner_pid.is_none());
        let SyncAction::Unprotect { path } = action(&["brain", "sync", "unprotect", "a.md"]) else {
            panic!("expected unprotect");
        };
        assert_eq!(path.as_deref(), Some("a.md"));
        assert!(Cli::try_parse_from(["brain", "sync", "protect", "--owner-pid", "x"]).is_err());
    }

    #[test]
    fn confirm_deletes_is_a_flag_of_every_sync_command() {
        let cli = Cli::try_parse_from(["brain", "sync", "--confirm-deletes"]).expect("the flag");
        let Some(crate::cli::Cmd::Sync(args)) = cli.command else {
            panic!("expected sync arguments");
        };
        assert!(args.confirm_deletes);
        assert!(Cli::try_parse_from(["brain", "sync", "repair", "--confirm-deletes"]).is_ok());
    }

    #[test]
    fn setup_accepts_only_an_exact_workspace_uuid_as_noninteractive_adoption_authority() {
        let cli = Cli::try_parse_from([
            "brain",
            "sync",
            "setup",
            "--adopt-workspace-id",
            "8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b",
        ])
        .expect("dedicated adoption authority flag");

        let Some(crate::cli::Cmd::Sync(SyncArgs {
            action: Some(SyncAction::Setup {
                adopt_workspace_id, ..
            }),
            ..
        })) = cli.command
        else {
            panic!("expected sync setup arguments");
        };
        assert_eq!(
            adopt_workspace_id.as_deref(),
            Some("8ccd7c41-1b6e-4a3c-b91e-1b0117b77a2b")
        );
        assert!(
            Cli::try_parse_from(["brain", "sync", "setup", "--yes"]).is_err(),
            "a generic confirmation flag must not authorize adoption"
        );

        let help = Cli::try_parse_from(["brain", "sync", "setup", "--help"])
            .unwrap_err()
            .to_string();
        assert!(help.contains("--adopt-workspace-id <WORKSPACE_UUID>"));
        assert!(help.contains("nonempty manifestless remote"));
    }
}
