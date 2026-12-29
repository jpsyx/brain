use super::live_tui::{OwnedTui, own_tui};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use brain::workspace::{WorkspaceContext, WorkspaceId, WorkspaceName};

use super::provider_request::{
    PERSONAL_EMAIL, PERSONAL_PHONE, PUBLIC_URL, post, post_without_response, signed_email_event,
    signed_received_email_event, signed_sms,
};
use super::{FAMILY_ID, PERSONAL_ID, ProcessFixtureProcess, poll_until};

#[path = "fixture_support.rs"]
mod fixture_support;
use fixture_support::*;

#[path = "email_policy_fixture.rs"]
mod email_policy_fixture;

pub struct SharedReceiverFixture {
    home: tempfile::TempDir,
    pub workspace: WorkspaceContext,
    pub ingress: brain::server::IngressId,
    owned: OwnedTui,
    _guard: brain::tui::singleton::Guard,
    client: brain::server::control::ServerClient,
    generation: brain::server::lifecycle::ServerGeneration,
    heartbeat: Option<brain::server::control::HeartbeatWorker>,
    target_registered: bool,
    anchor: Option<AnchorLease>,
    process: ProcessFixtureProcess,
    pub port: u16,
}

struct AnchorLease {
    heartbeat: brain::server::control::HeartbeatWorker,
    _owned: OwnedTui,
    _guard: brain::tui::singleton::Guard,
}

impl SharedReceiverFixture {
    pub fn start() -> Self {
        Self::start_inner(false)
    }

    pub fn start_with_anchor() -> Self {
        Self::start_inner(true)
    }

    fn start_inner(with_anchor: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("personal");
        let workspace_id = WorkspaceId::parse(PERSONAL_ID).unwrap();
        let manifest = brain::workspace::WorkspaceManifest::new(workspace_id);
        let ingress = manifest.receiver_ingress_id().into();
        manifest.write_new(&root).unwrap();
        let workspace = WorkspaceContext::new(
            home.path(),
            workspace_id,
            WorkspaceName::parse("personal").unwrap(),
            &root,
            "personal-member",
            home.path(),
        )
        .unwrap();
        save_personal_user(&workspace);
        let name = WorkspaceName::parse("personal").unwrap();
        let mut workspaces = BTreeMap::from([(
            name.clone(),
            brain::workspace::WorkspaceRecord {
                workspace_id,
                root,
                aliases: BTreeSet::new(),
                local_user_id: "personal-member".to_owned(),
                receiver_enabled: true,
                env: serde_json::Map::from_iter([
                    (
                        "twilio_auth_token".to_owned(),
                        serde_json::json!("personal-token"),
                    ),
                    (
                        "twilio_from_number".to_owned(),
                        serde_json::json!(PERSONAL_PHONE),
                    ),
                    (
                        "resend_from_email".to_owned(),
                        serde_json::json!(PERSONAL_EMAIL),
                    ),
                    (
                        "resend_webhook_signing_secret".to_owned(),
                        serde_json::json!(format!(
                            "whsec_{}",
                            STANDARD.encode(b"personal-resend-secret")
                        )),
                    ),
                    (
                        "resend_sending_api_key".to_owned(),
                        serde_json::json!("personal-resend-key"),
                    ),
                ]),
            },
        )]);
        let anchor_workspace = with_anchor.then(|| make_anchor_workspace(&home, &mut workspaces));
        let registry = brain::workspace::MachineRegistry {
            schema_version: brain::workspace::REGISTRY_SCHEMA_VERSION,
            default_workspace: name,
            workspaces,
            // The public origin is machine-global: one URL per channel serves
            // every workspace registered here.
            env: serde_json::Map::from_iter([(
                "brain_receiver_public_url".to_owned(),
                serde_json::json!(PUBLIC_URL),
            )]),
        };
        let store =
            brain::workspace::RegistryStore::from_path(home.path().join(".config/brain/env.json"));
        store.replace(&registry).unwrap();
        let process_permit = ProcessFixtureProcess::prepare(&home);
        let guard = brain::tui::singleton::Guard::acquire(&workspace).unwrap();
        let paths = brain::server::lifecycle::ServerPaths::from_home(home.path());
        let generation = brain::server::lifecycle::ServerGeneration::new();
        let election = brain::server::lifecycle::ElectionGuard::try_acquire(&paths, generation)
            .unwrap()
            .unwrap();
        let process = ProcessFixtureProcess::spawn(&home, generation, process_permit);
        let handoff = election.handoff();
        let client = brain::server::control::ServerClient::with_launch_context(
            paths,
            std::path::PathBuf::from(env!("CARGO_BIN_EXE_brain")),
            home.path().to_path_buf(),
        );
        let record = poll_value(Instant::now() + Duration::from_secs(3), || {
            client.connect_existing().ok()
        });
        handoff.cleanup().unwrap();
        let owned = own_tui(home.path(), workspace.id(), workspace.name().as_str());
        let heartbeat = register_workspace(&client, generation, &workspace, ingress, owned.id);
        let anchor = anchor_workspace.map(|workspace| {
            let guard = brain::tui::singleton::Guard::acquire(&workspace).unwrap();
            let owned = own_tui(home.path(), workspace.id(), workspace.name().as_str());
            let heartbeat = register_workspace(
                &client,
                generation,
                &workspace,
                brain::server::workspace_ingress(&workspace).unwrap(),
                owned.id,
            );
            AnchorLease {
                heartbeat,
                _owned: owned,
                _guard: guard,
            }
        });
        Self {
            home,
            workspace,
            ingress,
            owned,
            _guard: guard,
            client,
            generation,
            heartbeat: Some(heartbeat),
            target_registered: true,
            anchor,
            process,
            port: record.port,
        }
    }

