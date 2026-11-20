//! The store check (plan unit M1.6): before the first publish or discover of
//! a session, `format.json` is created when absent, or fetched and required
//! to name this protocol, this workspace and no required feature. A mismatch
//! stops every remote stage for the session.

use std::fs;

use anyhow::{Context, bail};
use serde_json::{Value as Json, json};

use super::Ctx;
use crate::PROTOCOL;
use crate::layout::FORMAT;
use crate::model::{WorkspaceId, canonical_bytes};
use crate::publish::remove_if_present;
use crate::remote::{JobId, PutMode, RemoteError};
use crate::transfer::{Poll, Slot};

#[derive(Debug, Default)]
pub(super) enum StoreCheck {
    #[default]
    Unchecked,
    Creating(JobId),
    Fetching(JobId),
    Ready,
    Refused(String),
}

impl StoreCheck {
    pub fn ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    /// Advances the check without waiting. True once the store is known
    /// good. An error when the store was refused.
    pub fn poll(&mut self, ctx: &mut Ctx<'_>, workspace: WorkspaceId) -> anyhow::Result<bool> {
        let file = ctx.paths.incoming.join(FORMAT);
        let next = match std::mem::take(self) {
            Self::Ready => Self::Ready,
            Self::Refused(why) => {
                *self = Self::Refused(why.clone());
                bail!(why);
            }
            Self::Unchecked => {
                if !ctx.transfers.free(Slot::ControlUp) || !ctx.transfers.free(Slot::ControlDown) {
                    Self::Unchecked
                } else if ctx.remote.stat(FORMAT)?.is_some() {
                    let job = ctx.transfers.start(
                        ctx.remote,
                        Slot::ControlDown,
                        FORMAT.to_owned(),
                        None,
                        |remote| remote.start_get(FORMAT, &file),
                    )?;
                    job.map_or(Self::Unchecked, Self::Fetching)
                } else {
                    let out = ctx.paths.outgoing.join(FORMAT);
                    let doc = json!({
                        "protocol": PROTOCOL,
                        "workspace": workspace.to_string(),
                        "required": [],
                        "created_by": ctx.ledger.replica().to_string(),
                        "created_at": ctx.clock.now_ms(),
                    });
                    fs::write(&out, canonical_bytes(&doc)?)
                        .with_context(|| format!("writing {}", out.display()))?;
                    let job = ctx.transfers.start(
                        ctx.remote,
                        Slot::ControlUp,
                        FORMAT.to_owned(),
                        None,
                        |remote| remote.start_put(&out, FORMAT, PutMode::Immutable),
                    )?;
                    job.map_or(Self::Unchecked, Self::Creating)
                }
            }
            Self::Creating(job) => match ctx.transfers.poll(ctx.remote, job) {
                Poll::Done => {
                    remove_if_present(&ctx.paths.outgoing.join(FORMAT))?;
                    Self::Ready
                }
                Poll::Running => Self::Creating(job),
                Poll::Lost => Self::Unchecked,
                // Another replica created it first: read theirs.
                Poll::Failed(error)
                    if matches!(error.downcast_ref(), Some(RemoteError::Immutable(_))) =>
                {
                    Self::Unchecked
                }
                Poll::Failed(error) => return Err(error),
            },
            Self::Fetching(job) => match ctx.transfers.poll(ctx.remote, job) {
                Poll::Done => {
                    let bytes =
                        fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
                    remove_if_present(&file)?;
                    if let Err(why) = check(&bytes, workspace) {
                        *self = Self::Refused(why.clone());
                        bail!(why);
                    }
                    Self::Ready
                }
                Poll::Running => Self::Fetching(job),
                Poll::Lost => Self::Unchecked,
                Poll::Failed(error) => return Err(error),
            },
        };
        *self = next;
        Ok(self.ready())
    }
}

/// Why a store's `format.json` is refused, if it is.
fn check(bytes: &[u8], workspace: WorkspaceId) -> Result<(), String> {
    let doc: Json = serde_json::from_slice(bytes)
        .map_err(|error| format!("the store's format.json is unreadable: {error}"))?;
    if doc["protocol"].as_u64() != Some(u64::from(PROTOCOL)) {
        return Err(format!(
            "the store speaks protocol {}, this engine speaks {PROTOCOL}",
            doc["protocol"]
        ));
    }
    let ours = workspace.to_string();
    if doc["workspace"].as_str() != Some(ours.as_str()) {
        return Err(format!(
            "the store belongs to workspace {}, not to workspace {ours}",
            doc["workspace"]
        ));
    }
    match doc["required"].as_array() {
        Some(required) if required.is_empty() => Ok(()),
        Some(required) => Err(format!(
            "the store requires features this engine does not know: {}",
            Json::Array(required.clone())
        )),
        None => Err("the store's format.json has no required list".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ws() -> WorkspaceId {
        WorkspaceId(uuid::Uuid::from_u128(7))
    }

    fn doc(protocol: u32, workspace: &str, required: &Json) -> Vec<u8> {
        json!({"protocol": protocol, "workspace": workspace, "required": required})
            .to_string()
            .into_bytes()
    }

    #[test]
    fn a_matching_format_is_accepted() {
        assert_eq!(check(&doc(2, &ws().to_string(), &json!([])), ws()), Ok(()));
    }

    #[test]
    fn another_protocol_workspace_or_a_required_feature_is_refused() {
        let ours = ws().to_string();
        assert!(check(&doc(3, &ours, &json!([])), ws()).is_err());
        assert!(check(&doc(2, "someone-else", &json!([])), ws()).is_err());
        assert!(check(&doc(2, &ours, &json!(["gc"])), ws()).is_err());
        assert!(check(b"{\"protocol\":2}", ws()).is_err());
        assert!(check(b"not json", ws()).is_err());
    }
}
