//! Process roles, workspace slugs, log filenames, and the logs directory.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone as _};

/// Which kind of Brain process owns a run log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProcessRole {
    /// The persistent shell.
    Tui,
    /// The shared HTTP server.
    Server,
    /// The sync v2 background runner.
    Runner,
    /// A short-lived CLI command.
    Cli,
    /// Installer migrations and workspace skill refreshes.
    Migration,
    /// The daily append log written by lifecycle hooks.
    Hook,
    /// The installer script.
    Install,
    /// A log whose role could not be determined.
    Unknown,
}

impl ProcessRole {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tui => "tui",
            Self::Server => "server",
            Self::Runner => "runner",
            Self::Cli => "cli",
            Self::Migration => "migration",
            Self::Hook => "hook",
            Self::Install => "install",
            Self::Unknown => "unknown",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "tui" => Self::Tui,
            "server" => Self::Server,
            "runner" => Self::Runner,
            "cli" => Self::Cli,
            "migration" => Self::Migration,
            "hook" => Self::Hook,
            "install" => Self::Install,
            _ => Self::Unknown,
        }
    }

    #[must_use]
    pub const fn display_label(self) -> &'static str {
        match self {
            Self::Tui => "TUI",
            Self::Server => "Server",
            Self::Runner => "Runner",
            Self::Cli => "CLI",
            Self::Migration => "Migration",
            Self::Hook => "Hook",
            Self::Install => "Install",
            Self::Unknown => "Unknown",
        }
    }
}

