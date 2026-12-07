//! `brain search`: find notes by content and by path, without the TUI.
//!
//! `bucket` names the places a search covers. The command shell is
//! `command::search`.

mod bucket;

pub use bucket::Bucket;
