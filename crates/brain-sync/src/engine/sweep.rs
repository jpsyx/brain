//! What a process that died left behind (plan unit M2.7, design 4.11),
//! cleared when the engine opens. No ledger row refers to a file in the
//! transfer directories: a segment is rebuilt from the outbox, a head is
//! written again, and a download starts again. A staged blob is kept only
//! while something needs it (M2 review): the winner of a dirty target writes
//! it, or an outbox revision refers to it and the remote lacks it. Any other
//! staged copy is removed, and a row whose staged copy is gone is unstaged;
//! capture, the publish pump or materialize stages it again when needed.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use anyhow::Context;

use crate::config::Paths;
use crate::ledger::{Blob, Ledger};
use crate::materialize;
use crate::model::{Digest, Value};
use crate::publish::remove_if_present;
use crate::register::winner;
use crate::staging;

pub(super) fn sweep(ledger: &mut Ledger, paths: &Paths) -> anyhow::Result<()> {
    for dir in [&paths.outgoing, &paths.incoming, &paths.scratch] {
        for file in files(dir)? {
            remove_if_present(&file)?;
        }
    }
    materialize::clear_batch(paths)?;
    let (install, upload) = needed(ledger)?;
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
            let Some(digest) = digest else {
                continue;
            };
            match ledger.blob(digest)? {
                None => remove_if_present(&file)?,
                Some(blob)
                    if install.contains(&digest) || (!blob.remote && upload.contains(&digest)) =>
                {
                    if !blob.staged {
                        ledger.put_blob(
                            digest,
                            &Blob {
                                staged: true,
                                ..blob
                            },
                        )?;
                    }
                }
                Some(_) => staging::unstage(ledger, paths, digest)?,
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

/// The blobs the winners of dirty targets write, and those outbox revisions
/// refer to.
fn needed(ledger: &Ledger) -> anyhow::Result<(BTreeSet<Digest>, BTreeSet<Digest>)> {
    let mut install = BTreeSet::new();
    for target in ledger.dirty()? {
        if let Some(best) = winner(&ledger.candidates(&target)?) {
            if let Value::Blob { sha256, .. } = best.value {
                install.insert(sha256);
            }
        }
    }
    let mut upload = BTreeSet::new();
    for row in ledger.outbox()? {
        let Some(revision) = ledger.revision(row.rev)? else {
            continue;
        };
        for mutation in revision.mutations {
            if let Value::Blob { sha256, .. } = mutation.value {
                upload.insert(sha256);
            }
        }
    }
    Ok((install, upload))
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
