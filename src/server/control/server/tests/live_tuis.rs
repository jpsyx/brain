use std::time::{Duration, Instant};

use super::fixtures::{ingress, lease, workspace_id};
use crate::ownership::model::TuiId;
use crate::server::control::{ControlRequest, ControlResponse, ControlServer, codec};
use crate::server::lifecycle::{IngressId, LeaseId, LiveTui, ServerGeneration};
use crate::workspace::{RegistryStore, WorkspaceId, WorkspaceManifest};

#[test]
fn live_tuis_names_each_tui_without_its_lease_or_ingress() {
    let home = tempfile::tempdir().unwrap();
    let now = Instant::now();
    let generation = ServerGeneration::new();
    let store = RegistryStore::from_path(home.path().join("env.json"));
    let mut server = ControlServer::new(generation, store, home.path().to_path_buf());
    let tui_id = TuiId::new();
    let mut registered = lease(now + Duration::from_secs(30));
    registered.tui_id = Some(tui_id);
    let lease_id = registered.lease_id;
    server.leases.register(registered, now).unwrap();
    // `brain habits` holds a lease for a browser page, and no TUI.
    let mut browser_only = lease(now + Duration::from_secs(30));
    browser_only.lease_id = LeaseId::new();
    browser_only.workspace_id = WorkspaceId::new();
    browser_only.ingress_id =
        IngressId::from(WorkspaceManifest::new(browser_only.workspace_id).receiver_ingress_id());
    browser_only.tui_pid = 0;
    assert_eq!(browser_only.tui_id, None);
    server.leases.register(browser_only, now).unwrap();

    let mut list = || server.apply(ControlRequest::LiveTuis { generation }, now);
    let response = list();
    assert_eq!(
        response,
        ControlResponse::LiveTuis {
            generation,
            tuis: vec![LiveTui {
                tui_id,
                workspace_id: workspace_id(),
                workspace_name: "personal".to_owned(),
                tui_pid: std::process::id(),
                receiver_enabled: true,
                accepting: true,
            }],
            omitted: false,
        }
    );
    let text = String::from_utf8(codec::encode(&response).unwrap()).unwrap();
    for private in [lease_id.to_string(), ingress().to_string()] {
        assert!(!text.contains(&private));
    }
}

#[test]
fn a_list_that_does_not_fit_in_one_frame_is_left_out() {
    let generation = ServerGeneration::new();
    let tuis = (0..100)
        .map(|_| LiveTui {
            tui_id: TuiId::new(),
            workspace_id: workspace_id(),
            workspace_name: "w".repeat(64),
            tui_pid: 42,
            receiver_enabled: true,
            accepting: true,
        })
        .collect();
    assert_eq!(
        super::super::live_tuis::response(generation, tuis),
        ControlResponse::LiveTuis {
            generation,
            tuis: Vec::new(),
            omitted: true,
        }
    );
}
