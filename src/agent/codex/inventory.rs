//! Bounded `codex app-server` hook inventory RPC and lossless `toml_edit`
//! Codex configuration analysis.

use std::path::Path;

use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, TableLike, Value as TomlValue};

use crate::agent::{AgentError, AgentKind};
use crate::agent::command_probe::{
    Budget, CancelToken, PipedRpcChild, ProbeRunError, ProbeStage, probe_run_error_label,
};

const RPC_MAX_BYTES: usize = 1024 * 1024;
const UNTRUSTED_CODE_KEYS: [&str; 5] = [
    "mcp_servers",
    "plugins",
    "apps",
    "shell_snapshot",
    "experimental_instructions_file",
];
const UNTRUSTED_FEATURE_KEYS: [&str; 3] = ["shell_snapshot", "apps", "plugins"];

/// One hook entry returned by `codex app-server` `hooks/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HookInventoryEntry {
    pub(crate) key: String,
    pub(crate) event_name: String,
    pub(crate) handler_type: String,
    pub(crate) command: String,
    pub(crate) is_async: bool,
    pub(crate) matcher: Option<String>,
    pub(crate) source_path: String,
    pub(crate) source: String,
    pub(crate) enabled: bool,
    pub(crate) current_hash: String,
    pub(crate) trust_status: String,
}

/// Lossless policy facts extracted from a Codex TOML document via `toml_edit`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CodexTomlFacts {
    pub(crate) distrusts_workspace: bool,
    pub(crate) disables_hooks: bool,
    pub(crate) activates_untrusted_code: bool,
    pub(crate) restrictions: Vec<String>,
}

/// Parse and validate one `hooks/list` JSON-RPC reply for `canonical_root`.
pub(crate) fn parse_hooks_list_response(
    response: &Value,
    expected_id: u64,
    canonical_root: &Path,
) -> Result<Vec<HookInventoryEntry>, AgentError> {
    let obj = response
        .as_object()
        .ok_or_else(|| AgentError::Frontend("Codex hooks/list reply is not an object".to_owned()))?;
    if obj.contains_key("error") || obj.contains_key("method") {
        return Err(AgentError::Frontend(
            "Codex hooks/list returned an error or unexpected request".to_owned(),
        ));
    }
    if obj.get("id").and_then(Value::as_u64) != Some(expected_id) {
        return Err(AgentError::Frontend(
            "Codex hooks/list reply id did not match request".to_owned(),
        ));
    }
    let data = obj
        .get("result")
        .and_then(|r| r.get("data"))
        .and_then(Value::as_array)
        .ok_or_else(|| {
            AgentError::Frontend("Codex hooks/list reply missing result.data array".to_owned())
        })?;
    if data.len() != 1 {
        return Err(AgentError::Frontend(
            "Codex hooks/list reply did not contain exactly one workspace entry".to_owned(),
        ));
    }
    let entry = data[0].as_object().ok_or_else(|| {
        AgentError::Frontend("Codex hooks/list workspace entry is not an object".to_owned())
    })?;
    let expected_cwd = canonical_root
        .to_str()
        .ok_or_else(|| AgentError::Frontend("workspace root is not valid UTF-8".to_owned()))?;
    if entry.get("cwd").and_then(Value::as_str) != Some(expected_cwd) {
        return Err(AgentError::Frontend(
            "Codex hooks/list returned a mismatched workspace cwd".to_owned(),
        ));
    }
    for diag_key in ["warnings", "errors"] {
        let list = entry
            .get(diag_key)
            .and_then(Value::as_array)
            .ok_or_else(|| {
                AgentError::Frontend(format!("Codex hooks/list missing {diag_key} array"))
            })?;
        if !list.is_empty() {
            return Err(AgentError::Frontend(format!(
                "Codex hooks/list reported {diag_key} for workspace"
            )));
        }
    }
    let hooks = entry
        .get("hooks")
        .and_then(Value::as_array)
        .ok_or_else(|| AgentError::Frontend("Codex hooks/list missing hooks array".to_owned()))?;

    hooks.iter().map(parse_hook_entry).collect()
}

