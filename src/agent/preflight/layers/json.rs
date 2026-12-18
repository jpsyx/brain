//! Strict duplicate-rejecting JSON parsing and canonical Brain artifact recognition.

use std::fmt::Formatter;

use serde::{
    Deserializer,
    de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value};

const BUNDLED_OPENCODE_PLUGIN: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/scripts/opencode_brain_plugin.js"
));

struct UniqueValue;

impl<'de> DeserializeSeed<'de> for UniqueValue {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueVisitor)
    }
}

struct UniqueVisitor;

impl<'de> Visitor<'de> for UniqueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value without duplicate object keys")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(Value::Number(Number::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Number::from_f64(value)
            .map(Value::Number)
            .ok_or_else(|| de::Error::custom("non-finite JSON number"))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(Value::String(value))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(element) = seq.next_element_seed(UniqueValue)? {
            values.push(element);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom("duplicate JSON object key"));
            }
            let value = map.next_value_seed(UniqueValue)?;
            object.insert(key, value);
        }
        Ok(Value::Object(object))
    }
}

/// Parse JSON strictly, rejecting duplicate object keys at any nesting depth
/// and never echoing raw values in the error message.
pub(in crate::agent::preflight) fn parse_json_no_duplicates(
    input: &str,
) -> Result<Value, &'static str> {
    let mut deserializer = serde_json::Deserializer::from_str(input);
    let value = UniqueValue
        .deserialize(&mut deserializer)
        .map_err(|error| {
            if error.to_string().contains("duplicate JSON object key") {
                "duplicate JSON object key"
            } else {
                "malformed JSON"
            }
        })?;
    deserializer.end().map_err(|_| "malformed JSON")?;
    Ok(value)
}

/// Expected Brain hook script for a known lifecycle event name.
#[must_use]
pub(in crate::agent::preflight) fn expected_brain_hook_script(event: &str) -> Option<&'static str> {
    match event {
        "SessionStart" => Some("agent_session_start_hook.py"),
        "Stop" => Some("agent_session_stop_hook.py"),
        "UserPromptSubmit" | "PostToolUse" => Some("receiver_observation_bridge.py"),
        _ => None,
    }
}

/// Whether `command` matches one of Brain's exact canonical managed hook commands
/// for the specific lifecycle `event`. Never performs a suffix match and never
/// accepts un-guarded relative commands.
#[must_use]
pub(in crate::agent::preflight) fn is_known_brain_hook_command_for_event(
    event: &str,
    command: &str,
) -> bool {
    let Some(script) = expected_brain_hook_script(event) else {
        return false;
    };
    let candidates = [
        format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks/{script}""#
        ),
        format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_ROOT}}/.brain/hooks/{script}""#
        ),
        format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR-${{BRAIN_ROOT}}/.brain/hooks}}/{script}""#
        ),
        format!(
            r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_LIFECYCLE_DIR:-${{BRAIN_ROOT}}/.brain/hooks}}/{script}""#
        ),
        format!(r#"python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/.brain/hooks/{script}""#),
        format!(r#"python3 "${{BRAIN_ROOT}}/.brain/hooks/{script}""#),
    ];
    candidates.iter().any(|candidate| candidate == command)
}

/// Whether `command` matches one of Brain's exact canonical managed hook commands.
///
/// Never performs a suffix match.
#[cfg(test)]
#[must_use]
pub(in crate::agent::preflight) fn is_known_brain_hook_command(command: &str) -> bool {
    ["SessionStart", "Stop", "UserPromptSubmit", "PostToolUse"]
        .into_iter()
        .any(|event| is_known_brain_hook_command_for_event(event, command))
}

/// Whether `value` contains unvalidated shell or config substitution syntax.
#[must_use]
pub(in crate::agent::preflight) fn has_unsafe_substitution(value: &str) -> bool {
    value.contains("${")
        || value.contains("$(")
        || value.contains('`')
        || value.contains("{env:")
        || value.contains("{file:")
}

/// Whether `bytes` exactly match Brain's bundled OpenCode lifecycle plugin.
#[must_use]
pub(super) fn is_known_brain_opencode_plugin(bytes: &[u8]) -> bool {
    bytes == BUNDLED_OPENCODE_PLUGIN.as_bytes()
}

/// Whether `value` is a non-empty array, object, non-blank string, or `true`.
#[must_use]
pub(super) fn is_active_code_value(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::String(text) => !text.trim().is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
        Value::Number(_) => true,
    }
}
