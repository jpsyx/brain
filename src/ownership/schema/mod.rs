//! Where the ownership record lives, and how it is opened safely.

mod cleanup;
pub(super) mod error;
pub(super) mod fs;
mod record;

#[cfg(target_os = "macos")]
pub(crate) use super::witness::witness_lock_path;
pub(crate) use super::witness::{witness_dir, witness_path};
pub(crate) use cleanup::Removal;
pub use cleanup::{is_present, remove_all, remove_earlier_boots};
pub use error::RecordError;
#[cfg_attr(not(test), expect(unused_imports))]
pub(super) use error::{BUSY, DAMAGED, LOST};
pub use fs::{ownership_dir, record_path};
pub use record::{OWNERSHIP_SCHEMA_VERSION, Record, RecordFile};