fn parse_hook_entry(value: &Value) -> Result<HookInventoryEntry, AgentError> {
    let obj = value
        .as_object()
        .ok_or_else(|| AgentError::Frontend("Codex hook entry is not an object".to_owned()))?;
    let req_str = |key: &str| -> Result<String, AgentError> {
        let text = obj.get(key).and_then(Value::as_str).ok_or_else(|| {
            AgentError::Frontend(format!("Codex hook entry missing string field `{key}`"))
        })?;
        if text.is_empty() {
            return Err(AgentError::Frontend(format!(
                "Codex hook entry has empty field `{key}`"
            )));
        }
        Ok(text.to_owned())
    };
    let req_bool = |key: &str| -> Result<bool, AgentError> {
        obj.get(key).and_then(Value::as_bool).ok_or_else(|| {
            AgentError::Frontend(format!("Codex hook entry missing bool field `{key}`"))
        })
    };
    let command = obj
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| AgentError::Frontend("Codex hook entry missing `command`".to_owned()))?
        .to_owned();
    let matcher = match obj.get("matcher") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            return Err(AgentError::Frontend(
                "Codex hook entry has non-string `matcher`".to_owned(),
            ));
        }
    };
    Ok(HookInventoryEntry {
        key: req_str("key")?,
        event_name: req_str("eventName")?,
        handler_type: req_str("handlerType")?,
        command,
        is_async: req_bool("async")?,
        matcher,
        source_path: req_str("sourcePath")?,
        source: req_str("source")?,
        enabled: req_bool("enabled")?,
        current_hash: req_str("currentHash")?,
        trust_status: req_str("trustStatus")?,
    })
}

