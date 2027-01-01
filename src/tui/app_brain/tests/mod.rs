use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use clap::Parser;
use crossterm::event::KeyCode;

use crate::agent::{
    AgentController, AgentError, AgentFrontend, AgentSession, AgentTransport, CompletionStrategy,
    HookMetadata, InputSequence, LaunchRequest, LaunchSpec, SessionStore,
};
use crate::config::Config;
use crate::pty_pane::PtyPane;
use crate::server::receiver::{Channel, InboundJob};
use crate::session;
use crate::session::AgentKind;
use crate::state::PanelSide;
use crate::state::{Db, SessionScope};
use crate::tasks::cli::Cli;
use crate::tasks::selector::Selector;
use crate::tasks::task::AssignmentContext;
use crate::tasks::view::{View, build_view};
use crate::tui::App;
use crate::tui::handlers::handle_brain_key;
use crate::tui::model::{BrainTab, Panel};
use crate::tui::shell::ZshFunctionRunner;
use crate::workspace::{
    CommandContext, RegistryStore, WorkspaceContext, WorkspaceId, WorkspaceName,
};

fn receiver_job(
    app: &App,
    actor: crate::actor::ActorContext,
    channel: Channel,
    prompt: &str,
) -> InboundJob {
    InboundJob {
        job_id: uuid::Uuid::new_v4(),
        workspace_id: app.context.workspace().id(),
        actor,
        channel,
        prompt: prompt.to_owned(),
        authenticated_sender: "+15551234567".to_owned(),
        response_sender: match channel {
            Channel::Sms => "+13105550100",
            Channel::Email => "brain@example.test",
        }
        .to_owned(),
        attachments: Vec::new(),
        received_at_unix_ms: 1,
        provider_id: Some("provider-message-1".to_owned()),
        thread_participants: vec!["+15551234567".to_owned()],
        response_email: None,
        allowed_response_recipients: Vec::new(),
        email_reply: None,
    }
}

mod brain_directory_tree;
mod capture_note;
mod command_targets;
mod fixtures;
mod input;
mod launch;
mod launch_compatibility;
mod lifecycle;
mod manual_session;
mod overlay_draw;
mod panel_geometry;
mod panel_screen;
mod receiver;
mod receiver_active_cleanup;
mod receiver_attachment_worker_support;
mod receiver_cleanup_worker;
mod receiver_durable_admission;
mod receiver_durable_answer_cleanup;
mod receiver_durable_answer_commit;
mod receiver_durable_answer_controller_queue;
mod receiver_durable_answer_handoff;
mod receiver_durable_attachment_prompt;
mod receiver_durable_attachment_worker;
mod receiver_durable_attachments;
mod receiver_durable_binding_completion;
mod receiver_durable_cancel;
mod receiver_durable_cancel_delivery;
mod receiver_durable_cleanup;
mod receiver_durable_cleanup_portability;
mod receiver_durable_cleanup_security;
mod receiver_durable_cleanup_umask;
mod receiver_durable_control_race;
mod receiver_durable_control_sync;
mod receiver_durable_controls;
mod receiver_durable_delivery;
mod receiver_durable_delivery_no_io;
mod receiver_durable_delivery_post_ack;
mod receiver_durable_diagnostics;
mod receiver_durable_future_completion;
mod receiver_durable_launch;
mod receiver_durable_lifecycle;
mod receiver_durable_observation;
mod receiver_durable_observation_composed;
mod receiver_durable_observation_continuity;
mod receiver_durable_observation_replacement;
mod receiver_durable_process_restart;
mod receiver_durable_producer_matrix;
mod receiver_durable_producer_saturation;
mod receiver_durable_producer_support;
mod receiver_durable_reconstruction_matrix;
mod receiver_durable_resume_boundaries;
mod receiver_durable_resume_completion;
mod receiver_durable_shutdown;
mod receiver_durable_slow_boundaries;
mod receiver_durable_slow_launch_effects;
mod receiver_durable_support;
mod receiver_recovery_authority;
mod receiver_recovery_effects;
mod receiver_recovery_fresh_conflict;
mod receiver_recovery_frontend_matrix;
mod receiver_recovery_issued;
mod receiver_recovery_native_cleanup;
mod receiver_recovery_native_cleanup_support;
mod receiver_recovery_owner_loss;
mod receiver_recovery_owner_loss_restart;
mod receiver_recovery_registration_fence;
mod receiver_recovery_restart;
mod receiver_recovery_shutdown_fence;
mod receiver_recovery_spawn_authority;
mod receiver_recovery_spawned_close;
mod receiver_recovery_tabbed_cleanup;
mod receiver_sync;
mod receiver_sync_engine;
mod receiver_tab;
mod screen_surfaces;
mod share;
mod skill_session;
mod sync_conflicts;
mod sync_drain;
mod sync_engine;
mod sync_mode;
mod sync_protect;
mod sync_support;
mod triage_overlay;

use fixtures::*;

mod native_task_removal;

mod native_task_removal_worker;

mod task_mutation_queue;

mod receiver_start_notice;

mod receiver_early_exit;
mod receiver_issued_spawn;
mod receiver_launch_identity;
mod receiver_retention;
mod receiver_ownership_cleanup;
mod receiver_ownership_pending;
mod review_catchup_fixes;
mod selection_tests;

mod ownership_gates;
mod ownership_responsiveness;
mod ownership_spawn_responsiveness;
mod receiver_launch_waits;
