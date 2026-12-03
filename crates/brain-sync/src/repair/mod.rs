//! The remote consistency check `brain sync repair` asks for (plan unit
//! M5.2, design 4.10).
//!
//! It runs after the reconcile capture of the pass that serves the request,
//! as a state machine the engine pumps once per step. Each pump makes at
//! most one direct remote call, so the runner loop never stalls on it:
//!
//! 1. For each stream under `heads/`: list `logs/<stream>` with a job in the
//!    listing slot when its turn comes (M7.6 B11), read the names through
//!    `Coverage`, and check that its segments cover sequences 1 to the last
//!    one this Mac knows (the cursor for another stream, the last durable
//!    segment for its own). A listing that fails is the step's error once and
//!    runs again after the retry delay.
//! 2. Compare this stream's head with `own_segments`, and write it again when
//!    it is missing or behind.
//! 3. For each current winner with a blob value: check its object exists,
//!    listing `objects/<aa>` once per prefix. A missing object whose bytes are
//!    on this Mac is staged and uploaded again; any other is reported.

mod coverage;
mod objects;
mod own_head;
mod streams;

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::engine::Ctx;
use crate::model::{Digest, StreamId};
use crate::publish::Publisher;
use crate::remote::JobId;
use crate::transfer::Poll;
use own_head::{fetched, own_head};
use streams::streams;

/// What a repair found and did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RepairReport {
    /// Streams whose segments were listed.
    pub streams: usize,
    /// Sequences missing from a stream: `stream <id>: <first> to <last>`.
    pub gaps: Vec<String>,
    /// This stream's head was written again.
    pub head_rewritten: bool,
    /// Current files whose object was checked.
    pub objects: usize,
    /// Paths whose missing object was uploaded again from this Mac.
    pub reuploaded: Vec<String>,
    /// Paths whose object is missing and whose bytes this Mac does not have.
    pub missing: Vec<String>,
}

/// One blob a current winner needs: its digest, length and path.
type Wanted = (Digest, u64, String);

enum Stage {
    Heads,
    /// The streams whose logs are still to be checked, each with its bound.
    Streams(VecDeque<(StreamId, u64)>),
    /// One stream's log, listed by a job in the listing slot (M7.6 B11).
    Log {
        stream: StreamId,
        bound: u64,
        job: Option<JobId>,
        rest: VecDeque<(StreamId, u64)>,
    },
    OwnHead,
    Fetching(JobId),
    Rewrite,
    Rewriting,
    Listing,
    Objects,
}

/// A repair in progress.
pub(crate) struct Repair {
    stage: Stage,
    report: RepairReport,
    /// Object prefixes still to list, with the blobs wanted under each.
    prefixes: BTreeMap<String, Vec<Wanted>>,
    /// Missing objects this Mac holds, to upload one at a time.
    uploads: VecDeque<Wanted>,
    upload: Option<(JobId, Wanted)>,
}

impl Repair {
    pub fn new() -> Self {
        Self {
            stage: Stage::Heads,
            report: RepairReport::default(),
            prefixes: BTreeMap::new(),
            uploads: VecDeque::new(),
            upload: None,
        }
    }

    /// Advances the repair by at most one direct remote call. The report
    /// once it is done.
    pub fn pump(
        &mut self,
        ctx: &mut Ctx<'_>,
        publisher: &mut Publisher,
    ) -> anyhow::Result<Option<RepairReport>> {
        let stage = std::mem::replace(&mut self.stage, Stage::Heads);
        self.stage = match stage {
            Stage::Heads => Stage::Streams(streams(ctx)?),
            Stage::Streams(mut rest) => match rest.pop_front() {
                Some((stream, bound)) => {
                    self.log(ctx, stream, bound, None, rest)?;
                    return Ok(None);
                }
                None => Stage::OwnHead,
            },
            Stage::Log {
                stream,
                bound,
                job,
                rest,
            } => {
                self.log(ctx, stream, bound, job, rest)?;
                return Ok(None);
            }
            Stage::OwnHead => own_head(ctx)?,
            Stage::Fetching(job) => match ctx.transfers.poll(ctx.remote, job) {
                Poll::Running => Stage::Fetching(job),
                Poll::Done => fetched(ctx)?,
                Poll::Lost => Stage::OwnHead,
                Poll::Failed(error) => {
                    self.stage = Stage::OwnHead;
                    return Err(error);
                }
            },
            Stage::Rewrite => {
                if publisher.rewrite_head(ctx)? {
                    self.report.head_rewritten = true;
                    Stage::Rewriting
                } else {
                    Stage::Rewrite
                }
            }
            Stage::Rewriting if publisher.in_flight() > 0 => Stage::Rewriting,
            Stage::Rewriting | Stage::Listing => {
                self.prefixes = self.wanted(ctx)?;
                Stage::Objects
            }
            Stage::Objects => {
                self.stage = Stage::Objects;
                return self.objects(ctx);
            }
        };
        Ok(None)
    }
}
