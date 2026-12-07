//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers, `matcher` decides what a query
//! matches, and `walk` decides which files are read. The command shell is
//! `command::search`.

mod bucket;
mod matcher;
mod walk;

pub use bucket::Bucket;
pub use matcher::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
pub use walk::{MAX_FILE_BYTES, collect_hits, is_text_file};
