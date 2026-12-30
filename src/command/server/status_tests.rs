use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixListener;

use super::{report_theme, server_view};
use crate::ownership::report::ServerView;
use crate::server::control::{
    CONTROL_PROTOCOL_VERSION, ControlResponse, ServerClient, ServerSnapshot,
};
use crate::server::lifecycle::{ProcessRecord, ServerGeneration, ServerPaths};
use crate::theme::Theme;

#[derive(Clone, Copy)]
enum Fake {
    /// Accepts and never answers.
    Silent,
    /// Answers the snapshot with this protocol, and drops every other request.
    Snapshot(u16),
}

/// A published server, with this process's ID, behind a fake control socket.
fn view(fake: Fake) -> ServerView {
    let home = tempfile::tempdir().unwrap();
    let paths = ServerPaths::from_home(home.path());
    std::fs::create_dir_all(paths.control_socket().parent().unwrap()).unwrap();
    let generation = ServerGeneration::new();
    let record = ProcessRecord {
        pid: std::process::id(),
        port: 1,
        generation,
        started_at: "2026-01-01T00:00:00Z".to_owned(),
    };
    std::fs::write(paths.process_record(), serde_json::to_vec(&record).unwrap()).unwrap();
    let listener = UnixListener::bind(paths.control_socket()).unwrap();
    // Ends with the test process: it waits in `accept`.
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = String::new();
            let _ = stream.read_to_string(&mut request);
            match fake {
                // Left open, or the client would see the end of the stream.
                Fake::Silent => std::mem::forget(stream),
                Fake::Snapshot(protocol_version) if !request.contains("live") => {
                    let response = ControlResponse::Snapshot(ServerSnapshot {
                        protocol_version,
                        generation,
                        live_leases: 1,
                        background_leases: 0,
                    });
                    let line = serde_json::to_string(&response).unwrap();
                    let _ = writeln!(stream, "{line}");
                }
                Fake::Snapshot(_) => {}
            }
        }
    });
    server_view(&ServerClient::with_launch_context(
        paths,
        std::path::PathBuf::new(),
        home.path().to_path_buf(),
    ))
}

#[test]
fn a_server_that_loses_the_list_is_still_running_and_nobody_is_unregistered() {
    assert_eq!(
        view(Fake::Snapshot(CONTROL_PROTOCOL_VERSION)),
        ServerView::Running {
            pid: std::process::id(),
            live: Vec::new(),
            omitted: true,
        }
    );
}

#[test]
fn a_server_of_another_version_is_named() {
    assert_eq!(
        view(Fake::Snapshot(CONTROL_PROTOCOL_VERSION - 1)),
        ServerView::DifferentVersion {
            pid: std::process::id()
        }
    );
}

#[test]
fn a_silent_server_reads_as_not_running() {
    assert_eq!(view(Fake::Silent), ServerView::NotRunning);
}

#[test]
fn color_follows_stdout() {
    let colored = Theme::dark(true);
    assert_eq!(report_theme(false, colored).success("x"), "x");
    assert_ne!(report_theme(true, colored).success("x"), "x");
}
