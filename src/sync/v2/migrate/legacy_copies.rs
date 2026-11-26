//! Legacy conflict copies (plan unit M6.4, design 5).
//!
//! Before a genesis or a join captures anything, copies the legacy engine
//! left beside their originals are tidied. A copy byte-identical to its
//! original is removed; any other copy stays as an ordinary file and is
//! listed in the migration report.
//!
//! This is the seam M6.3 left: both preparations call [`tidy`], which does
//! nothing until M6.4 fills it in.

use std::path::Path;

use anyhow::Result;

/// Tidies the legacy conflict copies under `root` once per ledger in
/// `state_dir`, before the first capture. Changes nothing in the remote.
///
/// # Errors
///
/// When the workspace or the state directory cannot be read or written.
#[allow(clippy::unnecessary_wraps)]
pub const fn tidy(_root: &Path, _state_dir: &Path) -> Result<()> {
    Ok(())
}
