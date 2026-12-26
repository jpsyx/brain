//! Read-only Claude `auth status --json` parity and organization enforcement.

use serde_json::{Map, Value};

use crate::agent::AgentError;

/// Fields that describe the stored login itself, so both profiles must agree on
/// them, including on leaving one out.
const LOGIN_FIELDS: [&str; 4] = [
    "authMethod",
    "apiProvider",
    "subscriptionType",
    "storedLoginOrganizationUuid",
];

/// Account metadata that Claude reads from its profile. Brain never copies it
/// into the private profile, so a claude.ai login reports it as null there.
const ACCOUNT_FIELDS: [&str; 4] = ["email", "orgId", "orgName", "accountId"];

/// Compare native and prepared `claude auth status --json` outputs for login,
/// method, provider, plan, stored organization, account identity when both
/// supply it, and required organization parity.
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

    let mismatch = |field: &str| {
        AgentError::Frontend(format!(
            "Claude auth status mismatch between native and prepared profiles on `{field}`"
        ))
    };
    for field in LOGIN_FIELDS {
        if native_obj.get(field) != prepared_obj.get(field) {
            return Err(mismatch(field));
        }
    }
    for field in ACCOUNT_FIELDS {
        if let (Some(native), Some(prepared)) =
            (supplied(native_obj, field), supplied(prepared_obj, field))
            && native != prepared
        {
            return Err(mismatch(field));
        }
    }

    if let Some(org) = required_org {
        let matches_org = |obj: &Map<String, Value>| {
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

fn supplied<'a>(status: &'a Map<String, Value>, field: &str) -> Option<&'a Value> {
    status.get(field).filter(|value| !value.is_null())
}
