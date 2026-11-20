//! What a process that died left behind (plan unit M2.7, design 4.11),
//! cleared when the engine opens. No ledger row refers to a file in the
//! transfer directories: a segment is rebuilt from the outbox, a head is
//! written again, and a download starts again. A staged blob the ledger has
//! no row for is removed, and a row whose staged copy is gone is unstaged;
//! capture or the publish pump stages it again when a revision needs it.

use std::fs;
use std::path::Path;

use anyhow::Context;

use crate::config::Paths;
use crate::ledger::Ledger;
use crate::model::Digest;
use crate::publish::remove_if_present;

pub(super) fn sweep(ledger: &mut Ledger, paths: &Paths) -> anyhow::Result<()> {
    for dir in [&paths.outgoing, &paths.incoming, &paths.scratch] {
        for file in files(dir)? {
            remove_if_present(&file)?;
        }
    }
    for shard in fs::read_dir(&paths.objects)
        .with_context(|| format!("listing {}", paths.objects.display()))?
    {
        let shard = shard?;
        if !shard.file_type()?.is_dir() {
            continue;
        }
        for file in files(&shard.path())? {
            let digest = file
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.parse::<Digest>().ok());
            if let Some(digest) = digest {
                if ledger.blob(digest)?.is_none() {
                    remove_if_present(&file)?;
                }
            }
        }
    }
    for digest in ledger.staged_blobs()? {
        if !paths.staged(&digest).is_file() {
            ledger.unstage_blob(digest)?;
        }
    }
    Ok(())
}

/// The regular files directly in `dir`.
fn files(dir: &Path) -> anyhow::Result<Vec<std::path::PathBuf>> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).with_context(|| format!("listing {}", dir.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            out.push(entry.path());
        }
    }
    Ok(out)
}
