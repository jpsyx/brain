//! `brain search`: find notes by content and by path, without the TUI.
//!
//! The walk, the matching, and the order are `crate::search`. This shell
//! resolves the terms (asking a person on a terminal when none were given),
//! runs the search, and prints grouped, themed rows or the JSON report.

use std::io::IsTerminal as _;
use std::path::Path;

use anyhow::{Result, bail};

use crate::cli::NotesSearchArgs;
use crate::search::{Bucket, Hit, Query, Report};
use crate::theme::Theme;
use crate::workspace::CommandContext;

const USAGE: &str = "brain search needs at least one term: \
                     brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...";

pub fn run(args: &NotesSearchArgs, context: &CommandContext) -> Result<()> {
    let theme = Theme::active();
    let query = resolve_query(&args.terms, std::io::stdin().is_terminal(), || {
        crate::command::prompt_tty_line(&theme.prompt("search for: "))
    })?;
    eprintln!(
        "{}",
        narration_line(&args.buckets, context.workspace.root(), theme)
    );
    let report = crate::search::run(context.workspace.root(), &query, &args.buckets, args.limit);
    if args.json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        eprint!("{}", render(&report, theme));
    }
    Ok(())
}

/// The terms given, or on a terminal the ones a person types when asked.
/// Off a terminal, or with a blank answer, it is the usage error.
fn resolve_query(
    given: &[String],
    interactive: bool,
    ask: impl FnOnce() -> Result<Option<String>>,
) -> Result<Query> {
    if let Some(query) = Query::parse(given) {
        return Ok(query);
    }
    if interactive
        && let Some(answer) = ask()?
        && let Some(query) = Query::parse(&[answer])
    {
        return Ok(query);
    }
    bail!("{USAGE}")
}

/// The one progress line printed before the walk starts.
fn narration_line(buckets: &[Bucket], root: &Path, theme: Theme) -> String {
    let names = Bucket::selected(buckets)
        .iter()
        .map(|bucket| bucket.label())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{} {} {} {}",
        theme.muted("Searching"),
        theme.accent(&names),
        theme.muted("under"),
        theme.value(&format!("{}.", root.display()))
    )
}

/// A note line with control characters (ESC included) dropped.
fn printable(text: &str) -> String {
    text.chars()
        .filter(|character| !character.is_control())
        .collect()
}

fn render(report: &Report, theme: Theme) -> String {
    use std::fmt::Write as _;

    if report.total == 0 {
        return format!(
            "{}\n",
            theme.muted(&format!("No notes match \"{}\".", report.query))
        );
    }
    let mut out = format!(
        "{}\n",
        theme.heading(&format!(
            "{} {} for \"{}\"",
            report.total,
            if report.total == 1 { "hit" } else { "hits" },
            report.query
        ))
    );
    let mut current_bucket = None;
    for hit in &report.hits {
        if current_bucket != Some(hit.bucket) {
            current_bucket = Some(hit.bucket);
            let _ = writeln!(out, "{}", theme.info(hit.bucket.label()));
        }
        let _ = writeln!(out, "{}", hit_line(hit, theme));
    }
    if report.truncated {
        let _ = writeln!(out, "{}", truncation_footer(report, theme));
    }
    out
}

fn hit_line(hit: &Hit, theme: Theme) -> String {
    if let (Some(line), Some(text)) = (hit.line, &hit.text) {
        format!(
            "  {}  {}",
            theme.accent(&format!("{}:{line}", hit.path)),
            theme.value(&printable(text))
        )
    } else {
        format!(
            "  {}  {}",
            theme.accent(&hit.path),
            theme.muted("(path match)")
        )
    }
}

fn truncation_footer(report: &Report, theme: Theme) -> String {
    theme.muted(&format!(
        "showing {} of {}; add a word, narrow with --in, or raise --limit",
        report.hits.len(),
        report.total
    ))
}

#[cfg(test)]
mod tests {
    use super::{narration_line, render, resolve_query};
    use crate::search::{Bucket, Hit, Report};
    use crate::theme::Theme;
    use crate::workspace::{BootstrapPolicy, Invocation, bootstrap_policy, invocation_for};

    fn report(total: usize, hits: Vec<Hit>) -> Report {
        Report {
            query: "oil change".to_owned(),
            total,
            truncated: total > hits.len(),
            hits,
        }
    }

    fn line_hit() -> Hit {
        Hit {
            path: "areas/home/car-maintenance.md".to_owned(),
            line: Some(4),
            text: Some("| 2026-09-14 | Oil change |".to_owned()),
            bucket: Bucket::Areas,
        }
    }

    fn path_hit() -> Hit {
        Hit {
            path: "resources/cars/oil-change-intervals/notes.md".to_owned(),
            line: None,
            text: None,
            bucket: Bucket::Resources,
        }
    }

