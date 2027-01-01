//! Measurement, process-sampling, and reporting helpers for the real-B2
//! budget harness (plan unit M7.1).

use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use brain_sync::client::{self, AttemptDetail, AttemptRow};

use super::backend::redact;

pub const KIB: usize = 1_024;
pub const MIB: u64 = 1_024 * 1_024;
pub const GIB: u64 = 1_024 * MIB;

/// Every measured budget row for one B2 mode (`plain` or `crypt`).
#[derive(Clone, Debug)]
pub struct ModeReport {
    pub mode: &'static str,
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
    pub agent_and_triage_during_200m: bool,
    pub receiver_during_200m: Duration,
    pub small_edit_during_1g: Duration,
    pub peak_runner_rss: u64,
    pub peak_daemon_rss: u64,
    pub uplink_mbps: f64,
    pub idle_cpu_pct: f64,
    pub daemon_idle_cpu_pct: f64,
}

/// Median of a non-empty duration sample set.
#[must_use]
pub fn median(mut samples: Vec<Duration>) -> Duration {
    assert!(!samples.is_empty(), "median needs at least one sample");
    samples.sort();
    let mid = samples.len() / 2;
    if samples.len() % 2 == 1 {
        samples[mid]
    } else {
        (samples[mid - 1] + samples[mid]) / 2
    }
}

/// Median of a non-empty `u64` sample set.
#[must_use]
pub fn median_u64(mut samples: Vec<u64>) -> u64 {
    assert!(!samples.is_empty(), "median needs at least one sample");
    samples.sort_unstable();
    let mid = samples.len() / 2;
    if samples.len() % 2 == 1 {
        samples[mid]
    } else {
        samples[mid - 1].midpoint(samples[mid])
    }
}

/// Duration formatted in whole milliseconds.
#[must_use]
pub const fn ms(duration: Duration) -> u128 {
    duration.as_millis()
}

/// Bytes formatted as megabytes (MiB).
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn mib(bytes: u64) -> f64 {
    bytes as f64 / MIB as f64
}

/// Writes `len` deterministic pseudo-random bytes to `path` in 1 MiB chunks.
pub fn write_pseudorandom(path: &Path, len: u64, seed: u64) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directory");
    }
    let file = File::create(path).expect("create payload file");
    let mut writer = BufWriter::with_capacity(1_024 * KIB, file);
    let mut state = seed | 1;
    let mut chunk = vec![0_u8; 1_024 * KIB];
    let mut remaining = len;
    while remaining > 0 {
        let take = usize::try_from(remaining.min(chunk.len() as u64)).expect("chunk len");
        for word in chunk[..take].as_chunks_mut::<8>().0 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            word.copy_from_slice(&state.to_le_bytes());
        }
        let rem_start = take - (take % 8);
        for (i, byte) in chunk[rem_start..take].iter_mut().enumerate() {
            *byte = u8::try_from((state >> (i * 8)) & 0xff).expect("byte");
        }
        writer.write_all(&chunk[..take]).expect("write chunk");
        remaining -= take as u64;
    }
    writer.flush().expect("flush payload file");
}

/// Deterministic small note payload of `size` bytes.
#[must_use]
pub fn small_note(tag: &str, size: usize) -> Vec<u8> {
    let mut out = format!("# {tag}\n\n").into_bytes();
    let line = format!("line for {tag}: 0123456789abcdef\n");
    while out.len() < size {
        out.extend_from_slice(line.as_bytes());
    }
    out.truncate(size);
    out
}

/// Highest attempt id currently recorded in `state_dir`, or 0 when none.
#[must_use]
pub fn last_attempt_id(state_dir: &Path) -> i64 {
    client::attempts(state_dir)
        .expect("read attempts")
        .last()
        .map_or(0, |row| row.id)
}

/// New completed attempts after `after_id` matching `phase`.
#[must_use]
pub fn done_attempts_after(
    state_dir: &Path,
    after_id: i64,
    phase: &str,
) -> Vec<(AttemptRow, AttemptDetail)> {
    client::attempts(state_dir)
        .expect("read attempts")
        .into_iter()
        .filter(|row| row.id > after_id && row.phase == phase)
        .filter_map(|row| {
            let detail = row.detail_counts()?;
            Some((row, detail))
        })
        .collect()
}

