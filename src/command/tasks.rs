//! Tasks and TUI command handler.

use std::path::PathBuf;

use anyhow::Result;
use chrono::Local;

use crate::tasks::cli::{Cli as TasksCli, Command as TasksCommand};

pub fn launch(
    mut cli: TasksCli,
    context: &crate::workspace::CommandContext,
    agent_kind: crate::session::AgentKind,
    skip_daily_triage_check: bool,
    startup_guard: Option<crate::startup_migration::invocation::Guard>,
) -> Result<crate::command::dispatch::DispatchOutcome> {
    use crate::command::dispatch::DispatchOutcome;
    if !matches!(
        cli.command,
        Some(TasksCommand::Doctor | TasksCommand::Remove(_))
    ) {
        prepare_empty_workspace(context)?;
    }
    let root = context.workspace.root();
    let today = Local::now().date_naive();
    let initial = match cli.command.take() {
        Some(TasksCommand::Complete(args)) => {
            sync_hint::after_command(context, crate::tasks::complete::run(context, &args.id))?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Add(args)) => {
            let request = crate::tasks::add::CreateRequest {
                name: args.name,
                task_type: args.task_type,
                priority: args.priority,
                due: args.due,
                start: args.start,
                hard_deadline: args.hard_deadline,
                see_also: args.see_also,
                notes: args.notes,
                project: args.project,
                energy: args.energy,
                context: args.context,
                duration: args.duration,
                blocked_by: args.blocked_by,
                assigned_to: args.assigned_to,
                linear_issue: args.linear_issue,
                habit: args.habit,
                interval: args.interval,
                unit: args.unit,
                ideal_time: args.ideal_time,
                chunks: args.chunks,
            };
            let added = crate::tasks::add::create_in_workspace(
                &context.registry_store,
                &context.workspace,
                &context.actor,
                &request,
            )
            .and_then(|result| {
                println!("{}", format_add_result(&result, args.json)?);
                Ok(())
            });
            sync_hint::after_command(context, added)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Set(args)) => {
            sync_hint::after_command(
                context,
                set::run(&context.registry_store, &context.workspace, *args),
            )?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::SyncAgenda(args)) => {
            sync_agenda::run(context, &args)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Lint(args)) if args.fix => {
            sync_hint::after_command(context, run_lint(context, true))?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Lint(_)) => {
            run_lint(context, false)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Streak(args)) => {
            let result = run_streak(context, &args);
            if streak_writes(&args) {
                sync_hint::after_command(context, result)?;
            } else {
                result?;
            }
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::AgendaPdf(args)) => {
            sync_agenda::run_pdf(context, &args)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Chronic(args)) => {
            scan::run_chronic(context, &args)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::StaleWaiting(args)) => {
            scan::run_waiting(context, &args)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Linked(args)) => {
            scan::run_linked(context, &args)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::AgendaAppendix(args)) => {
            sync_agenda::run_appendix(context, &args)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Remove(args)) => {
            let removed =
                mutate::run_remove(context, &args, &cli.filters, cli.csv.is_some(), &cli.query);
            sync_hint::after_command(context, removed)?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Defer(args)) => {
            sync_hint::after_command(context, mutate::run_defer(context, &args))?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Touch(args)) => {
            sync_hint::after_command(context, mutate::run_touch(context, &args))?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Assign(args)) => {
            sync_hint::after_command(context, mutate::run_assign(context, &args))?;
            return Ok(DispatchOutcome::Completed);
        }
        Some(TasksCommand::Search(args)) => browse::Initial::CustomSearch(args.query.join(" ")),
        Some(TasksCommand::Doctor) => {
            let db_path = context.workspace.paths().state_db();
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or_else(|| anyhow::anyhow!("HOME is not set"))?;
            let primary_health_path = crate::agent::primary_session_health_check().map_or_else(
                || root.to_path_buf(),
                |descriptor| descriptor.path(root, &home),
            );
            eprintln!(
                "{}",
                crate::tasks::doctor::format_doctor_plan(
                    &db_path,
                    &primary_health_path,
                    crate::theme::Theme::active(),
                )
            );
            let requirements = crate::workspace::requirements(context)?;
            let sync_ready = requirements.iter().any(|requirement| {
                requirement.scope() == &crate::workspace::RequirementScope::CloudSync
                    && matches!(
                        requirement.status(),
                        crate::workspace::RequirementStatus::Feature(
                            crate::workspace::FeatureStatus::Ready
                        )
                    )
            });
            let compatibility = crate::agent::registrations()
                .iter()
                .filter_map(|registration| {
                    let command = registration.configured_command(context);
                    registration
                        .compatibility(&command)
                        .map(|result| (registration.kind(), result))
                })
                .collect::<Vec<_>>();
            let diagnostic = crate::tasks::doctor::run_doctor_for_workspace(
                &db_path,
                root,
                &home,
                sync_ready,
                &compatibility,
            );
            std::process::exit(crate::tasks::doctor::print_workspace_report(
                &diagnostic,
                context.workspace.name(),
                context.workspace.root(),
                &requirements,
            ));
        }
        None => browse::resolve_query(&cli.query, today),
    };
    browse::run(
        initial,
        &mut cli,
        context,
        today,
        agent_kind,
        skip_daily_triage_check,
        startup_guard,
    )
}

