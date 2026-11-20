//! What the runner keeps in `status` at the end of each pass (plan unit
//! M4.3): the open conflict count and the apply generation.
//!
//! The end of a pass is a step that reports settled. Counting conflicts
//! reads every candidate of a document with a deleted row, so it runs only
//! there, and only when a step since the last count captured, discovered,
//! installed, or a restore or dismiss was served.

use std::collections::BTreeMap;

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
}

impl Summary {
    /// Continues the generation an earlier runner stored. The first pass
    /// counts the conflicts.
    pub fn resume(stored: &BTreeMap<String, String>) -> Self {
        Self {
            generation: number(stored, key::APPLY_GENERATION).unwrap_or_default(),
            installed: false,
            stale: true,
        }
    }

    pub fn note(&mut self, report: &StepReport) {
        let installed = !report.applied.is_empty();
        self.installed |= installed;
        self.stale |= installed || report.captured > 0 || report.discovered > 0;
    }

    /// A restore or dismiss recorded a revision.
    pub const fn chose(&mut self) {
        self.stale = true;
    }

    /// What a pass that ends now writes, or `None` when nothing changed.
    /// The generation rises by one however many paths the pass installed.
    pub fn close(&mut self) -> Option<Closing> {
        if !self.installed && !self.stale {
            return None;
        }
        if std::mem::take(&mut self.installed) {
            self.generation += 1;
        }
        Some(Closing {
            generation: self.generation,
            recount: std::mem::take(&mut self.stale),
        })
    }

    /// Ends a pass: writes the generation and, when it may have changed,
    /// the conflict count.
    pub fn write(&mut self, engine: &Engine, board: &mut Board, at: i64) -> anyhow::Result<()> {
        let Some(closing) = self.close() else {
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
        let stored = [(key::APPLY_GENERATION.to_owned(), "4".to_owned())].into();
        let mut summary = Summary::resume(&stored);
        assert_eq!(
            summary.close(),
            Some(Closing {
                generation: 4,
                recount: true
            }),
            "the first pass counts the conflicts"
        );
        assert_eq!(summary.close(), None, "nothing happened since");

        summary.note(&installed(&["a.md"]));
        summary.note(&installed(&["b.md", "c.md"]));
        assert_eq!(summary.close().map(|closing| closing.generation), Some(5));

        summary.note(&StepReport {
            captured: 1,
            ..StepReport::default()
        });
        assert_eq!(
            summary.close(),
            Some(Closing {
                generation: 5,
                recount: true
            })
        );
        summary.chose();
        assert_eq!(summary.close().map(|closing| closing.recount), Some(true));
        summary.note(&StepReport {
            published: 3,
            ..StepReport::default()
        });
        assert_eq!(summary.close(), None, "publishing changes no conflict");
    }
}
