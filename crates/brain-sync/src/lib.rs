//! Brain's sync engine. It knows files, tables and a remote object store, and
//! nothing about tasks, the TUI, workspaces or Brain's configuration types.

mod capture;
pub mod client;
pub mod clock;
pub mod config;
pub mod conflicts;
mod discover;
pub mod durable;
pub mod engine;
pub mod genesis;
pub mod join;
pub mod layout;
pub mod lease;
pub mod ledger;
pub mod log;
mod materialize;
pub mod model;
pub mod preview;
mod publish;
pub mod register;
pub mod remote;
pub mod repair;
mod resolve;
pub mod runner;
pub mod scheduler;
mod staging;
pub mod table;
pub mod testing;
mod transfer;

pub use capture::SkipRules;
pub use clock::{Clock, SystemClock};
pub use config::EngineConfig;
pub use conflicts::{Conflict, ConflictChanged, Seen};
pub use engine::{Capture, Engine, StepReport, TransferProgress, Work};
pub use ledger::Ledger;
pub use register::{Candidate, clamp_at, conflicted, winner};
pub use remote::{JobId, JobState, PutMode, Remote, RemoteCounts, RemoteEntry, RemoteError};
pub use repair::RepairReport;

pub use model::{
    CodecError, Digest, Mutation, PathError, Placed, RelPath, ReplicaId, Revision, RevisionId,
    StreamId, Target, Value, WorkspaceId,
};

/// The store protocol this engine reads and writes.
pub const PROTOCOL: u32 = 2;
