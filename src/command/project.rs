//! `brain project` — dispatch, output, and the reindex every mutation owes.
//!
//! A `.METADATA.json` the lookup CSV does not know about is the most common way
//! this tree drifts from itself, so each mutation rebuilds the project lookup
//! before it reports.

use anyhow::Result;
use chrono::Local;

use crate::cli::{ProjectAction, ProjectArgs, ProjectListArgs};
use crate::project::list::ProjectList;
use crate::project::scan::ProjectRecord;
use crate::project::{self, Change, Report};
use crate::theme::Theme;
use crate::workspace::CommandContext;

pub fn run(args: &ProjectArgs, context: &CommandContext) -> Result<()> {
    match &args.action {
        ProjectAction::List(list) => run_list(list, context),
        ProjectAction::New(new) => run_new(new, context),
        ProjectAction::Set(set) => run_set(set, context),
        ProjectAction::Archive(slug) => run_archive(slug, context),
        ProjectAction::Show(show) => run_show(show, context),
    }
}

fn run_new(new: &crate::cli::ProjectNewArgs, context: &CommandContext) -> Result<()> {
    let root = context.workspace.root();
    let owner = crate::tasks::store_lock::TaskStoreOwner::acquire(&context.workspace)?;
    let theme = Theme::active();
    let created = project::create(
        root,
        &new.slug,
        &new.title,
        &new.status,
        &new.priority,
        &new.due,
        &new.description,
    )?;
    reindex_projects(context, &owner)?;
    eprint!(
        "{}",
        render_created(
            &created.slug,
            &created.directory.display().to_string(),
            theme
        )
    );
    Ok(())
}

fn run_set(set: &crate::cli::ProjectSetArgs, context: &CommandContext) -> Result<()> {
    let root = context.workspace.root();
    let owner = crate::tasks::store_lock::TaskStoreOwner::acquire(&context.workspace)?;
    let theme = Theme::active();
    let (located, changes) = project::set(
        root,
        &set.slug,
        set.title.as_deref(),
        set.status.as_deref(),
        set.priority.as_deref(),
        set.due.as_deref(),
    )?;
    if !changes.is_empty() {
        reindex_projects(context, &owner)?;
    }
    eprint!("{}", render_changes(&located.slug, &changes, theme));
    Ok(())
}

fn run_archive(slug: &crate::cli::ProjectSlugArgs, context: &CommandContext) -> Result<()> {
    let root = context.workspace.root();
    let owner = crate::tasks::store_lock::TaskStoreOwner::acquire(&context.workspace)?;
    let theme = Theme::active();
    let located = project::archive(root, &slug.slug)?;
    reindex_projects(context, &owner)?;
    eprintln!(
        "{} {}  {}",
        theme.success("archived:"),
        theme.accent(&located.slug),
        theme.muted(&located.relative)
    );
    Ok(())
}

fn run_show(show: &crate::cli::ProjectShowArgs, context: &CommandContext) -> Result<()> {
    let root = context.workspace.root();
    let _owner = crate::tasks::store_lock::TaskStoreOwner::acquire(&context.workspace)?;
    let theme = Theme::active();
    let report = project::show(root, &show.slug, Local::now().date_naive())?;
    if show.json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        eprint!("{}", render_report(&report, theme));
    }
    Ok(())
}

/// Rebuild `projects-lookup.csv` so it mirrors what just changed on disk.
fn reindex_projects(
    context: &CommandContext,
    owner: &crate::tasks::store_lock::TaskStoreOwner,
) -> Result<()> {
    crate::reindex::run_owned(&context.workspace, true, false, false, owner)
}

/// `brain project list`. It writes nothing, so it takes no lock.
fn run_list(args: &ProjectListArgs, context: &CommandContext) -> Result<()> {
    let statuses = project::list::parse_statuses(&args.statuses)?;
    let found = project::scan::scan(context.workspace.root(), args.archived)?;
    let theme = Theme::active();
    eprint!("{}", render_unreadable(&found.unreadable, theme));
    let listed = project::list::list(found.records, &statuses);
    if args.json {
        println!("{}", serde_json::to_string(&listed)?);
    } else {
        eprint!("{}", render_list(&listed, theme));
    }
    Ok(())
}

fn render_unreadable(paths: &[String], theme: Theme) -> String {
    use std::fmt::Write as _;

    let mut out = String::new();
    for path in paths {
        let _ = writeln!(
            out,
            "{} {}  {}",
            theme.warning("skipped:"),
            theme.value(path),
            theme.muted("(unreadable)")
        );
    }
    out
}

