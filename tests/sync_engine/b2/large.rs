//! Large-transfer real-B2 budget measurements (plan unit M7.1):
//! - Agent session & daily triage during a real 200 MB upload
//! - Receiver run starting within 3 s during a real 200 MB upload (median of 5)
//! - Small 1 KB edit capture-to-head during a real 1 GB upload (median of 5)
//! - Peak runner RSS and uplink speed during the 1 GB upload

use std::thread;
use std::time::{Duration, Instant};

use brain_sync::client::{hold_open, stop_runner};

use super::measure::{
    GIB, KIB, MIB, RssSampler, attempt_duration, done_attempts_after, last_attempt_id, median, mib,
    ms, small_note, write_pseudorandom,
};
use crate::receiver;
use crate::support::{
    LIVENESS, Mac, WORKSPACE, WORKSPACE_ID, World, assert_success, status, wait_until_or, write,
};
use crate::tui::{Stub, Tui};

const SAMPLES: usize = 5;
const UPLOAD_200M: u64 = 200 * MIB;
const UPLOAD_1G: u64 = GIB;
const TRIAGE_PROMPT: &str = "/triage";
const TRANSFER_START_LIMIT: Duration = Duration::from_secs(60);
const LARGE_UPLOAD_LIMIT: Duration = Duration::from_secs(1_800);

/// Runs the 200 MB `never_blocks` flows (agent, daily triage, receiver) on real B2.
pub fn run_never_blocks_200m(world: &World, d: &Mac, mode: &'static str) -> (bool, Duration) {
    let result = measure_never_blocks_during_200m(world, d, mode);
    stop_runner(&d.state, LIVENESS).expect("stop d runner after 200 MB test");
    result
}

/// Runs the 1 GB concurrent small-edit, peak RSS, and uplink-speed measurement.
pub fn run_1g_concurrent_and_memory(
    world: &World,
    e: &Mac,
    mode: &'static str,
) -> (Duration, u64, u64, f64) {
    let result = measure_1g_concurrent_and_memory(world, e, mode);
    stop_runner(&e.state, LIVENESS).expect("stop e runner after 1 GB test");
    result
}

fn upload_in_flight(mac: &Mac, min_bytes: u64) -> bool {
    status(mac)
        .transfers
        .iter()
        .any(|transfer| transfer.upload && transfer.total.is_some_and(|total| total >= min_bytes))
}

fn upload_has_headroom(mac: &Mac, min_bytes: u64) -> bool {
    status(mac).transfers.iter().any(|transfer| {
        transfer.upload
            && transfer
                .total
                .is_some_and(|total| total >= min_bytes && transfer.bytes < total / 2)
    })
}

