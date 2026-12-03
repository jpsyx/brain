//! Rolling back more than once, and the second Mac's rollback (M7.6 B3,
//! spec 2.3 and 5): a rollback puts back only the minimum Brain version the
//! bucket's manifest had before the most recent upgrade, and never writes a
//! manifest the sync engine does not require.

use super::legacy::{MANIFEST, legacy_manifest, legacy_root};
use super::rollback::{NEW, OLD, downgrade, synced_on_legacy, upgrade};
use super::support::{World, assert_success, stderr};

/// The legacy manifest with its minimum moved to `OLD` by hand.
fn interval_manifest() -> Vec<u8> {
    String::from_utf8(legacy_manifest())
        .expect("UTF-8")
        .replace("0.108.3", OLD)
        .into_bytes()
}

#[test]
fn the_second_mac_down_writes_nothing() {
    let Some(world) = World::new() else { return };
    let (a, b) = synced_on_legacy(&world);
    upgrade(&world, &a, &b);
    downgrade(&world, &a);
    let manifest = legacy_root(&world).join(MANIFEST);
    assert_eq!(
        std::fs::read(&manifest).expect("the remote manifest"),
        legacy_manifest(),
        "the first Mac restored it"
    );
    // A change made after the first Mac restored: it must survive.
    let changed = interval_manifest();
    std::fs::write(&manifest, &changed).expect("a hand edit");

    let output = world.migrate(&b, NEW, OLD);

    assert_success(&output, "b's downgrade");
    assert!(
        !stderr(&output).contains("Restoring"),
        "{}",
        stderr(&output)
    );
    assert_eq!(
        std::fs::read(&manifest).expect("the remote manifest"),
        changed
    );
}