/// Lowercase ASCII `[a-z0-9-]` slug for a workspace name, at most 48 chars.
///
/// Separator characters collapse into single hyphens; a name with no usable
/// characters falls back to `"global"`.
#[must_use]
pub fn sanitize_workspace_slug(raw: &str) -> String {
    let mut slug = String::new();
    for character in raw.chars() {
        if slug.len() >= 48 {
            break;
        }
        let lower = character.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            slug.push(lower);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "global".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// Format one filename timestamp as `YYYY-MM-DDTHH-MM-SS`.
#[must_use]
pub fn format_filename_timestamp(started: DateTime<Local>) -> String {
    started.format("%Y-%m-%dT%H-%M-%S").to_string()
}

/// Build `<ts>__<role>__<workspace>__p<pid>[__r<part>].log`.
#[must_use]
pub fn build_log_filename(
    started: DateTime<Local>,
    role: ProcessRole,
    workspace: &str,
    pid: u32,
    part: Option<u32>,
) -> String {
    let suffix = part.map_or_else(String::new, |part| format!("__r{part:03}"));
    format!(
        "{}__{}__{}__p{pid}{suffix}.log",
        format_filename_timestamp(started),
        role.as_str(),
        sanitize_workspace_slug(workspace),
    )
}

/// Build `<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`.
#[must_use]
pub fn build_daily_hook_filename(workspace: &str, date: NaiveDate) -> String {
    format!(
        "{}T00-00-00__hook__{}__daily.log",
        date.format("%Y-%m-%d"),
        sanitize_workspace_slug(workspace),
    )
}

/// The pieces recovered from one run-log filename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLogFilename {
    pub started_at: DateTime<Local>,
    pub date: NaiveDate,
    pub role: ProcessRole,
    pub workspace: String,
    pub pid: Option<u32>,
    pub part: Option<u32>,
    pub daily: bool,
}

/// Parse a filename built by [`build_log_filename`] or
/// [`build_daily_hook_filename`]. Returns `None` for anything else.
#[must_use]
pub fn parse_log_filename(name: &str) -> Option<ParsedLogFilename> {
    let stem = name.strip_suffix(".log")?;
    let parts: Vec<&str> = stem.split("__").collect();
    let (timestamp, role, workspace) = match parts.as_slice() {
        [timestamp, role, workspace, ..] => (*timestamp, *role, *workspace),
        _ => return None,
    };
    let naive = NaiveDateTime::parse_from_str(timestamp, "%Y-%m-%dT%H-%M-%S").ok()?;
    let started_at = Local
        .from_local_datetime(&naive)
        .single()
        .or_else(|| Local.from_local_datetime(&naive).earliest())?;
    if role != "hook" && parts.len() > 3 && parts[3] == "daily" {
        return None;
    }
    if parts.len() == 4 && parts[3] == "daily" {
        if role != "hook" {
            return None;
        }
        return Some(ParsedLogFilename {
            started_at,
            date: naive.date(),
            role: ProcessRole::Hook,
            workspace: workspace.to_owned(),
            pid: None,
            part: None,
            daily: true,
        });
    }
    let pid_part = parts.get(3)?;
    let pid: u32 = pid_part.strip_prefix('p')?.parse().ok()?;
    let part = match parts.get(4) {
        None => None,
        Some(raw) => Some(raw.strip_prefix('r')?.parse().ok()?),
    };
    if parts.len() > 5 {
        return None;
    }
    Some(ParsedLogFilename {
        started_at,
        date: naive.date(),
        role: ProcessRole::parse(role),
        workspace: workspace.to_owned(),
        pid: Some(pid),
        part,
        daily: false,
    })
}

/// `~/.cache/brain/logs` for an explicit home directory.
#[must_use]
pub fn logs_dir_from_home(home: &Path) -> PathBuf {
    home.join(".cache").join("brain").join("logs")
}

/// The machine-wide logs directory.
///
/// Falls back to a temp directory only when `HOME` is unset or empty, so a
/// log is still written somewhere diagnosable.
#[must_use]
pub fn default_logs_dir() -> PathBuf {
    match std::env::var_os("HOME") {
        Some(home) if !home.is_empty() => logs_dir_from_home(&PathBuf::from(home)),
        _ => std::env::temp_dir().join("brain-logs"),
    }
}

/// The daily hook log path inside `logs_dir`.
#[must_use]
pub fn daily_hook_log_path(logs_dir: &Path, workspace: &str, date: NaiveDate) -> PathBuf {
    logs_dir.join(build_daily_hook_filename(workspace, date))
}

pub(crate) mod serde_local_datetime {
    use chrono::{DateTime, Local, SecondsFormat};
    use serde::{Deserialize as _, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &DateTime<Local>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_rfc3339_opts(SecondsFormat::Nanos, false))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<DateTime<Local>, D::Error> {
        let text = String::deserialize(deserializer)?;
        DateTime::parse_from_rfc3339(&text)
            .map(|parsed| parsed.with_timezone(&Local))
            .map_err(serde::de::Error::custom)
    }
}

pub(crate) mod serde_local_datetime_opt {
    use chrono::{DateTime, Local};
    use serde::{Deserializer, Serializer};

    // Serde's `with` contract passes the whole `Option` by reference.
    #[allow(clippy::ref_option)]
    pub fn serialize<S: Serializer>(
        value: &Option<DateTime<Local>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match value {
            Some(inner) => super::serde_local_datetime::serialize(inner, serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<DateTime<Local>>, D::Error> {
        let wrapped: Option<String> = serde::Deserialize::deserialize(deserializer)?;
        wrapped
            .map(|text| {
                DateTime::parse_from_rfc3339(&text)
                    .map(|parsed| parsed.with_timezone(&Local))
            })
            .transpose()
            .map_err(serde::de::Error::custom)
    }
}

pub(crate) mod serde_naive_date {
    use chrono::NaiveDate;
    use serde::{Deserialize as _, Deserializer, Serializer};

    // Serde's `with` contract passes the field by reference.
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub fn serialize<S: Serializer>(value: &NaiveDate, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.format("%Y-%m-%d").to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NaiveDate, D::Error> {
        let text = String::deserialize(deserializer)?;
        NaiveDate::parse_from_str(&text, "%Y-%m-%d").map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn daily_hook_name_for_a_non_hook_role_is_rejected() {
        assert!(parse_log_filename("2026-12-06T00-00-00__tui__brain__daily.log").is_none());
    }

    #[test]
    fn archive_r000_suffix_parses() {
        let parsed = parse_log_filename("2026-12-06T18-30-45__server__global__p42__r000.log")
            .expect("archive name");
        assert_eq!(parsed.part, Some(0));
        assert_eq!(parsed.role, ProcessRole::Server);
    }
}
