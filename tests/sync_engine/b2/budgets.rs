//! Small-file latency, cross-Mac propagation, batch download, task overhead,
//! idle poll, and idle CPU measurements on real B2 (plan unit M7.1).

use std::os::unix::fs::PermissionsExt as _;
use std::thread;
use std::time::{Duration, Instant};

use brain_sync::client::{Phase, hold_open, stop_runner};
use serde_json::Value;

use super::measure::{
    KIB, attempt_duration, cpu_time_secs, direct_children, done_attempts_after, last_attempt_id,
    median, median_u64, ms, rcd_retry_summary, small_note, tail_rcd_log,
};
use crate::support::{
    LIVENESS, Mac, WORKSPACE, World, assert_success, set_sync, status, wait_until_or, write,
};

const SAMPLES: usize = 5;
const TASK_SAMPLES: usize = 20;
const BATCH_FILES: usize = 6;
const IDLE_WINDOW: Duration = Duration::from_secs(60);
const B2_LIVENESS: Duration = Duration::from_secs(90);

pub struct CoreMetrics {
    pub warm_sync: Duration,
    pub cold_sync: Duration,
    pub small_edit_durable: Duration,
    pub idle_poll_calls: u64,
    pub idle_poll_downloads: u64,
    pub idle_poll_samples: usize,
    pub cross_mac_visible: Duration,
    pub batch_download_files: usize,
    pub task_bound_median: Duration,
    pub task_disabled_median: Duration,
    pub task_overhead_ms: f64,
    pub task_started_rclone: bool,
    pub idle_cpu_pct: f64,
    pub daemon_idle_cpu_pct: f64,
}

/// Runs all core (non-large-file) real-B2 budget measurements for `mode`.
pub fn run_core(world: &World, a: &Mac, b: &Mac, c: &Mac, mode: &'static str) -> CoreMetrics {
    // Seed and join both Macs.
    assert_success(
        &world.brain(a, &["-w", WORKSPACE, "sync"]),
        "a initial sync",
    );
    assert_success(
        &world.brain(b, &["-w", WORKSPACE, "sync"]),
        "b initial sync",
    );

    let batch_download_files = verify_batch_download(world, a, b, mode);
    let warm_sync = measure_warm_sync(world, a, mode);
    let cold_sync = measure_cold_sync(world, a, mode);
    let small_edit_durable = measure_small_edit_durable(world, a, mode);
    let cross_mac_visible = measure_cross_mac(world, a, b, mode);
    stop_runner(&b.state, LIVENESS).expect("stop b runner");

    let (task_bound_median, task_disabled_median, task_overhead_ms, task_started_rclone) =
        measure_task_overhead(world, a, c, mode);

    let (
        idle_cpu_pct,
        daemon_idle_cpu_pct,
        idle_poll_calls,
        idle_poll_downloads,
        idle_poll_samples,
    ) = measure_idle_cpu_and_polls(world, a, mode);
    let (b2_503, rcd_errors) = rcd_retry_summary(&a.state);
    eprintln!("[{mode}] rcd.log summary on Mac A: 503_lines={b2_503}, error_lines={rcd_errors}");

    CoreMetrics {
        warm_sync,
        cold_sync,
        small_edit_durable,
        idle_poll_calls,
        idle_poll_downloads,
        idle_poll_samples,
        cross_mac_visible,
        batch_download_files,
        task_bound_median,
        task_disabled_median,
        task_overhead_ms,
        task_started_rclone,
        idle_cpu_pct,
        daemon_idle_cpu_pct,
    }
}

