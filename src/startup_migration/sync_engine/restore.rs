//! Putting the legacy workspace manifest back on a downgrade (plan unit M6.1).
//!
//! Genesis saved the legacy remote manifest in the store before it raised
//! the manifest's minimum Brain version, so a Mac still on an older Brain
//! refused to sync. A downgrade writes that saved copy back, unless the
//! remote already holds exactly it. Absence is only ever concluded from a
//! listing that succeeded; anything the remote cannot answer stops the
//! downgrade with nothing changed.

use std::io::Write as _;
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail, ensure};

use crate::sync::config::SyncConfig;
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST, join, roots};
use crate::workspace::{WorkspaceId, WorkspaceManifest, WorkspaceName};

/// rclone's exit codes for a missing directory and a missing file.
const NOT_FOUND: [i32; 2] = [3, 4];

/// One remote manifest to write back.
pub(super) struct Write {
    env: Vec<(String, String)>,
    target: String,
    bytes: Vec<u8>,
}

/// What `name`'s remote needs: `None` when the store saved no manifest or
/// the remote already holds it.
///
/// # Errors
///
/// When the remote cannot be reached, or the saved copy is unreadable or
/// names another workspace.
pub(super) fn plan(
    name: &WorkspaceName,
    id: WorkspaceId,
    sync: &SyncConfig,
) -> Result<Option<Write>> {
    let roots = roots(sync);
    let env = roots.remote.env;
    let Some(saved) = read_saved(name, &env, &roots.store)? else {
        return Ok(None);
    };
    let manifest = WorkspaceManifest::parse(&saved, env!("CARGO_PKG_VERSION")).with_context(|| {
        format!(
            "{}: the workspace manifest saved in the sync store is invalid; nothing was changed",
            name.as_str()
        )
    })?;
    ensure!(
        manifest.workspace_id() == id,
        "{}: the workspace manifest saved in the sync store belongs to workspace {}, not {id}; nothing was changed",
        name.as_str(),
        manifest.workspace_id()
    );
    let target = join(&roots.legacy, WORKSPACE_MANIFEST);
    let current = rclone(&env, &["cat", &target]);
    if current.success && current.stdout == saved {
        return Ok(None);
    }
    if !current.success && !current.not_found() {
        return Err(unreachable(name, &current.stderr));
    }
    Ok(Some(Write {
        env,
        target,
        bytes: saved,
    }))
}

/// Writes `write`'s manifest and reads it back.
///
/// # Errors
///
/// When the remote cannot be reached or does not hold the bytes afterwards.
pub(super) fn apply(name: &WorkspaceName, write: &Write) -> Result<()> {
    let file = std::env::temp_dir().join(format!(
        "brain-legacy-manifest-{}.json",
        uuid::Uuid::new_v4()
    ));
    let result = (|| {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut handle = options
            .open(&file)
            .with_context(|| format!("create {}", file.display()))?;
        handle
            .write_all(&write.bytes)
            .and_then(|()| handle.sync_all())
            .with_context(|| format!("write {}", file.display()))?;
        let source = file.to_string_lossy();
        let copied = rclone(
            &write.env,
            &["copyto", &source, &write.target, "--ignore-times"],
        );
        if !copied.success {
            return Err(unreachable(name, &copied.stderr));
        }
        let read = rclone(&write.env, &["cat", &write.target]);
        if !read.success {
            return Err(unreachable(name, &read.stderr));
        }
        ensure!(
            read.stdout == write.bytes,
            "{}: the remote workspace manifest differs from the one just restored",
            name.as_str()
        );
        Ok(())
    })();
    let _ = std::fs::remove_file(&file);
    result
}

/// The saved manifest's bytes, or `None` when a listing of the store shows
/// there is none.
fn read_saved(
    name: &WorkspaceName,
    env: &[(String, String)],
    store: &str,
) -> Result<Option<Vec<u8>>> {
    let read = rclone(env, &["cat", &join(store, LEGACY_MANIFEST)]);
    if read.success && !read.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(Some(read.stdout));
    }
    let listing = rclone(env, &["lsf", store, "--files-only"]);
    if listing.not_found() {
        return Ok(None);
    }
    if !listing.success {
        return Err(unreachable(name, &listing.stderr));
    }
    let listed = String::from_utf8_lossy(&listing.stdout)
        .lines()
        .any(|line| line.trim() == LEGACY_MANIFEST);
    if listed {
        bail!(
            "{}: the sync store lists its saved workspace manifest but it could not be read ({}); nothing was changed",
            name.as_str(),
            read.stderr.trim()
        );
    }
    Ok(None)
}

fn unreachable(name: &WorkspaceName, stderr: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "{}: the downgrade needs the network to restore the remote workspace manifest, and the remote could not be reached ({}). Nothing was changed; connect and run the downgrade again.",
        name.as_str(),
        stderr.trim()
    )
}

struct Output {
    success: bool,
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: String,
}

impl Output {
    fn not_found(&self) -> bool {
        self.code.is_some_and(|code| NOT_FOUND.contains(&code))
    }
}

fn rclone(env: &[(String, String)], args: &[&str]) -> Output {
    crate::logging::log(format!(
        "spawn rclone downgrade args={args:?} env_keys={}",
        env.len()
    ));
    let output = Command::new("rclone")
        .args(args)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) => Output {
            success: output.status.success(),
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Err(error) => Output {
            success: false,
            code: None,
            stdout: Vec::new(),
            stderr: error.to_string(),
        },
    }
}
