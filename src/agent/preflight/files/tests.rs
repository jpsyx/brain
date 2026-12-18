use std::{
    os::unix::fs::PermissionsExt as _,
    path::Path,
    process::Command,
};

use super::{FileVerifyError, verify_static_file_contents, verify_workspace_files};
use crate::workspace::{WorkspaceId, WorkspaceManifest};

fn write_manifest(root: &Path, id: WorkspaceId) {
    let dir = root.join(".config");
    std::fs::create_dir_all(&dir).expect("mkdir .config");
    let manifest = WorkspaceManifest::new(id);
    std::fs::write(
        dir.join("workspace.json"),
        serde_json::to_string_pretty(&manifest).expect("serialize manifest"),
    )
    .expect("write manifest");
}

#[test]
fn verifies_regular_file_and_accepts_approved_root_alias_while_rejecting_child_symlink() {
    let temp = tempfile::tempdir().expect("tempdir");
    let real_root = temp.path().join("real-root");
    let root_alias = temp.path().join("root-alias");
    std::fs::create_dir_all(real_root.join(".brain/hooks")).expect("mkdir hooks");
    let rel = Path::new(".brain/hooks/test.py");
    let expected = b"print('ok')\n";
    std::fs::write(real_root.join(rel), expected).expect("write hook");
    std::os::unix::fs::symlink(&real_root, &root_alias).expect("symlink root alias");

    let ws_id = WorkspaceId::new();
    write_manifest(&real_root, ws_id);

    // Approved root alias resolves to canonical root and passes.
    let verified = verify_workspace_files(&root_alias, Some(ws_id), &[(rel, expected)])
        .expect("approved root alias passes");
    assert_eq!(
        verified.canonical_root(),
        std::fs::canonicalize(&real_root).unwrap()
    );
    assert_eq!(verified.file(rel).unwrap().bytes, expected);
    verified.recheck().expect("unchanged file passes recheck");

    // Child symlink inside root is rejected.
    let external = temp.path().join("external.py");
    std::fs::write(&external, expected).expect("write external");
    let sym_rel = Path::new(".brain/hooks/sym.py");
    std::os::unix::fs::symlink(&external, real_root.join(sym_rel)).expect("symlink leaf");
    assert_eq!(
        verify_static_file_contents(&real_root, sym_rel, expected),
        Err(FileVerifyError::SymlinkOrEscape)
    );

    // Symlinked ancestor directory inside root is rejected.
    let ext_dir = temp.path().join("ext-dir");
    std::fs::create_dir_all(&ext_dir).expect("mkdir ext-dir");
    std::fs::write(ext_dir.join("hook.py"), expected).expect("write ext hook");
    std::os::unix::fs::symlink(&ext_dir, real_root.join("linked-dir")).expect("symlink dir");
    assert_eq!(
        verify_static_file_contents(&real_root, Path::new("linked-dir/hook.py"), expected),
        Err(FileVerifyError::SymlinkOrEscape)
    );
}

#[test]
fn rejects_hard_link_fifo_directory_untrusted_perms_content_mismatch_and_escapes() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("ws");
    std::fs::create_dir_all(root.join(".brain/hooks")).expect("mkdir hooks");
    let expected = b"exact-bytes\n";

    // Hard link (nlink > 1) rejected.
    let orig = temp.path().join("orig.py");
    std::fs::write(&orig, expected).expect("write orig");
    let hard = Path::new(".brain/hooks/hard.py");
    std::fs::hard_link(&orig, root.join(hard)).expect("hard link");
    assert_eq!(
        verify_static_file_contents(&root, hard, expected),
        Err(FileVerifyError::HardLinked)
    );

    // FIFO rejected immediately without blocking.
    let fifo = Path::new(".brain/hooks/pipe.py");
    let status = Command::new("mkfifo")
        .arg(root.join(fifo))
        .status()
        .expect("mkfifo");
    assert!(status.success(), "mkfifo failed");
    assert_eq!(
        verify_static_file_contents(&root, fifo, expected),
        Err(FileVerifyError::NotRegularFile)
    );

    // Directory at leaf rejected.
    let dir_leaf = Path::new(".brain/hooks/dir.py");
    std::fs::create_dir_all(root.join(dir_leaf)).expect("mkdir dir leaf");
    assert_eq!(
        verify_static_file_contents(&root, dir_leaf, expected),
        Err(FileVerifyError::NotRegularFile)
    );

    // World-writable intermediate directory rejected.
    let ww_dir = root.join("ww");
    std::fs::create_dir_all(&ww_dir).expect("mkdir ww");
    std::fs::write(ww_dir.join("hook.py"), expected).expect("write hook");
    std::fs::set_permissions(&ww_dir, std::fs::Permissions::from_mode(0o777)).expect("chmod 777");
    assert_eq!(
        verify_static_file_contents(&root, Path::new("ww/hook.py"), expected),
        Err(FileVerifyError::UntrustedPermissions)
    );
    std::fs::set_permissions(&ww_dir, std::fs::Permissions::from_mode(0o755)).expect("restore");

    // Parent-dir escape and absolute path rejected.
    assert_eq!(
        verify_static_file_contents(&root, Path::new("../orig.py"), expected),
        Err(FileVerifyError::InvalidPath)
    );
    assert_eq!(
        verify_static_file_contents(&root, &orig, expected),
        Err(FileVerifyError::InvalidPath)
    );

    // Same-size content mismatch rejected.
    let bad_rel = Path::new(".brain/hooks/mismatch.py");
    std::fs::write(root.join(bad_rel), b"EXACT-BYTES\n").expect("write mismatch");
    assert_eq!(
        verify_static_file_contents(&root, bad_rel, expected),
        Err(FileVerifyError::ContentMismatch)
    );
}

