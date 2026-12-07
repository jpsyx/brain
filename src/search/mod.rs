//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers and `matcher` decides what a
//! query matches. The command shell is `command::search`.

mod bucket;
mod matcher;

pub use bucket::Bucket;
pub use matcher::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
