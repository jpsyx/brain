//! Brain's sync engine. It knows files, tables and a remote object store, and
//! nothing about tasks, the TUI, workspaces or Brain's configuration types.

pub mod model;

pub use model::{
    CodecError, Digest, Mutation, PathError, Placed, RelPath, ReplicaId, Revision, RevisionId,
    StreamId, Target, Value, WorkspaceId,
};

/// The store protocol this engine reads and writes.
pub const PROTOCOL: u32 = 2;
