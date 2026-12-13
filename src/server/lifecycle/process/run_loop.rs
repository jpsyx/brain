//! The shared server process loop: bind, publish, serve, and shut down.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use super::super::watchdog::Watchdog;
use super::super::{ElectionGuard, ProcessRecord, ServerDecision, ServerGeneration, ServerPaths};
use super::active_log::{append_log, publish_active_log_pointer, trigger_retention};
use super::{INITIAL_REGISTRATION_TIMEOUT, POLL_INTERVAL};
use crate::server::control::{ControlListener, ControlServer};

/// Run the token-guarded shared server process until final lease shutdown.
///
/// # Errors
///
/// Returns an error when election validation, binding, state publication, or
/// the process loop fails.
pub fn run_process(
    paths: &ServerPaths,
    generation: ServerGeneration,
    port: u16,
    background: bool,
) -> Result<()> {
    run_process_with_guard(paths, generation, port, background, None)
}

/// Run the token-guarded shared server process, handing off `startup_guard`
/// only after the kernel-flocked live server record is published.
pub fn run_process_with_guard(
    paths: &ServerPaths,
    generation: ServerGeneration,
    port: u16,
    background: bool,
    startup_guard: Option<crate::startup_migration::invocation::Guard>,
) -> Result<()> {
    let election = ElectionGuard::adopt(paths, generation)?;
    let runtime_home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
    let _live = register_server_live_guard(&runtime_home, startup_guard.is_some())?;
    drop(startup_guard);
    let _owner = ProcessOwner {
        paths: paths.clone(),
        generation,
        _election: election,
    };
    let terminate = termination_flag()?;
    let control = ControlListener::bind(paths)?;
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .with_context(|| format!("binding 127.0.0.1:{port}"))?;
    let actual_port = server
        .local_addr()
        .context("resolving the bound server address")?
        .port();
    let record = ProcessRecord {
        pid: std::process::id(),
        port: actual_port,
        generation,
        started_at: chrono::Utc::now().to_rfc3339(),
    };
    super::super::state::write_record(paths, &record)?;
    wait_at_test_startup_gate()?;
    publish_active_log_pointer(paths, generation);
    let run_log = crate::logging::path().map_or_else(
        || "unavailable".to_owned(),
        |path| path.display().to_string(),
    );
    append_log(
        paths,
        &format!(
            "server generation {generation} started on port {actual_port} background={background} run_log={run_log}"
        ),
    );
    crate::logging::log(format!(
        "shared-server started port={actual_port} background={background}"
    ));
    trigger_retention(paths);
    let control_server = Arc::new(Mutex::new(ControlServer::new(
        generation,
        crate::workspace::RegistryStore::real(),
        runtime_home,
    )));
    let http_workers = crate::server::http_workers::HttpWorkers::start(server, &control_server)?;
    let watchdog = if background {
        Watchdog::background(Instant::now())
    } else {
        Watchdog::new(Instant::now(), INITIAL_REGISTRATION_TIMEOUT)
    };

    let mut shutdown_reason = "signal";
    let mut last_retention = Instant::now();
    let loop_result: Result<()> = (|| {
        while !terminate.load(Ordering::Relaxed) {
            if last_retention.elapsed() >= Duration::from_secs(6 * 60 * 60) {
                last_retention = Instant::now();
                trigger_retention(paths);
            }
            let control_decision = control.drain(&control_server)?;
            if control_decision == ServerDecision::ShutdownNow {
                shutdown_reason = "control_shutdown_now";
                return Ok(());
            }
            let now = Instant::now();
            let deadline = now + Duration::from_secs(2);
            let expiry_decision =
                ControlServer::expire_shared_until(&control_server, now, deadline, &Instant::now)?;
            if expiry_decision == ServerDecision::ShutdownNow {
                shutdown_reason = "lease_expired";
                return Ok(());
            }
            let watchdog_decision = {
                let mut locked = control_server
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let decision = watchdog.tick(locked.leases_mut(), now)?;
                (decision, locked.leases_mut().is_empty())
            };
            if watchdog_decision.0 == ServerDecision::ShutdownNow {
                shutdown_reason = if watchdog_decision.1 && watchdog.initial_deadline_passed(now) {
                    "watchdog_timeout"
                } else {
                    "lease_expired"
                };
                return Ok(());
            }
            std::thread::park_timeout(POLL_INTERVAL);
        }
        Ok(())
    })();
    if loop_result.is_err() {
        shutdown_reason = "io_error";
    }
    crate::logging::log(format!(
        "shared-server shutting down reason={shutdown_reason}"
    ));
    append_log(
        paths,
        &format!("server generation {generation} stopped reason={shutdown_reason}"),
    );
    crate::logging::set_on_session_change(None);
    crate::logging::index::remove_active_pointer(&crate::logging::index::server_active_log_path(
        paths,
    ));
    http_workers.finish_process_exit();
    loop_result
}

fn wait_at_test_startup_gate() -> Result<()> {
    let Some(path) = std::env::var_os("BRAIN_TEST_SERVER_STARTUP_GATE") else {
        return Ok(());
    };
    let mut gate =
        UnixStream::connect(PathBuf::from(path)).context("connecting startup test gate")?;
    gate.write_all(b"ready")
        .context("signaling startup test gate")?;
    let mut release = [0];
    gate.read_exact(&mut release)
        .context("waiting for startup test gate")
}

struct ProcessOwner {
    paths: ServerPaths,
    generation: ServerGeneration,
    _election: ElectionGuard,
}

impl Drop for ProcessOwner {
    fn drop(&mut self) {
        if matches!(
            super::super::state::remove_generation(&self.paths, self.generation),
            Ok(false)
        ) && super::super::validate_election_token(&self.paths, self.generation).is_ok()
        {
            let _ = super::super::state::remove_unpublished(&self.paths);
        }
    }
}

fn register_server_live_guard(
    runtime_home: &std::path::Path,
    require_registration: bool,
) -> Result<Option<crate::startup_migration::live::LiveGuard>> {
    if runtime_home.as_os_str().is_empty() {
        return Ok(None);
    }
    match crate::startup_migration::live::LiveGuard::register_server(runtime_home) {
        Ok(guard) => Ok(Some(guard)),
        Err(error) if require_registration => Err(error),
        Err(error) => {
            crate::logging::log(format!("shared-server live guard skipped: {error:#}"));
            Ok(None)
        }
    }
}

fn termination_flag() -> Result<Arc<AtomicBool>> {
    use signal_hook::consts::signal::{SIGINT, SIGTERM};

    let flag = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(SIGINT, Arc::clone(&flag))?;
    signal_hook::flag::register(SIGTERM, Arc::clone(&flag))?;
    Ok(flag)
}
