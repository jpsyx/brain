//! What a running launch reported in its private directory.

use std::io::Read as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::agent::AgentKind;
use crate::ownership::model::{BindingReceipt, NativeConversation, TuiId};

const MAX_BYTES: u64 = 8192;
const BOUND: &str = "binding-receipt.json";

/// One running launch, with enough to read its reports off the UI thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WatchedLaunch {
    pub(crate) tui_id: TuiId,
    pub(crate) nonce: String,
    pub(crate) frontend: AgentKind,
    pub(crate) lifecycle_dir: PathBuf,
}

/// The versioned proof captured inside the hook's claim transaction.
#[derive(Deserialize)]
struct Named {
    schema_version: u32,
    tui_id: String,
    launch_nonce: String,
    frontend: String,
    session_id: String,
    revision: i64,
}

impl WatchedLaunch {
    /// Read only this launch's exact, versioned binding proof.
    pub(crate) fn bound(&self) -> Option<BindingReceipt> {
        let bytes = read_private(&self.lifecycle_dir, BOUND)?;
        let named: Named = serde_json::from_slice(&bytes).ok()?;
        if named.schema_version != 1
            || named.revision <= 0
            || named.tui_id != self.tui_id.to_string()
            || named.launch_nonce != self.nonce
            || named.frontend != self.frontend.as_str()
            || named.session_id.is_empty()
        {
            return None;
        }
        Some(BindingReceipt {
            tui_id: self.tui_id,
            launch_nonce: named.launch_nonce,
            conversation: NativeConversation {
                frontend: self.frontend,
                native_id: named.session_id,
            },
            revision: named.revision,
        })
    }
}

