#[cfg(test)]
use std::time::Duration;

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{self, ProbeStage},
    preflight::{Admission, Preflight, prepare_context_probe_with},
};

#[cfg(test)]
pub(super) use crate::agent::command_probe::terminate_process_group;
pub(super) use crate::agent::command_probe::{ProbeOutput, ProbeRunError};

pub(super) trait ProbeRunner {
    #[cfg(test)]
    fn run(&self, command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError>;

    fn run_isolated(&self, command: &str, arguments: &[&str])
    -> Result<ProbeOutput, ProbeRunError>;

    fn run_config(&self, command: &str, load_plugin: bool) -> Result<ProbeOutput, ProbeRunError> {
        let arguments = if load_plugin {
            &["debug", "config"][..]
        } else {
            &["debug", "config", "--pure"][..]
        };
        self.run_isolated(command, arguments)
    }
}

pub(super) struct PreflightProbeRunner<'a> {
    preflight: &'a Preflight,
}

impl<'a> PreflightProbeRunner<'a> {
    pub(super) const fn new(preflight: &'a Preflight) -> Self {
        Self { preflight }
    }
}

impl ProbeRunner for PreflightProbeRunner<'_> {
    #[cfg(test)]
    fn run(&self, _command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError> {
        self.preflight
            .run_isolated_stage(ProbeStage::VersionHelp, arguments)
    }

    fn run_isolated(
        &self,
        _command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.preflight
            .run_isolated_stage(ProbeStage::VersionHelp, arguments)
    }

    fn run_config(&self, _command: &str, load_plugin: bool) -> Result<ProbeOutput, ProbeRunError> {
        let safe_args = self
            .preflight
            .isolated_probe_args()
            .map_err(|_| ProbeRunError::Start)?;
        let directory = command_probe::create_private_probe_dir("brain-opencode-config-probe")?;
        let result = (|| {
            let mut environment = config_probe_environment(&directory)?;
            let _registry = if load_plugin {
                let lifecycle_dir = directory.join("lifecycle");
                std::fs::create_dir_all(&lifecycle_dir).map_err(|_| ProbeRunError::Start)?;
                let plugin_file = lifecycle_dir.join("opencode_brain_plugin.js");
                std::fs::write(
                    &plugin_file,
                    include_str!("../../../../scripts/opencode_brain_plugin.js"),
                )
                .map_err(|_| ProbeRunError::Start)?;
                write_bundled_plugin(&directory)?;
                command_probe::set_env(
                    &mut environment,
                    "BRAIN_LIFECYCLE_DIR".to_owned(),
                    lifecycle_dir.display().to_string(),
                );
                command_probe::set_env(
                    &mut environment,
                    "OPENCODE_DISABLE_AUTOUPDATE".to_owned(),
                    "1".to_owned(),
                );
                command_probe::set_env(
                    &mut environment,
                    "OPENCODE_DISABLE_DEFAULT_PLUGINS".to_owned(),
                    "1".to_owned(),
                );
                if let Some((_, raw_cfg)) = environment
                    .iter_mut()
                    .find(|(k, _)| k == "OPENCODE_CONFIG_CONTENT")
                    && let Ok(mut parsed) =
                        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw_cfg)
                    && super::super::plugin::merge_explicit_plugin(&mut parsed, &plugin_file).is_ok()
                    && let Ok(serialized) = serde_json::to_string(&parsed)
                {
                    *raw_cfg = serialized;
                }
                super::fixture::Loopback404Registry::start().ok().inspect(|registry| {
                    command_probe::set_env(
                        &mut environment,
                        "npm_config_registry".to_owned(),
                        registry.url(),
                    );
                })
            } else {
                None
            };
            for (name, value) in &self.preflight.command().assignments {
                command_probe::set_env(&mut environment, name.clone(), value.clone());
            }
            let mut argv = safe_args;
            argv.extend(["debug".to_owned(), "config".to_owned()]);
            if !load_plugin {
                argv.push("--pure".to_owned());
            }
            command_probe::ShellProbeRunner::for_stage(ProbeStage::OpenCodeConfig)
                .with_budget(self.preflight.budget(), self.preflight.cancel().clone())
                .run_direct(
                    self.preflight.resolved_executable(),
                    &argv,
                    &directory,
                    &environment,
                    None,
                )
        })();
        let _ = std::fs::remove_dir_all(directory);
        result
    }
}

fn write_bundled_plugin(directory: &std::path::Path) -> Result<(), ProbeRunError> {
    let plugin = directory.join(".opencode/plugins/brain.js");
    std::fs::create_dir_all(plugin.parent().ok_or(ProbeRunError::Start)?)
        .map_err(|_| ProbeRunError::Start)?;
    std::fs::write(
        plugin,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/opencode_brain_plugin.js"
        )),
    )
    .map_err(|_| ProbeRunError::Start)
}

fn config_probe_environment(
    directory: &std::path::Path,
) -> Result<Vec<(String, String)>, ProbeRunError> {
    let config = crate::agent::opencode::config::compatibility_probe(directory)
        .map_err(|_| ProbeRunError::Start)?;
    let mut environment = command_probe::isolated_environment(directory);
    command_probe::set_env(
        &mut environment,
        "BRAIN_ROOT".to_owned(),
        directory.display().to_string(),
    );
    command_probe::set_env(
        &mut environment,
        "BRAIN_AGENT_KIND".to_owned(),
        "opencode".to_owned(),
    );
    command_probe::set_env(
        &mut environment,
        "OPENCODE_CONFIG_CONTENT".to_owned(),
        config,
    );
    Ok(environment)
}

