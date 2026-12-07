//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers, `matcher` decides what a query
//! matches, `walk` decides which files are read, and `report` orders,
//! counts, and truncates. [`run`] is the glue; the command shell is
//! `command::search`.

mod bucket;
mod matcher;
mod report;
mod walk;

pub use bucket::Bucket;
pub use matcher::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
pub use report::{DEFAULT_LIMIT, Report, build};
pub use walk::{MAX_FILE_BYTES, collect_hits, is_text_file};

use std::path::Path;

/// Search the selected buckets of `root` (every bucket when `buckets` is
/// empty) and return the ordered report, keeping at most `limit` hits.
#[must_use]
pub fn run(root: &Path, query: &Query, buckets: &[Bucket], limit: usize) -> Report {
    build(
        query,
        collect_hits(root, &Bucket::selected(buckets), query),
        limit,
    )
}
