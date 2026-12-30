use std::path::{Path, PathBuf};

use super::*;

#[test]
fn workspace_grant_error_rejects_main_open_while_the_record_writer_is_busy() {
    grant_failure_during_busy_stop(false, false);
}

#[test]
fn workspace_grant_error_rejects_main_open_while_the_record_mutex_is_busy() {
    grant_failure_during_busy_stop(true, false);
}

#[test]
fn later_workspace_grant_error_cancels_main_open_while_the_record_writer_is_busy() {
    grant_failure_during_busy_stop(false, true);
}

#[test]
fn later_workspace_grant_error_cancels_main_open_while_the_record_mutex_is_busy() {
    grant_failure_during_busy_stop(true, true);
}

fn grant_failure_during_busy_stop(maintenance: bool, later: bool) {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let old = TransportRecording::default();
        app.brain.replace_brain_transport(old.transport());
        assert!(app.open_or_focus_brain(None));
        let handle = app
            .brain
            .admissions()
            .handle_for_tab(BrainTab::Main)
            .unwrap();
        let specs = old.launch_specs();
        let nonce = environment_value(&specs[0], "BRAIN_LAUNCH_NONCE");
        let lifecycle = Path::new(environment_value(&specs[0], "BRAIN_LIFECYCLE_DIR"));
        let bundle = lifecycle.parent().unwrap();
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        app.brain.use_real_async_workers_for_test();
        old.set_alive(false);

        if later {
            assert!(while_busy(&mine, maintenance, || {
                app.open_or_focus_brain(Some(PROMPT))
            }));
            assert!(app.status.error().is_none());
        }
        let unavailable = UnavailableStateDb::new(&temporary, app.context.state_db_path());
        let mut errors = Vec::new();
        let accepted = while_busy(&mine, maintenance, || {
            let accepted = if later {
                errors = app.drain_retained_failed_controllers();
                false
            } else {
                app.open_or_focus_brain(Some(PROMPT))
            };
            assert!(app.brain.is_main_closing());
            assert_eq!(
                app.brain.admissions().handle_for_tab(BrainTab::Main),
                Some(handle)
            );
            assert!(app.brain.has_retained_cleanups());
            assert!(replacement.launch_specs().is_empty());
            assert_eq!(old.shutdowns(), 0);
            assert_eq!(lifecycle.join("grant.json").exists(), !later);
            next_search_key(&mut app);
            accepted
        });
        let visible_error = app.status.error().unwrap_or_default().to_owned();
        drop(unavailable);

        let retained = app.brain.take_retained_failed_controllers();
        assert_eq!(retained.len(), 1);
        for item in retained {
            assert_eq!(item.controller.lease_nonce(), Some(nonce));
            assert!(item.controller.has_pending_cleanup());
            app.brain.retain_failed_controller(item);
        }
        assert_eq!(owned_launches(&temporary)[0].launch_nonce, nonce);
        assert!(bundle.exists());
        settle(&mut app);
        mine.maintain(|_| None).unwrap();
        for _ in 0..3 {
            app.poll_pending_launches();
        }

        if later {
            assert!(
                matches!(errors.as_slice(), [crate::agent::AgentError::Frontend(message)]
                    if message.contains("for grant boundary")),
                "{kind:?}: the later grant failure was hidden by ownership contention: {errors:?}"
            );
        } else {
            assert!(
                !accepted,
                "{kind:?}: a failed grant revocation accepted a reopen"
            );
            assert!(
                visible_error.contains("for grant boundary"),
                "{visible_error}"
            );
        }
        assert!(replacement.launch_specs().is_empty(), "{kind:?}");
        assert!(replacement.inputs().is_empty());
        assert!(old.inputs().is_empty());
        assert_eq!(old.shutdowns(), 1);
        assert!(!bundle.exists());
        assert!(owned_launches(&temporary).is_empty());
        assert!(!app.brain.has_retained_cleanups());
        assert!(
            app.brain
                .admissions()
                .handle_for_tab(BrainTab::Main)
                .is_none()
        );
        assert!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &interactive_scope(&app))
                .is_none()
        );
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}

struct UnavailableStateDb {
    path: PathBuf,
    saved: PathBuf,
    original: [(PathBuf, Option<Vec<u8>>); 4],
}

impl UnavailableStateDb {
    fn new(temporary: &tempfile::TempDir, path: &Path) -> Self {
        assert!(path.starts_with(temporary.path().canonicalize().unwrap()));
        assert_eq!(path.file_name().unwrap(), "state.db");
        let original = ["", "-wal", "-shm", "-journal"].map(|suffix| {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            let file = PathBuf::from(name);
            let bytes = fixture_bytes(&file);
            (file, bytes)
        });
        let saved = path.with_extension("grant-error-backup");
        assert!(!saved.exists());
        std::fs::rename(path, &saved).unwrap();
        let unavailable = Self {
            path: path.to_path_buf(),
            saved,
            original,
        };
        std::fs::create_dir(path).unwrap();
        unavailable
    }
}

impl Drop for UnavailableStateDb {
    fn drop(&mut self) {
        if self.path.exists() {
            std::fs::remove_dir(&self.path).unwrap();
        }
        std::fs::rename(&self.saved, &self.path).unwrap();
        for (path, bytes) in &self.original {
            assert_eq!(fixture_bytes(path), *bytes, "{}", path.display());
        }
    }
}

fn fixture_bytes(path: &Path) -> Option<Vec<u8>> {
    match std::fs::read(path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read fixture {}: {error}", path.display()),
    }
}
