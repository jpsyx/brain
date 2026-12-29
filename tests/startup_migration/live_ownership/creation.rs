use std::fs;
use std::os::unix::fs::MetadataExt as _;

const UNFINISHED: &[u8] = br#"{"schema_version":1,"record":null}"#;

pub(super) fn interrupted_creation() -> (Fixture, PathBuf, PathBuf) {
    let fixture = machine_with_a_record();
    let db = record_files(&fixture).remove(0);
    let note = directories(&fixture)[1].join(db.with_extension("json").file_name().unwrap());
    // A failed first SQLite open can leave a private, zero-byte database.
    fs::write(&note, UNFINISHED).unwrap();
    fs::write(&db, []).unwrap();
    (fixture, db, note)
}

pub(super) fn assert_current_record(fixture: &Fixture) {
    use brain::ownership::{process, schema::Record};

    let boot = process::boot_id().unwrap();
    let record = Record::open_read_only(&fixture.home, &boot)
        .unwrap()
        .expect("startup completed first creation");
    assert!(record.contents().unwrap().tuis.is_empty());
}

#[test]
fn ordinary_startup_completes_a_null_note_with_an_empty_database() {
    let (fixture, _, _) = interrupted_creation();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_current_record(&fixture);
}

#[test]
fn installer_up_retries_a_null_note_before_the_database_was_created() {
    let (fixture, db, _) = interrupted_creation();
    fs::remove_file(db).unwrap();

    succeeded(&explicit_up(&fixture));

    assert_current_record(&fixture);
}

#[test]
fn a_patch_upgrade_retries_first_creation_on_its_first_command() {
    let (fixture, _, _) = interrupted_creation();
    fs::write(
        fixture.xdg_config.join("brain/migrations/version"),
        "0.125.0\n",
    )
    .unwrap();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_current_record(&fixture);
}

#[test]
fn no_empty_file_alone_authorizes_replacement() {
    let (fixture, db, note) = interrupted_creation();
    let original = fs::metadata(&db).unwrap().ino();
    for malformed in [
        br#"{"schema_version":1}"#.as_slice(),
        br#"{"schema_version":1,"record":"lost:1"}"#,
        b"[1,null]",
        br#"{"schema_version":1,"record":"known","record":null}"#,
    ] {
        fs::write(&note, malformed).unwrap();
        succeeded(&fixture.run(&["workspace", "list"]));
        assert_eq!(fs::read(&note).unwrap(), malformed);
        assert_eq!(fs::metadata(&db).unwrap().ino(), original);
        assert_eq!(fs::metadata(&db).unwrap().len(), 0);
    }
}

#[test]
fn startup_does_not_clear_nonempty_or_aliased_files_under_a_null_note() {
    let (fixture, db, note) = interrupted_creation();
    fs::write(&db, b"indeterminate").unwrap();

    succeeded(&fixture.run(&["workspace", "list"]));
    assert_eq!(fs::read(&db).unwrap(), b"indeterminate");
    assert_eq!(fs::read(&note).unwrap(), UNFINISHED);

    fs::write(&db, []).unwrap();
    let link = fixture.home.join("another-name");
    fs::hard_link(&db, &link).unwrap();
    succeeded(&fixture.run(&["workspace", "list"]));
    assert_eq!(
        fs::metadata(&db).unwrap().ino(),
        fs::metadata(&link).unwrap().ino()
    );
    assert_eq!(fs::read(&note).unwrap(), UNFINISHED);
}

#[test]
fn a_null_note_does_not_authorize_discarding_an_existing_journal_at_startup() {
    let (fixture, db, note) = interrupted_creation();
    let journal = db.with_extension("db-journal");
    fs::write(&journal, b"not empty").unwrap();

    succeeded(&fixture.run(&["workspace", "list"]));

    assert_eq!(fs::read(&journal).unwrap(), b"not empty");
    assert_eq!(fs::read(&note).unwrap(), UNFINISHED);
    assert_eq!(fs::metadata(&db).unwrap().len(), 0);
}
