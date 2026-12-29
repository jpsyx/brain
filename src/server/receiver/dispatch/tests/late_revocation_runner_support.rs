use super::*;
use crate::server::receiver::InboundJob;

pub(super) fn provider_id(revocation: LateRevocation) -> &'static str {
    match revocation {
        LateRevocation::Disable => "SM-late-disable",
        LateRevocation::Unregister => "SM-late-unregister",
        LateRevocation::StopIngress => "SM-late-stop-ingress",
        LateRevocation::DisableEnableAba => "SM-late-aba",
        LateRevocation::Expire => "SM-late-expire",
        LateRevocation::RouteLookupThenExpire => "SM-route-prune-expire",
        LateRevocation::ExpireBeforeCommitWithoutWatchdog => "SM-expire-before-commit",
        LateRevocation::ExpireDuringCommitIntentReload => "SM-expire-during-intent-reload",
        LateRevocation::ExpireWhileCommitWaitsForControl => "SM-expire-waiting-for-control",
        LateRevocation::CommitLinearizesUnderControl => "SM-commit-under-control",
    }
}

pub(super) fn finish_pipeline(
    revocation: LateRevocation,
    result: anyhow::Result<InboundJob>,
    workspace: &crate::workspace::WorkspaceContext,
) {
    if matches!(revocation, LateRevocation::CommitLinearizesUnderControl) {
        let job = result.expect("live authority should commit under the control mutex");
        assert!(
            job.response_sender == "+13105550100",
            "authenticated dispatch did not freeze its verified receiving number"
        );
        let db = crate::state::Db::open(workspace).expect("durable receiver state");
        let persisted = db
            .receiver_job(crate::state::ReceiverJobId::from(job.job_id))
            .expect("load committed receiver job")
            .expect("committed receiver job");
        assert_eq!(persisted.inbound(), &job);
    } else {
        result.expect_err("revoked authority must reject before durable admission");
        assert_eq!(
            durable_job_count(workspace),
            0,
            "revoked work reached durable receiver state"
        );
    }
}

fn durable_job_count(workspace: &crate::workspace::WorkspaceContext) -> i64 {
    let path = workspace.paths().state_db();
    if !path.exists() {
        return 0;
    }
    let connection = rusqlite::Connection::open(path).expect("open receiver state observer");
    match connection.query_row("SELECT COUNT(*) FROM receiver_jobs", [], |row| row.get(0)) {
        Ok(count) => count,
        Err(error) if error.to_string().contains("no such table: receiver_jobs") => 0,
        Err(error) => panic!("count durable receiver jobs: {error}"),
    }
}

pub(super) fn tcp_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("test listener");
    let client = TcpStream::connect(listener.local_addr().expect("test address"))
        .expect("connect request client");
    let (server, _) = listener.accept().expect("accept request client");
    (client, server)
}

pub(super) fn own_tui(
    home: &std::path::Path,
    workspace_id: WorkspaceId,
    name: &str,
) -> (
    crate::startup_migration::live::LiveGuard,
    crate::ownership::handle::Ownership,
) {
    let live =
        crate::startup_migration::live::LiveGuard::register_tui(home, workspace_id, name).unwrap();
    let computer = crate::ownership::handle::Home::new(
        home.to_path_buf(),
        crate::startup_migration::live::lock_held,
    )
    .unwrap();
    let ownership = crate::ownership::handle::Ownership::register(
        computer,
        crate::ownership::model::TuiRow {
            tui_id: crate::ownership::model::TuiId::new(),
            workspace_id: workspace_id.to_string(),
            workspace_name: name.to_owned(),
            brain_version: env!("CARGO_PKG_VERSION").to_owned(),
            process: crate::ownership::model::AgentProcess {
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
