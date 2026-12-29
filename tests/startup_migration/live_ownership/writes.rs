use std::fs;
use std::os::unix::fs::PermissionsExt as _;

fn while_read_only(path: &Path, run: impl FnOnce() -> Output) -> Output {
    fs::create_dir_all(path).unwrap();
    let previous = fs::metadata(path).unwrap().permissions();
    fs::set_permissions(path, fs::Permissions::from_mode(0o555)).unwrap();
    let output = run();
    fs::set_permissions(path, previous).unwrap();
    output
}

fn blocked_upgrade(directory: &str) {
    let fixture = machine_on_the_last_release();
    let output = while_read_only(&fixture.work.join(directory), || {
        fixture.run(&["workspace", "list"])
    });

    assert_upgrade_refused(&fixture, &output);
}

fn assert_upgrade_refused(fixture: &Fixture, output: &Output) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(hooks_match(fixture, FROZEN), "{stderr}");
    assert!(nothing_is_left(fixture));
    assert!(!fixture.family.join(".claude/settings.json").exists());
    assert!(!fixture.family.join(".codex/hooks.json").exists());
    assert_eq!(stamp(fixture), LAST_WITHOUT_OWNERSHIP);

    succeeded(&fixture.run(&["workspace", "list"]));
    assert!(hooks_match(fixture, "scripts"));
}

#[test]
fn a_later_read_only_hooks_directory_blocks_the_whole_upgrade() {
    blocked_upgrade(".brain/hooks");
}

#[test]
fn a_later_read_only_claude_directory_blocks_the_whole_upgrade() {
    blocked_upgrade(".claude");
}

#[test]
fn a_later_read_only_codex_directory_blocks_the_whole_upgrade() {
    blocked_upgrade(".codex");
}

#[test]
fn a_missing_hooks_directory_needs_a_writable_ancestor_before_reconciliation() {
    let fixture = machine_with_a_record();
    let first = fixture.family.join(".brain/hooks").join(HOOKS[0]);
    fs::remove_file(&first).unwrap();
    fs::remove_dir_all(fixture.work.join(".brain/hooks")).unwrap();
    let output = while_read_only(&fixture.work.join(".brain"), || {
        fixture.run(&["workspace", "list"])
    });

    assert!(!output.status.success());
    assert!(
        !first.exists(),
        "an earlier migration rewrote the first workspace"
    );
    assert!(!fixture.work.join(".brain/hooks").exists());
}

fn blocked_downgrade(run: impl FnOnce(&Fixture) -> Output) {
    let fixture = machine_with_a_record();
    let record = protection::abandoned_launch(&fixture);
    record
        .execute("UPDATE launches SET state = 'claimed'", [])
        .unwrap();
    let file = &record_files(&fixture)[0];
    let original = fs::read(file).unwrap();
    let note = directories(&fixture)[1].join(file.with_extension("json").file_name().unwrap());
    let witness = fs::read(&note).unwrap();
    let output = run(&fixture);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "{stderr}");
    assert!(hooks_match(&fixture, "scripts"), "{stderr}");
    assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
    assert!(
        fs::read(file).unwrap() == original,
        "cleanup ran before preflight"
    );
    assert_eq!(fs::read(note).unwrap(), witness);

    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn a_later_read_only_hooks_directory_blocks_downgrade_before_claim_recovery() {
    blocked_downgrade(|fixture| {
        while_read_only(&fixture.work.join(".brain/hooks"), || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn no_write_access_is_needed_for_hooks_already_at_the_target() {
    let fixture = machine_with_a_record();
    let hooks = fixture.work.join(".brain/hooks");
    for name in HOOKS {
        let path = hooks.join(name);
        let previous = fs::metadata(&path).unwrap().permissions();
        fs::copy(repository(FROZEN).join(name), &path).unwrap();
        fs::set_permissions(path, previous).unwrap();
    }

    let output = while_read_only(&hooks, || fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));

    succeeded(&output);
    assert!(hooks_match(&fixture, FROZEN));
    assert!(nothing_is_left(&fixture));
}

#[test]
fn a_read_only_hook_can_be_replaced_by_rename() {
    let fixture = machine_with_a_record();
    let hook = fixture.work.join(".brain/hooks").join(HOOKS[0]);
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o444)).unwrap();

    succeeded(&fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP));
    assert!(hooks_match(&fixture, FROZEN));
    assert_eq!(mode(&hook), 0o755);
    assert!(nothing_is_left(&fixture));
}

