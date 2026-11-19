//! Isolated reproductions of lost edits in the current sync protocol.
//! Known-bug expectations are opt-in until fixed: run with `--include-ignored`.

#[path = "sync_repro/csv.rs"]
mod csv;
#[path = "sync_repro/files.rs"]
mod files;
#[path = "sync_repro/support.rs"]
mod support;
