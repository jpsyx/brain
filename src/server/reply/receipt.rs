pub(in crate::server) fn queued_sms_response(syncing: bool) -> crate::server::http::Response {
    let text = if syncing {
        "Received. I am currently re-syncing all documents first before I can process requests, I will let you know once I can work on your message."
    } else {
        "Received. The message has been queued."
    };
    crate::server::http::Response::xml(
        200,
        format!("<Response><Message>{text}</Message></Response>"),
    )
}

pub(in crate::server) fn sms_receipt(
    workspace: std::sync::Arc<crate::workspace::WorkspaceContext>,
    registry_store: crate::workspace::RegistryStore,
    job: &crate::server::receiver::InboundJob,
) -> crate::server::http::Response {
    let command = crate::workspace::CommandContext {
        workspace,
        actor: job.actor.clone(),
        registry_store,
    };
    queued_sms_response(receipt_mentions_sync(&command, job.job_id))
}

/// Whether the receipt for job `job_id` says the message waits for a sync.
/// Never for a v2 workspace: its receiver work starts within three seconds
/// on local state (design 4.10). A legacy workspace says so while a sync
/// runs, or when its last pull is over two hours old.
fn receipt_mentions_sync(command: &crate::workspace::CommandContext, job_id: uuid::Uuid) -> bool {
    let config = crate::sync::config::SyncConfig::load(command);
    if crate::sync::v2::Protocol::of(&config) == crate::sync::v2::Protocol::V2 {
        return false;
    }
    let configured = config.is_configured();
    let paths = command.workspace.paths();
    let running = configured && crate::sync::current::is_running(paths);
    let waiting_for_agent = configured
        && !running
        && match crate::state::Db::receiver_waiting_for_agent_read_only(
            &paths.state_db(),
            command.workspace.id(),
            job_id,
        ) {
            Ok(waiting) => waiting,
            Err(error) => {
                crate::logging::log(format!(
                    "receiver receipt agent-wait check failed detail={}",
                    crate::logging::format_error_chain(error.as_ref())
                ));
                true
            }
        };
    let last_pull = if configured && !running && !waiting_for_agent {
        crate::sync::journal::Journal::downstream_completion_read_only(&paths.sync_journal())
            .unwrap_or_else(|error| {
                crate::logging::log(format!(
                    "receiver receipt freshness unavailable detail={}",
                    crate::logging::format_error_chain(error.as_ref())
                ));
                None
            })
    } else {
        None
    };
    waiting_for_sync(
        configured,
        running,
        waiting_for_agent,
        last_pull.as_deref(),
        chrono::Utc::now(),
    )
}

fn waiting_for_sync(
    configured: bool,
    running: bool,
    waiting_for_agent: bool,
    last_pull: Option<&str>,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    configured
        && (running
            || (!waiting_for_agent && crate::sync::freshness::message_pull_due(last_pull, now)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn receipt_explains_running_or_required_sync_but_not_disabled_or_fresh_sync() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-07-30T12:00:00Z")
            .unwrap()
            .to_utc();
        assert!(!super::waiting_for_sync(true, false, true, None, now));
        assert!(super::waiting_for_sync(true, true, true, None, now));
        for (configured, running, last_pull, expected) in [
            (false, false, None, false),
            (false, true, None, false),
            (true, true, Some("2026-07-30T12:00:00Z"), true),
            (true, false, None, true),
            (true, false, Some("2026-07-30T09:59:59Z"), true),
            (true, false, Some("2026-07-30T10:00:00Z"), false),
        ] {
            assert_eq!(
                super::waiting_for_sync(configured, running, false, last_pull, now),
                expected
            );
        }
    }

    /// A workspace whose `sync` block is `block`, with a legacy
    /// `current.json` that names this live process as a running sync.
    fn command_with_a_running_legacy_sync(
        home: &std::path::Path,
        block: serde_json::Value,
    ) -> crate::workspace::CommandContext {
        let root = home.join("family");
        std::fs::create_dir_all(&root).expect("the root");
        let id = crate::workspace::WorkspaceId::new();
        let name = crate::workspace::WorkspaceName::parse("family").expect("a name");
        let workspace =
            crate::workspace::WorkspaceContext::new(home, id, name.clone(), &root, "pablo", home)
                .expect("a context");
        let store = crate::workspace::RegistryStore::from_path(home.join("config/brain/env.json"));
        store
            .replace(&crate::workspace::MachineRegistry {
                schema_version: crate::workspace::REGISTRY_SCHEMA_VERSION,
                default_workspace: name.clone(),
                workspaces: std::collections::BTreeMap::from([(
                    name,
                    crate::workspace::WorkspaceRecord {
                        workspace_id: id,
                        root,
                        aliases: std::collections::BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: true,
                        env: serde_json::Map::from_iter([("sync".to_owned(), block)]),
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("the registry");
        let current = workspace.paths().sync_current_state();
        std::fs::create_dir_all(current.parent().expect("a sync directory"))
            .expect("the sync directory");
        std::fs::write(
            &current,
            serde_json::to_string(&crate::sync::current::CurrentState {
                pid: std::process::id(),
                direction: "pull".to_owned(),
                started_at: "2026-11-24T12:00:00Z".to_owned(),
            })
            .expect("a state record"),
        )
        .expect("current.json");
        crate::workspace::CommandContext::for_test(std::sync::Arc::new(workspace), store, "pablo")
    }

    #[test]
    fn the_receipt_never_mentions_sync_for_v2() {
        let home = tempfile::tempdir().expect("a home");
        let legacy = command_with_a_running_legacy_sync(
            home.path(),
            serde_json::json!({"enabled": true, "b2_bucket": "bucket"}),
        );
        assert!(
            super::receipt_mentions_sync(&legacy, uuid::Uuid::new_v4()),
            "the fixture's legacy sync reads as running"
        );

        let home = tempfile::tempdir().expect("a home");
        let v2 = command_with_a_running_legacy_sync(
            home.path(),
            serde_json::json!({"enabled": true, "b2_bucket": "bucket", "protocol": 2}),
        );

        assert!(!super::receipt_mentions_sync(&v2, uuid::Uuid::new_v4()));
    }
}