/// A small regular file that only this user can read or replace.
pub(super) fn read_private(directory: &Path, name: &str) -> Option<Vec<u8>> {
    let owner = directory.symlink_metadata().ok()?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_CLOEXEC)
        .open(directory.join(name))
        .ok()?;
    let found = file.metadata().ok()?;
    let shared = |mode: u32| mode & 0o077 != 0;
    if !owner.is_dir()
        || shared(owner.mode())
        || owner.uid() != nix::unistd::geteuid().as_raw()
        || !found.is_file()
        || shared(found.mode())
        || found.uid() != owner.uid()
        || found.nlink() != 1
        || found.len() > MAX_BYTES
    {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= usize::try_from(MAX_BYTES).ok()?).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::model::TuiId;
    use std::os::unix::fs::PermissionsExt as _;

    fn launch(directory: &tempfile::TempDir, frontend: AgentKind) -> WatchedLaunch {
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        WatchedLaunch {
            tui_id: TuiId::new(),
            nonce: "nonce-1".to_owned(),
            frontend,
            lifecycle_dir: directory.path().to_path_buf(),
        }
    }

    fn receipt(launch: &WatchedLaunch) -> serde_json::Value {
        serde_json::json!({"schema_version":1,"tui_id":launch.tui_id.to_string(),
            "launch_nonce":launch.nonce,"frontend":launch.frontend.as_str(),
            "session_id":"thread-1","revision":7})
    }

    fn write(directory: &tempfile::TempDir, value: &serde_json::Value, mode: u32) {
        let path = directory.path().join(BOUND);
        std::fs::write(&path, serde_json::to_vec(value).unwrap()).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn versioned_receipt_preserves_the_hook_revision_for_every_frontend() {
        for frontend in AgentKind::ALL {
            let directory = tempfile::tempdir().unwrap();
            let launch = launch(&directory, frontend);
            assert_eq!(launch.bound(), None);
            write(&directory, &receipt(&launch), 0o600);
            let bound = launch.bound().unwrap();
            assert_eq!(bound.tui_id, launch.tui_id);
            assert_eq!(bound.launch_nonce, launch.nonce);
            assert_eq!(bound.conversation.frontend, frontend);
            assert_eq!(bound.conversation.native_id, "thread-1");
            assert_eq!(bound.revision, 7);
        }
    }

    #[test]
    fn a_receipt_requires_every_exact_identity_and_a_positive_versioned_revision() {
        let directory = tempfile::tempdir().unwrap();
        let launch = launch(&directory, AgentKind::Codex);
        for (field, wrong) in [
            ("tui_id", serde_json::json!(TuiId::new().to_string())),
            ("launch_nonce", serde_json::json!("another-launch")),
            ("frontend", serde_json::json!("claude")),
            ("session_id", serde_json::json!("")),
            ("revision", serde_json::json!(0)),
            ("revision", serde_json::json!(-1)),
            ("revision", serde_json::json!(true)),
            ("schema_version", serde_json::json!(2)),
        ] {
            let mut value = receipt(&launch);
            value[field] = wrong;
            write(&directory, &value, 0o600);
            assert_eq!(launch.bound(), None, "{field}");
        }
        for field in [
            "schema_version",
            "revision",
            "tui_id",
            "launch_nonce",
            "frontend",
            "session_id",
        ] {
            let mut value = receipt(&launch);
            value.as_object_mut().unwrap().remove(field);
            write(&directory, &value, 0o600);
            assert_eq!(launch.bound(), None, "missing {field}");
        }
    }

    #[test]
    fn receipt_must_be_a_small_private_regular_file() {
        let directory = tempfile::tempdir().unwrap();
        let launch = launch(&directory, AgentKind::Pi);
        write(&directory, &receipt(&launch), 0o644);
        assert_eq!(launch.bound(), None);
        let path = directory.path().join(BOUND);
        std::fs::remove_file(&path).unwrap();
        std::fs::write(directory.path().join("elsewhere"), b"{}").unwrap();
        std::os::unix::fs::symlink("elsewhere", &path).unwrap();
        assert_eq!(launch.bound(), None);
        std::fs::remove_file(&path).unwrap();
        write(&directory, &receipt(&launch), 0o600);
        std::fs::hard_link(&path, directory.path().join("hardlink")).unwrap();
        assert_eq!(launch.bound(), None);
        std::fs::remove_file(directory.path().join("hardlink")).unwrap();
        std::fs::write(&path, vec![b' '; 8193]).unwrap();
        assert_eq!(launch.bound(), None);
        std::fs::write(&path, b"{").unwrap();
        assert_eq!(launch.bound(), None);
        write(&directory, &receipt(&launch), 0o600);
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(launch.bound(), None);
    }
    #[test]
    fn manual_receipt_before_bind_settles_only_its_captured_revision() {
        use crate::ownership::{model::SessionRole, schema::Record, test_support as owned};
        for frontend in AgentKind::ALL {
            let home = tempfile::tempdir().unwrap();
            let mine = owned::ownership(home.path(), "brain", true, std::process::id());
            let mut identity = owned::identity("nonce-1", "previous", SessionRole::Main);
            identity.frontend = frontend;
            let mut lease = mine.claim(identity).unwrap();
            lease.mark_spawning().unwrap();
            let directory = tempfile::tempdir().unwrap();
            let mut launch = launch(&directory, frontend);
            launch.tui_id = mine.tui_id();
            let mut record = Record::open(home.path(), owned::BOOT).unwrap();
            let next = NativeConversation {
                frontend,
                native_id: "thread-1".to_owned(),
            };
            record.add_claim(&next, &launch.nonce).unwrap();
            let mut proof = receipt(&launch);
            proof["revision"] = serde_json::json!(
                record
                    .launch(&launch.nonce)
                    .unwrap()
                    .unwrap()
                    .launch
                    .revision
            );
            write(&directory, &proof, 0o600);
            mine.maintain(|_| launch.bound()).unwrap();
            let previous = NativeConversation {
                frontend,
                native_id: "previous".to_owned(),
            };
            assert!(record.owner_of(&previous).unwrap().is_none());
            assert!(record.owner_of(&next).unwrap().is_some());
        }
    }

    #[test]
    fn stale_skill_receipt_after_bind_never_releases_the_new_conversation() {
        use crate::ownership::{model::SessionRole, schema::Record, test_support as owned};
        for frontend in AgentKind::ALL {
            let home = tempfile::tempdir().unwrap();
            let mine = owned::ownership(home.path(), "brain", true, std::process::id());
            let mut identity = owned::identity("nonce-1", "thread-1", SessionRole::Skill);
            identity.frontend = frontend;
            let mut lease = mine.claim(identity).unwrap();
            lease.mark_spawning().unwrap();
            let directory = tempfile::tempdir().unwrap();
            let mut launch = launch(&directory, frontend);
            launch.tui_id = mine.tui_id();
            let mut record = Record::open(home.path(), owned::BOOT).unwrap();
            let mut old = receipt(&launch);
            old["revision"] = serde_json::json!(
                record
                    .launch(&launch.nonce)
                    .unwrap()
                    .unwrap()
                    .launch
                    .revision
            );
            write(&directory, &old, 0o600);
            let next = NativeConversation {
                frontend,
                native_id: "next".to_owned(),
            };
            record.add_claim(&next, &launch.nonce).unwrap();
            let snapshot = record.launch(&launch.nonce).unwrap().unwrap().launch;
            let bound = BindingReceipt {
                tui_id: mine.tui_id(),
                launch_nonce: launch.nonce.clone(),
                conversation: next.clone(),
                revision: snapshot.revision,
            };
            assert!(
                record
                    .settle_rotation(mine.tui_id(), &snapshot, &bound)
                    .unwrap()
            );
            // A skill bound first, crashed before receipt publication, then retried the old ID.
            let previous = NativeConversation {
                frontend,
                native_id: "thread-1".to_owned(),
            };
            record.add_claim(&previous, &launch.nonce).unwrap();
            mine.maintain(|_| launch.bound()).unwrap();
            assert!(record.owner_of(&next).unwrap().is_some());
            assert!(record.owner_of(&previous).unwrap().is_some());
            assert_eq!(
                record
                    .launch(&launch.nonce)
                    .unwrap()
                    .unwrap()
                    .launch
                    .native_id
                    .as_deref(),
                Some("next")
            );
        }
    }
}