/// Exercises `start_get_objects` batch download on real B2 by publishing
/// several distinct files from A and syncing them to B.
fn verify_batch_download(world: &World, a: &Mac, b: &Mac, mode: &str) -> usize {
    let mut expected = Vec::with_capacity(BATCH_FILES);
    for i in 0..BATCH_FILES {
        let rel = format!("notes/batch-{i}.md");
        let body = small_note(&format!("{mode}-batch-{i}"), 2 * KIB);
        write(a, &rel, &body);
        expected.push((rel, body));
    }
    assert_success(
        &world.brain(a, &["-w", WORKSPACE, "sync"]),
        "a publishes batch",
    );
    let before_b = last_attempt_id(&b.state);
    assert_success(&world.brain(b, &["-w", WORKSPACE, "sync"]), "b pulls batch");
    for (rel, body) in &expected {
        let got = std::fs::read(b.root.join(rel)).expect("batch file arrived on b");
        assert_eq!(&got, body, "{mode}: batch file {rel} matches");
    }
    let passes = done_attempts_after(&b.state, before_b, "pass");
    assert!(
        passes
            .iter()
            .any(|(_, d)| d.applied >= BATCH_FILES && d.downloads >= BATCH_FILES as u64),
        "{mode}: b recorded batch download in attempts: {passes:?}"
    );
    eprintln!("[{mode}] batch download: {BATCH_FILES} files verified on Mac B");
    BATCH_FILES
}

fn measure_warm_sync(world: &World, a: &Mac, mode: &str) -> Duration {
    let _lease = hold_open(&a.state).expect("hold frontend lease");
    assert_success(&world.brain(a, &["-w", WORKSPACE, "sync"]), "warm runner");
    wait_idle(a);
    let mut samples = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        assert_success(
            &world.brain(a, &["-w", WORKSPACE, "sync"]),
            "warm no-change sync",
        );
        samples.push(t0.elapsed());
    }
    let med = median(samples.clone());
    eprintln!(
        "[{mode}] warm no-change sync: median {} ms (samples: {:?})",
        ms(med),
        samples.iter().map(|d| ms(*d)).collect::<Vec<_>>()
    );
    med
}

fn measure_cold_sync(world: &World, a: &Mac, mode: &str) -> Duration {
    let mut samples = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        stop_runner(&a.state, LIVENESS).expect("stop runner before cold sync");
        wait_until_or(
            "runner fully gone",
            || status(a).runner.is_none(),
            || format!("{:?}", status(a)),
        );
        let t0 = Instant::now();
        assert_success(
            &world.brain(a, &["-w", WORKSPACE, "sync"]),
            "cold no-change sync",
        );
        samples.push(t0.elapsed());
    }
    let med = median(samples.clone());
    eprintln!(
        "[{mode}] cold no-change sync: median {} ms (samples: {:?})",
        ms(med),
        samples.iter().map(|d| ms(*d)).collect::<Vec<_>>()
    );
    med
}

fn measure_small_edit_durable(world: &World, a: &Mac, mode: &str) -> Duration {
    let _lease = hold_open(&a.state).expect("hold frontend lease");
    assert_success(
        &world.brain(a, &["-w", WORKSPACE, "sync"]),
        "ensure runner live",
    );
    wait_idle(a);
    let mut samples = Vec::with_capacity(SAMPLES);
    let mut call_counts = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        wait_idle(a);
        let before = last_attempt_id(&a.state);
        let body = small_note(&format!("{mode}-small-{i}"), KIB);
        write(a, &format!("notes/small-{i}.md"), &body);
        let mut found = None;
        wait_until_or(
            "watcher publishes small edit",
            || {
                if let Some((row, detail)) = done_attempts_after(&a.state, before, "pass")
                    .into_iter()
                    .find(|(_, d)| d.published >= 1)
                {
                    found = Some((attempt_duration(&row), detail.calls));
                    true
                } else {
                    false
                }
            },
            || format!("status: {:?}", status(a)),
        );
        let (dur, calls) = found.expect("attempt duration");
        samples.push(dur);
        call_counts.push(calls);
    }
    let med = median(samples.clone());
    eprintln!(
        "[{mode}] small edit (capture to head put): median {} ms (samples: {:?}, calls: {call_counts:?})",
        ms(med),
        samples.iter().map(|d| ms(*d)).collect::<Vec<_>>()
    );
    med
}

