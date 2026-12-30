use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::fixtures::{registry_with_receiver, workspace_id};
use crate::ownership::model::TuiId;
use crate::ownership::process::boot_id;
use crate::ownership::schema::{Record, RecordError};
use crate::server::control::{ControlRequest, ControlResponse, ControlServer, LeaseRegistration};
use crate::server::lifecycle::{LeaseId, ServerGeneration};
use crate::workspace::{RegistryStore, WorkspaceManifest, WorkspacePaths};

/// The answer a TUI gets is meant for its user. Only the log says why the
/// record could not be used.
#[test]
fn a_registration_refused_over_a_damaged_record_logs_what_is_wrong_with_it() {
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
    let record = Record::open(home.path(), &boot_id().unwrap()).unwrap();
    std::fs::write(&record.file.path, "broken").unwrap();
    drop(record);

    let generation = ServerGeneration::new();
    let registration = LeaseRegistration {
        tui_id: Some(TuiId::new()),
        generation,
        lease_id: LeaseId::new(),
        workspace_id: workspace_id(),
        canonical_name: "personal".to_owned(),
        ingress_id: manifest.receiver_ingress_id().into(),
        tui_pid: std::process::id(),
        resolved_root: root,
    };
    let private = [
        registration.lease_id.to_string(),
        registration.ingress_id.to_string(),
        registration.tui_id.unwrap().to_string(),
        home.path().display().to_string(),
    ];
    let shared = Arc::new(Mutex::new(ControlServer::new(
        generation,
        store,
        home.path().to_path_buf(),
    )));

    let mut response = None;
    let logs = crate::logging::capture_logs(|| {
        response = Some(ControlServer::apply_shared_until(
            &shared,
            ControlRequest::Register(registration),
            Instant::now(),
            Instant::now() + Duration::from_secs(5),
        ));
    });

    assert_eq!(
        response,
        Some(ControlResponse::Rejected {
            message: RecordError::Damaged(String::new()).to_string(),
        })
    );
    let rejections = logs
        .iter()
        .filter(|line| line.contains("shared-server control rejected op=register"))
        .collect::<Vec<_>>();
    assert_eq!(rejections.len(), 1, "{logs:?}");
    assert!(rejections[0].contains("record=Damaged(\""), "{logs:?}");
    for private in private {
        assert!(!rejections[0].contains(&private), "{logs:?}");
    }
}
