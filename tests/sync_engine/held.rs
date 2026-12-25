//! A transfer held in flight (plan unit M5.10): the runner of one Mac is
//! throttled to 256 KiB/s while it uploads a 32 MiB file, so a test can show
//! that an action finished before the transfer did, by order and not by
//! elapsed time.

use super::support::{LIVENESS, Mac, WORKSPACE, World, assert_success, object_path, status, write};

/// Two minutes at the throttle below. rclone's limiter hands out about 1 MiB
/// at a time, so everything else this Mac transfers waits for whole turns of
/// the held upload: a slower limit makes each turn take minutes, and tests
/// spend their time in that queue.
const HELD_BYTES: usize = 32 * 1024 * 1024;

/// The bytes of the held file: distinct from anything else a test writes.
fn held_bytes() -> Vec<u8> {
    (0..HELD_BYTES)
        .map(|n| u8::try_from(n % 251).expect("below 251"))
        .collect()
}

/// Starts `mac`'s runner throttled to 256 KiB/s on a 32 MiB file and returns
/// once its status shows the upload in flight. A runner already alive is
/// stopped first, so the new one gets the throttle; it and its daemon keep
/// that environment, so every transfer of `mac` stays throttled.
pub fn hold_upload(world: &World, mac: &Mac) {
    brain_sync::client::stop_runner(&mac.state, LIVENESS).expect("the runner stops");
    write(mac, "big.bin", &held_bytes());
    let output = world.brain_with(
        mac,
        &[("RCLONE_BWLIMIT", "256k")],
        &["-w", WORKSPACE, "sync", "--if-idle"],
    );
    assert_success(&output, "starting the held upload");
    world.wait_until("the status shows the held upload", || uploading(mac));
}

/// True while `mac`'s status shows the held file's upload in flight: an
/// upload whose size covers it. Smaller uploads, such as `format.json`,
/// come and go around it.
pub fn uploading(mac: &Mac) -> bool {
    status(mac).transfers.iter().any(|transfer| {
        transfer.upload
            && transfer
                .total
                .is_some_and(|total| total >= HELD_BYTES as u64)
    })
}

/// Panics unless the held upload of `mac` is still in flight and its
/// object is not in the remote yet: `what` finished before the transfer.
pub fn assert_still_uploading(world: &World, mac: &Mac, what: &str) {
    let in_flight = uploading(mac);
    let arrived = object_path(&world.store(), &held_bytes()).exists();
    assert!(
        in_flight && !arrived,
        "{what} finished only after the held upload (in flight {in_flight}, arrived {arrived}); status: {:?}",
        status(mac)
    );
}
