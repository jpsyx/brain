//! Brain's sync engine. It knows files, tables and a remote object store, and
//! nothing about tasks, the TUI, workspaces or Brain's configuration types.

pub mod clock;
pub mod layout;
pub mod ledger;
pub mod model;
pub mod register;
pub mod remote;
pub mod testing;

pub use clock::{Clock, SystemClock};
pub use ledger::Ledger;
pub use register::{Candidate, clamp_at, conflicted, winner};
pub use remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};

pub use model::{
    CodecError, Digest, Mutation, PathError, Placed, RelPath, ReplicaId, Revision, RevisionId,
    StreamId, Target, Value, WorkspaceId,
};

/// The store protocol this engine reads and writes.
pub const PROTOCOL: u32 = 2;
