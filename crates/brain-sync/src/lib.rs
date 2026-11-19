//! Brain's sync engine. It knows files, tables and a remote object store, and
//! nothing about tasks, the TUI, workspaces or Brain's configuration types.

/// The store protocol this engine reads and writes.
pub const PROTOCOL: u32 = 2;
