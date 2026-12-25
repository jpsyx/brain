//! Compose configured Claude append content without retaining conflicting flags.

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{
        Budget, CancelToken, ProbeStage, ShellProbeRunner, create_private_probe_dir,
        isolated_environment, set_env,
    },
    direct_command::parse_launch,
    preflight::prepare_context_probe_with,
};
use std::{io::Read as _, path::Path};

const DIAGNOSTIC: &str = "cannot preserve Claude launch instructions; use a direct claude_cmd with literal --append-system-prompt or --append-system-prompt-file arguments";
fn error() -> AgentError {
    AgentError::Frontend(DIAGNOSTIC.to_owned())
}

#[cfg(test)]
pub(in crate::agent) fn prepare(
    command: &str,
    root: &Path,
    environment: &[(String, String)],
    payload: &str,
) -> Result<(String, String), AgentError> {
    prepare_with(
        command,
        root,
        environment,
        payload,
        Budget::default_now(),
        &CancelToken::new(),
    )
}

pub(in crate::agent) fn prepare_with(
    command: &str,
    root: &Path,
    environment: &[(String, String)],
    payload: &str,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<(String, String), AgentError> {
    let started = std::time::Instant::now();
    let result = prepare_inner(command, root, environment, payload, budget, cancel);
    match &result {
        Ok(_) => crate::logging::log(format!(
            "claude instructions prepared elapsed_ms={}",
            started.elapsed().as_millis()
        )),
        Err(error) => crate::logging::log(format!(
            "claude instructions failed elapsed_ms={} error={error}",
            started.elapsed().as_millis()
        )),
    }
    result
}

fn prepare_inner(
    command: &str,
    root: &Path,
    environment: &[(String, String)],
    payload: &str,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<(String, String), AgentError> {
    let words = crate::agent::direct_command::parse_words(command).ok_or_else(error)?;
    let parsed = parse_launch(AgentKind::Claude, command).map_err(|_| error())?;
    let probe = prepare_context_probe_with(
        AgentKind::Claude,
        command,
        root,
        environment,
        true,
        budget,
        cancel.clone(),
    )
    .map_err(|_| error())?;
    let probe_dir = create_private_probe_dir("brain-claude-help-probe").map_err(|_| error())?;
    let mut help_env = isolated_environment(&probe_dir);
    for (key, value) in &parsed.assignments {
        set_env(&mut help_env, key.clone(), value.clone());
    }
    let mut argv = probe.args;
    argv.push("--help".to_owned());
    let help = ShellProbeRunner::for_stage(ProbeStage::VersionHelp)
        .with_budget(probe.budget, probe.cancel)
        .run_direct(&probe.executable, &argv, &probe_dir, &help_env, None);
    let _ = std::fs::remove_dir_all(probe_dir);
    let help = help.map_err(|failure| failure.no_answer_or(AgentKind::Claude, error()))?;
    if !help.success
        || !help
            .stdout
            .lines()
            .any(|line| line.contains("--system-prompt-snapshot") && line.contains("off"))
    {
        return Err(AgentError::Frontend("Claude must support --system-prompt-snapshot off to refresh Brain instructions on resume; update Claude Code or select a compatible claude_cmd before launching".to_owned()));
    }
    let mut removed = Vec::new();
    let mut inline = None;
    let mut file = None;
    let mut index = 0;
    while index < words.len() {
        let word = &words[index];
        let (flag, equals_value) = word
            .value
            .split_once('=')
            .map_or((word.value.as_str(), None), |(flag, value)| {
                (flag, Some(value))
            });
        let target = match flag {
            "--append-system-prompt" => &mut inline,
            "--append-system-prompt-file" => &mut file,
            _ => {
                if equals_value.is_none()
                    && crate::agent::direct_command::CLAUDE_GRAMMAR
                        .options
                        .iter()
                        .any(|spec| {
                            spec.names.contains(&flag)
                                && spec.arity == crate::agent::direct_command::OptionArity::Value
                        })
                {
                    index += 2;
                } else {
                    index += 1;
                }
                continue;
            }
        };
        let mut span = word.span.clone();
        let value = if let Some(value) = equals_value {
            value.to_owned()
        } else {
            index += 1;
            let next = words.get(index).ok_or_else(error)?;
            span.end = next.span.end;
            next.value.clone()
        };
        *target = Some(value);
        removed.push(span);
        index += 1;
    }
    if inline.is_none() && file.is_none() {
        return Ok((command.to_owned(), payload.to_owned()));
    }
    if inline.is_some() && file.is_some() {
        return Err(error());
    }
    let prior = if let Some(path) = file {
        let mut contents = Vec::new();
        std::fs::File::open(root.join(path))
            .and_then(|file| {
                file.take(crate::agent::frontend::SHELL_INSTRUCTION_BUDGET_BYTES as u64 + 1)
                    .read_to_end(&mut contents)
            })
            .map_err(|_| error())?;
        crate::agent::instructions::validate_byte_length(contents.len())?;
        Some(String::from_utf8(contents).map_err(|_| error())?)
    } else {
        inline
    };
    let combined = prior.map_or_else(
        || payload.to_owned(),
        |prior| format!("{prior}\n\n{payload}"),
    );
    crate::agent::instructions::validate_size(&combined)?;
    let mut prefix = command.to_owned();
    for span in removed.into_iter().rev() {
        prefix.replace_range(span, "");
    }
    Ok((prefix.trim_end().to_owned(), combined))
}
