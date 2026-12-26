//! Read the native resolved prompt without loading external integrations.

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{Budget, CancelToken, ProbeStage, ShellProbeRunner, set_env},
    preflight::{Admission, prepare_context_probe_with},
};
use serde_json::Value;
use std::path::Path;

const OUTPUT_LIMIT: usize = 1024 * 1024;
const DIAGNOSTIC: &str = "cannot preserve OpenCode instructions; use a compatible OpenCode command with `debug config --pure` and literal arguments. Existing instructions were not replaced";

fn error() -> AgentError {
    AgentError::Frontend(DIAGNOSTIC.to_owned())
}

struct ProbeScratchDir {
    root: std::path::PathBuf,
}

impl ProbeScratchDir {
    fn create() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt as _;

        let root = std::env::temp_dir().join(format!(
            "brain-opencode-cfg-probe-{}",
            uuid::Uuid::new_v4()
        ));
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        builder.create(&root)?;
        let scratch = Self { root };
        std::fs::create_dir_all(scratch.state_dir())?;
        std::fs::create_dir_all(scratch.cache_dir())?;
        Ok(scratch)
    }

    fn state_dir(&self) -> std::path::PathBuf {
        self.root.join("state")
    }

    fn cache_dir(&self) -> std::path::PathBuf {
        self.root.join("cache")
    }
}

impl Drop for ProbeScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(super) fn validate_prefix(command: &str) -> Result<(), AgentError> {
    let words = crate::agent::direct_command::parse(command).ok_or_else(error)?;
    if words
        .iter()
        .take_while(|word| {
            word.contains('=')
                || Path::new(word)
                    .file_name()
                    .is_some_and(|name| name == "env")
        })
        .any(|word| word.starts_with("OPENCODE_CONFIG_CONTENT="))
    {
        return Err(AgentError::Frontend("opencode_cmd must not assign OPENCODE_CONFIG_CONTENT because it overrides Brain launch instructions; move that configuration to a native OpenCode config file or the inherited environment".to_owned()));
    }
    if !crate::agent::direct_command::accepts_appended_options(command) {
        return Err(error());
    }
    Ok(())
}

#[cfg(test)]
pub(in crate::agent) fn resolve(
    command: &str,
    cwd: &Path,
    environment: &[(String, String)],
) -> Result<Option<String>, AgentError> {
    resolve_with(
        command,
        cwd,
        environment,
        Budget::default_now(),
        &CancelToken::new(),
    )
}

pub(in crate::agent) fn resolve_with(
    command: &str,
    cwd: &Path,
    environment: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Option<String>, AgentError> {
    let started = std::time::Instant::now();
    let result = resolve_inner(command, cwd, environment, budget, cancel);
    match &result {
        Ok(_) => crate::logging::log(format!(
            "opencode instructions resolved elapsed_ms={}",
            started.elapsed().as_millis()
        )),
        Err(error) => crate::logging::log(format!(
            "opencode instructions failed elapsed_ms={} error={error}",
            started.elapsed().as_millis()
        )),
    }
    result
}

fn resolve_inner(
    command: &str,
    cwd: &Path,
    environment: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Option<String>, AgentError> {
    validate_prefix(command)?;
    let arguments = ["debug", "config", "--pure"];
    let bytes = arguments.iter().fold(command.len(), |total, argument| {
        total.saturating_add(crate::agent::frontend::shell_quote(argument).len() + 1)
    });
    if bytes > crate::agent::frontend::SHELL_COMMAND_ARGUMENT_BUDGET_BYTES {
        return Err(error());
    }
    let mut probe = prepare_context_probe_with(
        AgentKind::OpenCode,
        command,
        cwd,
        environment,
        true,
        budget,
        cancel.clone(),
    )
    .map_err(|_| error())?;
    if probe.admission == Admission::Isolate {
        set_env(
            &mut probe.environment,
            "OPENCODE_DISABLE_PROJECT_CONFIG".to_owned(),
            "1".to_owned(),
        );
    }
    // Keep read-only `debug config --pure` probes out of the caller's live
    // OpenCode state/cache dirs so short-lived probes never leave stale
    // `~/.local/state/opencode/locks/*` directories that stall the real
    // OpenCode session launched milliseconds later.
    let probe_scratch = ProbeScratchDir::create().map_err(|_| error())?;
    set_env(
        &mut probe.environment,
        "XDG_STATE_HOME".to_owned(),
        probe_scratch.state_dir().display().to_string(),
    );
    set_env(
        &mut probe.environment,
        "XDG_CACHE_HOME".to_owned(),
        probe_scratch.cache_dir().display().to_string(),
    );
    let mut argv = probe.args;
    argv.extend(arguments.iter().map(|argument| (*argument).to_owned()));
    let output = ShellProbeRunner::for_stage(ProbeStage::OpenCodeConfig)
        .with_budget(probe.budget, probe.cancel)
        .run_direct(&probe.executable, &argv, cwd, &probe.environment, None)
        .map_err(|failure| failure.no_answer_or(AgentKind::OpenCode, error()))?;
    if !output.success || output.stdout.len() > OUTPUT_LIMIT {
        return Err(error());
    }
    let config: Value = serde_json::from_str(&output.stdout).map_err(|_| error())?;
    let config = config.as_object().ok_or_else(error)?;
    let Some(agent) = config.get("agent") else {
        return Ok(None);
    };
    let agent = agent.as_object().ok_or_else(error)?;
    let Some(brain) = agent.get("brain") else {
        return Ok(None);
    };
    let brain = brain.as_object().ok_or_else(error)?;
    brain
        .get("prompt")
        .map(|prompt| prompt.as_str().map(str::to_owned).ok_or_else(error))
        .transpose()
}