#[test]
fn a_read_only_stamp_directory_blocks_handoff_before_recovery() {
    blocked_downgrade(|fixture| {
        while_read_only(&fixture.xdg_config.join("brain/migrations"), || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn a_directory_at_the_stamp_blocks_an_explicit_upgrade_before_any_hook_change() {
    let fixture = machine_on_the_last_release();
    let path = fixture.xdg_config.join("brain/migrations/version");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();

    let output = explicit_up(&fixture);

    assert!(!output.status.success());
    assert!(path.is_dir());
    assert!(nothing_is_left(&fixture));
    assert!(hooks_match(&fixture, FROZEN));
}

#[cfg(target_os = "macos")]
mod macos {
    use nix::sys::stat::{FileFlag, lstat};
    use nix::unistd::chflags;

    use super::*;

    struct RestoreFlags<'a>(&'a Path, FileFlag);

    impl Drop for RestoreFlags<'_> {
        fn drop(&mut self) {
            let restored = chflags(self.0, self.1);
            if !std::thread::panicking() {
                restored.expect("restore fixture flags");
            }
        }
    }

    fn while_flagged(path: &Path, flag: FileFlag, run: impl FnOnce() -> Output) -> Output {
        let original = FileFlag::from_bits_retain(lstat(path).unwrap().st_flags);
        chflags(path, original | flag).unwrap();
        let _restore = RestoreFlags(path, original);
        run()
    }

    #[test]
    fn an_immutable_stamp_blocks_downgrade_before_recovery() {
        blocked_downgrade(|fixture| {
            let path = fixture.xdg_config.join("brain/migrations/version");
            while_flagged(&path, FileFlag::UF_IMMUTABLE, || {
                fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
            })
        });
    }

    #[test]
    fn an_immutable_stamp_blocks_an_explicit_upgrade_before_record_creation() {
        let fixture = machine_on_the_last_release();
        let path = fixture.xdg_config.join("brain/migrations/version");
        let output = while_flagged(&path, FileFlag::UF_IMMUTABLE, || explicit_up(&fixture));

        assert_upgrade_refused(&fixture, &output);
    }

    #[test]
    fn an_immutable_stamp_is_best_effort_on_ordinary_startup() {
        let fixture = machine_on_the_last_release();
        let path = fixture.xdg_config.join("brain/migrations/version");
        succeeded(&while_flagged(&path, FileFlag::UF_IMMUTABLE, || {
            fixture.run(&["workspace", "list"])
        }));

        assert_eq!(stamp(&fixture), LAST_WITHOUT_OWNERSHIP);
        assert!(hooks_match(&fixture, "scripts"));
        assert_eq!(record_files(&fixture).len(), 1);
        succeeded(&fixture.run(&["workspace", "list"]));
        assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn an_exact_immutable_stamp_allows_an_idempotent_explicit_handoff() {
        let fixture = machine_with_a_record();
        let path = fixture.xdg_config.join("brain/migrations/version");
        fs::remove_file(fixture.work.join(".brain/hooks").join(HOOKS[0])).unwrap();

        succeeded(&while_flagged(&path, FileFlag::UF_IMMUTABLE, || {
            explicit_up(&fixture)
        }));

        assert_eq!(stamp(&fixture), env!("CARGO_PKG_VERSION"));
        assert!(hooks_match(&fixture, "scripts"));
    }

    mod inheritance {
        use super::*;

        include!("inheritance.rs");
    }

    mod removal {
        use super::*;

        include!("removal.rs");
    }

    #[test]
    fn a_later_immutable_hook_blocks_the_whole_upgrade() {
        let fixture = machine_on_the_last_release();
        let hook = fixture.work.join(".brain/hooks").join(HOOKS[0]);
        let output = while_flagged(&hook, FileFlag::UF_IMMUTABLE, || {
            fixture.run(&["workspace", "list"])
        });

        assert_upgrade_refused(&fixture, &output);
    }

    #[test]
    fn a_later_immutable_hook_blocks_downgrade_before_claim_recovery() {
        blocked_downgrade(|fixture| {
            let hook = fixture.work.join(".brain/hooks").join(HOOKS[0]);
            while_flagged(&hook, FileFlag::UF_IMMUTABLE, || {
                fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
            })
        });
    }

    #[test]
    fn an_append_only_directory_blocks_renaming_a_new_settings_file() {
        let fixture = machine_on_the_last_release();
        let parent = fixture.work.join(".claude");
        fs::create_dir(&parent).unwrap();
        let output = while_flagged(&parent, FileFlag::UF_APPEND, || {
            fixture.run(&["workspace", "list"])
        });

        assert!(fs::read_dir(parent).unwrap().next().is_none());
        assert_upgrade_refused(&fixture, &output);
    }

    #[test]
    fn an_exact_immutable_hook_does_not_block_other_replacements() {
        let fixture = machine_with_a_record();
        let hook = fixture.work.join(".brain/hooks").join(HOOKS[0]);
        fs::write(&hook, fs::read(repository(FROZEN).join(HOOKS[0])).unwrap()).unwrap();

        succeeded(&while_flagged(&hook, FileFlag::UF_IMMUTABLE, || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        }));
        assert!(hooks_match(&fixture, FROZEN));
        assert!(nothing_is_left(&fixture));

        fs::write(
            &hook,
            fs::read(repository("scripts").join(HOOKS[0])).unwrap(),
        )
        .unwrap();
        succeeded(&while_flagged(&hook, FileFlag::UF_IMMUTABLE, || {
            fixture.run(&["workspace", "list"])
        }));
        assert!(hooks_match(&fixture, "scripts"));
        assert_eq!(record_files(&fixture).len(), 1);
    }
}

#[test]
fn crossing_opencode_checks_a_later_hook_write_even_when_ownership_would_skip_it() {
    let fixture = machine_with_a_record();
    let hooks = fixture.work.join(".brain/hooks");
    for name in HOOKS {
        fs::write(
            hooks.join(name),
            fs::read(repository(FROZEN).join(name)).unwrap(),
        )
        .unwrap();
    }
    let output = while_read_only(&hooks, || fixture.acknowledged_down("0.123.1"));

    assert!(!output.status.success());
    assert_eq!(record_files(&fixture).len(), 1);
    assert_eq!(
        fs::read(fixture.family.join(".brain/hooks").join(HOOKS[0])).unwrap(),
        fs::read(repository("scripts").join(HOOKS[0])).unwrap()
    );
}

#[test]
fn crossing_opencode_checks_a_later_skill_link_before_ownership_recovery() {
    let fixture = machine_with_a_record();
    let links = fixture.work.join(".claude/skills");
    fs::create_dir_all(&links).unwrap();
    std::os::unix::fs::symlink("../../.agents/skills/custom", links.join("custom")).unwrap();
    let output = while_read_only(&fixture.work.join(".opencode/skills"), || {
        fixture.acknowledged_down("0.123.1")
    });

    assert!(!output.status.success());
    assert!(hooks_match(&fixture, "scripts"));
    assert_eq!(record_files(&fixture).len(), 1);
}

#[test]
fn a_read_only_witness_parent_blocks_ownership_removal_before_recovery() {
    blocked_downgrade(|fixture| {
        while_read_only(&fixture.home.join(".config/brain"), || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn an_existing_journal_must_not_write_through_a_second_link() {
    blocked_downgrade(|fixture| {
        let outside = fixture.home.join("other-file");
        fs::write(&outside, b"").unwrap();
        let journal = record_files(fixture)[0].with_extension("db-journal");
        fs::hard_link(&outside, &journal).unwrap();

        let output = fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP);

        assert_eq!(
            fs::metadata(outside).unwrap().len(),
            0,
            "journal write escaped"
        );
        fs::remove_file(journal).unwrap();
        output
    });
}
