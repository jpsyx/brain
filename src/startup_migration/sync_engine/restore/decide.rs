//! The `down` rule for one workspace's remote manifest (M7.6 B3, spec 2.3):
//! a pure decision on the parsed remote manifest and the saved copy. Only a
//! manifest that requires exactly the sync engine's Brain is ever written,
//! and only its minimum changes: the design's `down` "restores the
//! manifest's previous minimum version", and every other field, including
//! one changed while the new engine ran, stays.

use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use crate::startup_migration::SYNC_ENGINE;
use crate::startup_migration::version::Version;
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};
use crate::workspace::{WorkspaceId, WorkspaceManifest};

/// What `down` does to one workspace's remote manifest.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// The remote holds no manifest, or one the engine does not require:
    /// it is never written.
    Nothing,
    /// Put `bytes` back. `merged` when the remote's other fields changed
    /// since the upgrade and are kept.
    Write { bytes: Vec<u8>, merged: bool },
    /// The new engine set the workspace up and the legacy engine never
    /// synced it: the remote stays as it is.
    NewEngineOnly,
    /// The workspace stays on the new engine, for this reason.
    Refuse(String),
}

/// What `down` read of one workspace.
pub(super) struct Facts<'a> {
    pub(super) name: &'a str,
    pub(super) id: WorkspaceId,
    /// The state directory, named in the no-copy refusal.
    pub(super) state: &'a Path,
    /// The store's prefix in the remote root, named in the
    /// unreadable-minimum refusal.
    pub(super) v2_path: &'a str,
    /// The remote manifest; `None` when absent or blank, `Value::Null`
    /// when it is not JSON.
    pub(super) current: Option<&'a Value>,
    /// The saved copy as JSON and as its bytes, already checked to be a
    /// valid manifest of `id`.
    pub(super) saved: Option<(&'a Value, &'a [u8])>,
    /// The saved copy is the one kept in `state`: the store holds none.
    pub(super) saved_kept: bool,
}

/// The decision for `facts`. `set_up_by_new_engine` lists the bucket, and
/// is asked only for a raised manifest with no saved copy.
///
/// # Errors
///
/// Only when `set_up_by_new_engine` fails.
pub(super) fn decide(
    facts: &Facts<'_>,
    set_up_by_new_engine: impl FnOnce() -> Result<bool>,
) -> Result<Decision> {
    let name = facts.name;
    let Some(current) = facts.current else {
        return Ok(Decision::Nothing);
    };
    let Some((minimum, minimum_text)) = minimum_of(current) else {
        return Ok(Decision::Refuse(unreadable_minimum(facts)));
    };
    if minimum < SYNC_ENGINE {
        return Ok(Decision::Nothing);
    }
    let Some((saved, saved_bytes)) = facts.saved else {
        return Ok(if set_up_by_new_engine()? {
            Decision::NewEngineOnly
        } else {
            Decision::Refuse(no_saved_copy(name, facts.state))
        });
    };
    if minimum > SYNC_ENGINE {
        return Ok(Decision::Refuse(format!(
            "the remote workspace manifest of {name} requires Brain {minimum_text}, newer than the sync engine; no older Brain can sync it, so it stays on the new engine"
        )));
    }
    let restored = match minimum_of(saved) {
        Some((saved_minimum, text)) if saved_minimum < SYNC_ENGINE => text,
        other => {
            let text = other.map_or("an unreadable version", |(_, text)| text);
            return Ok(Decision::Refuse(format!(
                "{name}: the saved copy of the legacy workspace manifest is itself raised (it requires Brain {text}); Brain never keeps such a copy, so it cannot be put back"
            )));
        }
    };
    let mut target = current.clone();
    target["minimum_brain_version"] = Value::String(restored.to_owned());
    if target == *saved {
        return Ok(Decision::Write {
            bytes: saved_bytes.to_vec(),
            merged: false,
        });
    }
    Ok(match rewrite(&target, facts.id) {
        Ok(bytes) => Decision::Write {
            bytes,
            merged: true,
        },
        Err(reason) => Decision::Refuse(format!(
            "{name}: the remote workspace manifest with its saved minimum Brain version put back is not a valid manifest of this workspace ({reason}); nothing was written"
        )),
    })
}

/// A manifest's minimum Brain version, parsed and as written.
fn minimum_of(manifest: &Value) -> Option<(Version, &str)> {
    let text = manifest.get("minimum_brain_version")?.as_str()?;
    Some((Version::parse(text).ok()?, text))
}

