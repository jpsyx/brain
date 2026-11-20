//! The operations, chosen by weight from the seeded generator. An operation
//! is chosen from the generator alone, never from the world's state, so one
//! seed always makes the same ones.

use std::fmt;

use super::workspace::{FIELDS, FILES, REPEATS, ROWS, TOKENS, VALUES};
use crate::engine::{Capture, Work};
use crate::testing::{CrashPoint, Rng};

/// Key prefixes a hold can cover.
pub(super) const PREFIXES: [&str; 4] = ["objects/", "logs/", "heads/", "format.json"];

#[derive(Clone, Debug)]
pub(super) enum Op {
    Write {
        replica: usize,
        path: usize,
        token: usize,
        repeat: usize,
        rename: bool,
    },
    Delete {
        replica: usize,
        path: usize,
    },
    SetCell {
        replica: usize,
        row: usize,
        field: usize,
        value: usize,
    },
    AddRow {
        replica: usize,
        row: usize,
        value: usize,
    },
    DeleteRow {
        replica: usize,
        row: usize,
    },
    Step {
        replica: usize,
        work: Work,
    },
    /// Holds the prefix, or releases it when it is held.
    Toggle {
        prefix: &'static str,
    },
    Fail {
        calls: u32,
    },
    Crash {
        replica: usize,
        point: CrashPoint,
    },
    Advance {
        ms: i64,
    },
}

/// Each operation's weight, in the order `pick` tests them.
const WEIGHTS: [u64; 10] = [18, 6, 12, 6, 4, 36, 4, 3, 3, 8];

fn index(rng: &mut Rng, n: usize) -> usize {
    usize::try_from(rng.below(n as u64)).expect("below a usize bound")
}

impl Op {
    pub fn pick(rng: &mut Rng, replicas: usize) -> Self {
        let mut roll = rng.below(WEIGHTS.iter().sum());
        let kind = WEIGHTS
            .iter()
            .position(|weight| {
                let hit = roll < *weight;
                roll = roll.saturating_sub(*weight);
                hit
            })
            .expect("the roll is below the total");
        let replica = index(rng, replicas);
        match kind {
            0 => Self::Write {
                replica,
                path: index(rng, FILES.len()),
                token: index(rng, TOKENS.len()),
                repeat: REPEATS[index(rng, REPEATS.len())],
                rename: rng.chance(1, 2),
            },
            1 => Self::Delete {
                replica,
                path: index(rng, FILES.len()),
            },
            2 => Self::SetCell {
                replica,
                row: index(rng, ROWS.len()),
                field: index(rng, FIELDS.len()),
                value: index(rng, VALUES.len()),
            },
            3 => Self::AddRow {
                replica,
                row: index(rng, ROWS.len()),
                value: index(rng, VALUES.len()),
            },
            4 => Self::DeleteRow {
                replica,
                row: index(rng, ROWS.len()),
            },
            5 => Self::Step {
                replica,
                work: random_work(rng),
            },
            6 => Self::Toggle {
                prefix: PREFIXES[index(rng, PREFIXES.len())],
            },
            7 => Self::Fail {
                calls: 1 + u32::try_from(rng.below(3)).expect("small"),
            },
            8 => {
                let points: Vec<CrashPoint> = CrashPoint::ALL
                    .into_iter()
                    .chain([CrashPoint::AfterTableWrite])
                    .collect();
                Self::Crash {
                    replica,
                    point: points[index(rng, points.len())],
                }
            }
            _ => Self::Advance {
                ms: 1 + i64::try_from(rng.below(120_000)).expect("small"),
            },
        }
    }
}

fn random_work(rng: &mut Rng) -> Work {
    let capture = match rng.below(3) {
        0 => Capture::None,
        1 => Capture::Hints,
        _ => Capture::Reconcile,
    };
    Work {
        capture,
        publish: rng.chance(1, 2),
        discover: rng.chance(1, 2),
        materialize: rng.chance(1, 2),
        confirm_deletes: false,
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Write {
                replica,
                path,
                token,
                repeat,
                rename,
            } => write!(
                f,
                "replica {replica} saves {} as {:?} x{repeat}{}",
                FILES[*path],
                TOKENS[*token].trim_end(),
                if *rename { " through a rename" } else { "" }
            ),
            Self::Delete { replica, path } => {
                write!(f, "replica {replica} deletes {}", FILES[*path])
            }
            Self::SetCell {
                replica,
                row,
                field,
                value,
            } => write!(
                f,
                "replica {replica} sets {}.{} to {}",
                ROWS[*row], FIELDS[*field], VALUES[*value]
            ),
            Self::AddRow {
                replica,
                row,
                value,
            } => {
                write!(
                    f,
                    "replica {replica} adds row {} with f1 {}",
                    ROWS[*row], VALUES[*value]
                )
            }
            Self::DeleteRow { replica, row } => {
                write!(f, "replica {replica} deletes row {}", ROWS[*row])
            }
            Self::Step { replica, work } => write!(
                f,
                "replica {replica} steps (capture {:?}{}{}{})",
                work.capture,
                if work.publish { ", publish" } else { "" },
                if work.discover { ", discover" } else { "" },
                if work.materialize {
                    ", materialize"
                } else {
                    ""
                }
            ),
            Self::Toggle { prefix } => write!(f, "hold or release {prefix}"),
            Self::Fail { calls } => write!(f, "fail the next {calls} remote calls"),
            Self::Crash { replica, point } => write!(f, "crash replica {replica} at {point:?}"),
            Self::Advance { ms } => write!(f, "advance the clocks {ms} ms"),
        }
    }
}