fn measure_cross_mac(world: &World, a: &Mac, b: &Mac, mode: &str) -> Duration {
    let _lease_a = hold_open(&a.state).expect("hold lease on a");
    let _lease_b = hold_open(&b.state).expect("hold lease on b");
    assert_success(&world.brain(a, &["-w", WORKSPACE, "sync"]), "warm a");
    assert_success(&world.brain(b, &["-w", WORKSPACE, "sync"]), "warm b");
    let mut samples = Vec::with_capacity(SAMPLES);
    for i in 0..SAMPLES {
        wait_idle(a);
        wait_idle(b);
        let rel = format!("notes/cross-{i}.md");
        let body = small_note(&format!("{mode}-cross-{i}"), KIB);
        let t0 = Instant::now();
        write(a, &rel, &body);
        let target = b.root.join(&rel);
        let deadline = Instant::now() + B2_LIVENESS;
        loop {
            if std::fs::read(&target).is_ok_and(|bytes| bytes == body) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{mode}: {rel} did not reach Mac B; a={:?}\nb={:?}\nA {}\nB {}",
                status(a),
                status(b),
                tail_rcd_log(&a.state),
                tail_rcd_log(&b.state),
            );
            thread::sleep(Duration::from_millis(25));
        }
        samples.push(t0.elapsed());
    }
    let med = median(samples.clone());
    eprintln!(
        "[{mode}] cross-Mac A -> B: median {:.2} s (samples ms: {:?})",
        med.as_secs_f64(),
        samples.iter().map(|d| ms(*d)).collect::<Vec<_>>()
    );
    med
}