    pub fn disable_target(&self) {
        self.persist_target_disabled();
        self.client
            .refresh_enabled_generation(self.generation, self.workspace.id())
            .unwrap();
    }

    pub fn persist_target_disabled(&self) {
        brain::workspace::RegistryStore::from_path(self.home.path().join(".config/brain/env.json"))
            .transition_receiver(
                self.workspace.name(),
                self.workspace.id(),
                brain::workspace::ReceiverAction::Stop,
            )
            .expect("persist disabled receiver intent");
    }

    pub fn persist_target_enabled(&self) {
        brain::workspace::RegistryStore::from_path(self.home.path().join(".config/brain/env.json"))
            .transition_receiver(
                self.workspace.name(),
                self.workspace.id(),
                brain::workspace::ReceiverAction::Start,
            )
            .expect("persist enabled receiver intent");
    }

    pub fn unregister_target(&mut self) {
        self.heartbeat
            .as_mut()
            .expect("target heartbeat")
            .shutdown()
            .unwrap();
        self.heartbeat = None;
        self.target_registered = false;
    }

    pub fn register_target(&mut self) {
        assert!(!self.target_registered, "target is already registered");
        self.heartbeat = Some(register_workspace(
            &self.client,
            self.generation,
            &self.workspace,
            self.ingress,
            self.owned.id,
        ));
        self.target_registered = true;
    }

    pub fn post_sms(&self, provider_id: &str, prompt: &str) -> String {
        post(
            self.port,
            &signed_sms(
                PERSONAL_PHONE,
                "personal-token",
                provider_id,
                prompt,
                "+12125550100",
            ),
        )
    }

    pub fn post_sms_from(&self, provider_id: &str, prompt: &str, sender: &str) -> String {
        post(
            self.port,
            &signed_sms(
                PERSONAL_PHONE,
                "personal-token",
                provider_id,
                prompt,
                sender,
            ),
        )
    }

