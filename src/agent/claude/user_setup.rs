//! The user's own rules, skills and plugins inside a private launch profile.
//!
//! A private `CLAUDE_CONFIG_DIR` hides everything in the user's own Claude
//! folder. This puts back what the user wrote or installed there, and keeps
//! Claude's own writes private: rules are imported, each skill is linked on its
//! own, and the plugin lists are copies that point at the installed plugins.
//!
//! Something that cannot be read is left out and logged. Claude without one
//! plugin is better than no Claude.

use std::{
    ffi::OsString,
    fs,
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, symlink},
    path::{Path, PathBuf},
};

use serde_json::{Map, Value};

use crate::agent::{
    AgentError,
    command_probe::{Budget, CancelToken},
    preflight::read_regular_file_bounded,
};

const RULES_FILE: &str = "CLAUDE.md";
const INSTALLED_PLUGINS: &str = "installed_plugins.json";
const KNOWN_MARKETPLACES: &str = "known_marketplaces.json";
/// Claude fills this skills folder from the user's account.
const ACCOUNT_SKILLS: &str = "synced";

/// Load the user's `CLAUDE.md` and `rules/`.
///
/// Claude documents the import for a moved configuration folder. It loads
/// without a question because it sits in the user's own scope.
pub(super) fn share_rules(native: &Path, private: &Path) -> Result<(), AgentError> {
    let rules = native.join(RULES_FILE);
    if rules.is_file() {
        let import = rules.display().to_string().replace(' ', "\\ ");
        write_private(&private.join(RULES_FILE), format!("@{import}\n").as_bytes())?;
    }
    link_directory(&native.join("rules"), &private.join("rules"))
}

/// Load the user's skills, commands and installed plugins.
pub(super) fn share_skills_and_plugins(
    native: &Path,
    private: &Path,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<(), AgentError> {
    let skills = link_skills(&native.join("skills"), &private.join("skills"))?;
    link_directory(&native.join("commands"), &private.join("commands"))?;
    let plugins = match read_plugin_lists(&native.join("plugins"), budget, cancel) {
        Ok(None) => "none",
        Ok(Some(lists)) => {
            write_plugin_lists(&private.join("plugins"), &lists)?;
            "shared"
        }
        Err(reason) => {
            crate::logging::log(format!("claude user plugins left out: {reason}"));
            "unreadable"
        }
    };
    crate::logging::log(format!(
        "claude user setup shared skills={skills} plugins={plugins}"
    ));
    Ok(())
}

/// Link every skill by itself, because Claude writes to the skills folder.
fn link_skills(native: &Path, private: &Path) -> Result<usize, AgentError> {
    let Ok(entries) = fs::read_dir(native) else {
        return Ok(0);
    };
    let skills: Vec<(OsString, PathBuf)> = entries
        .flatten()
        .map(|entry| (entry.file_name(), entry.path()))
        .filter(|(name, _)| name != ACCOUNT_SKILLS && !name.as_encoded_bytes().starts_with(b"."))
        .filter_map(|(name, path)| Some((name, real_directory(&path)?)))
        .collect();
    if !skills.is_empty() {
        create_private_directory(private)?;
    }
    for (name, target) in &skills {
        link(target, &private.join(name))?;
    }
    Ok(skills.len())
}

/// Link to the directory `native` leads to, or do nothing when there is none.
fn link_directory(native: &Path, private: &Path) -> Result<(), AgentError> {
    real_directory(native).map_or(Ok(()), |target| link(&target, private))
}

fn real_directory(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok().filter(|target| target.is_dir())
}

fn link(target: &Path, private: &Path) -> Result<(), AgentError> {
    symlink(target, private).map_err(|error| failed("link", &error))
}

struct PluginLists {
    installed: Value,
    marketplaces: Map<String, Value>,
}

/// Both lists, which hold absolute paths to the installed plugins.
fn read_plugin_lists(
    native: &Path,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Option<PluginLists>, String> {
    let read = |name: &str| -> Result<Option<Value>, String> {
        let Ok(path) = fs::canonicalize(native.join(name)) else {
            return Ok(None);
        };
        read_regular_file_bounded(&path, budget, cancel)?
            .map(|bytes| serde_json::from_slice(&bytes))
            .transpose()
            .map_err(|_| format!("{name} is not valid JSON"))
    };
    let (Some(installed), Some(marketplaces)) = (read(INSTALLED_PLUGINS)?, read(KNOWN_MARKETPLACES)?)
    else {
        return Ok(None);
    };
    let Value::Object(mut marketplaces) = marketplaces else {
        return Err(format!("{KNOWN_MARKETPLACES} is not an object"));
    };
    // An update would write to the user's copy of the marketplace.
    for marketplace in marketplaces.values_mut().filter_map(Value::as_object_mut) {
        marketplace.insert("autoUpdate".to_owned(), Value::Bool(false));
    }
    Ok(Some(PluginLists {
        installed,
        marketplaces,
    }))
}

fn write_plugin_lists(private: &Path, lists: &PluginLists) -> Result<(), AgentError> {
    create_private_directory(private)?;
    write_private(
        &private.join(INSTALLED_PLUGINS),
        lists.installed.to_string().as_bytes(),
    )?;
    write_private(
        &private.join(KNOWN_MARKETPLACES),
        Value::Object(lists.marketplaces.clone())
            .to_string()
            .as_bytes(),
    )
}

fn create_private_directory(path: &Path) -> Result<(), AgentError> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|error| failed("create", &error))
}

fn write_private(path: &Path, contents: &[u8]) -> Result<(), AgentError> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| file.write_all(contents))
        .map_err(|error| failed("write", &error))
}

fn failed(action: &str, error: &std::io::Error) -> AgentError {
    AgentError::Frontend(format!(
        "{action} the user's Claude setup in the private profile: {error}"
    ))
}

#[cfg(test)]
mod tests;
