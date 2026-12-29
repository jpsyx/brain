const FILE_GRANT: &str = "everyone allow delete,file_inherit,only_inherit";
const DENY_CHILD: &str = "everyone deny delete_child";

#[test]
fn an_inherited_grant_allows_a_temp_rename_in_an_existing_directory() {
    let fixture = machine_with_a_record();
    let folder = fixture.work.join(".claude");
    let settings = folder.join("settings.json");
    fs::remove_file(&settings).unwrap();

    succeeded(&with_rules(
        &fixture,
        &folder,
        &[FILE_GRANT, DENY_CHILD],
        || explicit_up(&fixture),
    ));

    assert!(settings.is_file());
}

#[test]
fn an_existing_target_still_needs_its_own_delete_permission() {
    blocked_downgrade(|fixture| {
        let folder = fixture.work.join(".brain/hooks");
        with_rules(fixture, &folder, &[FILE_GRANT, DENY_CHILD], || {
            fixture.acknowledged_down(LAST_WITHOUT_OWNERSHIP)
        })
    });
}

#[test]
fn the_source_grant_does_not_override_append_only_or_immutable_directories() {
    for flag in [FileFlag::UF_APPEND, FileFlag::UF_IMMUTABLE] {
        let fixture = machine_on_the_last_release();
        let folder = fixture.work.join(".claude");
        fs::create_dir(&folder).unwrap();

        let output = with_rules(&fixture, &folder, &[FILE_GRANT, DENY_CHILD], || {
            while_flagged(&folder, flag, || explicit_up(&fixture))
        });

        assert!(fs::read_dir(&folder).unwrap().next().is_none());
        assert_upgrade_refused(&fixture, &output);
    }
}

#[test]
fn an_explicit_file_denial_wins_over_parent_removal_permission() {
    let fixture = machine_on_the_last_release();
    let folder = fixture.work.join(".codex");
    fs::create_dir(&folder).unwrap();

    let output = with_rules(
        &fixture,
        &folder,
        &["everyone allow delete_child", FILE_DENIAL],
        || explicit_up(&fixture),
    );

    assert!(fs::read_dir(&folder).unwrap().next().is_none());
    assert_upgrade_refused(&fixture, &output);
}

#[test]
fn creating_a_file_does_not_require_permission_to_create_subdirectories() {
    let fixture = machine_with_a_record();
    let folder = fixture.work.join(".brain/hooks");
    fs::remove_file(folder.join(HOOKS[0])).unwrap();

    succeeded(&with_acl(
        &fixture,
        &folder,
        "everyone deny add_subdirectory",
        || explicit_up(&fixture),
    ));
    assert!(hooks_match(&fixture, "scripts"));
}

#[test]
fn creating_a_directory_does_not_require_permission_to_create_sibling_files() {
    let fixture = machine_with_a_record();
    let folder = fixture.work.join(".brain");
    fs::remove_dir_all(folder.join("hooks")).unwrap();

    succeeded(&with_acl(
        &fixture,
        &folder,
        "everyone deny add_file",
        || explicit_up(&fixture),
    ));
    assert!(hooks_match(&fixture, "scripts"));
}