    pub fn post_sms_async(
        &self,
        provider_id: &str,
        prompt: &str,
    ) -> std::sync::mpsc::Receiver<String> {
        let request = signed_sms(
            PERSONAL_PHONE,
            "personal-token",
            provider_id,
            prompt,
            "+12125550100",
        );
        let port = self.port;
        let (response_tx, response_rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            response_tx.send(post(port, &request)).unwrap();
        });
        response_rx
    }

    pub fn post_sms_without_response(&self, provider_id: &str, prompt: &str) {
        post_without_response(
            self.port,
            &signed_sms(
                PERSONAL_PHONE,
                "personal-token",
                provider_id,
                prompt,
                "+12125550100",
            ),
        );
    }

    pub fn crash_and_recover_server(&mut self) {
        assert!(self.anchor.is_none(), "crash fixture must have one lease");
        self.process
            .kill_and_wait()
            .expect("terminate and reap shared receiver process");
        let heartbeat = self.heartbeat.as_ref().expect("target heartbeat");
        let generation = poll_value(Instant::now() + Duration::from_secs(8), || {
            heartbeat.poll().find_map(|event| match event {
                brain::server::control::HeartbeatEvent::Recovered(generation) => Some(generation),
                brain::server::control::HeartbeatEvent::RecoveryFailed(_) => None,
            })
        });
        let record = poll_value(Instant::now() + Duration::from_secs(3), || {
            self.client
                .connect_existing()
                .ok()
                .filter(|record| record.generation == generation)
        });
        self.generation = generation;
        self.port = record.port;
    }

    pub fn post_email_without_credentials(&self) -> String {
        let request = signed_email_event(PERSONAL_EMAIL, b"wrong-secret", "unsigned", "invalid");
        post(self.port, &request)
    }

    pub fn post_unavailable_email_event(&self) -> String {
        post(
            self.port,
            &signed_email_event(
                PERSONAL_EMAIL,
                b"personal-resend-secret",
                "unavailable-webhook",
                "email.received",
            ),
        )
    }

    pub fn post_received_email_event(&self) -> String {
        post(
            self.port,
            &signed_received_email_event(
                PERSONAL_EMAIL,
                b"personal-resend-secret",
                "unavailable-replay-webhook",
                "email-for-unavailable-replay",
            ),
        )
    }

    pub fn server_log(&self) -> String {
        std::fs::read_to_string(self.client.paths().log()).unwrap_or_default()
    }

    pub fn post_permanent_email_event(&self) -> String {
        post(
            self.port,
            &signed_email_event(
                PERSONAL_EMAIL,
                b"personal-resend-secret",
                "permanent-webhook",
                "email.received",
            ),
        )
    }

    pub fn post_ignored_email_event(&self) -> String {
        post(
            self.port,
            &signed_email_event(
                PERSONAL_EMAIL,
                b"personal-resend-secret",
                "ignored-webhook",
                "email.delivered",
            ),
        )
    }

    pub fn post_oversized_sms(&self) -> String {
        const OVERSIZED: usize = 1024 * 1024 + 1;
        let request = format!(
            "POST /sms HTTP/1.1\r\nHost: localhost\r\nContent-Length: {OVERSIZED}\r\nConnection: close\r\n\r\n"
        );
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream.write_all(&vec![b'x'; OVERSIZED]).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    pub fn shutdown(&mut self) {
        if self.target_registered {
            self.heartbeat
                .as_mut()
                .expect("target heartbeat")
                .shutdown()
                .unwrap();
            self.heartbeat = None;
            self.target_registered = false;
        }
        if let Some(anchor) = self.anchor.take() {
            let mut heartbeat = anchor.heartbeat;
            heartbeat.shutdown().unwrap();
        }
        poll_until(Instant::now() + Duration::from_secs(3), || {
            self.client.connect_existing().is_err()
        });
    }
}

impl Drop for SharedReceiverFixture {
    fn drop(&mut self) {
        if self.target_registered {
            if let Some(heartbeat) = self.heartbeat.as_mut() {
                let _ = heartbeat.shutdown();
            }
        }
        if let Some(anchor) = self.anchor.take() {
            let mut heartbeat = anchor.heartbeat;
            let _ = heartbeat.shutdown();
        }
        self.process.terminate();
        let _ = self.home.path();
    }
}