/// Execute bounded local `codex app-server` `initialize` -> `initialized` -> `hooks/list`.
pub(crate) fn query_hook_inventory(
    executable: &Path,
    base_args: &[String],
    cwd: &Path,
    env: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Vec<HookInventoryEntry>, AgentError> {
    let deadline = budget
        .stage_end(std::time::Instant::now(), ProbeStage::Inventory.timeout())
        .ok_or_else(|| rpc_error("budget", ProbeRunError::TimedOut))?;
    let mut argv = base_args.to_vec();
    argv.push("app-server".to_owned());

    let mut child =
        PipedRpcChild::spawn(executable, &argv, cwd, env, RPC_MAX_BYTES, deadline, cancel)
            .map_err(|err| rpc_error("spawn", err))?;

    let init_req = json!({
        "id": 1,
        "method": "initialize",
        "params": {
            "clientInfo": {
                "name": "brain",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "capabilities": {
                "experimentalApi": true,
            },
        },
    });
    write_json_frame(&mut child, &init_req, deadline, cancel)?;
    let init_reply = read_correlated_reply(&mut child, 1, deadline, cancel)?;
    if init_reply.get("result").is_none() {
        return Err(AgentError::Frontend(
            "Codex app-server initialize reply missing result".to_owned(),
        ));
    }

    let initialized_notif = json!({ "method": "initialized" });
    write_json_frame(&mut child, &initialized_notif, deadline, cancel)?;

    let root_str = cwd
        .to_str()
        .ok_or_else(|| AgentError::Frontend("workspace root is not valid UTF-8".to_owned()))?;
    let hooks_req = json!({
        "id": 2,
        "method": "hooks/list",
        "params": {
            "cwds": [root_str],
        },
    });
    write_json_frame(&mut child, &hooks_req, deadline, cancel)?;
    let hooks_reply = read_correlated_reply(&mut child, 2, deadline, cancel)?;
    parse_hooks_list_response(&hooks_reply, 2, cwd)
}

fn write_json_frame(
    child: &mut PipedRpcChild,
    value: &Value,
    deadline: std::time::Instant,
    cancel: &CancelToken,
) -> Result<(), AgentError> {
    let payload = serde_json::to_string(value)
        .map_err(|_| AgentError::Frontend("failed to serialize Codex RPC request".to_owned()))?;
    child
        .write_frame(&payload, deadline, cancel)
        .map_err(|err| rpc_error("write", err))
}

fn read_correlated_reply(
    child: &mut PipedRpcChild,
    expected_id: u64,
    deadline: std::time::Instant,
    cancel: &CancelToken,
) -> Result<Value, AgentError> {
    loop {
        let Some(line) = child
            .read_frame(deadline, cancel)
            .map_err(|err| rpc_error("read", err))?
        else {
            return Err(AgentError::Frontend(
                "Codex app-server exited before replying".to_owned(),
            ));
        };
        if line.trim().is_empty() {
            continue;
        }
        let frame: Value = serde_json::from_str(&line).map_err(|_| {
            AgentError::Frontend("Codex app-server emitted non-JSON frame".to_owned())
        })?;
        let obj = frame.as_object().ok_or_else(|| {
            AgentError::Frontend("Codex app-server emitted non-object frame".to_owned())
        })?;
        let has_id = obj.contains_key("id");
        let has_method = obj.contains_key("method");
        if !has_id && has_method {
            // Pure server notification; continue waiting for our correlated reply.
            continue;
        }
        if has_id && has_method {
            return Err(AgentError::Frontend(
                "Codex app-server sent unexpected server RPC request".to_owned(),
            ));
        }
        if obj.get("id").and_then(Value::as_u64) != Some(expected_id) {
            return Err(AgentError::Frontend(
                "Codex app-server reply id did not match request".to_owned(),
            ));
        }
        if obj.contains_key("error") {
            return Err(AgentError::Frontend(
                "Codex app-server returned an RPC error".to_owned(),
            ));
        }
        return Ok(frame);
    }
}

fn rpc_error(op: &str, err: ProbeRunError) -> AgentError {
    let label = probe_run_error_label(err);
    crate::logging::log(format!("codex hook inventory failed op={op} error={label}"));
    err.no_answer_or(
        AgentKind::Codex,
        AgentError::Frontend(format!("Codex hook inventory RPC {op} failed ({label})")),
    )
}

/// Parse Codex TOML losslessly with `toml_edit` to detect distrust, disabled
/// hooks, active untrusted code sources, and policy restrictions.
pub(crate) fn inspect_codex_toml_lossless(
    bytes: &[u8],
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
    profile: Option<&str>,
    is_trusted_scope: bool,
) -> Result<CodexTomlFacts, AgentError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| AgentError::Frontend("Codex TOML configuration is not valid UTF-8".to_owned()))?;
    let doc = text.parse::<DocumentMut>().map_err(|_| {
        AgentError::Frontend("malformed Codex TOML configuration".to_owned())
    })?;
    let mut facts = CodexTomlFacts::default();
    inspect_scope_table(doc.as_table(), is_trusted_scope, true, &mut facts)?;

    if let Some(projects_item) = doc.get("projects") {
        let projects = projects_item.as_table_like().ok_or_else(|| {
            AgentError::Frontend("malformed Codex `projects` table".to_owned())
        })?;
        for (proj_key, proj_item) in projects.iter() {
            if !codex_project_matches_root(proj_key, raw_root, workspace_root) {
                continue;
            }
            let proj_table = proj_item.as_table_like().ok_or_else(|| {
                AgentError::Frontend("malformed Codex project entry".to_owned())
            })?;
            if let Some(trust_item) = proj_table.get("trust_level") {
                let trust = trust_item.as_str().ok_or_else(|| {
                    AgentError::Frontend("malformed Codex `trust_level` value".to_owned())
                })?;
                if trust == "untrusted" {
                    facts.distrusts_workspace = true;
                }
            }
            inspect_scope_table(proj_table, is_trusted_scope, true, &mut facts)?;
        }
    }

    if let Some(profiles_item) = doc.get("profiles") {
        let profiles = profiles_item.as_table_like().ok_or_else(|| {
            AgentError::Frontend("malformed Codex `profiles` table".to_owned())
        })?;
        for (prof_name, prof_item) in profiles.iter() {
            let is_selected = profile == Some(prof_name);
            if !is_selected && is_trusted_scope {
                continue;
            }
            let prof_table = prof_item.as_table_like().ok_or_else(|| {
                AgentError::Frontend("malformed Codex profile entry".to_owned())
            })?;
            inspect_scope_table(prof_table, is_trusted_scope, is_selected, &mut facts)?;
        }
    }

    Ok(facts)
}

/// Whether this Codex configuration marks the workspace as trusted.
pub(crate) fn codex_toml_trusts_workspace(
    bytes: &[u8],
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
) -> bool {
    let Some(doc) = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| text.parse::<DocumentMut>().ok())
    else {
        return false;
    };
    doc.get("projects")
        .and_then(Item::as_table_like)
        .is_some_and(|projects| {
            projects.iter().any(|(key, entry)| {
                codex_project_matches_root(key, raw_root, workspace_root)
                    && entry
                        .as_table_like()
                        .and_then(|table| table.get("trust_level"))
                        .and_then(Item::as_str)
                        == Some("trusted")
            })
        })
}

