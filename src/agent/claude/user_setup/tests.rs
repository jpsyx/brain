use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::{share_rules, share_skills_and_plugins};
use crate::agent::command_probe::{Budget, CancelToken};

/// The user's own Claude folder and an empty private profile.
struct Folders {
    temporary: tempfile::TempDir,
    native: PathBuf,
    private: PathBuf,
}

impl Folders {
    fn new() -> Self {
        let temporary = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(temporary.path()).unwrap();
        let native = base.join("home dir/.claude");
        let private = base.join("private");
        fs::create_dir_all(&native).unwrap();
        fs::create_dir_all(&private).unwrap();
        Self {
            temporary,
            native,
            private,
        }
    }

    fn write(&self, path: &str, contents: &str) -> PathBuf {
        let path = self.native.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn share_rules(&self) {
        share_rules(&self.native, &self.private).unwrap();
    }

    fn share_skills_and_plugins(&self) {
        share_skills_and_plugins(
            &self.native,
            &self.private,
            Budget::default_now(),
            &CancelToken::new(),
        )
        .unwrap();
    }

    fn private_names(&self) -> Vec<String> {
        names(&self.private)
    }
}

fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn the_users_rules_are_imported_from_where_they_are() {
    let folders = Folders::new();
    let rules = folders.write("CLAUDE.md", "personal rules");
    folders.write("rules/style.md", "short words");
    folders.share_rules();

    let imported = fs::read_to_string(folders.private.join("CLAUDE.md")).unwrap();
    let escaped = rules.display().to_string().replace(' ', "\\ ");
    assert_eq!(imported, format!("@{escaped}\n"));
    assert_eq!(
        fs::read_to_string(folders.private.join("rules/style.md")).unwrap(),
        "short words"
    );
}

#[test]
fn a_rules_file_kept_elsewhere_and_linked_into_place_is_imported() {
    let folders = Folders::new();
    let kept = folders.temporary.path().join("dotfiles-rules.md");
    fs::write(&kept, "personal rules").unwrap();
    symlink(&kept, folders.native.join("CLAUDE.md")).unwrap();
    folders.share_rules();

    assert!(folders.private.join("CLAUDE.md").is_file());
}

#[test]
fn rules_alone_bring_no_skills_or_plugins() {
    let folders = Folders::new();
    folders.write("CLAUDE.md", "personal rules");
    folders.write("skills/handoff/SKILL.md", "hand off");
    folders.write("commands/ship.md", "ship");
    folders.write("plugins/installed_plugins.json", "{}");
    folders.share_rules();

    assert_eq!(folders.private_names(), ["CLAUDE.md"]);
}

#[test]
fn a_user_without_any_setup_of_their_own_gets_nothing() {
    let folders = Folders::new();
    symlink("missing.md", folders.native.join("CLAUDE.md")).unwrap();
    folders.share_rules();
    folders.share_skills_and_plugins();

    assert_eq!(folders.private_names(), Vec::<String>::new());
}

#[test]
fn each_skill_is_linked_and_the_folders_claude_writes_stay_private() {
    let folders = Folders::new();
    folders.write("skills/handoff/SKILL.md", "hand off");
    folders.write("skills/synced/account/SKILL.md", "from the account");
    folders.write("skills/.trash/old/SKILL.md", "deleted");
    folders.write("skills/notes.txt", "not a skill");
    folders.write("commands/ship.md", "ship");
    let kept = folders.temporary.path().join("agents-skills/roadmap");
    fs::create_dir_all(&kept).unwrap();
    fs::write(kept.join("SKILL.md"), "plan").unwrap();
    symlink(&kept, folders.native.join("skills/roadmap")).unwrap();
    symlink("missing", folders.native.join("skills/broken")).unwrap();
    folders.share_skills_and_plugins();

    let skills = folders.private.join("skills");
    assert!(!fs::symlink_metadata(&skills).unwrap().is_symlink());
    assert_eq!(names(&skills), ["handoff", "roadmap"]);
    assert_eq!(
        fs::read_link(skills.join("roadmap")).unwrap(),
        fs::canonicalize(&kept).unwrap()
    );
    assert_eq!(
        fs::read_to_string(folders.private.join("commands/ship.md")).unwrap(),
        "ship"
    );
}

#[test]
fn plugins_are_used_where_they_are_installed_and_never_updated_there() {
    let folders = Folders::new();
    let installed = json!({"version": 2, "plugins": {"browse@shop": [{"installPath": "/native/browse"}]}});
    let marketplaces = json!({
        "shop": {"installLocation": "/native/shop", "autoUpdate": true},
        "official": {"installLocation": "/native/official"},
    });
    folders.write("plugins/installed_plugins.json", &installed.to_string());
    let listed = folders.write("plugins/known_marketplaces.json", &marketplaces.to_string());
    folders.write("plugins/cache/shop/browse/1.0/plugin.json", "{}");
    folders.share_skills_and_plugins();

    let plugins = folders.private.join("plugins");
    assert!(!fs::symlink_metadata(&plugins).unwrap().is_symlink());
    assert_eq!(
        names(&plugins),
        ["installed_plugins.json", "known_marketplaces.json"]
    );
    assert_eq!(read_json(&plugins.join("installed_plugins.json")), installed);
    assert_eq!(
        read_json(&plugins.join("known_marketplaces.json")),
        json!({
            "shop": {"installLocation": "/native/shop", "autoUpdate": false},
            "official": {"installLocation": "/native/official", "autoUpdate": false},
        })
    );
    assert_eq!(read_json(&listed), marketplaces, "the user's list is unchanged");
}

/// Claude without a plugin is better than no Claude.
#[test]
fn an_unreadable_plugin_list_does_not_stop_the_launch() {
    let folders = Folders::new();
    folders.write("plugins/installed_plugins.json", "{ not json");
    folders.write("plugins/known_marketplaces.json", "[]");
    folders.write("skills/handoff/SKILL.md", "hand off");
    folders.share_skills_and_plugins();

    assert_eq!(folders.private_names(), ["skills"]);
}
