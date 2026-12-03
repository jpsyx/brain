//! Rolling back more than once, and the second Mac's rollback (M7.6 B3,
//! spec 2.3 and 5): a rollback puts back only the minimum Brain version the
//! bucket's manifest had before the most recent upgrade, and never writes a
//! manifest the sync engine does not require.

use super::legacy::{MANIFEST, legacy_manifest, legacy_root};
use super::rollback::{
    NEW, OLD, RoundTrip, downgrade, round_trip, sync, synced_on_legacy, upgrade,
};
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

/// True when the remote manifest at `path` requires the sync engine's Brain.
fn raised(path: &std::path::Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|value| {
            value["minimum_brain_version"] == brain::startup_migration::SYNC_ENGINE_VERSION
        })
}

#[test]
fn a_second_rollback_keeps_a_legacy_interval_change() {
    let Some(world) = World::new() else { return };
    let RoundTrip { a, b, .. } = round_trip(&world, |_, _| {});
    let manifest = legacy_root(&world).join(MANIFEST);
    // While both Macs are on the legacy engine, the minimum changes.
    let changed = interval_manifest();
    std::fs::write(&manifest, &changed).expect("a hand edit in the legacy interval");

    for mac in [&a, &b] {
        assert_success(&world.migrate(mac, OLD, NEW), "the second upgrade");
    }
    for mac in [&a, &b, &a] {
        sync(&world, mac);
    }
    world.wait_until("the manifest is raised again", || raised(&manifest));
    for mac in [&a, &b] {
        downgrade(&world, mac);
    }

    assert_eq!(
        std::fs::read(&manifest).expect("the remote manifest"),
        changed,
        "the minimum set in the legacy interval is back, every other field as it was"
    );
}