fn shown_status(status: &str) -> &str {
    if status.is_empty() { "(none)" } else { status }
}

fn column_width<'a>(values: impl Iterator<Item = &'a str>) -> usize {
    values.map(|value| value.chars().count()).max().unwrap_or(0)
}

struct ListColumns {
    slug: usize,
    status: usize,
    priority: usize,
}

impl ListColumns {
    fn of(projects: &[ProjectRecord]) -> Self {
        Self {
            slug: column_width(projects.iter().map(|project| project.slug.as_str())),
            status: column_width(projects.iter().map(|project| shown_status(&project.status))),
            priority: column_width(projects.iter().map(|project| project.priority.as_str())),
        }
    }
}

fn render_list(listed: &ProjectList, theme: Theme) -> String {
    use std::fmt::Write as _;

    if listed.projects.is_empty() {
        return format!("{}\n", theme.muted("No projects match."));
    }
    let tally = listed
        .by_status
        .iter()
        .map(|(status, count)| format!("{} {count}", shown_status(status)))
        .collect::<Vec<_>>()
        .join(", ");
    let mut out = format!(
        "{}  {}\n",
        theme.heading(&format!(
            "Projects: {} total, {} open",
            listed.total, listed.open
        )),
        theme.muted(&format!("({tally})"))
    );
    let columns = ListColumns::of(&listed.projects);
    for project in &listed.projects {
        let _ = writeln!(out, "{}", project_row(project, &columns, theme));
    }
    out
}

fn project_row(project: &ProjectRecord, columns: &ListColumns, theme: Theme) -> String {
    let archived = if project.archived {
        format!("  {}", theme.muted("(archived)"))
    } else {
        String::new()
    };
    format!(
        "  {}  {}  {}  {}  {}{archived}",
        theme.accent(&format!("{:<width$}", project.slug, width = columns.slug)),
        theme.muted(&format!(
            "{:<width$}",
            shown_status(&project.status),
            width = columns.status
        )),
        theme.value(&format!(
            "{:<width$}",
            project.priority,
            width = columns.priority
        )),
        theme.muted(&format!("due {:<10}", project.due)),
        theme.value(&project.title)
    )
}

fn render_created(slug: &str, directory: &str, theme: Theme) -> String {
    format!(
        "{} {}\n  {}\n",
        theme.success("created:"),
        theme.accent(slug),
        theme.muted(directory)
    )
}

fn render_changes(slug: &str, changes: &[Change], theme: Theme) -> String {
    use std::fmt::Write as _;

    if changes.is_empty() {
        return format!(
            "{} {}  {}\n",
            theme.info("unchanged:"),
            theme.accent(slug),
            theme.muted("(already had those values)")
        );
    }
    let mut out = format!("{} {}\n", theme.success("updated:"), theme.accent(slug));
    for change in changes {
        let _ = writeln!(
            out,
            "  {} {} → {}",
            theme.muted(&format!("{}:", change.field)),
            theme.muted(&change.before),
            theme.value(&change.after)
        );
    }
    out
}

