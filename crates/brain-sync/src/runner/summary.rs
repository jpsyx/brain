//! What the runner keeps in `status` (plan unit M4.3, M4 milestone review):
//! the open conflict count and the apply generation.
//!
//! They are written at the end of each pass (a step that reports settled),
//! and during a long pass after any step that installed something, at most
//! once a second, so a held upload never hides a remote install from Brain.
//! Counting conflicts reads every candidate of a document with a deleted
//! row, so it runs only at those writes, and only when a step since the
//! last count captured, discovered, installed or failed, or a restore or
//! dismiss was served.

use std::collections::BTreeMap;
use std::time::Instant;

use super::report::EVERY;

use crate::engine::{Engine, StepReport};
use crate::ledger::Board;
use crate::ledger::status::{key, number};

/// What to write at the end of a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Closing {
    /// The apply generation to write.
    pub generation: u64,
    /// Count the conflicts again.
    pub recount: bool,
}

#[derive(Debug)]
pub(super) struct Summary {
    generation: u64,
    /// Something was installed since the last pass ended.
    installed: bool,
    /// The conflict count may have changed since it was last written.
    stale: bool,
    /// When the generation last rose.
    raised: Option<Instant>,
}

impl Summary {
    /// Continues the generation an earlier runner stored. The first pass
    /// counts the conflicts.
    pub fn resume(stored: &BTreeMap<String, String>) -> Self {
        Self {
            generation: number(stored, key::APPLY_GENERATION).unwrap_or_default(),
            installed: false,
            stale: true,
            raised: None,
        }
    }

    pub fn note(&mut self, report: &StepReport) {
        let installed = !report.applied.is_empty();
        self.installed |= installed;
        self.stale |= installed || report.captured > 0 || report.discovered > 0;
    }

    /// A restore or dismiss recorded a revision, or a step failed after
    /// doing part of its work: count the conflicts again.
    pub const fn invalidate(&mut self) {
        self.stale = true;
    }

    /// What to write after a step that ends at `now`, or `None`. A settled
    /// step writes whatever changed. Any other writes only when something
    /// was installed and the generation last rose a second ago or more. The
    /// generation rises by one however many paths were installed meanwhile.
    pub fn close(&mut self, now: Instant, settled: bool) -> Option<Closing> {
        let due = if settled {
            self.installed || self.stale
        } else {
            self.installed
                && self
                    .raised
                    .is_none_or(|raised| now.duration_since(raised) >= EVERY)
        };
        if !due {
            return None;
        }
        if std::mem::take(&mut self.installed) {
            self.generation += 1;
            self.raised = Some(now);
        }
        Some(Closing {
            generation: self.generation,
            recount: std::mem::take(&mut self.stale),
        })
    }

    /// After a step: writes the generation and, when it may have changed,
    /// the conflict count, as `close` decides.
    pub fn write(
        &mut self,
        engine: &Engine,
        board: &mut Board,
        now: Instant,
        settled: bool,
        at: i64,
    ) -> anyhow::Result<()> {
        let Some(closing) = self.close(now, settled) else {
            return Ok(());
        };
        let conflicts = if closing.recount {
            Some(engine.conflicts()?.len().to_string())
        } else {
            None
        };
        let mut values = vec![(key::APPLY_GENERATION, Some(closing.generation.to_string()))];
        if conflicts.is_some() {
            values.push((key::CONFLICTS, conflicts));
        }
        board.report(&values, None, at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::RelPath;

    fn installed(paths: &[&str]) -> StepReport {
        StepReport {
            applied: paths
                .iter()
                .map(|path| RelPath::new(path).unwrap())
                .collect(),
            ..StepReport::default()
        }
    }

    #[test]
    fn the_generation_rises_once_per_pass_that_installed() {
        let now = Instant::now();
        let stored = [(key::APPLY_GENERATION.to_owned(), "4".to_owned())].into();
        let mut summary = Summary::resume(&stored);
        let close = |summary: &mut Summary| summary.close(now, true);
        assert_eq!(
            close(&mut summary),
            Some(Closing {
                generation: 4,
                recount: true
            }),
            "the first pass counts the conflicts"
        );
        assert_eq!(close(&mut summary), None, "nothing happened since");

        summary.note(&installed(&["a.md"]));
        summary.note(&installed(&["b.md", "c.md"]));
        assert_eq!(
            close(&mut summary).map(|closing| closing.generation),
            Some(5)
        );

        summary.note(&StepReport {
            captured: 1,
            ..StepReport::default()
        });
        assert_eq!(
            close(&mut summary),
            Some(Closing {
                generation: 5,
                recount: true
            })
        );
        summary.invalidate();
        assert_eq!(
            close(&mut summary).map(|closing| closing.recount),
            Some(true)
        );
        summary.note(&StepReport {
            published: 3,
            ..StepReport::default()
        });
        assert_eq!(close(&mut summary), None, "publishing changes no conflict");
    }

    #[test]
    fn an_unsettled_step_writes_installs_at_most_once_a_second() {
        let start = Instant::now();
        let mut summary = Summary::resume(&BTreeMap::new());
        summary.note(&StepReport {
            captured: 1,
            ..StepReport::default()
        });
        assert_eq!(
            summary.close(start, false),
            None,
            "no install: wait for the pass"
        );

        summary.note(&installed(&["a.md"]));
        assert_eq!(
            summary.close(start, false),
            Some(Closing {
                generation: 1,
                recount: true
            })
        );
        summary.note(&installed(&["b.md"]));
        let soon = start + EVERY / 2;
        assert_eq!(summary.close(soon, false), None, "within the second");
        let later = start + EVERY;
        assert_eq!(
            summary.close(later, false),
            Some(Closing {
                generation: 2,
                recount: true
            })
        );
        assert_eq!(summary.close(later + EVERY, false), None);
    }
}