#[test]
fn recheck_detects_replacement_same_size_mutation_and_workspace_uuid_rebind() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("ws");
    std::fs::create_dir_all(root.join(".brain/hooks")).expect("mkdir hooks");
    let rel = Path::new(".brain/hooks/target.py");
    let expected = b"hello-world\n";
    std::fs::write(root.join(rel), expected).expect("write target");
    let ws_id = WorkspaceId::new();
    write_manifest(&root, ws_id);

    let verified =
        verify_workspace_files(&root, Some(ws_id), &[(rel, expected)]).expect("initial verify");
    verified.recheck().expect("recheck ok before mutation");

    // Atomic replacement with new inode (same bytes, same size) is detected by recheck.
    let replacement = root.join(".brain/hooks/replacement.tmp");
    std::fs::write(&replacement, expected).expect("write replacement");
    std::fs::rename(&replacement, root.join(rel)).expect("rename over target");
    assert!(
        verified.recheck().is_err(),
        "recheck must detect inode replacement"
    );

    // Re-verify, then rebind workspace UUID in manifest -> recheck must fail.
    let verified2 =
        verify_workspace_files(&root, Some(ws_id), &[(rel, expected)]).expect("re-verify");
    write_manifest(&root, WorkspaceId::new());
    assert_eq!(
        verified2.recheck(),
        Err(FileVerifyError::WorkspaceMismatch)
    );
}

#[test]
fn read_regular_file_bounded_rejects_symlink_fifo_cancel_and_expired_budget() {
    use std::time::{Duration, Instant};

    use super::read_regular_file_bounded;
    use crate::agent::command_probe::{Budget, CancelToken};

    let temp = tempfile::tempdir().expect("tempdir");
    let regular = temp.path().join("settings.json");
    std::fs::write(&regular, b"{\"ok\":true}").expect("write regular");

    let budget = Budget::for_duration(Instant::now(), Duration::from_secs(5)).expect("valid budget");
    let cancel = CancelToken::new();

    // Missing returns Ok(None).
    assert_eq!(
        read_regular_file_bounded(&temp.path().join("missing.json"), budget, &cancel).unwrap(),
        None
    );

    // Regular file reads cleanly.
    assert_eq!(
        read_regular_file_bounded(&regular, budget, &cancel).unwrap(),
        Some(b"{\"ok\":true}".to_vec())
    );

    // Symlink is rejected (O_NOFOLLOW).
    let link = temp.path().join("link.json");
    std::os::unix::fs::symlink(&regular, &link).expect("symlink");
    assert!(read_regular_file_bounded(&link, budget, &cancel).is_err());

    // FIFO is rejected immediately without blocking (O_NONBLOCK + !is_file()).
    let fifo = temp.path().join("pipe.json");
    let status = Command::new("mkfifo").arg(&fifo).status().expect("mkfifo");
    assert!(status.success());
    assert!(read_regular_file_bounded(&fifo, budget, &cancel).is_err());

    // Cancelled token is rejected.
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert!(read_regular_file_bounded(&regular, budget, &cancelled).is_err());

    // Expired budget is rejected.
    let expired = Budget::for_duration(
        Instant::now()
            .checked_sub(Duration::from_secs(2))
            .expect("past instant"),
        Duration::from_secs(1),
    )
    .expect("expired budget");
    assert!(read_regular_file_bounded(&regular, expired, &cancel).is_err());
}