fn render_report(report: &Report, theme: Theme) -> String {
    use std::fmt::Write as _;

    let mut out = format!(
        "{} {}\n  {} {}\n  {} {}  {}  {}\n",
        theme.heading(&report.title),
        theme.muted(&format!("({})", report.slug)),
        theme.muted("directory:"),
        theme.value(&report.directory),
        theme.muted("status:"),
        theme.value(&report.status),
        theme.value(&report.priority),
        theme.muted(&format!("due {}", report.due))
    );
    let _ = writeln!(
        out,
        "  {} {} open, {} ignored",
        theme.muted("tasks:"),
        theme.value(&report.open_tasks.len().to_string()),
        theme.value(&report.ignored_tasks.len().to_string())
    );
    if report.died_quietly {
        let _ = writeln!(
            out,
            "  {}",
            theme.warning(&format!(
                "all {} open task(s) have been ignored for weeks — this project \
                 probably stopped rather than finished",
                report.open_tasks.len()
            ))
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{render_changes, render_created, render_list, render_report, render_unreadable};
    use crate::project::scan::ProjectRecord;
    use crate::project::{Change, Report};
    use crate::theme::Theme;

    fn plain() -> Theme {
        Theme::dark(false)
    }

    fn report(open: usize, ignored: usize) -> Report {
        Report {
            slug: "work__apply".to_owned(),
            directory: "projects/work__apply".to_owned(),
            archived: false,
            title: "Apply".to_owned(),
            status: "in-progress".to_owned(),
            priority: "p1".to_owned(),
            due: "none".to_owned(),
            open_tasks: (0..open).map(|n| format!("T{n}")).collect(),
            ignored_tasks: (0..ignored).map(|n| format!("T{n}")).collect(),
            died_quietly: open > 0 && open == ignored,
        }
    }

    #[test]
    fn a_new_project_reports_where_it_landed() {
        let out = render_created("work__apply", "/b/projects/work__apply", plain());
        assert!(out.contains("created: work__apply"), "{out}");
        assert!(out.contains("/b/projects/work__apply"), "{out}");
    }

    #[test]
    fn a_no_op_set_says_so_rather_than_claiming_an_update() {
        let out = render_changes("work__apply", &[], plain());
        assert!(out.contains("unchanged: work__apply"), "{out}");
    }

    #[test]
    fn a_set_lists_each_field_that_moved() {
        let changes = [Change {
            field: "status",
            before: "in-progress".to_owned(),
            after: "done".to_owned(),
        }];
        let out = render_changes("work__apply", &changes, plain());
        assert!(out.contains("status: in-progress → done"), "{out}");
    }

    #[test]
    fn a_project_that_died_quietly_is_called_out() {
        let out = render_report(&report(3, 3), plain());
        assert!(out.contains("3 open, 3 ignored"), "{out}");
        assert!(
            out.contains("probably stopped rather than finished"),
            "{out}"
        );
    }

    #[test]
    fn a_live_project_gets_no_warning() {
        let out = render_report(&report(3, 1), plain());
        assert!(!out.contains("probably stopped"), "{out}");
    }

    #[test]
    fn a_finished_project_is_not_reported_as_abandoned() {
        let out = render_report(&report(0, 0), plain());
        assert!(!out.contains("probably stopped"), "{out}");
    }

    fn project(slug: &str, title: &str, status: &str, priority: &str, due: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: title.to_owned(),
            status: status.to_owned(),
            priority: priority.to_owned(),
            due: due.to_owned(),
            archived: false,
        }
    }

    #[test]
    fn project_list_parses_repeated_statuses_archived_and_json() {
        let cli = crate::cli::try_parse_from([
            "brain",
            "project",
            "list",
            "--status",
            "done",
            "--status",
            "blocked",
            "--archived",
            "--json",
        ])
        .expect("parse");
        let Some(crate::cli::Cmd::Project(args)) = &cli.command else {
            panic!("expected brain project");
        };
        let crate::cli::ProjectAction::List(list) = &args.action else {
            panic!("expected project list");
        };
        assert_eq!(list.statuses, ["done", "blocked"]);
        assert!(list.archived && list.json);
    }

    #[test]
    fn a_project_list_is_a_table_headed_by_its_counts() {
        let mut shed = project(
            "home__paint-the-shed",
            "Paint the shed",
            "done",
            "p2",
            "none",
        );
        shed.archived = true;
        let listed = crate::project::list::list(
            vec![
                project(
                    "home__launch-newsletter",
                    "Launch the newsletter",
                    "in-progress",
                    "p1",
                    "2026-12-20",
                ),
                shed,
            ],
            &[],
        );
        let out = render_list(&listed, plain());
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(
            lines[0],
            "Projects: 2 total, 1 open  (done 1, in-progress 1)"
        );
        assert_eq!(
            lines[1],
            "  home__launch-newsletter  in-progress  p1  due 2026-12-20  Launch the newsletter"
        );
        assert!(lines[2].ends_with("Paint the shed  (archived)"), "{out}");
        assert_eq!(lines[1].find("in-progress"), lines[2].find("done"), "{out}");
        assert_eq!(lines[1].find("p1"), lines[2].find("p2"), "{out}");
    }

    #[test]
    fn an_empty_project_list_says_so() {
        let listed = crate::project::list::list(Vec::new(), &[]);
        assert_eq!(render_list(&listed, plain()), "No projects match.\n");
    }

    #[test]
    fn an_unreadable_record_is_named_as_skipped() {
        assert_eq!(
            render_unreadable(
                &["projects/home__broken/.METADATA.json".to_owned()],
                plain()
            ),
            "skipped: projects/home__broken/.METADATA.json  (unreadable)\n"
        );
        assert_eq!(render_unreadable(&[], plain()), "");
    }
}