/// `target` as the raise writes a manifest: validated, pretty JSON and a
/// newline.
fn rewrite(target: &Value, id: WorkspaceId) -> std::result::Result<Vec<u8>, String> {
    let manifest =
        WorkspaceManifest::parse(target.to_string().as_bytes(), env!("CARGO_PKG_VERSION"))
            .map_err(|error| error.to_string())?;
    if manifest.workspace_id() != id {
        return Err(format!("it names workspace {}", manifest.workspace_id()));
    }
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn no_saved_copy(name: &str, state: &Path) -> String {
    format!(
        "{name}: the remote workspace manifest requires the new sync engine's Brain, and {}; copy it into the sync store as {LEGACY_MANIFEST}",
        no_copy_here(state)
    )
}

/// The refusal for a manifest whose minimum cannot be read, naming the
/// copy that exists: the store's, the one kept in the state directory, or
/// the one the Mac that built the store keeps.
fn unreadable_minimum(facts: &Facts<'_>) -> String {
    let name = facts.name;
    let lead =
        format!("{name}: the remote workspace manifest has no readable minimum Brain version");
    let copy = match (facts.saved, facts.saved_kept) {
        (None, _) => {
            return format!(
                "{lead}, and {}; copy it over {WORKSPACE_MANIFEST} in the workspace's remote, then run the downgrade again",
                no_copy_here(facts.state)
            );
        }
        (Some(_), false) => format!("{}/{LEGACY_MANIFEST}", facts.v2_path),
        (Some(_), true) => facts.state.join(LEGACY_MANIFEST).display().to_string(),
    };
    format!(
        "{lead}; to put the legacy one back, copy {copy} over {WORKSPACE_MANIFEST} in the workspace's remote, then run the downgrade again"
    )
}

fn no_copy_here(state: &Path) -> String {
    format!(
        "there is no saved copy of the legacy one to put back (neither {LEGACY_MANIFEST} in the sync store nor in {}). The Mac that built the store keeps it as sync-v2/{LEGACY_MANIFEST} in that workspace's cache directory",
        state.display()
    )
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::*;

    const ID: &str = "e806258e-491a-436d-9db4-a5ca9903e0d4";
    const INGRESS: &str = "7a0c1d2e-3f40-4152-8637-48596a7b8c9d";
    const OTHER_INGRESS: &str = "1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b";

    fn manifest(minimum: &str, ingress: &str) -> Value {
        json!({
            "schema_version": 1,
            "workspace_id": ID,
            "receiver_ingress_id": ingress,
            "minimum_brain_version": minimum,
        })
    }

    fn pretty(value: &Value) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(value).expect("JSON");
        bytes.push(b'\n');
        bytes
    }

    /// `decide` for `current` and `saved`, with `new_engine_only` as the
    /// bucket listing's answer.
    fn run(current: Option<&Value>, saved: Option<&Value>, new_engine_only: bool) -> Decision {
        let saved_bytes = saved.map(pretty);
        let facts = Facts {
            name: "family",
            id: WorkspaceId::parse(ID).expect("a UUID"),
            state: Path::new("/cache/sync-v2"),
            v2_path: "brain-sync-v2",
            current,
            saved: saved.zip(saved_bytes.as_deref()),
            saved_kept: false,
        };
        decide(&facts, || Ok(new_engine_only)).expect("a decision")
    }

    fn refusal(decision: Decision) -> String {
        match decision {
            Decision::Refuse(text) => text,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn decide_an_absent_or_blank_manifest_writes_nothing() {
        let saved = manifest("0.108.3", INGRESS);
        assert_eq!(run(None, Some(&saved), false), Decision::Nothing);
        assert_eq!(run(None, None, false), Decision::Nothing);
    }

    #[test]
    fn decide_a_manifest_below_the_engine_is_never_written() {
        let saved = manifest("0.108.3", INGRESS);
        for minimum in ["0.108.3", "0.111.0", "0.111.99"] {
            let current = manifest(minimum, OTHER_INGRESS);
            assert_eq!(
                run(Some(&current), Some(&saved), false),
                Decision::Nothing,
                "{minimum}"
            );
            assert_eq!(
                run(Some(&current), None, false),
                Decision::Nothing,
                "{minimum}"
            );
        }
    }

    #[test]
    fn decide_a_raised_manifest_without_a_saved_copy_keeps_the_earlier_rules() {
        // D2: equal or above, with no copy, is today's rule.
        for minimum in ["0.112.0", "0.112.62", "0.200.0"] {
            let current = manifest(minimum, INGRESS);
            assert_eq!(
                run(Some(&current), None, true),
                Decision::NewEngineOnly,
                "{minimum}"
            );
            let text = refusal(run(Some(&current), None, false));
            assert!(text.contains("no saved copy"), "{text}");
            assert!(text.contains("/cache/sync-v2"), "{text}");
        }
    }

    #[test]
    fn decide_restores_the_saved_copy_byte_for_byte() {
        let current = manifest("0.112.0", INGRESS);
        let saved = manifest("0.108.3", INGRESS);
        // Compact bytes: the write must be these, not a reformatting.
        let saved_bytes = serde_json::to_vec(&saved).expect("JSON");
        let facts = Facts {
            name: "family",
            id: WorkspaceId::parse(ID).expect("a UUID"),
            state: Path::new("/cache/sync-v2"),
            v2_path: "brain-sync-v2",
            current: Some(&current),
            saved: Some((&saved, &saved_bytes)),
            saved_kept: false,
        };

        let decision =
            decide(&facts, || panic!("no listing with a saved copy")).expect("a decision");

        assert_eq!(
            decision,
            Decision::Write {
                bytes: saved_bytes,
                merged: false
            }
        );
    }

    #[test]
    fn decide_keeps_the_fields_changed_since_the_upgrade() {
        let current = manifest("0.112.0", OTHER_INGRESS);
        let saved = manifest("0.108.3", INGRESS);

        let Decision::Write { bytes, merged } = run(Some(&current), Some(&saved), false) else {
            panic!("expected a write");
        };

        assert!(merged);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).expect("JSON"),
            manifest("0.108.3", OTHER_INGRESS)
        );
        assert!(bytes.ends_with(b"}\n"), "serialized like the raise");
    }

    #[test]
    fn decide_refuses_a_target_the_manifest_schema_rejects() {
        let mut current = manifest("0.112.0", INGRESS);
        current["note"] = json!("a hand edit");
        let saved = manifest("0.108.3", INGRESS);

        let text = refusal(run(Some(&current), Some(&saved), false));

        assert!(text.contains("nothing was written"), "{text}");
    }

    #[test]
    fn decide_refuses_a_saved_copy_that_is_itself_raised() {
        let current = manifest("0.112.0", INGRESS);
        let saved = manifest("0.112.0", OTHER_INGRESS);

        let text = refusal(run(Some(&current), Some(&saved), false));

        assert!(text.contains("is itself raised"), "{text}");
    }

    #[test]
    fn decide_refuses_a_manifest_raised_above_the_engine() {
        let current = manifest("0.200.0", INGRESS);
        let saved = manifest("0.108.3", INGRESS);

        assert_eq!(
            refusal(run(Some(&current), Some(&saved), false)),
            "the remote workspace manifest of family requires Brain 0.200.0, newer than the sync engine; no older Brain can sync it, so it stays on the new engine"
        );
    }

    #[test]
    fn decide_refuses_a_manifest_without_a_readable_minimum() {
        for current in [
            json!({"schema_version": 1}),
            Value::Null,
            json!({"minimum_brain_version": "v1"}),
        ] {
            let saved = manifest("0.108.3", INGRESS);
            let text = refusal(run(Some(&current), Some(&saved), false));
            assert!(text.contains("no readable minimum Brain version"), "{text}");
            assert!(
                text.contains(
                    "copy brain-sync-v2/legacy-manifest.json over .config/workspace.json"
                ),
                "names the remedy: {text}"
            );
        }
    }

    /// The remedy names the copy that exists: the kept one in the state
    /// directory when the store has none, and no copy when there is none.
    #[test]
    fn decide_an_unreadable_minimum_names_the_copy_that_exists() {
        let current = json!({"schema_version": 1});
        let saved = manifest("0.108.3", INGRESS);
        let saved_bytes = pretty(&saved);
        let mut facts = Facts {
            name: "family",
            id: WorkspaceId::parse(ID).expect("a UUID"),
            state: Path::new("/cache/sync-v2"),
            v2_path: "brain-sync-v2",
            current: Some(&current),
            saved: Some((&saved, &saved_bytes)),
            saved_kept: true,
        };

        let kept = refusal(decide(&facts, || Ok(false)).expect("a decision"));
        assert!(
            kept.contains("copy /cache/sync-v2/legacy-manifest.json over .config/workspace.json"),
            "names the kept copy: {kept}"
        );

        facts.saved = None;
        facts.saved_kept = false;
        let none = refusal(decide(&facts, || Ok(false)).expect("a decision"));
        assert!(none.contains("no readable minimum Brain version"), "{none}");
        assert!(none.contains("no saved copy"), "{none}");
        assert!(
            !none.contains("copy brain-sync-v2/legacy-manifest.json over"),
            "names no copy that does not exist: {none}"
        );
    }
}
