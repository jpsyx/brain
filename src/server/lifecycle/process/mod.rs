//! Thin process, control-socket, and client shells around lifecycle decisions.

use std::fs::{self, OpenOptions};
use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, TcpListener};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{
    ElectionGuard, ProcessRecord, ServerClient, ServerDecision, ServerGeneration, ServerPaths,
    StartDecision, decide_start, pid_alive, watchdog::Watchdog,
};
use crate::server::control::{ControlListener, ControlServer};
use crate::theme::Theme;
use anyhow::{Context, Result};

mod active_log;
mod run_loop;

#[cfg(not(test))]
pub(crate) use active_log::append_event_log;
#[cfg(test)]
use active_log::append_log;
pub use run_loop::run_process;

const PREFERRED_PORT: u16 = 8787;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(2);
const INITIAL_REGISTRATION_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
/// Report current process reachability without starting or cleaning anything.
pub fn status() -> Result<()> {
    let theme = Theme::active();
    let mut output = std::io::stdout().lock();
    match ServerClient::default().snapshot() {
        Ok((record, snapshot)) => {
            writeln!(output, "{}", theme.success("Brain server  running"))?;
            writeln!(
                output,
                "{}  {}",
                theme.muted("Process"),
                theme.value(&record.pid.to_string())
            )?;
            writeln!(
                output,
                "{}       {}",
                theme.muted("Live TUIs"),
                theme.value(&snapshot.live_leases.to_string())
            )?;
        }
        Err(_) => writeln!(output, "{}", theme.muted("brain server is not running"))?,
    }
    Ok(())
}

/// Print the machine-wide shared-process lifecycle log without starting it.
pub fn logs() -> Result<()> {
    let theme = Theme::active();
    let paths = ServerPaths::default();
    let mut output = std::io::stdout().lock();
    match fs::read_to_string(paths.log()) {
        Ok(contents) => write!(output, "{contents}")?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            writeln!(output, "{}", theme.muted("no brain server log yet"))?;
        }
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", paths.log().display()));
        }
    }
    Ok(())
}

/// Connect to the shared process or elect exactly one detached starter.
///
/// Only long-lived TUI startup and crash recovery may call this function.
/// Short-lived callers must use [`ServerClient::connect_existing`].
///
/// # Errors
///
/// Returns an error when election, spawning, or bounded startup fails.
pub fn connect_or_elect(client: &ServerClient) -> Result<ProcessRecord> {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    connect_or_elect_until_with_mode(client, deadline, false)
}

pub fn connect_or_elect_background(client: &ServerClient) -> Result<ProcessRecord> {
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    connect_or_elect_until_with_mode(client, deadline, true)
}

fn connect_or_elect_until_with_mode(
    client: &ServerClient,
    deadline: Instant,
    background: bool,
) -> Result<ProcessRecord> {
    connect_or_elect_until_with_publication_hook_and_mode(client, deadline, &mut |_| {}, background)
}

pub(crate) fn connect_or_elect_until_with_publication_hook(
    client: &ServerClient,
    deadline: Instant,
    after_publication: &mut impl FnMut(&ProcessRecord),
) -> Result<ProcessRecord> {
    connect_or_elect_until_with_publication_hook_and_mode(
        client,
        deadline,
        after_publication,
        false,
    )
}

fn connect_or_elect_until_with_publication_hook_and_mode(
    client: &ServerClient,
    deadline: Instant,
    after_publication: &mut impl FnMut(&ProcessRecord),
    background: bool,
) -> Result<ProcessRecord> {
    let mut legacy_protocol_observed = false;
    let mut protocol_mismatch_logged = false;
    let mut wait_logged = false;
    loop {
        let record = super::state::read_record(client.paths());
        let process_live = record.as_ref().is_some_and(|state| pid_alive(state.pid));
        let socket_live =
            record
                .as_ref()
                .is_some_and(|state| match client.connect_existing_until(deadline) {
                    Ok(found) => found == *state,
                    Err(error) => {
                        legacy_protocol_observed |=
                            crate::server::control::is_protocol_mismatch(&error);
                        false
                    }
                });
        if process_live && socket_live {
            crate::logging::log("shared-server election decision=reuse");
            return Ok(record.expect("live probes require a process record"));
        }
        if process_live && legacy_protocol_observed {
            if !protocol_mismatch_logged {
                protocol_mismatch_logged = true;
                crate::logging::log("shared-server election protocol mismatch with live process");
            }
            if Instant::now() >= deadline {
                return Err(anyhow::Error::new(crate::server::control::ProtocolMismatch));
            }
            std::thread::park_timeout(POLL_INTERVAL);
            continue;
        }

        let generation = ServerGeneration::new();
        let election = ElectionGuard::try_acquire(client.paths(), generation)?;
        match decide_start(
            record.as_ref(),
            process_live,
            socket_live,
            election.is_some(),
        ) {
            StartDecision::Reuse(record) => {
                crate::logging::log("shared-server election decision=reuse");
                return Ok(record);
            }
            StartDecision::Start { remove_stale_state } => {
                let guard = election.expect("start decision requires election ownership");
                if remove_stale_state {
                    crate::logging::log("shared-server election decision=start stale_cleanup=true");
                    if let Some(stale) = record {
                        super::state::remove_generation(client.paths(), stale.generation)?;
                    }
                } else {
                    crate::logging::log(
                        "shared-server election decision=start stale_cleanup=false",
                    );
                    remove_stale_socket(client.paths())?;
                }
                let port = choose_port(preferred_is_free(PREFERRED_PORT), PREFERRED_PORT);
                if port == 0 {
                    crate::logging::log(
                        "shared-server election preferred port busy; using ephemeral port",
                    );
                }
                let mut starter = client.spawn(guard.generation(), port, background)?;
                let handoff = guard.handoff();
                let connection = wait_for_started_connection(client, deadline, &mut starter);
                match connection {
                    Ok(Some(found)) => {
                        reap_published_child(starter);
                        after_publication(&found);
                        handoff.cleanup()?;
                        return Ok(found);
                    }
                    Ok(None) => {
                        crate::logging::log(
                            "shared-server election starter exited before publishing",
                        );
                        handoff.cleanup()?;
                    }
                    Err(error) => {
                        handoff.cleanup()?;
                        return Err(error);
                    }
                }
            }
            StartDecision::WaitForWinner => {
                if !wait_logged {
                    wait_logged = true;
                    crate::logging::log("shared-server election decision=wait-for-winner");
                }
                if let Some(found) = wait_for_winner(client, deadline)? {
                    return Ok(found);
                }
            }
        }
        if Instant::now() >= deadline {
            if legacy_protocol_observed {
                return Err(anyhow::Error::new(crate::server::control::ProtocolMismatch));
            }
            anyhow::bail!("brain server did not come up within {STARTUP_TIMEOUT:?}");
        }
    }
}

