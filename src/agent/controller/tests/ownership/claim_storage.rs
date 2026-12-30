use super::grant_barrier::grant_wait;
use super::*;

#[test]
fn missing_claim_storage_revokes_grant_and_retains_exact_cleanup_until_restored() {
    let mut damaged = Vec::new();
    let (home, mine) = grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("ALTER TABLE claims RENAME TO saved_claims")
            .unwrap();
        damaged = std::fs::read(&mine.record_file().path).unwrap();
    });
    assert!(matches!(
        Record::open(home.path(), owned::BOOT).unwrap().contents(),
        Err(crate::ownership::schema::RecordError::Damaged(_))
    ));
    assert_eq!(std::fs::read(&mine.record_file().path).unwrap(), damaged);
    let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    conn.execute_batch("ALTER TABLE saved_claims RENAME TO claims")
        .unwrap();
    assert_eq!(
        states(&home),
        [(Some("a".to_owned()), LaunchState::Spawning)]
    );
    mine.maintain(|_| None).unwrap();
    assert!(states(&home).is_empty());
}

#[test]
fn missing_exact_claim_revokes_grant_before_spawn() {
    let (home, mine) = grant_wait(|_home, mine| {
        let conn = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        conn.execute_batch("DELETE FROM claims WHERE native_id = 'a'")
            .unwrap();
    });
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
    });
    mine.maintain(|_| None).unwrap();
    let record = Record::open(home.path(), owned::BOOT).unwrap();
    let owner = record
        .owner_of(&crate::ownership::model::NativeConversation {
            frontend: AgentKind::Claude,
            native_id: "a".to_owned(),
        })
        .unwrap()
        .unwrap();
    assert_eq!(owner.launch.launch_nonce, "other");
    assert_eq!(record.contents().unwrap().owners.len(), 1);
}
