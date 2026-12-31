//! The real `brain server` commands beside live and ended TUIs.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use super::{WAIT, helper::Tui, output};
use brain::ownership::schema::record_path;

/// The exit code, and everything the command printed.
fn brain(home: &Path, arguments: &[&str]) -> (i32, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_brain"));
    command
        .args(arguments)
        .stdin(Stdio::null())
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("BRAIN_WORKSPACE")
        .env_remove("BRAIN_WORKSPACE_ID")
        .env("NO_COLOR", "1")
        .current_dir(home);
    let output = output::run(&mut command, Instant::now() + WAIT, "brain server command").unwrap();
    let mut text = String::from_utf8(output.stdout).unwrap();
    text.push_str(&String::from_utf8(output.stderr).unwrap());
    (output.status.code().unwrap(), text)
}

/// Every file of the record and its note, with its bytes.
fn files(home: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut folders = [".cache", ".config"]
        .map(|parent| home.join(parent).join("brain/ownership"))
        .to_vec();
    let mut files = BTreeMap::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let content = fs::read(&path).unwrap();
                files.insert(path, content);
            }
        }
    }
    files
}

/// `brain` has conversation `a` open. `family` ended while starting `b`.
fn two_tuis(home: &Path) -> Tui {
    // The first command on a computer runs Brain's own migrations.
    let (code, printed) = brain(home, &["server", "status"]);
    assert_eq!(code, 0, "{printed}");
    let mut open = Tui::start(home, "brain");
    open.ask("claim n1 a");
    let mut ended = Tui::start(home, "family");
    ended.ask("claim n2 b");
    ended.ask("spawning");
    ended.kill();
    open
}

/// Run `brain server …` and expect an exit code, a text and no change at all.
fn expect(home: &Path, arguments: &[&str], code: i32, text: &str) {
    let before = files(home);
    let arguments = [&["server"], arguments].concat();
    let (found, printed) = brain(home, &arguments);
    assert_eq!(found, code, "{arguments:?}: {printed}");
    assert!(printed.contains(text), "{arguments:?}: {printed}");
    assert_eq!(files(home), before, "{arguments:?} wrote");
}

#[test]
fn looking_and_refusing_leave_the_record_byte_for_byte() {
    let home = tempfile::tempdir().unwrap();
    let _open = two_tuis(home.path());
    assert!(files(home.path()).len() >= 2);
    for (arguments, code, text) in [
        (&["status"][..], 0, "Needs attention"),
        (&["status", "--json"], 0, "restart-needed"),
        // Nobody to ask, so the list names the command instead.
        (&["release"], 2, "brain server release codex b"),
        (&["release", "codex", "a", "--yes"], 1, "open in brain"),
        (
            &["release", "codex", "b", "--yes"],
            1,
            "Restart this computer",
        ),
        (&["release", "codex", "unknown"], 0, "Nothing to clear"),
    ] {
        expect(home.path(), arguments, code, text);
    }
    assert!(
        !home
            .path()
            .join(".cache/brain/server/process.json")
            .exists(),
        "looking never starts a server"
    );
}

#[test]
fn a_lost_record_is_named_and_no_command_replaces_it() {
    let home = tempfile::tempdir().unwrap();
    let _open = two_tuis(home.path());
    let boot = super::computer(home.path()).boot_id;
    fs::remove_file(record_path(home.path(), &boot)).unwrap();
    let lost = "until you restart this computer";
    for (arguments, code, text) in [
        (&["status"][..], 0, lost),
        (&["status", "--json"], 0, r#""record": "lost""#),
        (&["release"], 1, lost),
        (&["release", "codex", "b", "--yes"], 1, lost),
    ] {
        expect(home.path(), arguments, code, text);
    }
}
