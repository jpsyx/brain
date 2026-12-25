//! Every durable flush goes through `SyncDurably`, so tests under cargo get a
//! plain fsync. A raw `sync_all` is macOS `F_FULLFSYNC`, which the drive serves
//! one at a time: a few of them make every parallel test wait in one queue.

use std::path::Path;

/// The trait's own file, the only place that may flush the drive cache.
const OWNER: &str = "crates/brain-sync/src/durable.rs";

#[test]
fn only_the_durable_write_module_flushes_the_drive_cache() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let raw_flushes: Vec<String> = ["src", "crates/brain-sync/src"]
        .iter()
        .flat_map(|root| walkdir::WalkDir::new(repo.join(root)))
        .map(|entry| entry.expect("walk the sources").into_path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .map(|path| {
            let text = std::fs::read_to_string(&path).expect("read a source file");
            let name = path.strip_prefix(repo).expect("inside the repository");
            (name.display().to_string(), text)
        })
        .filter(|(name, _)| name != OWNER)
        .flat_map(|(name, text)| {
            text.lines()
                .enumerate()
                .filter(|(_, line)| line.contains(".sync_all()"))
                .map(|(index, _)| format!("{name}:{}", index + 1))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        raw_flushes.is_empty(),
        "use `sync_durably()` from `brain_sync::durable` instead of `sync_all()`:\n{}",
        raw_flushes.join("\n")
    );
}
