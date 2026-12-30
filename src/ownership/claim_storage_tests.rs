use super::handle::Ownership;
use super::model::SessionRole;
use super::test_support::{computer, identity, ownership, tui};

mod operational;

const WITHOUT_KEY: &str = "
ALTER TABLE claims RENAME TO old_claims;
CREATE TABLE claims (frontend TEXT NOT NULL, native_id TEXT NOT NULL,
                     launch_nonce TEXT NOT NULL REFERENCES launches(launch_nonce),
                     claimed_at INTEGER NOT NULL);
INSERT INTO claims SELECT * FROM old_claims;
DROP TABLE old_claims;
CREATE INDEX claims_by_launch ON claims(launch_nonce);
";
const WRONG_INDEX: &str = "
DROP INDEX claims_by_launch;
CREATE INDEX claims_by_launch ON claims(native_id);
";

pub(crate) const DAMAGE: [(&str, &str); 8] = [
    ("missing table", "DROP TABLE claims"),
    ("missing primary key", WITHOUT_KEY),
    ("missing index", "DROP INDEX claims_by_launch"),
    ("wrong index", WRONG_INDEX),
    ("unknown frontend", "UPDATE claims SET frontend = 'unknown'"),
    (
        "invalid timestamp",
        "UPDATE claims SET claimed_at = 'invalid'",
    ),
    (
        "orphan claim",
        "PRAGMA foreign_keys = OFF; UPDATE claims SET launch_nonce = 'missing-launch'",
    ),
    (
        "orphan launch",
        "PRAGMA foreign_keys = OFF; UPDATE launches SET tui_id = 'missing-tui'",
    ),
];

#[test]
fn registration_refuses_unrecognized_claim_content_without_mutation() {
    registration_refuses_content("UPDATE claims SET frontend = 'unknown'");
}

#[test]
fn registration_refuses_orphaned_launch_content_without_mutation() {
    registration_refuses_content(
        "PRAGMA foreign_keys = OFF; UPDATE launches SET tui_id = 'missing-tui'",
    );
}

fn registration_refuses_content(damage: &str) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mine = ownership(home.path(), "brain", true, std::process::id());
    let _lease = mine
        .claim(identity("original", "conversation", SessionRole::Main))
        .unwrap();
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch(damage).unwrap();
    let before = std::fs::read(&mine.record_file().path).unwrap();

    assert!(
        Ownership::register(
            computer(home.path()),
            tui("family", true, std::process::id())
        )
        .is_err()
    );

    assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
}

#[test]
fn registration_requires_the_claim_storage_keys() {
    for damage in [WITHOUT_KEY, WRONG_INDEX] {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch(damage).unwrap();
        let before = std::fs::read(&mine.record_file().path).unwrap();

        assert!(
            Ownership::register(
                computer(home.path()),
                tui("family", true, std::process::id())
            )
            .is_err()
        );

        assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), before);
    }
}

#[test]
fn unknown_launch_requires_the_claim_storage_keys() {
    for damage in [WITHOUT_KEY, WRONG_INDEX] {
        let home = tempfile::tempdir_in("/tmp").unwrap();
        let mine = ownership(home.path(), "brain", true, std::process::id());
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch(damage).unwrap();
        let mut launch = identity("new", "unused", SessionRole::Main);
        launch.native_id = None;

        assert!(mine.claim(launch).is_err());
        assert_eq!(
            conn.query_row("SELECT COUNT(*) FROM launches", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
}

#[test]
fn spawn_barrier_requires_the_claim_storage_keys_for_known_and_unknown_ids() {
    for known in [false, true] {
        for damage in [WITHOUT_KEY, WRONG_INDEX] {
            let home = tempfile::tempdir_in("/tmp").unwrap();
            let mine = ownership(home.path(), "brain", true, std::process::id());
            let mut launch = identity("new", "conversation", SessionRole::Main);
            if !known {
                launch.native_id = None;
            }
            let mut lease = mine.claim(launch).unwrap();
            lease.mark_spawning().unwrap();
            let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
            conn.execute_batch(damage).unwrap();

            assert!(lease.recheck_before_spawn().is_err());
        }
    }
}