/// `brain tasks lint [--fix]`, and the rule half of `brain reindex --tasks`.
pub(crate) fn run_lint(context: &crate::workspace::CommandContext, fix: bool) -> Result<()> {
    let report = lint_report(context, fix)?;
    eprint!(
        "{}",
        crate::tasks::rules::render(&report, fix, crate::theme::Theme::active())
    );
    if !fix && !report.issues.is_empty() {
        std::process::exit(1);
    }
    Ok(())
}

/// Run the rules, holding the task-store lock while they may write.
pub(crate) fn lint_report(
    context: &crate::workspace::CommandContext,
    fix: bool,
) -> Result<crate::tasks::rules::LintReport> {
    let _owner = fix
        .then(|| crate::tasks::store_lock::TaskStoreOwner::acquire(&context.workspace))
        .transpose()?;
    crate::tasks::rules::run(context.workspace.root(), Local::now().date_naive(), fix)
}

/// Whether `brain tasks streak` records or forgets a day.
const fn streak_writes(args: &crate::tasks::cli::StreakArgs) -> bool {
    matches!(
        args.action,
        Some(crate::tasks::cli::StreakAction::Mark | crate::tasks::cli::StreakAction::Unmark)
    )
}

/// `brain tasks streak <name> [status|mark|unmark]`.
fn run_streak(
    context: &crate::workspace::CommandContext,
    args: &crate::tasks::cli::StreakArgs,
) -> Result<()> {
    use crate::tasks::cli::StreakAction;

    let date = match &args.date {
        Some(raw) => chrono::NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("'{raw}' is not a date (expected YYYY-MM-DD)"))?,
        None => Local::now().date_naive(),
    };
    let root = context.workspace.root();
    let status = match args.action.as_ref().unwrap_or(&StreakAction::Status) {
        StreakAction::Status => crate::tasks::streak::status(root, &args.name, date)?,
        StreakAction::Mark => crate::tasks::streak::mark(root, &args.name, date)?,
        StreakAction::Unmark => crate::tasks::streak::unmark(root, &args.name, date)?,
    };
    println!("{}", serde_json::to_string(&status)?);
    Ok(())
}

