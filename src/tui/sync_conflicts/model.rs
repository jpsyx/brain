//! The conflict review overlay's state and key decisions.
//!
//! Plan unit M5.4. Pure: a key moves the selection or names a [`Choice`];
//! the app turns a choice into the same requests `brain sync restore` and
//! `brain sync conflicts --dismiss` make.

use std::fmt::Display;

use brain_sync::client::{ConflictList, RequestId};
use brain_sync::{Conflict, ReplicaId, Target};
use chrono::TimeZone;
use crossterm::event::KeyCode;

use crate::sync::v2::command::conflicts::select::Choice;
use crate::sync::v2::command::conflicts::view::{label, short, version_line};
use crate::sync::v2::status::count;
use crate::theme::Theme;

/// What a key asks of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReviewKey {
    /// Nothing beyond the overlay's own state changed.
    Stay,
    /// Close the overlay.
    Close,
    /// Ask the runner for this choice.
    Choose(Choice),
}

/// Which list the overlay shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Every open conflict.
    Conflicts,
    /// The restorable versions of the selected conflict.
    Versions { selected: usize },
}

/// One line of the overlay, and whether it is the highlighted row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewLine {
    pub(crate) text: String,
    pub(crate) selected: bool,
}

/// The open conflicts of one workspace, as the overlay walks them.
pub(crate) struct ConflictReview {
    workspace: String,
    own: Option<ReplicaId>,
    conflicts: Vec<Conflict>,
    selected: usize,
    stage: Stage,
    /// The choice the runner has not served yet, and its request.
    pending: Option<(RequestId, Choice)>,
    /// What happened to the last choice, shown above the list.
    notice: Option<String>,
}

impl ConflictReview {
    pub(crate) fn new(workspace: String, list: ConflictList) -> Self {
        Self {
            workspace,
            own: list.replica,
            conflicts: list.conflicts,
            selected: 0,
            stage: Stage::Conflicts,
            pending: None,
            notice: None,
        }
    }

    /// Records that `choice` was asked of the runner as request `id`. Until
    /// [`Self::settle`], no other choice is made.
    pub(crate) fn requested(&mut self, id: RequestId, choice: Choice) {
        self.notice = Some(format!("{}; waiting for the sync runner…", doing(&choice)));
        self.pending = Some((id, choice));
    }

    /// The request the overlay waits for, if any.
    #[must_use]
    pub(crate) fn pending_request(&self) -> Option<RequestId> {
        self.pending.as_ref().map(|(id, _)| *id)
    }

    /// The runner served the pending choice (`Ok`) or refused it with a
    /// reason. A served choice drops its conflict; a refused one keeps it and
    /// says why. Returns how many conflicts are left.
    pub(crate) fn settle(&mut self, outcome: Result<(), String>) -> usize {
        let Some((_, choice)) = self.pending.take() else {
            return self.conflicts.len();
        };
        let what = label(choice.target());
        match outcome {
            Ok(()) => {
                self.notice = Some(match &choice {
                    Choice::Restore { revision, .. } => {
                        format!("✓ restored {what} to version {}", short(*revision))
                    }
                    Choice::Dismiss { .. } => format!("✓ kept the current version of {what}"),
                });
                self.resolved(choice.target())
            }
            Err(reason) => {
                let verb = match choice {
                    Choice::Restore { .. } => "restored",
                    Choice::Dismiss { .. } => "dismissed",
                };
                self.notice = Some(format!("✗ {what} was not {verb}: {reason}"));
                self.conflicts.len()
            }
        }
    }

    /// Replaces the list with a fresh one, keeping the selected conflict
    /// selected when it is still open.
    pub(crate) fn refresh(&mut self, list: ConflictList) {
        let target = self
            .conflicts
            .get(self.selected)
            .map(|conflict| conflict.target.clone());
        self.own = list.replica;
        self.conflicts = list.conflicts;
        self.selected = target
            .and_then(|target| {
                self.conflicts
                    .iter()
                    .position(|conflict| conflict.target == target)
            })
            .unwrap_or(0)
            .min(self.conflicts.len().saturating_sub(1));
        self.stage = Stage::Conflicts;
    }

    /// One key. In the conflict list: `j`/`k` move, `Enter` shows the
    /// versions, `r` restores the only other version (or shows them all),
    /// `d` keeps the current version, `Esc`/`q` close. In the version list:
    /// `j`/`k` move, `Enter`/`r` restore the highlighted version, `d` keeps the
    /// current one, `Esc`/`q` go back.
    pub(crate) fn key(&mut self, code: KeyCode) -> ReviewKey {
        match self.move_or_choose(code) {
            ReviewKey::Choose(_) if self.pending.is_some() => ReviewKey::Stay,
            other => other,
        }
    }

