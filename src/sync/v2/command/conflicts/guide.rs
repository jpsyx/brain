//! The guided picker of the conflict commands (plan unit M5.3): a thin
//! `/dev/tty` shell over the pure answer parsers at the end, used only when
//! stdin is a terminal. Every value it asks for also has a flag.

use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anyhow::Result;
use brain_sync::{Conflict, ReplicaId, RevisionId};

use super::select::Choice;
use super::view::{label, version_line, write_conflict};
use crate::theme::Theme;

/// True when there is a person at a terminal to ask.
#[must_use]
pub fn interactive() -> bool {
    std::io::stdin().is_terminal()
}

/// Asks on the terminal.
pub struct Guide {
    pub theme: Theme,
    pub own: Option<ReplicaId>,
}

impl Guide {
    /// Picks one of `conflicts`; `None` when cancelled.
    ///
    /// # Errors
    ///
    /// When the terminal cannot be read.
    pub fn conflict<'a>(&self, conflicts: &[&'a Conflict]) -> Result<Option<&'a Conflict>> {
        let mut out = format!("{}\n", self.theme.heading("Open sync conflicts"));
        for (n, conflict) in conflicts.iter().enumerate() {
            let _ = writeln!(
                out,
                "  {} {}",
                self.theme.accent(&format!("{}.", n + 1)),
                self.theme.value(&label(&conflict.target))
            );
        }
        eprint!("{out}");
        let answer = self.ask("Pick a conflict by number (empty to cancel)")?;
        Ok(number(&answer, conflicts.len()).map(|n| conflicts[n]))
    }

    /// Picks the version of `conflict` to restore; `None` when cancelled.
    ///
    /// # Errors
    ///
    /// When the terminal cannot be read.
    pub fn version(&self, conflict: &Conflict) -> Result<Option<RevisionId>> {
        let mut out = format!(
            "{}\n    {}\n",
            self.theme.heading(&label(&conflict.target)),
            version_line(
                &conflict.target,
                &conflict.winner,
                true,
                self.own,
                &chrono::Local,
                self.theme
            )
        );
        for (n, loser) in conflict.losers.iter().enumerate() {
            let _ = writeln!(
                out,
                "  {} {}",
                self.theme.accent(&format!("{}.", n + 1)),
                version_line(
                    &conflict.target,
                    loser,
                    false,
                    self.own,
                    &chrono::Local,
                    self.theme
                )
            );
        }
        eprint!("{out}");
        let answer = self.ask("Pick the version to restore by number (empty to cancel)")?;
        Ok(number(&answer, conflict.losers.len()).map(|n| conflict.losers[n].rev))
    }

    /// Asks a yes or no question; anything but yes is no.
    ///
    /// # Errors
    ///
    /// When the terminal cannot be read.
    pub fn confirm(&self, question: &str) -> Result<bool> {
        Ok(yes(&self.ask(&format!("{question} [y/N]"))?))
    }

    /// Walks every conflict, offering restore or dismiss. Returns the
    /// choices made, up to a quit.
    ///
    /// # Errors
    ///
    /// When the terminal cannot be read.
    pub fn walk(&self, conflicts: &[Conflict]) -> Result<Vec<Choice>> {
        let mut choices = Vec::new();
        for (n, conflict) in conflicts.iter().enumerate() {
            let mut out = format!(
                "{}\n",
                self.theme
                    .muted(&format!("Conflict {} of {}", n + 1, conflicts.len()))
            );
            write_conflict(&mut out, conflict, self.own, &chrono::Local, self.theme);
            eprint!("{out}");
            let action = loop {
                let answer = self
                    .ask("[r]estore another version, [d]ismiss (keep current), [s]kip, [q]uit")?;
                if let Some(action) = action(&answer) {
                    break action;
                }
                eprintln!("{}", self.theme.warning("Answer r, d, s or q."));
            };
            match action {
                Action::Restore => {
                    let picked = match conflict.losers.as_slice() {
                        [only] => Some(only.rev),
                        _ => self.version(conflict)?,
                    };
                    if let Some(revision) = picked {
                        choices.push(Choice::Restore(conflict.target.clone(), revision));
                    }
                }
                Action::Dismiss => choices.push(Choice::Dismiss(conflict.target.clone())),
                Action::Skip => {}
                Action::Quit => break,
            }
        }
        Ok(choices)
    }

    fn ask(&self, question: &str) -> Result<String> {
        crate::sync::setup::prompt(&self.theme.prompt(question), "")
    }
}

/// What to do with one conflict in the walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Restore,
    Dismiss,
    Skip,
    Quit,
}

/// The action an answer names, by its first letter or whole word.
#[must_use]
pub fn action(answer: &str) -> Option<Action> {
    match answer.trim().to_ascii_lowercase().as_str() {
        "r" | "restore" => Some(Action::Restore),
        "d" | "dismiss" => Some(Action::Dismiss),
        "s" | "skip" | "" => Some(Action::Skip),
        "q" | "quit" => Some(Action::Quit),
        _ => None,
    }
}

/// The zero-based index a one-based answer names among `len` items.
#[must_use]
pub fn number(answer: &str, len: usize) -> Option<usize> {
    answer
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=len).contains(n))
        .map(|n| n - 1)
}

/// True for `y` or `yes`, in any case.
#[must_use]
pub fn yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests;
