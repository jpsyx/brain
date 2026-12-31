use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::fixtures::{lease, registry_with_receiver, workspace_id};
use crate::ownership::handle::{Home, Ownership};
use crate::ownership::model::{AgentProcess, TuiId, TuiRow};
use crate::ownership::process::boot_id;
use crate::ownership::schema::{Record, RecordError};
use crate::server::control::{ControlRequest, ControlResponse, ControlServer, LeaseRegistration};
use crate::server::lifecycle::{LeaseId, ServerGeneration};
use crate::startup_migration::live::{LiveGuard, lock_held};
use crate::workspace::{RegistryStore, WorkspaceManifest, WorkspacePaths};

/// A server for one workspace, and a TUI that asks it for a lease.
struct Refused {
    home: tempfile::TempDir,
    root: PathBuf,
    server: ControlServer,
    registration: LeaseRegistration,
}

impl Refused {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("workspace");
        let manifest = WorkspaceManifest::new(workspace_id());
        manifest.write_new(&root).unwrap();
        let mut registry = registry_with_receiver(true);
        for record in registry.workspaces.values_mut() {
            record.root.clone_from(&root);
        }
        let store = RegistryStore::from_path(home.path().join("env.json"));
        store.replace(&registry).unwrap();
        let lock = WorkspacePaths::new(home.path(), workspace_id()).tui_lock();
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(lock, std::process::id().to_string()).unwrap();
        let generation = ServerGeneration::new();
        Self {
            server: ControlServer::new(generation, store, home.path().to_path_buf()),
            registration: LeaseRegistration {
                tui_id: Some(TuiId::new()),
                generation,
                lease_id: LeaseId::new(),
                workspace_id: workspace_id(),
                canonical_name: "personal".to_owned(),
                ingress_id: manifest.receiver_ingress_id().into(),
                tui_pid: std::process::id(),
                resolved_root: root.clone(),
            },
            home,
            root,
        }
    }

    /// Another TUI already has the lease of this workspace.
    fn occupied() -> Self {
        let mut refused = Self::new();
        let now = Instant::now();
        let other = lease(now + Duration::from_secs(30));
        refused.server.leases.register(other, now).unwrap();
        refused
    }

    /// Put the TUI in the ownership record, so that only its lease is refused.
    fn own_tui(&self) -> (LiveGuard, Ownership) {
        let home = self.home.path();
        let live = LiveGuard::register_tui(home, workspace_id(), "personal").unwrap();
        let ownership = Ownership::register(
            Home::new(home.to_path_buf(), lock_held).unwrap(),
            TuiRow {
                tui_id: self.registration.tui_id.unwrap(),
                workspace_id: workspace_id().to_string(),
                workspace_name: "personal".to_owned(),
                brain_version: env!("CARGO_PKG_VERSION").to_owned(),
                process: AgentProcess {
                    pid: std::process::id(),
                    started: None,
                },
                live_lock: live.lock_name().to_owned(),
                started_at: 1,
                superseded: false,
            },
        )
        .unwrap();
        (live, ownership)
    }

    /// The answer, and the one line the server logged. Neither names anything
    /// private: the TUI logs the answer too.
    fn ask(self, request: impl FnOnce(LeaseRegistration) -> ControlRequest) -> (String, String) {
        let (response, line) = self.ask_within(Duration::from_secs(5), request);
        let ControlResponse::Rejected { message } = response else {
            panic!("the request was not refused: {response:?}");
        };
        (message, line)
    }

    fn ask_within(
        self,
        time: Duration,
        request: impl FnOnce(LeaseRegistration) -> ControlRequest,
    ) -> (ControlResponse, String) {
        let private = [
            self.registration.lease_id.to_string(),
            self.registration.ingress_id.to_string(),
            self.registration.tui_id.unwrap().to_string(),
            self.home.path().display().to_string(),
        ];
        let request = request(self.registration);
        let shared = Arc::new(Mutex::new(self.server));
        let mut response = None;
        let logs = crate::logging::capture_logs(|| {
            response = Some(ControlServer::apply_shared_until(
                &shared,
                request,
                Instant::now(),
                Instant::now() + time,
            ));
        });
        let response = response.unwrap();
        for private in private {
            assert!(!logs.join("\n").contains(&private), "{logs:?}");
            assert!(!format!("{response:?}").contains(&private), "{response:?}");
        }
        let mut rejections = logs
            .into_iter()
            .filter(|line| line.contains("shared-server control rejected"))
            .collect::<Vec<_>>();
        assert_eq!(rejections.len(), 1, "{rejections:?}");
        (response, rejections.remove(0))
    }
}

/// The answer a TUI gets is meant for its user. Only the log says why the
/// record could not be used.
#[test]
fn a_registration_refused_over_a_damaged_record_logs_what_is_wrong_with_it() {
    let refused = Refused::new();
    let record = Record::open(refused.home.path(), &boot_id().unwrap()).unwrap();
    std::fs::write(&record.file.path, "broken").unwrap();

    let (message, line) = refused.ask(ControlRequest::Register);

    assert_eq!(message, RecordError::Damaged(String::new()).to_string());
    assert!(line.contains("op=register"), "{line}");
    assert!(line.contains("record=Damaged(\""), "{line}");
}

#[test]
fn damaged_claim_storage_refuses_server_registration_without_mutation() {
    for (name, sql) in crate::ownership::claim_storage_tests::damage() {
        let mut refused = Refused::new();
        let (_live, ownership) = refused.own_tui();
        let _lease = ownership
            .claim(crate::ownership::test_support::identity(
                "original",
                "conversation",
                crate::ownership::model::SessionRole::Main,
            ))
            .unwrap();
        let conn = rusqlite::Connection::open(&ownership.record_file().path).unwrap();
        conn.execute_batch(sql).unwrap();
        let before = std::fs::read(&ownership.record_file().path).unwrap();
        let response = refused.server.apply(
            ControlRequest::Register(refused.registration.clone()),
            Instant::now(),
        );
        assert!(
            matches!(response, ControlResponse::Rejected { ref message } if *message == RecordError::Damaged(String::new()).to_string()),
            "{name}: {response:?}"
        );
        assert_eq!(
            std::fs::read(&ownership.record_file().path).unwrap(),
            before
        );
    }
}

