//! Opt-in performance budget harness on real Backblaze B2 (plan unit M7.1,
//! design 7 and 6).
//!
//! Run with:
//! `cargo test --release --test sync_engine b2 -- --ignored --nocapture --test-threads 1`
//!
//! Every test is `#[ignore]` and skips cleanly when `.env` at the worktree
//! root or `rclone` is missing. Credentials are never printed or logged, every
//! write stays under `sync-engine-tests/<run uuid>/`, and the run prefix is
//! purged when its `World` drops (including on failure).

#[path = "b2/backend.rs"]
pub mod backend;
#[path = "b2/budgets.rs"]
mod budgets;
#[path = "b2/large.rs"]
mod large;
#[path = "b2/measure.rs"]
mod measure;

use crate::support::World;
use measure::{ModeReport, assert_budgets, print_table};

fn measure_mode(crypt: bool) -> Option<ModeReport> {
    let mode = if crypt { "crypt" } else { "plain" };
    eprintln!("\n--- Starting real-B2 budget run ({mode}) ---");
    let core = {
        let world = World::b2(crypt)?;
        let a = world.mac("a");
        let b = world.mac("b");
        let c = world.mac("c");
        budgets::run_core(&world, &a, &b, &c, mode)
    };

    // Separate B2 worlds for the 200 MB never_blocks and 1 GB transfer runs so
    // each starts clean and purges its own objects immediately on drop.
    let (agent_and_triage_during_200m, receiver_during_200m) = {
        let world = World::b2(crypt)?;
        let d = world.mac("d");
        large::run_never_blocks_200m(&world, &d, mode)
    };
    let (small_edit_during_1g, peak_runner_rss, peak_daemon_rss, uplink_mbps) = {
        let world = World::b2(crypt)?;
        let e = world.mac("e");
        large::run_1g_concurrent_and_memory(&world, &e, mode)
    };

    Some(ModeReport {
        mode,
        warm_sync: core.warm_sync,
        cold_sync: core.cold_sync,
        small_edit_durable: core.small_edit_durable,
        idle_poll_calls: core.idle_poll_calls,
        idle_poll_downloads: core.idle_poll_downloads,
        idle_poll_samples: core.idle_poll_samples,
        cross_mac_visible: core.cross_mac_visible,
        batch_download_files: core.batch_download_files,
        task_bound_median: core.task_bound_median,
        task_disabled_median: core.task_disabled_median,
        task_overhead_ms: core.task_overhead_ms,
        task_started_rclone: core.task_started_rclone,
        agent_and_triage_during_200m,
        receiver_during_200m,
        small_edit_during_1g,
        peak_runner_rss,
        peak_daemon_rss,
        uplink_mbps,
        idle_cpu_pct: core.idle_cpu_pct,
        daemon_idle_cpu_pct: core.daemon_idle_cpu_pct,
    })
}

#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn budgets_on_real_b2() {
    let Some(plain) = measure_mode(false) else {
        return;
    };
    let Some(crypt) = measure_mode(true) else {
        return;
    };
    print_table(&plain, &crypt, &backend::rclone_version());
    assert_budgets(&plain, &crypt);
}

/// Run after `budgets_on_real_b2` (with `--test-threads 1`): confirms every
/// run purged its prefix cleanly and left no object versions behind.
#[test]
#[ignore = "real B2: needs .env at the worktree root"]
fn nothing_is_left_under_the_test_prefix() {
    let Some(result) = backend::check_all_leftovers() else {
        return;
    };
    let left = result.expect("list the test prefix");
    eprintln!(
        "object versions under {}/: {}",
        backend::TEST_PREFIX,
        left.len()
    );
    assert!(left.is_empty(), "{} object versions left", left.len());
}