fn measure_task_overhead(
    world: &World,
    a: &Mac,
    c: &Mac,
    mode: &str,
) -> (Duration, Duration, f64, bool) {
    let _lease = hold_open(&a.state).expect("hold lease on a");
    assert_success(&world.brain(a, &["-w", WORKSPACE, "sync"]), "warm a runner");
    wait_idle(a);
    set_sync(c, "enabled", Value::Bool(false));

    // Untimed warmup on both Macs so SQLite/startup caches are equivalent.
    for mac in [a, c] {
        assert_success(
            &world.brain(
                mac,
                &[
                    "-w",
                    WORKSPACE,
                    "tasks",
                    "add",
                    "--name",
                    "Warmup",
                    "--type",
                    "personal",
                    "--priority",
                    "p2",
                ],
            ),
            "warmup tasks add",
        );
    }

    // Prove `brain tasks add` itself never invokes `rclone` by placing a trap
    // script first on PATH only for that invocation while the runner is alive.
    let trap_dir = a.home.join("trap-bin");
    std::fs::create_dir_all(&trap_dir).expect("trap dir");
    let marker = a.home.join("rclone-invoked");
    let trap = trap_dir.join("rclone");
    std::fs::write(
        &trap,
        format!("#!/bin/sh\ntouch '{}'\nexit 99\n", marker.display()),
    )
    .expect("write trap");
    std::fs::set_permissions(&trap, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let path_env = format!(
        "{}:{}",
        trap_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let probe = world.brain_with(
        a,
        &[("PATH", &path_env)],
        &[
            "-w",
            WORKSPACE,
            "tasks",
            "add",
            "--name",
            "Trap check",
            "--type",
            "personal",
            "--priority",
            "p2",
        ],
    );
    assert_success(&probe, "tasks add under rclone trap");
    let started_rclone = marker.exists();

    let mut bound = Vec::with_capacity(TASK_SAMPLES);
    let mut disabled = Vec::with_capacity(TASK_SAMPLES);
    for i in 0..TASK_SAMPLES {
        let name = format!("Task {i}");
        let t0 = Instant::now();
        assert_success(
            &world.brain(
                a,
                &[
                    "-w",
                    WORKSPACE,
                    "tasks",
                    "add",
                    "--name",
                    &name,
                    "--type",
                    "personal",
                    "--priority",
                    "p2",
                ],
            ),
            "tasks add (sync bound)",
        );
        bound.push(t0.elapsed());

        let t1 = Instant::now();
        assert_success(
            &world.brain(
                c,
                &[
                    "-w",
                    WORKSPACE,
                    "tasks",
                    "add",
                    "--name",
                    &name,
                    "--type",
                    "personal",
                    "--priority",
                    "p2",
                ],
            ),
            "tasks add (sync disabled)",
        );
        disabled.push(t1.elapsed());
    }
    let bound_med = median(bound);
    let disabled_med = median(disabled);
    let overhead_ms = (bound_med.as_secs_f64() - disabled_med.as_secs_f64()) * 1_000.0;
    eprintln!(
        "[{mode}] task overhead: bound {} ms, disabled {} ms, diff {:+.1} ms, rclone={started_rclone}",
        ms(bound_med),
        ms(disabled_med),
        overhead_ms
    );
    (bound_med, disabled_med, overhead_ms, started_rclone)
}

fn measure_idle_cpu_and_polls(world: &World, a: &Mac, mode: &str) -> (f64, f64, u64, u64, usize) {
    let _lease = hold_open(&a.state).expect("hold lease on a");
    // Sync once so pending task edits are published and the scheduler is in
    // its active 5 s poll band (the busiest idle state).
    assert_success(
        &world.brain(a, &["-w", WORKSPACE, "sync"]),
        "settle before idle",
    );
    wait_idle(a);
    thread::sleep(Duration::from_secs(2));
    wait_idle(a);

    let runner_pid = status(a).runner.expect("runner alive").pid;
    let daemon_pid = direct_children(runner_pid).into_iter().next();
    let before_attempt = last_attempt_id(&a.state);
    let cpu_before = cpu_time_secs(runner_pid).expect("runner cpu before");
    let daemon_before = daemon_pid.and_then(cpu_time_secs).unwrap_or(0.0);
    let wall_start = Instant::now();

    while wall_start.elapsed() < IDLE_WINDOW {
        let remaining = IDLE_WINDOW.saturating_sub(wall_start.elapsed());
        thread::sleep(remaining.min(Duration::from_secs(5)));
        assert_eq!(
            status(a).runner.map(|r| r.pid),
            Some(runner_pid),
            "{mode}: runner stayed alive during idle window"
        );
    }

    let wall_secs = wall_start.elapsed().as_secs_f64();
    let cpu_after = cpu_time_secs(runner_pid).expect("runner cpu after");
    let daemon_after = daemon_pid.and_then(cpu_time_secs).unwrap_or(daemon_before);
    let idle_cpu_pct = ((cpu_after - cpu_before).max(0.0) / wall_secs) * 100.0;
    let daemon_cpu_pct = ((daemon_after - daemon_before).max(0.0) / wall_secs) * 100.0;

    let polls: Vec<_> = done_attempts_after(&a.state, before_attempt, "poll")
        .into_iter()
        .filter(|(_, d)| d.discovered == 0 && d.applied == 0)
        .collect();
    assert!(
        polls.len() >= SAMPLES,
        "{mode}: expected at least {SAMPLES} idle polls in 60 s, saw {}",
        polls.len()
    );
    let calls: Vec<u64> = polls.iter().map(|(_, d)| d.calls).collect();
    let downloads: Vec<u64> = polls.iter().map(|(_, d)| d.downloads).collect();
    let med_calls = median_u64(calls.clone());
    let med_downloads = median_u64(downloads.clone());
    eprintln!(
        "[{mode}] idle 60 s: runner CPU {idle_cpu_pct:.2}% (daemon {daemon_cpu_pct:.2}%), {} idle polls calls={calls:?} dl={downloads:?}",
        polls.len()
    );
    (
        idle_cpu_pct,
        daemon_cpu_pct,
        med_calls,
        med_downloads,
        polls.len(),
    )
}

fn wait_idle(mac: &Mac) {
    wait_until_or(
        "runner idle",
        || {
            let s = status(mac);
            s.phase == Phase::Idle && s.outbox == 0 && s.transfers.is_empty()
        },
        || format!("{:?}", status(mac)),
    );
}