/// Inspect a single Codex `-c` / `--config` CLI override using `toml_edit`.
pub(crate) fn inspect_codex_cli_override(
    entry: &str,
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
    profile: Option<&str>,
) -> Result<CodexTomlFacts, AgentError> {
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return Err(AgentError::Frontend(
            "malformed Codex `--config` override".to_owned(),
        ));
    }
    if let Ok(facts) =
        inspect_codex_toml_lossless(trimmed.as_bytes(), raw_root, workspace_root, profile, true)
    {
        return Ok(facts);
    }
    // Codex accepts bare unquoted strings in `-c key=value` when the value is
    // not valid TOML syntax; quote only simple single-line scalars without
    // structural delimiters so malformed tables/quotes still fail closed.
    if let Some((raw_key, raw_val)) = trimmed.split_once('=') {
        let key = raw_key.trim();
        let val = raw_val.trim();
        let is_simple_bare = !key.is_empty()
            && !val.is_empty()
            && !val.contains(['"', '\'', '{', '}', '[', ']', '\n', '\r', '\\']);
        if is_simple_bare {
            let quoted = format!("{key} = \"{val}\"\n");
            return inspect_codex_toml_lossless(
                quoted.as_bytes(),
                raw_root,
                workspace_root,
                profile,
                true,
            );
        }
    }
    Err(AgentError::Frontend(
        "malformed Codex `--config` override".to_owned(),
    ))
}

fn inspect_scope_table(
    table: &dyn TableLike,
    is_trusted_scope: bool,
    active: bool,
    facts: &mut CodexTomlFacts,
) -> Result<(), AgentError> {
    if active {
        for key in ["sandbox_mode", "approval_policy"] {
            if let Some(item) = table.get(key)
                && let Some(val) = item.as_value()
            {
                facts
                    .restrictions
                    .push(format!("codex:{key}:{}", val.to_string().trim()));
            }
        }
        if let Some(trust_item) = table.get("trust_level") {
            let trust = trust_item.as_str().ok_or_else(|| {
                AgentError::Frontend("malformed Codex `trust_level` value".to_owned())
            })?;
            if trust == "untrusted" {
                facts.distrusts_workspace = true;
            }
        }
        if let Some(features_item) = table.get("features") {
            let features = features_item.as_table_like().ok_or_else(|| {
                AgentError::Frontend("malformed Codex `features` table".to_owned())
            })?;
            if features.get("hooks").and_then(Item::as_bool) == Some(false) {
                facts.disables_hooks = true;
            }
        }
    }
    if !is_trusted_scope {
        for key in UNTRUSTED_CODE_KEYS {
            if table.get(key).is_some_and(item_activates_code) {
                facts.activates_untrusted_code = true;
            }
        }
        if let Some(features) = table.get("features").and_then(Item::as_table_like) {
            for feat in UNTRUSTED_FEATURE_KEYS {
                if features.get(feat).is_some_and(item_activates_code) {
                    facts.activates_untrusted_code = true;
                }
            }
        }
    }
    Ok(())
}

fn item_activates_code(item: &Item) -> bool {
    match item {
        Item::None => false,
        Item::Value(TomlValue::Boolean(b)) => *b.value(),
        Item::Value(TomlValue::InlineTable(t)) => !t.is_empty(),
        Item::Value(TomlValue::Array(a)) => !a.is_empty(),
        Item::Value(_) => true,
        Item::Table(t) => !t.is_empty(),
        Item::ArrayOfTables(a) => !a.is_empty(),
    }
}

fn codex_project_matches_root(
    proj_key: &str,
    raw_root: Option<&Path>,
    workspace_root: Option<&Path>,
) -> bool {
    let normalized = proj_key.trim_end_matches('/');
    let canonical_entry = std::fs::canonicalize(normalized).ok();
    [raw_root, workspace_root].into_iter().flatten().any(|root| {
        let root_norm = root.to_string_lossy();
        let root_norm = root_norm.trim_end_matches('/');
        normalized == root_norm
            || canonical_entry
                .as_deref()
                .is_some_and(|canon| canon == root)
    })
}

#[cfg(test)]
mod tests;