fn start_upload(world: &World, mac: &Mac, rel: &str, bytes: u64, seed: u64, mode: &str) {
    let path = mac.root.join(rel);
    write_pseudorandom(&path, bytes, seed);
    assert_success(
        &world.brain(mac, &["-w", WORKSPACE, "sync", "--if-idle"]),
        "queue large upload",
    );
    let deadline = Instant::now() + TRANSFER_START_LIMIT;
    while !upload_in_flight(mac, bytes) {
        assert!(
            Instant::now() < deadline,
            "{mode}: {rel} ({:.0} MiB) upload did not start; status={:?}",
            mib(bytes),
            status(mac)
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn measure_never_blocks_during_200m(world: &World, mac: &Mac, mode: &str) -> (bool, Duration) {
    let stub = Stub::install(mac);
    receiver::enable(mac);
    assert_success(&world.brain(mac, &["-w", WORKSPACE, "sync"]), "seed mac d");

    let mut upload_seq = 0_u64;
    let ensure_200m = |seq: &mut u64| {
        if !upload_has_headroom(mac, UPLOAD_200M) {
            if upload_in_flight(mac, UPLOAD_200M) {
                stop_runner(&mac.state, LIVENESS)
                    .expect("restart runner for fresh 200 MB headroom");
            }
            *seq += 1;
            let rel = format!("large/200m-{mode}-{}.bin", *seq);
            let seed = 0x200_u64 ^ (*seq * 9_973) ^ u64::from(mode.as_bytes()[0]);
            start_upload(world, mac, &rel, UPLOAD_200M, seed, mode);
        }
    };

    ensure_200m(&mut upload_seq);
    let before_starts = stub.starts().len();
    let tui = Tui::open(world, mac, &[]);
    wait_until_or(
        "agent starts during 200 MB upload",
        || stub.starts().len() > before_starts,
        || tui.screen(),
    );
    let agent_ok = upload_in_flight(mac, UPLOAD_200M);

    tui.wait_for_text("Today's triage isn't done. Run it now?");
    tui.send(b"y");
    wait_until_or(
        "daily triage starts during 200 MB upload",
        || stub.started_with(TRIAGE_PROMPT) > 0,
        || tui.screen(),
    );
    let triage_ok =
        upload_in_flight(mac, UPLOAD_200M) && !tui.screen().contains("waiting for workspace sync");
    wait_until_or(
        "first TUI elects shared server before quit",
        || receiver::server_port(mac).is_some(),
        || tui.screen(),
    );
    tui.quit();
    wait_until_or(
        "first TUI shared server stops",
        || receiver::server_port(mac).is_none(),
        || format!("server_port={:?}", receiver::server_port(mac)),
    );
    let reopen_ok = upload_in_flight(mac, UPLOAD_200M);
    let agent_and_triage_ok = agent_ok && triage_ok && reopen_ok;
    eprintln!(
        "[{mode}] 200 MB never_blocks: agent_during={agent_ok}, triage_during={triage_ok}, quit_during={reopen_ok}"
    );

    let mut rx_samples = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        // Clear TUI/receiver state.db (sync state lives separately in sync-v2/ledger.db)
        // so each sample starts with a clean receiver queue and no 30 s stale claim.
        clear_tui_state_db(mac);
        ensure_200m(&mut upload_seq);
        let before_starts = stub.starts().len();
        let tui = Tui::open(world, mac, &[]);
        wait_until_or(
            "agent starts on reopen during 200 MB upload",
            || stub.starts().len() > before_starts,
            || tui.screen(),
        );
        wait_until_or(
            "TUI elects shared server",
            || receiver::server_port(mac).is_some(),
            || tui.screen(),
        );
        let port = receiver::server_port(mac).expect("shared server port");
        ensure_200m(&mut upload_seq);

        let prompt = format!("Receiver B2 check {mode} {i}");
        let sid = format!("SM{:032x}", 0x7100_u64 + i as u64);
        let t0 = Instant::now();
        let response = receiver::post_sms(port, &sid, &prompt);
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(
            !response.to_ascii_lowercase().contains("sync"),
            "receiver receipt mentioned sync: {response}"
        );
        wait_until_or(
            "receiver agent starts during 200 MB upload",
            || stub.started_with(&prompt) > 0,
            || {
                format!(
                    "response={response:?}\n{}\n{}",
                    tui.screen(),
                    tail_brain_log(mac)
                )
            },
        );
        let elapsed = t0.elapsed();
        assert!(
            upload_in_flight(mac, UPLOAD_200M),
            "{mode}: receiver sample {i} finished only after 200 MB upload ended"
        );
        rx_samples.push(elapsed);
        tui.quit();
        wait_until_or(
            "shared server stops after receiver sample",
            || receiver::server_port(mac).is_none(),
            || format!("server_port={:?}", receiver::server_port(mac)),
        );
    }
    let rx_med = median(rx_samples.clone());
    eprintln!(
        "[{mode}] receiver during 200 MB upload: median {} ms (samples: {:?})",
        ms(rx_med),
        rx_samples.iter().map(|d| ms(*d)).collect::<Vec<_>>()
    );
    (agent_and_triage_ok, rx_med)
}

fn measure_1g_concurrent_and_memory(
    world: &World,
    mac: &Mac,
    mode: &str,
) -> (Duration, u64, u64, f64) {
    let _lease = hold_open(&mac.state).expect("hold lease on mac e");
    assert_success(&world.brain(mac, &["-w", WORKSPACE, "sync"]), "seed mac e");
    let runner_pid = status(mac).runner.expect("runner alive").pid;
    let sampler = RssSampler::start(runner_pid);

    let seed = 0x1000_u64 ^ u64::from(mode.as_bytes()[0]);
    let rel = format!("large/1g-{mode}.bin");
    let upload_t0 = Instant::now();
    start_upload(world, mac, &rel, UPLOAD_1G, seed, mode);
    // Wait until bytes are actively moving on the wire before timing edits.
    let active_deadline = Instant::now() + TRANSFER_START_LIMIT;
    while !status(mac)
        .transfers
        .iter()
        .any(|t| t.upload && t.total.is_some_and(|total| total >= UPLOAD_1G) && t.bytes > 0)
    {
        assert!(
            Instant::now() < active_deadline,
            "{mode}: 1 GB upload showed 0 bytes moved; status={:?}",
            status(mac)
        );
        thread::sleep(Duration::from_millis(50));
    }

    let mut edit_samples = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        assert!(
            upload_in_flight(mac, UPLOAD_1G),
            "{mode}: 1 GB upload finished before small edit sample {i}"
        );
        let before = last_attempt_id(&mac.state);
        let body = small_note(&format!("{mode}-during-1g-{i}"), KIB);
        write(mac, &format!("notes/during-1g-{i}.md"), &body);
        let mut found = None;
        wait_until_or(
            "1 KB edit publishes during 1 GB upload",
            || {
                if let Some((row, _)) = done_attempts_after(&mac.state, before, "publish")
                    .into_iter()
                    .find(|(_, d)| d.published >= 1)
                {
                    found = Some(attempt_duration(&row));
                    true
                } else {
                    false
                }
            },
            || format!("status: {:?}", status(mac)),
        );
        assert!(
            upload_in_flight(mac, UPLOAD_1G),
            "{mode}: 1 GB upload ended before small edit sample {i} completed"
        );
        edit_samples.push(found.expect("publish attempt duration"));
        thread::sleep(Duration::from_millis(250));
    }
    let edit_med = median(edit_samples.clone());
    eprintln!(
        "[{mode}] small edit during 1 GB upload: median {} ms (samples: {:?})",
        ms(edit_med),
        edit_samples.iter().map(|d| ms(*d)).collect::<Vec<_>>()
    );

    // Wait for the 1 GB upload to finish so peak memory and uplink speed cover
    // the full transfer.
    let mut last_log = Instant::now();
    let deadline = Instant::now() + LARGE_UPLOAD_LIMIT;
    while upload_in_flight(mac, UPLOAD_1G) {
        assert!(
            Instant::now() < deadline,
            "{mode}: 1 GB upload did not finish within {LARGE_UPLOAD_LIMIT:?}; status={:?}",
            status(mac)
        );
        if last_log.elapsed() >= Duration::from_secs(15) {
            if let Some(t) = status(mac)
                .transfers
                .iter()
                .find(|t| t.upload && t.total.is_some_and(|total| total >= UPLOAD_1G))
            {
                eprintln!(
                    "[{mode}] 1 GB upload progress: {:.1} / {:.1} MiB ({:.1} s)",
                    mib(t.bytes),
                    mib(t.total.unwrap_or(UPLOAD_1G)),
                    upload_t0.elapsed().as_secs_f64()
                );
            }
            last_log = Instant::now();
        }
        thread::sleep(Duration::from_millis(250));
    }
    let upload_secs = upload_t0.elapsed().as_secs_f64().max(0.001);
    #[allow(clippy::cast_precision_loss)]
    let uplink_mbps = (UPLOAD_1G as f64 * 8.0) / (upload_secs * 1_000_000.0);
    let (peak_runner, peak_daemon) = sampler.finish();
    eprintln!(
        "[{mode}] 1 GB upload finished in {upload_secs:.1} s ({uplink_mbps:.1} Mbps), peak RSS runner {:.1} MiB, daemon {:.1} MiB",
        mib(peak_runner),
        mib(peak_daemon)
    );
    (edit_med, peak_runner, peak_daemon, uplink_mbps)
}

fn clear_tui_state_db(mac: &Mac) {
    let dir = mac.home.join(".cache/brain/workspaces").join(WORKSPACE_ID);
    for name in ["state.db", "state.db-wal", "state.db-shm"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

fn tail_brain_log(mac: &Mac) -> String {
    let log_dir = mac.home.join(".cache/brain/logs");
    let mut files: Vec<_> = std::fs::read_dir(&log_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    files.sort();
    let Some(latest) = files.last() else {
        return String::new();
    };
    let text = std::fs::read_to_string(latest).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(30);
    format!("--- brain log tail ---\n{}", lines[start..].join("\n"))
}
