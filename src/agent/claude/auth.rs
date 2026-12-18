//! Read-only Claude `auth status --json` parity and organization enforcement.

use serde_json::Value;

use crate::agent::AgentError;

const COMPARABLE_FIELDS: [&str; 7] = [
    "authMethod",
    "apiProvider",
    "subscriptionType",
    "email",
    "orgId",
    "orgName",
    "accountId",
];

/// Compare native and prepared `claude auth status --json` outputs for login,
/// method, provider, comparable identity, and required organization parity.
pub(crate) fn verify_auth_status_parity(
    native: &Value,
    prepared: &Value,
    required_org: Option<&str>,
) -> Result<(), AgentError> {
    let native_obj = native.as_object().ok_or_else(|| {
        AgentError::Frontend("Claude native auth status is not a JSON object".to_owned())
    })?;
    let prepared_obj = prepared.as_object().ok_or_else(|| {
        AgentError::Frontend("Claude prepared auth status is not a JSON object".to_owned())
    })?;

    if native_obj.get("loggedIn") != Some(&Value::Bool(true))
        || prepared_obj.get("loggedIn") != Some(&Value::Bool(true))
    {
        return Err(AgentError::Frontend(
            "Claude is not logged in under both native and prepared profiles".to_owned(),
        ));
    }

    for field in COMPARABLE_FIELDS {
        let a = native_obj.get(field);
        let b = prepared_obj.get(field);
        if a != b {
            return Err(AgentError::Frontend(format!(
                "Claude auth status mismatch between native and prepared profiles on `{field}`"
            )));
        }
    }

    if let Some(org) = required_org {
        let matches_org = |obj: &serde_json::Map<String, Value>| {
            obj.get("orgId").and_then(Value::as_str) == Some(org)
                || obj.get("orgName").and_then(Value::as_str) == Some(org)
        };
        if !matches_org(native_obj) || !matches_org(prepared_obj) {
            return Err(AgentError::Frontend(
                "Claude auth status could not verify the required organization".to_owned(),
            ));
        }
    }

    Ok(())
}