    fn move_or_choose(&mut self, code: KeyCode) -> ReviewKey {
        let Some(conflict) = self.conflicts.get(self.selected) else {
            return match code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => ReviewKey::Close,
                _ => ReviewKey::Stay,
            };
        };
        match self.stage {
            Stage::Conflicts => match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.selected = step(self.selected, self.conflicts.len(), true);
                    ReviewKey::Stay
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.selected = step(self.selected, self.conflicts.len(), false);
                    ReviewKey::Stay
                }
                KeyCode::Enter => {
                    self.stage = Stage::Versions { selected: 0 };
                    ReviewKey::Stay
                }
                KeyCode::Char('r') => {
                    if let [only] = conflict.losers.as_slice() {
                        ReviewKey::Choose(Choice::restore(conflict, only.rev))
                    } else {
                        self.stage = Stage::Versions { selected: 0 };
                        ReviewKey::Stay
                    }
                }
                KeyCode::Char('d') => ReviewKey::Choose(Choice::dismiss(conflict)),
                KeyCode::Esc | KeyCode::Char('q') => ReviewKey::Close,
                _ => ReviewKey::Stay,
            },
            Stage::Versions { selected } => match code {
                KeyCode::Char('j') | KeyCode::Down => {
                    self.stage = Stage::Versions {
                        selected: step(selected, conflict.losers.len(), true),
                    };
                    ReviewKey::Stay
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.stage = Stage::Versions {
                        selected: step(selected, conflict.losers.len(), false),
                    };
                    ReviewKey::Stay
                }
                KeyCode::Enter | KeyCode::Char('r') => conflict
                    .losers
                    .get(selected)
                    .map_or(ReviewKey::Stay, |loser| {
                        ReviewKey::Choose(Choice::restore(conflict, loser.rev))
                    }),
                KeyCode::Char('d') => ReviewKey::Choose(Choice::dismiss(conflict)),
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.stage = Stage::Conflicts;
                    ReviewKey::Stay
                }
                _ => ReviewKey::Stay,
            },
        }
    }

    /// Drops the conflict on `target` once its choice was requested, and
    /// returns how many are left.
    pub(crate) fn resolved(&mut self, target: &Target) -> usize {
        self.conflicts.retain(|conflict| &conflict.target != target);
        self.selected = self.selected.min(self.conflicts.len().saturating_sub(1));
        self.stage = Stage::Conflicts;
        self.conflicts.len()
    }

    /// The key hints for the current list.
    #[must_use]
    pub(crate) fn hints(&self) -> &'static str {
        match self.stage {
            Stage::Conflicts if self.conflicts.is_empty() => " Esc closes ",
            Stage::Conflicts => " j/k move · ↵ versions · r restore · d keep current · Esc closes ",
            Stage::Versions { .. } => " j/k move · ↵ restore · d keep current · Esc back ",
        }
    }

    /// The overlay's lines, times shown in `zone`.
    #[must_use]
    pub(crate) fn lines<Tz: TimeZone>(&self, zone: &Tz) -> Vec<ReviewLine>
    where
        Tz::Offset: Display,
    {
        let theme = Theme::dark(false);
        let plain = |text: String| ReviewLine {
            text,
            selected: false,
        };
        let mut lines = Vec::new();
        if let Some(notice) = &self.notice {
            lines.push(plain(notice.clone()));
            lines.push(plain(String::new()));
        }
        if self.conflicts.is_empty() {
            lines.push(plain(format!("No sync conflicts in {}.", self.workspace)));
            return lines;
        }
        lines.extend(self.list_lines(zone, theme));
        lines
    }

    fn list_lines<Tz: TimeZone>(&self, zone: &Tz, theme: Theme) -> Vec<ReviewLine>
    where
        Tz::Offset: Display,
    {
        let plain = |text: String| ReviewLine {
            text,
            selected: false,
        };
        match self.stage {
            Stage::Conflicts => {
                let mut lines = vec![
                    plain(format!(
                        "{} in {}",
                        count(self.conflicts.len() as u64, "sync conflict"),
                        self.workspace
                    )),
                    plain(
                        "The newest version is current everywhere; the others stay restorable."
                            .to_owned(),
                    ),
                    plain(String::new()),
                ];
                for (n, conflict) in self.conflicts.iter().enumerate() {
                    lines.push(ReviewLine {
                        text: format!(
                            "{} ({})",
                            label(&conflict.target),
                            count(conflict.losers.len() as u64, "other version")
                        ),
                        selected: n == self.selected,
                    });
                }
                lines
            }
            Stage::Versions { selected } => {
                let conflict = &self.conflicts[self.selected];
                let mut lines = vec![
                    plain(label(&conflict.target)),
                    plain(String::new()),
                    plain(version_line(
                        &conflict.target,
                        &conflict.winner,
                        true,
                        self.own,
                        zone,
                        theme,
                    )),
                ];
                for (n, loser) in conflict.losers.iter().enumerate() {
                    lines.push(ReviewLine {
                        text: version_line(&conflict.target, loser, false, self.own, zone, theme),
                        selected: n == selected,
                    });
                }
                lines
            }
        }
    }
}

/// What `choice` does, as the overlay narrates it.
fn doing(choice: &Choice) -> String {
    let what = label(choice.target());
    match choice {
        Choice::Restore { revision, .. } => {
            format!("Restoring {what} to version {}", short(*revision))
        }
        Choice::Dismiss { .. } => format!("Keeping the current version of {what}"),
    }
}

/// The first line to show so line `selected` is visible in `visible` rows.
/// Pure.
#[must_use]
pub(crate) const fn scroll_offset(selected: usize, visible: usize) -> usize {
    if visible == 0 {
        selected
    } else {
        selected.saturating_sub(visible - 1)
    }
}

/// The next or previous index among `len`, wrapping.
const fn step(index: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        0
    } else if forward {
        (index + 1) % len
    } else {
        (index + len - 1) % len
    }
}

#[cfg(test)]
mod tests;
