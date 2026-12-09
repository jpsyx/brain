//! An open TUI follows a binding change made in another process (M7.6 B2),
//! through the binary in a pseudoterminal.

use brain_sync::ledger::Board;

use super::receiver;
use super::setup::{empty_bucket, setup};
use super::support::{Mac, World, assert_success, edit_record, sync_block, wait_until_or};
use super::tui::{Stub, Tui};

const PROMPT: &str = "What changed while I was away";

/// How many frontends hold `mac`'s runner open.
fn live_frontends(mac: &Mac) -> usize {
    Board::open(&mac.state)
        .and_then(|board| board.live_frontends(0))
        .unwrap_or(0)
}

#[test]
fn a_tui_opened_before_setup_takes_the_engine() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let a = world.mac("a");
    // Unconfigured: setup writes a fresh block, as on a first setup.
    edit_record(&a, |record| {
        record.env.remove("sync");
    });
    let stub = Stub::install(&a);
    receiver::enable(&a);
    let tui = Tui::open(&world, &a, &[]);
    wait_until_or(
        "the stub agent starts",
        || !stub.starts().is_empty(),
        || tui.screen(),
    );
    wait_until_or(
        "the TUI elects the shared server",
        || receiver::server_port(&a).is_some(),
        || tui.screen(),
    );

    assert_success(&setup(&world, &a, &[]), "setup in another process");
    assert_eq!(sync_block(&a)["protocol"], 2, "setup bound the workspace");

    wait_until_or(
        "the TUI holds the runner open",
        || live_frontends(&a) > 0,
        || tui.log(),
    );
    let port = receiver::server_port(&a).expect("a port");
    let response = receiver::post_sms(port, "SM0123456789abcdef0123456789abcdee", PROMPT);
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    wait_until_or(
        "the receiver run's agent starts",
        || stub.started_with(PROMPT) > 0,
        || tui.screen(),
    );
    let log = tui.log();
    assert!(log.contains("receiver freshness job="), "{log}");
    assert!(!log.contains("did not start after three attempts"), "{log}");
    assert!(
        !tui.screen().contains("receiver sync could not start"),
        "{}",
        tui.screen()
    );
    tui.quit();
}