#[cfg(test)]
pub(super) struct ShellProbeRunner {
    shared: command_probe::ShellProbeRunner,
    config_output_limit: usize,
}

#[cfg(test)]
impl ShellProbeRunner {
    pub(super) const fn with_limits(timeout: Duration, output_limit: usize) -> Self {
        Self {
            shared: command_probe::ShellProbeRunner::with_limits(timeout, output_limit),
            config_output_limit: output_limit,
        }
    }
}

#[cfg(test)]
impl ProbeRunner for ShellProbeRunner {
    fn run(&self, command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError> {
        command_probe::ProbeRunner::run(&self.shared, command, arguments)
    }

    fn run_isolated(
        &self,
        command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        command_probe::ProbeRunner::run_isolated(&self.shared, command, arguments)
    }

    fn run_config(&self, command: &str, load_plugin: bool) -> Result<ProbeOutput, ProbeRunError> {
        let directory = command_probe::create_private_probe_dir("brain-opencode-config-probe")?;
        let result = (|| {
            if load_plugin {
                write_bundled_plugin(&directory)?;
            }
            let environment = config_probe_environment(&directory)?;
            let arguments = if load_plugin {
                &["debug", "config"][..]
            } else {
                &["debug", "config", "--pure"][..]
            };
            command_probe::ShellProbeRunner::with_limits(
                ProbeStage::OpenCodeConfig.timeout(),
                self.config_output_limit,
            )
            .run_at_with_environment(
                command,
                arguments,
                Some(&directory),
                Some(&environment),
            )
        })();
        let _ = std::fs::remove_dir_all(directory);
        result
    }
}

struct ReadOnlyScratchDir {
    root: std::path::PathBuf,
}

impl ReadOnlyScratchDir {
    fn create() -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt as _;

        let root = std::env::temp_dir().join(format!(
            "brain-opencode-ro-probe-{}",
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

impl Drop for ReadOnlyScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(in crate::agent::opencode) fn read_only_output_with(
    command: &str,
    arguments: &[&str],
    cwd: &std::path::Path,
    operation: &str,
    budget: command_probe::Budget,
    cancel: &command_probe::CancelToken,
) -> Result<String, AgentError> {
    let started = std::time::Instant::now();
    let scratch = ReadOnlyScratchDir::create().map_err(|_| {
        AgentError::Frontend(format!(
            "OpenCode {operation} could not prepare isolated probe directory"
        ))
    })?;
    let mut base_env = command_probe::default_probe_environment();
    for name in [
        "OPENCODE_CONFIG_CONTENT",
        "OPENCODE_CONFIG",
        "OPENCODE_CONFIG_DIR",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
        "OPENCODE_PURE",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
    ] {
        if let Ok(value) = std::env::var(name) {
            command_probe::set_env(&mut base_env, name.to_owned(), value);
        }
    }
    command_probe::set_env(
        &mut base_env,
        "XDG_STATE_HOME".to_owned(),
        scratch.state_dir().display().to_string(),
    );
    command_probe::set_env(
        &mut base_env,
        "XDG_CACHE_HOME".to_owned(),
        scratch.cache_dir().display().to_string(),
    );
    let mut probe = prepare_context_probe_with(
        AgentKind::OpenCode,
        command,
        cwd,
        &base_env,
        true,
        budget,
        cancel.clone(),
    )?;
    if probe.admission == Admission::Isolate {
        command_probe::set_env(
            &mut probe.environment,
            "OPENCODE_DISABLE_PROJECT_CONFIG".to_owned(),
            "1".to_owned(),
        );
    }
    command_probe::set_env(
        &mut probe.environment,
        "XDG_STATE_HOME".to_owned(),
        scratch.state_dir().display().to_string(),
    );
    command_probe::set_env(
        &mut probe.environment,
        "XDG_CACHE_HOME".to_owned(),
        scratch.cache_dir().display().to_string(),
    );
    let mut argv = probe.args;
    argv.extend(arguments.iter().map(|argument| (*argument).to_owned()));
    let output = command_probe::ShellProbeRunner::for_stage(ProbeStage::Inventory)
        .with_budget(probe.budget, probe.cancel)
        .run_direct(&probe.executable, &argv, cwd, &probe.environment, None)
        .map_err(|error| {
            crate::logging::log(format!(
                "opencode {operation} failed elapsed_ms={} error={}",
                started.elapsed().as_millis(),
                run_error_label(error)
            ));
            AgentError::Frontend(format!(
                "OpenCode {operation} could not complete ({})",
                run_error_label(error)
            ))
        })?;
    if !output.success {
        crate::logging::log(format!(
            "opencode {operation} failed elapsed_ms={} error=non_zero_exit",
            started.elapsed().as_millis()
        ));
        return Err(AgentError::Frontend(format!(
            "OpenCode {operation} failed; run `opencode session list --format json` in the selected workspace"
        )));
    }
    crate::logging::log(format!(
        "opencode {operation} ok elapsed_ms={} stdout_bytes={}",
        started.elapsed().as_millis(),
        output.stdout.len()
    ));
    Ok(output.stdout)
}

const fn run_error_label(error: ProbeRunError) -> &'static str {
    match error {
        ProbeRunError::Start => "command could not start",
        ProbeRunError::Wait => "command status was unavailable",
        ProbeRunError::Capture => "command output could not be captured",
        ProbeRunError::OutputLimitExceeded => "command output exceeded the safety limit",
        ProbeRunError::Cancelled => "command was cancelled",
        ProbeRunError::TimedOut => "command timed out",
    }
}