    #[test]
    fn search_parses_terms_buckets_limit_and_json() {
        let cli = crate::cli::try_parse_from([
            "brain", "search", "oil", "change", "--in", "areas", "--in", "archive", "--limit", "5",
            "--json",
        ])
        .expect("parse");
        let Some(crate::cli::Cmd::Search(args)) = &cli.command else {
            panic!("expected brain search");
        };
        assert_eq!(args.terms, ["oil", "change"]);
        assert_eq!(args.buckets, [Bucket::Areas, Bucket::Archive]);
        assert_eq!(args.limit, 5);
        assert!(args.json);
        assert_eq!(invocation_for(&cli), Invocation::Search);
    }

    #[test]
    fn search_runs_against_a_ready_workspace() {
        assert_eq!(
            bootstrap_policy(Invocation::Search),
            BootstrapPolicy::ReadyWorkspace
        );
    }

    #[test]
    fn narration_names_every_bucket_and_the_root_by_default() {
        assert_eq!(
            narration_line(&[], std::path::Path::new("/brain"), Theme::dark(false)),
            "Searching projects, areas, resources, capture, scratch, archive under /brain."
        );
    }

    #[test]
    fn narration_names_only_the_selected_buckets() {
        assert_eq!(
            narration_line(
                &[Bucket::Areas, Bucket::Archive],
                std::path::Path::new("/brain"),
                Theme::dark(false)
            ),
            "Searching areas, archive under /brain."
        );
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        let mut hit = line_hit();
        hit.text = Some("evil\u{1b}[2Jtext\u{7}\tend".to_owned());
        let out = render(&report(1, vec![hit]), Theme::dark(false));
        assert!(!out.contains('\u{1b}') && !out.contains('\u{7}'), "{out:?}");
        assert!(out.contains("evil[2Jtext"), "{out:?}");
    }

    #[test]
    fn one_hit_is_singular() {
        let out = render(&report(1, vec![line_hit()]), Theme::dark(false));
        assert!(out.starts_with("1 hit for \"oil change\"\n"), "{out}");
    }

    #[test]
    fn the_limit_defaults_to_fifty_and_refuses_zero() {
        let cli = crate::cli::try_parse_from(["brain", "search", "oil"]).expect("parse");
        let Some(crate::cli::Cmd::Search(args)) = &cli.command else {
            panic!("expected brain search");
        };
        assert_eq!(args.limit, crate::search::DEFAULT_LIMIT);
        assert_eq!(crate::search::DEFAULT_LIMIT, 50);
        assert!(crate::cli::try_parse_from(["brain", "search", "oil", "--limit", "0"]).is_err());
    }

    #[test]
    fn no_terms_still_parses_so_the_command_can_ask() {
        let cli = crate::cli::try_parse_from(["brain", "search"]).expect("parse");
        let Some(crate::cli::Cmd::Search(args)) = &cli.command else {
            panic!("expected brain search");
        };
        assert_eq!(args.terms, Vec::<String>::new());
    }

    #[test]
    fn given_terms_are_used_without_asking() {
        let query = resolve_query(&["oil".to_owned(), "change".to_owned()], true, || {
            panic!("must not ask")
        })
        .expect("a query");
        assert_eq!(query.text(), "oil change");
    }

    #[test]
    fn a_terminal_with_no_terms_asks_for_them() {
        let query =
            resolve_query(&[], true, || Ok(Some("oil change\n".to_owned()))).expect("a query");
        assert_eq!(query.text(), "oil change");
    }

    #[test]
    fn no_terms_off_a_terminal_or_a_blank_answer_errors_with_the_usage() {
        let off_terminal = resolve_query(&[], false, || panic!("must not ask"))
            .expect_err("no terms")
            .to_string();
        assert!(
            off_terminal.contains("brain search <terms...>"),
            "{off_terminal}"
        );
        assert!(resolve_query(&[], true, || Ok(Some("   \n".to_owned()))).is_err());
        assert!(resolve_query(&[], true, || Ok(None)).is_err());
    }

    #[test]
    fn hits_print_grouped_by_bucket_with_path_line_and_text() {
        assert_eq!(
            render(&report(2, vec![line_hit(), path_hit()]), Theme::dark(false)),
            concat!(
                "2 hits for \"oil change\"\n",
                "areas\n",
                "  areas/home/car-maintenance.md:4  | 2026-09-14 | Oil change |\n",
                "resources\n",
                "  resources/cars/oil-change-intervals/notes.md  (path match)\n",
            )
        );
    }

    #[test]
    fn a_truncated_report_says_how_many_were_left_out() {
        let out = render(&report(3, vec![line_hit()]), Theme::dark(false));
        assert!(out.starts_with("3 hits for \"oil change\"\n"), "{out}");
        assert!(out.contains("showing 1 of 3"), "{out}");
    }

    #[test]
    fn no_hits_says_so() {
        assert_eq!(
            render(&report(0, Vec::new()), Theme::dark(false)),
            "No notes match \"oil change\".\n"
        );
    }
}
