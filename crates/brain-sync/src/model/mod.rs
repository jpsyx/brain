//! The data model of design 4.2 and its wire codec (plan contracts 5.1, 5.2).

pub mod codec;
pub mod ids;
pub mod path;
pub mod revision;
mod strict;
pub mod target;
pub mod value;

pub use codec::{
    CodecError, canonical_bytes, decode_content, decode_line, encode_content, encode_line,
    revision_id, seal,
};
pub use ids::{Digest, IdError, ReplicaId, RevisionId, StreamId, WorkspaceId};
pub use path::{PathError, RelPath};
pub use revision::{Mutation, Placed, Revision};
pub use target::Target;
pub use value::Value;

#[cfg(test)]
mod decode_tests;
#[cfg(test)]
mod tests;