fn reap_published_child(mut child: std::process::Child) {
    std::thread::Builder::new()
        .name("brain-server-reaper".to_owned())
        .spawn(move || {
            if let Err(error) = child.wait() {
                crate::logging::log(format!("shared-server child reap failed: {error}"));
            }
        })
        .expect("shared-server child reaper thread must start");
}

fn wait_for_winner(client: &ServerClient, deadline: Instant) -> Result<Option<ProcessRecord>> {
    let observation_deadline = deadline.min(Instant::now() + Duration::from_millis(100));
    loop {
        if let Ok(record) = client.connect_existing_until(observation_deadline) {
            return Ok(Some(record));
        }
        if retry_winner_election(
            client.paths().election_lock().exists(),
            Instant::now(),
            observation_deadline,
        ) {
            return Ok(None);
        }
        std::thread::park_timeout(POLL_INTERVAL);
    }
}

fn wait_for_started_connection(
    client: &ServerClient,
    deadline: Instant,
    starter: &mut std::process::Child,
) -> Result<Option<ProcessRecord>> {
    loop {
        let observation_deadline = deadline.min(Instant::now() + Duration::from_millis(100));
        if let Ok(record) = client.connect_existing_until(observation_deadline) {
            return Ok(Some(record));
        }
        let starter_exited = starter
            .try_wait()
            .context("observing elected shared-server starter")?
            .is_some();
        if retry_after_starter_wait(starter_exited, Instant::now(), deadline) {
            return Ok(None);
        }
        std::thread::park_timeout(POLL_INTERVAL);
    }
}

fn retry_winner_election(
    election_token_exists: bool,
    now: Instant,
    observation_deadline: Instant,
) -> bool {
    !election_token_exists || now >= observation_deadline
}

fn retry_after_starter_wait(starter_exited: bool, now: Instant, deadline: Instant) -> bool {
    starter_exited || now >= deadline
}

/// Pick the preferred port when free, otherwise request an ephemeral port.
#[must_use]
pub const fn choose_port(preferred_free: bool, preferred: u16) -> u16 {
    if preferred_free { preferred } else { 0 }
}

fn preferred_is_free(preferred: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, preferred)).is_ok()
}

fn remove_stale_socket(paths: &ServerPaths) -> Result<()> {
    match fs::remove_file(paths.control_socket()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).context("removing stale server control socket"),
    }
}

#[cfg(test)]
mod retry_tests;

#[cfg(test)]
mod append_log_tests {
    use std::sync::{Arc, Barrier};

    use super::*;

    #[test]
    fn concurrent_lifecycle_writers_append_only_complete_lines() {
        const WRITERS: usize = 16;
        const LINES_PER_WRITER: usize = 64;

        let temporary = tempfile::tempdir().expect("temporary server log");
        let paths = ServerPaths::from_directory(temporary.path().to_path_buf());
        let barrier = Arc::new(Barrier::new(WRITERS));
        let workers = (0..WRITERS)
            .map(|writer| {
                let paths = paths.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    for line in 0..LINES_PER_WRITER {
                        append_log(
                            &paths,
                            &format!(
                                "writer={writer:02} line={line:03} payload={}",
                                "x".repeat(8 * 1024)
                            ),
                        );
                    }
                })
            })
            .collect::<Vec<_>>();
        for worker in workers {
            worker.join().expect("concurrent log writer");
        }

        let contents = fs::read_to_string(paths.log()).expect("shared lifecycle log");
        let lines = contents.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), WRITERS * LINES_PER_WRITER);
        for line in lines {
            assert!(
                line.matches("writer=").count() == 1
                    && line.matches(" payload=").count() == 1
                    && line.ends_with(&"x".repeat(8 * 1024)),
                "shared lifecycle log contains a fragmented line"
            );
        }
    }
}
