use brain_sync::Target;

use super::super::fixture::{field, file, meta, revision, row};
use super::*;

fn cell(row: Option<&str>, field: Option<&str>, key: Option<&str>) -> ConflictCell {
    ConflictCell {
        row: row.map(str::to_owned),
        field: field.map(str::to_owned),
        meta_key: key.map(str::to_owned),
    }
}

#[test]
fn a_path_names_its_conflicts_and_a_cell_narrows_them() {
    let all = [file("notes/a.md", 1), row(), field(), meta()];
    let none = ConflictCell::default();

    let targets = |path, cell: &ConflictCell| -> Vec<Target> {
        named(&all, path, cell)
            .expect("named")
            .into_iter()
            .map(|conflict| conflict.target.clone())
            .collect()
    };

    assert_eq!(targets(None, &none).len(), 4);
    assert_eq!(
        targets(Some("./notes/a.md"), &none),
        [all[0].target.clone()]
    );
    assert_eq!(
        targets(Some("tasks/tasks.csv"), &none),
        [all[1].target.clone(), all[2].target.clone()]
    );
    assert_eq!(
        targets(Some("tasks/tasks.csv"), &cell(Some("r1"), None, None)),
        [all[1].target.clone()]
    );
    assert_eq!(
        targets(
            Some("tasks/tasks.csv"),
            &cell(Some("r1"), Some("priority"), None)
        ),
        [all[2].target.clone()]
    );
    assert_eq!(
        targets(
            Some("projects/a/.METADATA.json"),
            &cell(None, None, Some("title"))
        ),
        [all[3].target.clone()]
    );
}

#[test]
fn naming_nothing_open_or_a_cell_without_a_path_is_refused() {
    let all = [file("notes/a.md", 1), field()];

    let error = named(&all, Some("notes/b.md"), &ConflictCell::default()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("no open sync conflict on notes/b.md")
    );
    let error = named(&all, Some("tasks/tasks.csv"), &cell(Some("r2"), None, None)).unwrap_err();
    assert!(error.to_string().contains("that cell of tasks/tasks.csv"));
    let error = named(&all, None, &cell(Some("r1"), None, None)).unwrap_err();
    assert!(error.to_string().contains("<PATH>"), "{error}");
}

#[test]
fn a_version_is_named_by_a_prefix_or_is_the_only_loser() {
    let one = file("notes/a.md", 1);
    let two = file("notes/a.md", 2);

    assert_eq!(version(&one, None).unwrap(), Some(revision(0x11)));
    assert_eq!(version(&two, None).unwrap(), None, "two to choose from");
    assert_eq!(
        version(&two, Some("1212")).unwrap(),
        Some(revision(0x12)),
        "a prefix"
    );
    assert_eq!(
        version(&two, Some(&revision(0x11).to_string().to_uppercase())).unwrap(),
        Some(revision(0x11)),
        "a full id, in any case"
    );
    let error = version(&two, Some("aaaa")).unwrap_err().to_string();
    assert!(
        error.contains("current version") && error.contains("--dismiss"),
        "{error}"
    );
    let error = version(&two, Some("ffff")).unwrap_err().to_string();
    assert!(error.contains("no restorable version"), "{error}");
    assert!(version(&two, Some(" ")).is_err());
}

#[test]
fn missing_values_name_the_flags_that_supply_them() {
    let two = file("notes/a.md", 2);
    let text = need_revision(&two).to_string();
    assert!(text.contains("--revision <ID>"), "{text}");
    assert!(text.contains("111111111111, 121212121212"), "{text}");
    assert!(need_path("family").to_string().contains("<PATH>"));
    assert!(need_path("family").to_string().contains("-w family"));
    let text = need_cell("family", "tasks/tasks.csv", 2).to_string();
    assert!(
        text.contains("--row <KEY>") && text.contains("--key <NAME>"),
        "{text}"
    );
    assert!(need_dismissed("family").to_string().contains("--all"));
    assert!(need_resolved("family").to_string().contains("<PATH>..."));
}