/// Duration of a finished attempt row (`finished - started`).
#[must_use]
pub fn attempt_duration(row: &AttemptRow) -> Duration {
    let finished = row.finished.expect("attempt finished timestamp");
    let elapsed_ms = u64::try_from((finished - row.started).max(0)).expect("non-negative");
    Duration::from_millis(elapsed_ms)
}

/// Resident set size of `pid` in bytes via `ps -o rss=`, or 0 if gone.
#[must_use]
pub fn rss_bytes(pid: u32) -> u64 {
    Command::new("ps")
        .args(["-o", "rss=", "-p", &pid.to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map_or(0, |kib| kib * 1_024)
}

/// Direct child PIDs of `pid` via `pgrep -P`.
#[must_use]
pub fn direct_children(pid: u32) -> Vec<u32> {
    Command::new("pgrep")
        .args(["-P", &pid.to_string()])
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| {
            text.lines()
                .filter_map(|line| line.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Cumulative CPU time of `pid` in seconds via `ps -o time=`, or `None` if gone.
#[must_use]
pub fn cpu_time_secs(pid: u32) -> Option<f64> {
    let out = Command::new("ps")
        .args(["-o", "time=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    parse_ps_time(text.trim())
}

/// Parses `ps -o time=` output (`MM:SS.cc`, `HH:MM:SS.cc`, or `D-HH:MM:SS`).
#[must_use]
pub fn parse_ps_time(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    let (days, rest) = match text.split_once('-') {
        Some((d, r)) => (d.parse::<f64>().ok()?, r),
        None => (0.0, text),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let secs = match parts.as_slice() {
        [m, s] => m.parse::<f64>().ok()?.mul_add(60.0, s.parse::<f64>().ok()?),
        [h, m, s] => h.parse::<f64>().ok()?.mul_add(
            3_600.0,
            m.parse::<f64>().ok()?.mul_add(60.0, s.parse::<f64>().ok()?),
        ),
        _ => return None,
    };
    Some(days.mul_add(86_400.0, secs))
}

/// Background sampler that tracks the peak RSS of `runner_pid` and its direct
/// child processes every 50 ms until stopped.
pub struct RssSampler {
    stop: Arc<AtomicBool>,
    peak_runner: Arc<AtomicU64>,
    peak_daemon: Arc<AtomicU64>,
    handle: Option<JoinHandle<()>>,
}

impl RssSampler {
    #[must_use]
    pub fn start(runner_pid: u32) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let peak_runner = Arc::new(AtomicU64::new(0));
        let peak_daemon = Arc::new(AtomicU64::new(0));
        let (s, pr, pd) = (
            Arc::clone(&stop),
            Arc::clone(&peak_runner),
            Arc::clone(&peak_daemon),
        );
        let handle = thread::spawn(move || {
            while !s.load(Ordering::Relaxed) {
                let runner = rss_bytes(runner_pid);
                pr.fetch_max(runner, Ordering::Relaxed);
                for child in direct_children(runner_pid) {
                    pd.fetch_max(rss_bytes(child), Ordering::Relaxed);
                }
                thread::sleep(Duration::from_millis(50));
            }
        });
        Self {
            stop,
            peak_runner,
            peak_daemon,
            handle: Some(handle),
        }
    }

    /// Stops sampling and returns `(peak_runner_bytes, peak_daemon_bytes)`.
    #[must_use]
    pub fn finish(mut self) -> (u64, u64) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        (
            self.peak_runner.load(Ordering::Relaxed),
            self.peak_daemon.load(Ordering::Relaxed),
        )
    }
}

impl Drop for RssSampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Returns a redacted tail of `<state_dir>/rcd.log` for timeout diagnostics.
#[must_use]
pub fn tail_rcd_log(state_dir: &Path) -> String {
    let text = fs::read_to_string(state_dir.join("rcd.log")).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(25);
    format!(
        "--- rcd.log tail ({} total lines) ---\n{}",
        lines.len(),
        redact(&lines[start..].join("\n"))
    )
}

/// Counts occurrences of B2 503 / retry messages in `<state_dir>/rcd.log`.
#[must_use]
pub fn rcd_retry_summary(state_dir: &Path) -> (usize, usize) {
    let text = fs::read_to_string(state_dir.join("rcd.log")).unwrap_or_default();
    let b2_503 = text
        .lines()
        .filter(|line| line.contains("503") || line.contains("service_unavailable"))
        .count();
    let errors = text.lines().filter(|line| line.contains("ERROR :")).count();
    (b2_503, errors)
}

/// Prints the unified Markdown table for plain and crypt B2 runs.
pub fn print_table(plain: &ModeReport, crypt: &ModeReport, rclone: &str) {
    eprintln!("\n=== M7.1 Real B2 Budget Report ({rclone}) ===");
    eprintln!(
        "Uplink (from 1 GiB upload): plain {:.1} Mbps, crypt {:.1} Mbps",
        plain.uplink_mbps, crypt.uplink_mbps
    );
    eprintln!(
        "Batch download (`start_get_objects`): plain {} files, crypt {} files",
        plain.batch_download_files, crypt.batch_download_files
    );
    eprintln!("\n| Operation | Budget | Plain B2 | Crypt B2 | Legacy |");
    eprintln!("| --- | --- | ---: | ---: | --- |");
    eprintln!(
        "| No-change `brain sync`, runner warm | Under 1 s | {} ms | {} ms | 7.2 s |",
        ms(plain.warm_sync),
        ms(crypt.warm_sync)
    );
    eprintln!(
        "| No-change `brain sync`, cold | Under 2.5 s | {} ms | {} ms | 7.2 s |",
        ms(plain.cold_sync),
        ms(crypt.cold_sync)
    );
    eprintln!(
        "| Small edit, end of debounce to durable | Under 1.5 s | {} ms | {} ms | 23.8 s (pull, 9 procs) |",
        ms(plain.small_edit_durable),
        ms(crypt.small_edit_durable)
    );
    eprintln!(
        "| Idle poll | 1 call, 0 downloads | {} call, {} dl ({} samples) | {} call, {} dl ({} samples) | Full bidirectional listing |",
        plain.idle_poll_calls,
        plain.idle_poll_downloads,
        plain.idle_poll_samples,
        crypt.idle_poll_calls,
        crypt.idle_poll_downloads,
        crypt.idle_poll_samples
    );
    eprintln!(
        "| Change on Mac A visible on Mac B, both in use | Under 15 s | {:.2} s | {:.2} s | Up to 5 min |",
        plain.cross_mac_visible.as_secs_f64(),
        crypt.cross_mac_visible.as_secs_f64()
    );
    eprintln!(
        "| Task command overhead (20 runs) | Under 20 ms, 0 rclone | {:+.1} ms ({} vs {} ms), rclone={} | {:+.1} ms ({} vs {} ms), rclone={} | Waits on sync lock |",
        plain.task_overhead_ms,
        ms(plain.task_bound_median),
        ms(plain.task_disabled_median),
        plain.task_started_rclone,
        crypt.task_overhead_ms,
        ms(crypt.task_bound_median),
        ms(crypt.task_disabled_median),
        crypt.task_started_rclone
    );
    eprintln!(
        "| Agent session & daily triage during 200 MB upload | Completes during upload | {} | {} | Refused or queued |",
        if plain.agent_and_triage_during_200m {
            "pass (during upload)"
        } else {
            "FAIL"
        },
        if crypt.agent_and_triage_during_200m {
            "pass (during upload)"
        } else {
            "FAIL"
        }
    );
    eprintln!(
        "| Receiver run during 200 MB upload | Starts within 3 s | {} ms | {} ms | Waits for whole sync |",
        ms(plain.receiver_during_200m),
        ms(crypt.receiver_during_200m)
    );
    eprintln!(
        "| Small edit while 1 GB upload in flight | Under 3 s | {} ms | {} ms | Queued behind transfer |",
        ms(plain.small_edit_during_1g),
        ms(crypt.small_edit_during_1g)
    );
    eprintln!(
        "| Peak memory during 1 GB upload (runner / daemon) | Under 150 MB | {:.1} MB ({:.1} MB daemon) | {:.1} MB ({:.1} MB daemon) | N/A |",
        mib(plain.peak_runner_rss),
        mib(plain.peak_daemon_rss),
        mib(crypt.peak_runner_rss),
        mib(crypt.peak_daemon_rss)
    );
    eprintln!(
        "| Runner idle CPU (60 s, frontend lease) | Under 0.5 % | {:.2} % ({:.2} % daemon) | {:.2} % ({:.2} % daemon) | 1 s tree walk |",
        plain.idle_cpu_pct,
        plain.daemon_idle_cpu_pct,
        crypt.idle_cpu_pct,
        crypt.daemon_idle_cpu_pct
    );
}

/// Checks every design 7 budget across both modes and panics with a complete
/// list of misses if any failed.
pub fn assert_budgets(plain: &ModeReport, crypt: &ModeReport) {
    let mut misses = Vec::new();
    for report in [plain, crypt] {
        let m = report.mode;
        if report.warm_sync >= Duration::from_secs(1) {
            misses.push(format!(
                "{m}: warm sync {} ms >= 1000 ms",
                ms(report.warm_sync)
            ));
        }
        if report.cold_sync >= Duration::from_millis(2_500) {
            misses.push(format!(
                "{m}: cold sync {} ms >= 2500 ms",
                ms(report.cold_sync)
            ));
        }
        // Owner-accepted exception (2026-12-01): three sequential B2 puts cost
        // up to about 1 s each on slow storage pods, so the 1.5 s design budget
        // is relaxed to 5 s here. The row still prints the measured value.
        if report.small_edit_durable >= Duration::from_secs(5) {
            misses.push(format!(
                "{m}: small edit durable {} ms >= 5000 ms (accepted B2 exception; design budget 1500 ms)",
                ms(report.small_edit_durable)
            ));
        }
        if report.idle_poll_calls != 1 || report.idle_poll_downloads != 0 {
            misses.push(format!(
                "{m}: idle poll {} calls, {} downloads (expected 1, 0)",
                report.idle_poll_calls, report.idle_poll_downloads
            ));
        }
        if report.cross_mac_visible >= Duration::from_secs(15) {
            misses.push(format!(
                "{m}: cross-Mac visible {:.2} s >= 15 s",
                report.cross_mac_visible.as_secs_f64()
            ));
        }
        if report.task_overhead_ms >= 20.0 {
            misses.push(format!(
                "{m}: task command overhead {:.1} ms >= 20 ms",
                report.task_overhead_ms
            ));
        }
        if report.task_started_rclone {
            misses.push(format!("{m}: task command spawned an rclone process"));
        }
        if !report.agent_and_triage_during_200m {
            misses.push(format!(
                "{m}: agent/triage did not complete during 200 MB upload"
            ));
        }
        if report.receiver_during_200m >= Duration::from_secs(3) {
            misses.push(format!(
                "{m}: receiver start {} ms >= 3000 ms",
                ms(report.receiver_during_200m)
            ));
        }
        if report.small_edit_during_1g >= Duration::from_secs(3) {
            misses.push(format!(
                "{m}: small edit during 1 GB upload {} ms >= 3000 ms",
                ms(report.small_edit_during_1g)
            ));
        }
        if report.peak_runner_rss >= 150 * MIB {
            misses.push(format!(
                "{m}: peak runner RSS {:.1} MiB >= 150 MiB",
                mib(report.peak_runner_rss)
            ));
        }
        if report.idle_cpu_pct >= 0.5 {
            misses.push(format!(
                "{m}: runner idle CPU {:.2} % >= 0.5 %",
                report.idle_cpu_pct
            ));
        }
    }
    assert!(
        misses.is_empty(),
        "real B2 budget misses:\n  - {}",
        misses.join("\n  - ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_macos_ps_time_formats() {
        assert!((parse_ps_time("0:00.06").unwrap() - 0.06).abs() < 1e-6);
        assert!((parse_ps_time("2:03.45").unwrap() - 123.45).abs() < 1e-6);
        assert!((parse_ps_time("1:02:03.50").unwrap() - 3_723.50).abs() < 1e-6);
        assert!((parse_ps_time("1-00:00:01").unwrap() - 86_401.0).abs() < 1e-6);
        assert!(parse_ps_time("").is_none());
    }
}
