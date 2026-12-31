use super::grant_barrier::grant_wait;
use super::*;
use crate::ownership::schema::RecordError;

/// Nothing may be cleaned up on the word of a record that contradicts itself.
fn stays_protected_until_restored(
    home: &tempfile::TempDir,
    mine: &Ownership,
    damaged: &[u8],
    restore: &str,
) {
    assert!(matches!(
        Record::open(home.path(), owned::BOOT).unwrap().contents(),
        Err(RecordError::Damaged(_))
    ));
    assert!(matches!(
        mine.maintain(|_| None),
        Err(RecordError::Damaged(_))
    ));
    assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), damaged);
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch(restore).unwrap();
}

#[test]
fn missing_claim_storage_revokes_grant_and_retains_exact_cleanup_until_restored() {
    let mut damaged = Vec::new();
    let (home, mine) = grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("ALTER TABLE claims RENAME TO saved_claims")
            .unwrap();
        damaged = std::fs::read(&mine.record_file().path).unwrap();
    });
    stays_protected_until_restored(
        &home,
        &mine,
        &damaged,
        "ALTER TABLE saved_claims RENAME TO claims",
    );
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Spawning)]
    );
    mine.maintain(|_| None).unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn missing_exact_claim_revokes_grant_and_retains_exact_cleanup_until_restored() {
    let mut damaged = Vec::new();
    let (home, mine) = grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch(
            "CREATE TABLE saved_claims AS SELECT * FROM claims WHERE native_id = 'a';
             DELETE FROM claims WHERE native_id = 'a'",
        )
        .unwrap();
        damaged = std::fs::read(&mine.record_file().path).unwrap();
    });
    stays_protected_until_restored(
        &home,
        &mine,
        &damaged,
        "INSERT INTO claims SELECT * FROM saved_claims",
    );
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Spawning)]
    );
    mine.maintain(|_| None).unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn inconsistent_claim_revokes_grant_before_spawn() {
    grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("UPDATE claims SET native_id = 'other'")
            .unwrap();
    });
}

#[test]
fn malformed_claim_revokes_grant_before_spawn() {
    grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("UPDATE claims SET claimed_at = 'unreadable'")
            .unwrap();
    });
}

#[test]
fn a_claim_moved_to_another_launch_refuses_spawn_and_preserves_the_other_custody() {
    let mut damaged = Vec::new();
    let (home, mine) = grant_wait(|_home, mine| {
        let mut other = mine
            .claim(owned::identity(
                "other",
                "other-id",
                SessionRole::Additional,
            ))
            .unwrap();
        other.mark_spawning().unwrap();
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("UPDATE claims SET launch_nonce = 'other' WHERE native_id = 'a'")
            .unwrap();
        damaged = std::fs::read(&mine.record_file().path).unwrap();
    });
    stays_protected_until_restored(
        &home,
        &mine,
        &damaged,
        "UPDATE claims SET launch_nonce = (SELECT launch_nonce FROM launches WHERE native_id = 'a')
         WHERE native_id = 'a'",
    );
    mine.maintain(|_| None).unwrap();
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    let owner = record
        .owner_of(&crate::ownership::model::NativeConversation {
            frontend: AgentKind::Codex,
            native_id: "other-id".to_owned(),
        })
        .unwrap()
        .unwrap();
    assert_eq!(owner.launch.launch_nonce, "other");
    assert_eq!(record.contents().unwrap().owners.len(), 1);
}