fn prepare_empty_workspace(context: &crate::workspace::CommandContext) -> Result<()> {
    if !crate::workspace::is_empty_workspace(context.workspace.root())? {
        return Ok(());
    }

    let sync_config = crate::sync::config::SyncConfig::load(context);
    // On the new engine nothing here would finish a sync first: workspace
    // initialization owes the seed until the runner has seen the remote.
    if crate::sync::v2::engine_active(&sync_config) {
        return Ok(());
    }
    if sync_config.is_configured() {
        eprintln!(
            "{}",
            crate::theme::Theme::active().info(
                "This workspace is empty; finishing its configured sync before initialization…",
            )
        );
        if !crate::command::sync::run_startup_sync(context, crate::sync::args::Direction::Pull)? {
            anyhow::bail!(
                "workspace initialization stopped because the configured sync did not complete"
            );
        }
    }

    if !crate::workspace::initialize_if_empty(&context.workspace)? {
        return Ok(());
    }
    eprintln!(
        "{}",
        crate::theme::Theme::active().success("Initialized the empty workspace")
    );

    if sync_config.is_configured()
        && !crate::command::sync::run_startup_sync(context, crate::sync::args::Direction::Push)?
    {
        anyhow::bail!(
            "workspace initialization completed locally, but the configured sync push did not complete"
        );
    }
    Ok(())
}

fn format_add_result(result: &crate::tasks::add::CreateResult, json: bool) -> Result<String> {
    if json {
        Ok(serde_json::to_string(result)?)
    } else {
        Ok(result
            .created
            .iter()
            .map(|row| row.id.as_str())
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

mod set;

mod mutate;

pub(crate) mod sync_hint;

mod scan;
pub(crate) use mutate::run_backlog_move;

mod sync_agenda;

mod browse;

#[must_use]
pub fn rewrite_mark_grammar(args: Vec<String>) -> Vec<String> {
    if args.len() < 3 || !args[1].eq_ignore_ascii_case("mark") {
        return args;
    }
    let id_position = 2;
    let after_id = &args[id_position + 1..];
    let consume = match after_id {
        [first, second, ..]
            if first.eq_ignore_ascii_case("as") && second.eq_ignore_ascii_case("done") =>
        {
            2
        }
        [first, ..] if first.eq_ignore_ascii_case("done") => 1,
        [] => 0,
        [first, ..] if first.starts_with('-') => 0,
        _ => return args,
    };
    let mut rewritten = Vec::with_capacity(args.len());
    rewritten.push(args[0].clone());
    rewritten.push("complete".to_owned());
    rewritten.push(args[id_position].clone());
    rewritten.extend_from_slice(&args[id_position + 1 + consume..]);
    rewritten
}

#[cfg(test)]
mod tests {
    use super::format_add_result;
    use crate::tasks::add::{CreateResult, CreatedRow};

    #[test]
    fn add_output_is_stable_text_or_json() {
        let result = CreateResult {
            created: vec![
                CreatedRow {
                    id: "T1".to_owned(),
                    name: "Reply".to_owned(),
                    kind: "task".to_owned(),
                    due: Some("2026-08-08".to_owned()),
                },
                CreatedRow {
                    id: "H2".to_owned(),
                    name: "Walk".to_owned(),
                    kind: "habit".to_owned(),
                    due: None,
                },
            ],
        };
        assert_eq!(format_add_result(&result, false).unwrap(), "T1\nH2");
        assert_eq!(
            format_add_result(&result, true).unwrap(),
            r#"{"created":[{"id":"T1","name":"Reply","kind":"task","due":"2026-08-08"},{"id":"H2","name":"Walk","kind":"habit","due":null}]}"#
        );
    }
}

/// A command has already rendered its sole result; main must preserve its exit.
#[derive(Debug)]
pub struct RenderedExit(pub i32);
impl std::fmt::Display for RenderedExit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "command reported exit {}", self.0)
    }
}
impl std::error::Error for RenderedExit {}

/// Parse delegated task syntax before logging/bootstrap can write stdout or prompt.
/// Clap owns syntax errors and their exit status.
#[must_use]
pub fn removal_mode(cli: &crate::cli::Cli) -> Option<bool> {
    use clap::Parser as _;
    let Some(crate::cli::Cmd::Tasks(args)) = &cli.command else {
        return None;
    };
    let parsed = TasksCli::parse_from(rewrite_mark_grammar(
        std::iter::once("brain tasks".to_owned())
            .chain(args.rest.iter().cloned())
            .collect(),
    ));
    match parsed.command {
        Some(TasksCommand::Remove(args)) => Some(args.json),
        _ => None,
    }
}
