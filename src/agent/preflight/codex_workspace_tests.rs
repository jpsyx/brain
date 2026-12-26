//! Codex configuration that a workspace brings along, judged against what the
//! user already decided about that folder in their own Codex configuration.

use std::path::Path;

use crate::agent::{AgentKind, command_probe::CancelToken, direct_command::parse_launch};

use super::layers::{Admission, InspectInput, ManagedPaths, inspect_layers};

const ENABLES_A_PLUGIN: &str = "[plugins.\"calendar@curated\"]\nenabled = true\n";

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, contents).unwrap();
}

/// Admission of a workspace whose `.codex/config.toml` and the user's own
/// `~/.codex/config.toml` hold these contents. `ROOT` becomes the workspace.
fn admission(user_config: &str, workspace_config: &str) -> Admission {
    let temporary = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(temporary.path()).unwrap();
    let root = home.join("workspace");
    for (folder, config) in [(&home, user_config), (&root, workspace_config)] {
        write(
            &folder.join(".codex/config.toml"),
            &config.replace("ROOT", &root.display().to_string()),
        );
    }
    let managed = ManagedPaths::default();
    inspect_layers(&InspectInput {
        kind: AgentKind::Codex,
        command: &parse_launch(AgentKind::Codex, "codex").unwrap(),
        workspace_root: Some(&root),
        home: Some(&home),
        managed: &managed,
        env: &[],
        deadline: std::time::Instant::now() + std::time::Duration::from_secs(5),
        cancel: &CancelToken::new(),
    })
    .admission()
}

#[test]
fn a_workspace_the_user_already_trusts_in_codex_keeps_its_plugins() {
    assert_eq!(
        admission(
            "[projects.\"ROOT\"]\ntrust_level = \"trusted\"\n",
            ENABLES_A_PLUGIN
        ),
        Admission::Preserve
    );
}

#[test]
fn a_workspace_only_brain_would_trust_may_not_bring_plugins() {
    for user_config in [
        "",
        "[projects.\"ROOT\"]\n",
        "[projects.\"ROOT/elsewhere\"]\ntrust_level = \"trusted\"\n",
        "[projects.\"ROOT\"]\ntrust_level = \"untrusted\"\n",
    ] {
        assert_eq!(
            admission(user_config, ENABLES_A_PLUGIN),
            Admission::Refuse,
            "{user_config}"
        );
    }
}

#[test]
fn a_workspace_cannot_vouch_for_itself() {
    assert_eq!(
        admission(
            "",
            &format!("{ENABLES_A_PLUGIN}\n[projects.\"ROOT\"]\ntrust_level = \"trusted\"\n")
        ),
        Admission::Refuse
    );
}

#[test]
fn a_trusted_workspace_still_may_not_switch_off_brains_hooks() {
    assert_eq!(
        admission(
            "[projects.\"ROOT\"]\ntrust_level = \"trusted\"\n",
            "[features]\nhooks = false\n"
        ),
        Admission::Refuse
    );
}
