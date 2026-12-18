//! Scoped Codex project and hook trust synthesis using lossless `toml_edit`
//! inline table serialization.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use toml_edit::{InlineTable, Item, Table, TableLike, Value as TomlValue};

use super::inventory::HookInventoryEntry;
use crate::agent::{
    AgentError,
    registry::{HookCommandStyle, HookLayout, ManagedEvent, render_hook_command},
};

/// Build a merged `-c projects={...}` override trusting `canonical_root` while
/// preserving existing project entries, or `Ok(None)` when already trusted.
pub(crate) fn build_projects_trust_override(
    existing_projects: Option<&Table>,
    canonical_root: &Path,
) -> Result<Option<String>, AgentError> {
    let root_key = canonical_root
        .to_str()
        .ok_or_else(|| AgentError::Frontend("workspace root is not valid UTF-8".to_owned()))?;
    if let Some(table) = existing_projects
        && let Some(entry) = table.get(root_key).and_then(Item::as_table_like)
        && entry.get("trust_level").and_then(Item::as_str) == Some("trusted")
    {
        return Ok(None);
    }

    let mut merged = InlineTable::new();
    if let Some(table) = existing_projects {
        for (key, item) in table {
            let inline = item_to_inline_table(item)?;
            merged.insert(key, TomlValue::InlineTable(inline));
        }
    }

    let mut root_entry = existing_projects
        .and_then(|table| table.get(root_key))
        .map(item_to_inline_table)
        .transpose()?
        .unwrap_or_default();
    root_entry.insert("trust_level", TomlValue::from("trusted"));
    root_entry.fmt();
    merged.insert(root_key, TomlValue::InlineTable(root_entry));
    merged.fmt();
    Ok(Some(format!("projects={merged}")))
}

/// Validate `inventory` and return a merged `-c hooks.state={...}` override
/// covering ONLY the four exact verified Brain lifecycle hooks that still need
/// a `trusted_hash`, preserving any already-trusted user hooks.
pub(crate) fn plan_scoped_hook_trust(
    inventory: &[HookInventoryEntry],
    canonical_root: &Path,
    existing_hooks_state: Option<&Table>,
) -> Result<Option<String>, AgentError> {
    let expected_source = canonical_root.join(".codex/hooks.json");
    let expected_source_str = expected_source
        .to_str()
        .ok_or_else(|| AgentError::Frontend("workspace hook path is not valid UTF-8".to_owned()))?;

    let mut matched: HashMap<ManagedEvent, &HookInventoryEntry> = HashMap::new();
    for entry in inventory {
        if entry.source == "project" && entry.source_path == expected_source_str {
            let event = parse_codex_event(&entry.event_name).ok_or_else(|| {
                AgentError::Frontend("unexpected Codex project hook event".to_owned())
            })?;
            validate_brain_hook_entry(event, entry)?;
            if matched.insert(event, entry).is_some() {
                return Err(AgentError::Frontend(
                    "duplicate Brain lifecycle hook registration in Codex inventory".to_owned(),
                ));
            }
        } else if entry.trust_status != "trusted" {
            return Err(AgentError::Frontend(
                "untrusted non-Brain hook present in Codex inventory".to_owned(),
            ));
        }
    }

    if matched.len() != ManagedEvent::ALL.len() {
        return Err(AgentError::Frontend(
            "Codex hook inventory is missing one or more required Brain lifecycle hooks".to_owned(),
        ));
    }

    let needed: Vec<&HookInventoryEntry> = ManagedEvent::ALL
        .into_iter()
        .filter_map(|event| matched.get(&event).copied())
        .filter(|entry| entry.trust_status != "trusted")
        .collect();
    if needed.is_empty() {
        return Ok(None);
    }

    let mut merged = InlineTable::new();
    if let Some(table) = existing_hooks_state {
        for (key, item) in table {
            let inline = item_to_inline_table(item)?;
            merged.insert(key, TomlValue::InlineTable(inline));
        }
    }
    for entry in needed {
        let mut state_entry = existing_hooks_state
            .and_then(|table| table.get(&entry.key))
            .map(item_to_inline_table)
            .transpose()?
            .unwrap_or_default();
        state_entry.insert("trusted_hash", TomlValue::from(entry.current_hash.as_str()));
        state_entry.fmt();
        merged.insert(&entry.key, TomlValue::InlineTable(state_entry));
    }
    merged.fmt();
    Ok(Some(format!("hooks.state={merged}")))
}

