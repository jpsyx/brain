//! `brain server release`.

use std::io::{IsTerminal as _, Write};

use anyhow::{Context as _, Result};

use crate::agent::AgentKind;
use crate::ownership::handle::Home;
use crate::ownership::release::{Reason, Released, StuckSession, Target, address};
use crate::startup_migration::live;
use crate::theme::Theme;

/// This computer, for the commands that work on all of it.
pub(super) fn computer() -> Result<Home> {
    Home::new(crate::startup_migration::home_dir()?, live::lock_held)
        .context("Brain could not tell when this computer started")
}

/// Asks a person. `None` and an error both mean that nobody could be asked.
type Ask<'a> = &'a mut dyn FnMut(&str) -> Result<Option<String>>;

fn answer(ask: Ask<'_>, question: &str) -> Option<String> {
    ask(question).unwrap_or_else(|error| {
        crate::logging::log(format!("server release could not ask: {error:#}"));
        None
    })
}

/// Returns the exit code.
pub(crate) fn run(frontend: Option<AgentKind>, session_id: Option<&str>, yes: bool) -> Result<u8> {
    let terminal = std::io::stdin().is_terminal();
    let mut ask = |question: &str| {
        if terminal {
            crate::command::configuration::prompt_tty_line(question)
        } else {
            Ok(None)
        }
    };
    let computer = computer()?;
    let mut out = std::io::stdout().lock();
    let mut command = Command {
        computer: &computer,
        yes,
        ask: terminal.then_some(&mut ask),
        out: &mut out,
        theme: Theme::active(),
    };
    match frontend.zip(session_id) {
        Some((frontend, id)) => command.clear(&Target::parse(frontend, id)),
        None => command.choose(),
    }
}

struct Command<'a> {
    computer: &'a Home,
    yes: bool,
    ask: Option<Ask<'a>>,
    out: &'a mut dyn Write,
    theme: Theme,
}

impl Command<'_> {
    fn choose(&mut self) -> Result<u8> {
        let (sessions, theme) = (self.computer.stuck()?, self.theme);
        if sessions.is_empty() {
            writeln!(self.out, "{}", Released::NothingThere.message())?;
            return Ok(0);
        }
        writeln!(self.out, "{}", theme.warning("Needs attention"))?;
        for (index, session) in sessions.iter().enumerate() {
            writeln!(
                self.out,
                "{:>3}. {}  {}\n     {}",
                index + 1,
                theme.value(&session.workspace),
                session.address,
                session.reason.text(),
            )?;
            if self.ask.is_none() {
                let command = format!("brain server release {}", session.address);
                writeln!(self.out, "     {}", theme.accent(&command))?;
            }
        }
        let Some(ask) = &mut self.ask else {
            return Ok(2);
        };
        let question = theme.prompt("Clear which one? Number, or Enter to leave: ");
        loop {
            let Some(answer) = answer(*ask, &question) else {
                return self.could_not_ask(&sessions);
            };
            if answer.trim().is_empty() {
                writeln!(self.out, "{}", Released::Declined.message())?;
                return Ok(0);
            }
            let number = answer.trim().parse::<usize>().ok();
            if let Some(session) = number.and_then(|n| sessions.get(n.checked_sub(1)?)) {
                let target = session.target.clone();
                return self.clear(&target);
            }
            writeln!(self.out, "Type a number from 1 to {}.", sessions.len())?;
        }
    }

    /// Print what works without a question: `--yes` where an agent runs.
    fn could_not_ask(&mut self, sessions: &[StuckSession]) -> Result<u8> {
        let text = "Brain could not ask which one. To clear one, run:";
        writeln!(self.out, "{text}")?;
        for session in sessions {
            let yes = if session.reason == Reason::AgentRunning {
                " --yes"
            } else {
                ""
            };
            let command = format!("brain server release {}{yes}", session.address);
            writeln!(self.out, "  {}", self.theme.accent(&command))?;
        }
        Ok(2)
    }

    fn clear(&mut self, target: &Target) -> Result<u8> {
        let (yes, theme, ask, out) = (self.yes, self.theme, &mut self.ask, &mut self.out);
        let mut nobody_to_ask = None;
        let released = self.computer.release(target, &mut |owner| {
            let agreed = if yes {
                Some(true)
            } else {
                let question = theme.prompt(&format!(
                    "The {} agent of {} is still running. Stop it and clear its \
                     conversation? [y/N] ",
                    owner.launch.frontend.as_str(),
                    owner.tui.workspace_name,
                ));
                ask.as_mut()
                    .and_then(|ask| answer(*ask, &question))
                    .map(|answer| is_yes(&answer))
            };
            if agreed.is_none() {
                nobody_to_ask = Some(address(owner));
            }
            let agreed = agreed == Some(true);
            if agreed {
                let _ = writeln!(out, "{}", theme.muted("Stopping the agent..."));
            }
            agreed
        })?;
        if let Some(address) = nobody_to_ask {
            let command = format!("brain server release {address} --yes");
            writeln!(self.out, "Its agent is still running. To stop it, run:")?;
            writeln!(self.out, "  {}", theme.accent(&command))?;
            return Ok(2);
        }
        let message = released.message();
        let message = match &released {
            Released::Cleared => theme.success(&message),
            other if other.exit_code() == 0 => message,
            _ => theme.warning(&message),
        };
        writeln!(self.out, "{message}")?;
        Ok(released.exit_code())
    }
}

fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