#[test]
fn a_choice_becomes_the_request_the_runner_serves_with_the_versions_it_saw() {
    let conflict = file("notes/a.md", 1);
    let target = conflict.target.clone();
    let (kind, args) = Choice::restore(&conflict, revision(0x11)).request();
    assert_eq!(kind, RequestKind::Restore);
    assert_eq!(args.target.as_ref(), Some(&target));
    assert_eq!(args.revision, Some(revision(0x11)));
    assert_eq!(args.winner, Some(revision(0xaa)));
    assert_eq!(args.losers, Some(vec![revision(0x11)]));
    let (kind, args) = Choice::dismiss(&conflict).request();
    assert_eq!(kind, RequestKind::Dismiss);
    assert_eq!(args.target, Some(target));
    assert_eq!(args.revision, None);
    assert_eq!(args.winner, Some(revision(0xaa)));
    assert_eq!(args.losers, Some(vec![revision(0x11)]));
    assert_eq!(args.field_candidates, Some(Vec::new()));

    let row = row();
    for choice in [Choice::restore(&row, revision(0xee)), Choice::dismiss(&row)] {
        let (_, args) = choice.request();
        assert_eq!(
            args.field_candidates,
            Some(vec![revision(0x41), revision(0x42)]),
            "a row's choice names its field versions"
        );
    }
}

#[test]
fn a_reviewed_winner_must_still_be_current() {
    let conflict = file("notes/a.md", 1);
    let current = revision(0xaa).to_string();

    reviewed(&conflict, None, &[]).expect("no winner given");
    reviewed(&conflict, Some(&current), &[]).expect("the full id");
    reviewed(&conflict, Some(&current[..8].to_ascii_uppercase()), &[]).expect("a prefix");
    let stale = reviewed(&conflict, Some(&revision(0x11).to_string()[..12]), &[])
        .expect_err("another version")
        .to_string();
    assert!(stale.contains("changed since it was reviewed"), "{stale}");
    assert!(stale.contains(&current[..12]), "{stale}");
    assert!(reviewed(&conflict, Some(" "), &[]).is_err(), "an empty id");
}

#[test]
fn the_reviewed_losers_must_still_be_the_other_versions() {
    let conflict = file("notes/a.md", 2);
    let id = |byte: u8| revision(byte).to_string();

    reviewed(&conflict, None, &[]).expect("no loser given");
    reviewed(
        &conflict,
        None,
        &[id(0x12), id(0x11)[..8].to_ascii_uppercase()],
    )
    .expect("every loser, in any order, full or by prefix");
    let late = reviewed(&conflict, None, &[id(0x11)])
        .expect_err("a version arrived")
        .to_string();
    assert!(
        late.contains("are not the ones given with --loser"),
        "{late}"
    );
    assert!(late.contains("not given: 121212121212"), "{late}");
    let gone = reviewed(
        &conflict,
        None,
        &[id(0x11), id(0x12), id(0x13)[..12].to_owned()],
    )
    .expect_err("a version left")
    .to_string();
    assert!(gone.contains("not restorable now: 131313131313"), "{gone}");
    let current = reviewed(
        &conflict,
        None,
        &[id(0x11), id(0x12), id(0xaa)[..12].to_owned()],
    )
    .expect_err("the winner named as a loser")
    .to_string();
    assert!(
        current.contains("aaaaaaaaaaaa is the current version") && current.contains("--winner"),
        "{current}"
    );
    let ambiguous = reviewed(&conflict, None, &["1".to_owned()])
        .expect_err("a prefix of two versions")
        .to_string();
    assert!(ambiguous.contains("give more of it"), "{ambiguous}");
    assert!(
        reviewed(&conflict, None, &[" ".to_owned()]).is_err(),
        "an empty id"
    );
}