/// Verify a post-override `hooks/list` inventory against the pre-override
/// inventory: all four Brain hooks are enabled and trusted with identical
/// hashes, and no non-Brain hook gained trust or changed state.
pub(crate) fn verify_post_trust_inventory(
    before: &[HookInventoryEntry],
    after: &[HookInventoryEntry],
    canonical_root: &Path,
) -> Result<(), AgentError> {
    if before.len() != after.len() {
        return Err(AgentError::Frontend(
            "Codex hook inventory changed size after trust overrides".to_owned(),
        ));
    }
    let expected_source = canonical_root.join(".codex/hooks.json");
    let expected_source_str = expected_source
        .to_str()
        .ok_or_else(|| AgentError::Frontend("workspace hook path is not valid UTF-8".to_owned()))?;

    let before_map: BTreeMap<&str, &HookInventoryEntry> =
        before.iter().map(|entry| (entry.key.as_str(), entry)).collect();
    let mut verified_brain = 0usize;

    for entry in after {
        let Some(prev) = before_map.get(entry.key.as_str()) else {
            return Err(AgentError::Frontend(
                "Codex hook inventory introduced an unexpected hook key".to_owned(),
            ));
        };
        if entry.current_hash != prev.current_hash
            || entry.command != prev.command
            || entry.source_path != prev.source_path
            || entry.source != prev.source
            || entry.enabled != prev.enabled
        {
            return Err(AgentError::Frontend(
                "Codex hook inventory changed between pre-trust and post-trust checks".to_owned(),
            ));
        }
        if entry.source == "project" && entry.source_path == expected_source_str {
            let event = parse_codex_event(&entry.event_name).ok_or_else(|| {
                AgentError::Frontend("unexpected Codex project hook event".to_owned())
            })?;
            validate_brain_hook_entry(event, entry)?;
            if entry.trust_status != "trusted" {
                return Err(AgentError::Frontend(
                    "Brain lifecycle hook remained untrusted after scoped override".to_owned(),
                ));
            }
            verified_brain += 1;
        } else if entry.trust_status != prev.trust_status {
            return Err(AgentError::Frontend(
                "non-Brain hook changed trust status after scoped override".to_owned(),
            ));
        }
    }

    if verified_brain != ManagedEvent::ALL.len() {
        return Err(AgentError::Frontend(
            "post-trust Codex inventory did not verify all four Brain lifecycle hooks".to_owned(),
        ));
    }
    Ok(())
}

fn parse_codex_event(event_name: &str) -> Option<ManagedEvent> {
    match event_name {
        "sessionStart" => Some(ManagedEvent::SessionStart),
        "userPromptSubmit" => Some(ManagedEvent::UserPromptSubmit),
        "postToolUse" => Some(ManagedEvent::PostToolUse),
        "stop" => Some(ManagedEvent::Stop),
        _ => None,
    }
}

fn validate_brain_hook_entry(
    event: ManagedEvent,
    entry: &HookInventoryEntry,
) -> Result<(), AgentError> {
    if entry.handler_type != "command"
        || entry.is_async
        || entry.matcher.is_some()
        || !entry.enabled
        || entry.current_hash.is_empty()
    {
        return Err(AgentError::Frontend(
            "Brain lifecycle hook in Codex inventory violated execution contract".to_owned(),
        ));
    }
    let expected_legacy = render_hook_command(
        HookCommandStyle::PortableBrainRoot,
        HookLayout::Legacy,
        event,
    );
    let expected_private = render_hook_command(
        HookCommandStyle::PortableBrainRoot,
        HookLayout::Private,
        event,
    );
    if entry.command != expected_legacy && entry.command != expected_private {
        return Err(AgentError::Frontend(
            "Brain lifecycle hook command in Codex inventory did not match managed script"
                .to_owned(),
        ));
    }
    Ok(())
}

fn item_to_inline_table(item: &Item) -> Result<InlineTable, AgentError> {
    let table_like: &dyn TableLike = item.as_table_like().ok_or_else(|| {
        AgentError::Frontend("expected TOML table when merging Codex trust overrides".to_owned())
    })?;
    let mut inline = InlineTable::new();
    for (key, value_item) in table_like.iter() {
        if let Some(val) = value_item.as_value() {
            inline.insert(key, val.clone());
        } else if value_item.is_table_like() {
            let nested = item_to_inline_table(value_item)?;
            inline.insert(key, TomlValue::InlineTable(nested));
        } else {
            return Err(AgentError::Frontend(
                "unsupported TOML item when merging Codex trust overrides".to_owned(),
            ));
        }
    }
    inline.fmt();
    Ok(inline)
}

#[cfg(test)]
mod tests;