/// The causes of this refusal name the workspace directory.
#[test]
fn a_registration_refused_over_its_manifest_logs_no_path() {
    for (op, request) in [
        ("op=register", ControlRequest::Register as fn(_) -> _),
        ("op=background-start", ControlRequest::BackgroundStart),
    ] {
        let refused = Refused::new();
        std::fs::remove_file(WorkspaceManifest::path(&refused.root)).unwrap();

        let (message, line) = refused.ask(request);

        assert_eq!(message, "reopening the registered workspace manifest");
        assert!(line.contains(op), "{line}");
        assert!(line.ends_with(&message), "{line}");
    }
}

#[test]
fn a_registration_refused_by_the_lease_table_logs_a_fixed_reason() {
    for (op, request) in [
        ("op=register", ControlRequest::Register as fn(_) -> _),
        ("op=background-start", ControlRequest::BackgroundStart),
    ] {
        let refused = Refused::occupied();
        let _tui = refused.own_tui();

        let (_, line) = refused.ask(request);

        let expected = format!("{op} reason=workspace-already-leased");
        assert!(line.ends_with(&expected), "{line}");
    }
}

fn heartbeat(
    LeaseRegistration {
        generation,
        lease_id,
        ..
    }: LeaseRegistration,
) -> ControlRequest {
    ControlRequest::Heartbeat {
        generation,
        lease_id,
    }
}

fn stop_ingress(
    LeaseRegistration {
        generation,
        lease_id,
        ..
    }: LeaseRegistration,
) -> ControlRequest {
    ControlRequest::StopIngress {
        generation,
        lease_id,
    }
}

fn refresh_enabled(
    LeaseRegistration {
        generation,
        workspace_id,
        ..
    }: LeaseRegistration,
) -> ControlRequest {
    ControlRequest::RefreshEnabled {
        generation,
        workspace_id,
    }
}

type Ask = fn(LeaseRegistration) -> ControlRequest;

#[test]
fn a_request_for_a_lease_that_is_gone_logs_and_answers_without_its_id() {
    for (op, request) in [
        ("op=heartbeat", heartbeat as Ask),
        ("op=stop-ingress", stop_ingress),
    ] {
        let (message, line) = Refused::new().ask(request);

        assert_eq!(message, "this lease is not live");
        let expected = format!("rejected {op} reason=lease-not-live");
        assert!(line.ends_with(&expected), "{line}");
    }
}

#[test]
fn a_request_for_another_server_logs_what_was_asked() {
    for (op, request) in [
        ("op=register", ControlRequest::Register as Ask),
        ("op=heartbeat", heartbeat),
    ] {
        let mut refused = Refused::new();
        refused.registration.generation = ServerGeneration::new();

        let (response, line) = refused.ask_within(Duration::from_secs(5), request);

        assert_eq!(response, ControlResponse::StaleGeneration);
        let expected = format!("rejected {op} reason=stale-generation");
        assert!(line.ends_with(&expected), "{line}");
    }
}

#[test]
fn a_request_that_ran_out_of_time_logs_what_was_asked() {
    for (op, request) in [
        ("op=register", ControlRequest::Register as Ask),
        ("op=background-start", ControlRequest::BackgroundStart),
        ("op=refresh-enabled", refresh_enabled),
        ("op=stop-ingress", stop_ingress),
    ] {
        let (_, line) = Refused::new().ask_within(Duration::ZERO, request);

        let expected = format!("rejected {op} reason=deadline");
        assert!(line.ends_with(&expected), "{line}");
    }
}

/// The cause of this refusal names the registry file.
#[test]
fn a_refresh_refused_over_its_registry_logs_no_path() {
    let refused = Refused::new();
    std::fs::write(refused.home.path().join("env.json"), "broken").unwrap();

    let (message, line) = refused.ask(refresh_enabled);

    assert!(line.contains("rejected op=refresh-enabled reason=error"));
    assert!(line.ends_with(&message), "{line}");
}

#[test]
fn a_refresh_refused_by_the_lease_table_logs_a_fixed_reason() {
    let mut refused = Refused::occupied();
    refused
        .server
        .leases
        .exhaust_authority_for_test(workspace_id());
    let mut registry = registry_with_receiver(false);
    for record in registry.workspaces.values_mut() {
        record.root.clone_from(&refused.root);
    }
    RegistryStore::from_path(refused.home.path().join("env.json"))
        .replace(&registry)
        .unwrap();

    let (_, line) = refused.ask(refresh_enabled);

    assert!(line.contains("rejected op=refresh-enabled reason="));
    assert!(!line.contains("reason=error"), "{line}");
}

/// A server that has no shared state yet answers through this path.
#[test]
fn a_direct_request_logs_what_was_asked() {
    for (stale, reason) in [(true, "stale-generation"), (false, "lease-not-live")] {
        let mut refused = Refused::new();
        if stale {
            refused.registration.generation = ServerGeneration::new();
        }
        let request = heartbeat(refused.registration.clone());

        let logs = crate::logging::capture_logs(|| {
            let _ = refused.server.apply(request, Instant::now());
        });

        let expected = format!("rejected op=heartbeat reason={reason}");
        assert!(
            logs.iter().any(|line| line.ends_with(&expected)),
            "{logs:?}"
        );
    }
}
