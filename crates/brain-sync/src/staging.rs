//! What the staging directory keeps (M2 review). A staged blob is a copy
//! kept only while something needs it: an upload of a blob the remote lacks,
//! or the install of a winner. Capture drops a copy it staged for a file
//! that turned out unchanged or adopted, materialize drops a downloaded copy
//! once no plan of its pump needs it, the publish pump drops the copies of
//! the blobs it made durable, and the engine drops the rest when it opens.

use crate::config::Paths;
use crate::ledger::{Blob, Ledger};
use crate::model::Digest;
use crate::publish::remove_if_present;

/// Removes the staged copy of `digest` and records it gone.
pub(crate) fn unstage(ledger: &mut Ledger, paths: &Paths, digest: Digest) -> anyhow::Result<()> {
    remove_if_present(&paths.staged(&digest))?;
    if let Some(blob) = ledger.blob(digest)? {
        if blob.staged {
            ledger.put_blob(
                digest,
                &Blob {
                    staged: false,
                    ..blob
                },
            )?;
        }
    }
    Ok(())
}
