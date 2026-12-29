use super::*;

#[test]
fn registration_refuses_malformed_owned_rows_without_mutation() {
    refuses_registration("UPDATE tuis SET pid = 'not-a-pid'");
}

#[test]
fn registration_refuses_missing_claim_storage_without_mutation() {
    refuses_registration("DROP TABLE claims");
}

#[test]
fn registration_refuses_malformed_claim_storage_without_mutation() {
    refuses_registration("ALTER TABLE claims DROP COLUMN claimed_at");
}

fn refuses_registration(damage: &str) {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    let mine = register_at(home.path(), "id-1", "brain", "one.lock").unwrap();
    let path = &mine.record_file().path;
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.execute_batch(damage).unwrap();
    let before = std::fs::read(path).unwrap();

    let error = register_at(home.path(), "id-2", "family", "two.lock").err();

    assert!(error.is_some(), "registration accepted {damage}");
    let error = error.unwrap();
    assert!(
        error.to_string().contains("Restart this computer"),
        "{error:?}"
    );
    assert_eq!(std::fs::read(path).unwrap(), before);
    assert_eq!(
        conn.query_row("SELECT COUNT(*) FROM tuis", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
