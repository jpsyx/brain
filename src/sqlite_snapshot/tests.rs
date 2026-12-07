use super::*;
use std::{cell::Cell, os::unix::fs::PermissionsExt as _};

#[test]
fn changed_capture_is_bounded_and_never_queried() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("state.db");
    fs::write(&path, "initial").unwrap();
    let attempts = Cell::new(0);
    let error = read_with(
        &path,
        |_| -> Result<()> { panic!("unstable image reached SQLite") },
        || {
            attempts.set(attempts.get() + 1);
            fs::write(&path, attempts.get().to_string()).unwrap();
        },
    )
    .expect_err("a capture that keeps changing fails");
    assert_eq!(attempts.get(), ATTEMPTS);
    assert!(
        error.downcast_ref::<SnapshotChanged>().is_some(),
        "the failure is typed, so callers can treat it as contention: {error:#}"
    );
}

#[test]
fn copied_database_is_private_and_removed_after_query() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("state.db");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch("CREATE TABLE evidence(value TEXT); INSERT INTO evidence VALUES('fixture');")
        .unwrap();
    drop(connection);
    let private = read(&path, |connection| {
        let private = PathBuf::from(connection.path().unwrap());
        assert_eq!(fs::metadata(&private)?.permissions().mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(private.parent().unwrap())?
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let value: String =
            connection.query_row("SELECT value FROM evidence", [], |row| row.get(0))?;
        assert_eq!(value, "fixture");
        Ok(private)
    })
    .unwrap()
    .unwrap();
    assert!(!private.parent().unwrap().exists());
}

#[test]
fn a_component_that_grows_while_it_is_copied_is_a_change_not_damage() {
    let error = complete(5, 4).expect_err("a short read means the file changed");
    assert!(
        error.downcast_ref::<SnapshotChanged>().is_some(),
        "{error:#}"
    );
    assert!(complete(4, 4).is_ok());
}
