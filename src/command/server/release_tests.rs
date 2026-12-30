use std::path::Path;

use super::*;
use crate::ownership::model::SessionRole;
use crate::ownership::schema::ownership_dir;
use crate::ownership::test_support as owned;

/// Runs the command. `answers` is what a person types, or `None` without a
/// terminal.
fn run_with(
    home: &Path,
    target: Option<&str>,
    yes: bool,
    answers: Option<&[&str]>,
) -> (u8, String) {
    let mut answers = answers.map(|answers| answers.iter().copied());
    let terminal = answers.is_some();
    let mut ask = |_: &str| Ok(answers.as_mut().and_then(Iterator::next).map(str::to_owned));
    run_asking(
        home,
        target,
        yes,
        if terminal { Some(&mut ask) } else { None },
    )
}

fn run_asking(
    home: &Path,
    target: Option<&str>,
    yes: bool,
    mut ask: Option<Ask<'_>>,
) -> (u8, String) {
    let computer = owned::computer(home);
    let terminal = ask.is_some();
    let mut ask = |question: &str| ask.as_mut().unwrap()(question);
    let mut out = Vec::new();
    let mut command = Command {
        computer: &computer,
        yes,
        ask: if terminal { Some(&mut ask) } else { None },
        out: &mut out,
        theme: Theme::dark(false),
    };
    let code = match target {
        Some(id) => command.clear(&Target::parse(AgentKind::Codex, id)),
        None => command.choose(),
    }
    .unwrap();
    (code, String::from_utf8(out).unwrap())
}

/// An ended TUI of `family` whose agent still runs conversation `a`.
fn leftover(home: &Path) -> owned::Guarded {
    let mut lease = owned::ended(home, "family")
        .claim(owned::identity("one", "a", SessionRole::Main))
        .unwrap();
    owned::Guarded::start(home, &mut lease, "one")
}

#[test]
fn with_nothing_to_clear_it_says_so_and_creates_nothing() {
    let home = tempfile::tempdir().unwrap();
    for answers in [None, Some(&["1"][..])] {
        assert_eq!(
            run_with(home.path(), None, false, answers),
            (0, "Nothing to clear.\n".to_owned())
        );
    }
    assert!(!ownership_dir(home.path()).exists());
    assert!(!home.path().join(".config").exists());
}

#[test]
fn without_a_terminal_it_prints_the_exact_commands_and_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    assert_eq!(
        run_with(home.path(), None, false, None),
        (
            2,
            "\
Needs attention
  1. family  codex a
     Its TUI ended and its agent is still running.
     brain server release codex a
"
            .to_owned()
        )
    );
    assert_eq!(
        run_with(home.path(), Some("a"), false, None),
        (
            2,
            "Its agent is still running. To stop it, run:\n  brain server release codex a --yes\n"
                .to_owned()
        )
    );
    assert!(agent.is_running());
}

#[test]
fn a_person_chooses_one_and_agrees() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    let (code, text) = run_with(home.path(), None, false, Some(&["1", "no"]));
    assert_eq!(code, 0);
    assert!(text.ends_with("Nothing changed.\n"), "{text}");
    assert!(agent.is_running());

    let (code, text) = run_with(home.path(), None, false, Some(&["7", "1", "y"]));
    assert_eq!(code, 0);
    assert!(!agent.is_running());
    assert!(
        text.ends_with(
            "Type a number from 1 to 1.\nStopping the agent...\n\
             Cleared. The conversation can be opened again.\n"
        ),
        "{text}"
    );
    assert_eq!(run_with(home.path(), None, false, None).0, 0);
}

#[test]
fn yes_skips_the_question_and_never_overrides_a_refusal() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    assert_eq!(run_with(home.path(), Some("a"), true, None).0, 0);
    assert!(!agent.is_running());

    owned::ended(home.path(), "family")
        .claim(owned::identity("two", "b", SessionRole::Main))
        .unwrap()
        .mark_spawning()
        .unwrap();
    let (code, text) = run_with(home.path(), Some("b"), true, None);
    assert_eq!(code, 1);
    assert!(text.contains("Restart this computer"), "{text}");
    assert_eq!(run_with(home.path(), None, true, None).0, 2);
}

#[test]
fn a_prompt_that_cannot_ask_changes_nothing_and_prints_the_command_that_works() {
    let home = tempfile::tempdir().unwrap();
    let agent = leftover(home.path());
    let stop =
        "Its agent is still running. To stop it, run:\n  brain server release codex a --yes\n";
    for broken in [false, true] {
        let no_answer = || {
            if broken {
                Err(anyhow::anyhow!("reading /dev/tty failed"))
            } else {
                Ok(None)
            }
        };
        assert_eq!(
            run_asking(home.path(), Some("a"), false, Some(&mut |_| no_answer())),
            (2, stop.to_owned())
        );
        assert_eq!(
            run_asking(home.path(), None, false, Some(&mut |_| no_answer())),
            (
                2,
                "\
Needs attention
  1. family  codex a
     Its TUI ended and its agent is still running.
Brain could not ask which one. To clear one, run:
  brain server release codex a --yes
"
                .to_owned()
            )
        );
        // It answers the list and not the question about the agent.
        let mut first = Some("1".to_owned());
        let (code, text) = run_asking(
            home.path(),
            None,
            false,
            Some(&mut |_| {
                first
                    .take()
                    .map_or_else(no_answer, |answer| Ok(Some(answer)))
            }),
        );
        assert_eq!(code, 2);
        assert!(text.ends_with(stop), "{text}");
        assert!(agent.is_running());
    }
}

#[test]
fn a_list_that_cannot_ask_adds_yes_only_where_an_agent_runs() {
    let home = tempfile::tempdir().unwrap();
    owned::ended(home.path(), "family")
        .claim(owned::identity("two", "b", SessionRole::Main))
        .unwrap()
        .mark_spawning()
        .unwrap();
    let (code, text) = run_asking(home.path(), None, false, Some(&mut |_| Ok(None)));
    assert_eq!(code, 2);
    assert!(
        text.ends_with("\n  brain server release codex b\n"),
        "{text}"
    );
}
