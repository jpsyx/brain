#[cfg(test)]
use std::time::Duration;

use crate::agent::{
    AgentError,
    command_probe::{self, Budget, CancelToken, ProbeStage},
};

#[cfg(test)]
pub(super) use crate::agent::command_probe::terminate_process_group;
pub(super) use crate::agent::command_probe::{ProbeOutput, ProbeRunError};

pub(super) trait ProbeRunner {
    fn run(&self, command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError>;

    fn run_isolated(
        &self,
        command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.run(command, arguments)
    }

    fn run_config(&self, command: &str, load_plugin: bool) -> Result<ProbeOutput, ProbeRunError> {
        let arguments = if load_plugin {
            &["debug", "config"][..]
        } else {
            &["debug", "config", "--pure"][..]
        };
        self.run_isolated(command, arguments)
    }
}

pub(super) struct ShellProbeRunner {
    shared: command_probe::ShellProbeRunner,
    config_output_limit: usize,
}

impl ShellProbeRunner {
    #[cfg(test)]
    pub(super) const fn with_limits(timeout: Duration, output_limit: usize) -> Self {
        Self {
            shared: command_probe::ShellProbeRunner::with_limits(timeout, output_limit),
            config_output_limit: output_limit,
        }
    }
}

impl Default for ShellProbeRunner {
    fn default() -> Self {
        Self {
            shared: command_probe::ShellProbeRunner::default(),
            config_output_limit: ProbeStage::OpenCodeConfig.stream_limit(),
        }
    }
}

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
                .map_err(|_| ProbeRunError::Start)?;
            }
            let config = crate::agent::opencode::config::compatibility_probe(&directory)
                .map_err(|_| ProbeRunError::Start)?;
            let mut environment = command_probe::isolated_environment(&directory);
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

pub(in crate::agent::opencode) fn read_only_output(
    command: &str,
    arguments: &[&str],
    cwd: &std::path::Path,
    operation: &str,
) -> Result<String, AgentError> {
    let started = std::time::Instant::now();
    let output = command_probe::ShellProbeRunner::for_stage(ProbeStage::Inventory)
        .with_budget(Budget::default_now(), CancelToken::new())
        .run_at(command, arguments, Some(cwd))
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
