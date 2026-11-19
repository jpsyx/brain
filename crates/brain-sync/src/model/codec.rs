//! Canonical bytes, revision ids and the segment-line codec (plan contract 5.1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::{Map, Value as Json};
use sha2::{Digest as _, Sha256};

use super::ids::{Digest, ReplicaId, RevisionId};
use super::revision::{Mutation, Placed, Revision};
use super::strict;
use super::target::Target;
use super::value::Value;

/// Why a revision could not be encoded or decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CodecError {
    /// Not a revision this format can describe.
    Malformed(String),
    /// A target or value kind this engine does not know.
    Unsupported(String),
    /// The stated id is not the digest of the content.
    Mismatch {
        stated: RevisionId,
        actual: RevisionId,
    },
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "malformed revision: {why}"),
            Self::Unsupported(why) => write!(f, "unsupported revision: {why}"),
            Self::Mismatch { stated, actual } => {
                write!(
                    f,
                    "revision id {stated} does not match its content ({actual})"
                )
            }
        }
    }
}

impl std::error::Error for CodecError {}

fn malformed(why: impl fmt::Display) -> CodecError {
    CodecError::Malformed(why.to_string())
}

const REVISION_KEYS: [&str; 7] = ["id", "stream", "seq", "replica", "actor", "at", "mutations"];
const MUTATION_KEYS: [&str; 5] = ["target", "value", "observed", "at", "mtime_ms"];

/// Compact JSON with object keys sorted by code point at every depth. Floats
/// are refused. Keys are sorted here, never left to `serde_json::Map`.
pub fn canonical_bytes(value: &Json) -> Result<Vec<u8>, CodecError> {
    let mut out = Vec::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

fn write_canonical(value: &Json, out: &mut Vec<u8>) -> Result<(), CodecError> {
    match value {
        Json::Number(number) if number.is_f64() => {
            return Err(malformed(format!("float {number}")));
        }
        Json::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical(item, out)?;
            }
            out.push(b']');
        }
        Json::Object(map) => {
            let entries = map.iter().map(|(key, value)| (key.as_str(), value));
            write_object(entries.collect(), out)?;
        }
        scalar => serde_json::to_writer(&mut *out, scalar).map_err(malformed)?,
    }
    Ok(())
}

/// Writes one object with its entries sorted by key, whatever order they
/// arrive in.
pub(super) fn write_object(
    mut entries: Vec<(&str, &Json)>,
    out: &mut Vec<u8>,
) -> Result<(), CodecError> {
    entries.sort_unstable_by_key(|(key, _)| *key);
    out.push(b'{');
    for (index, (key, value)) in entries.into_iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut *out, key).map_err(malformed)?;
        out.push(b':');
        write_canonical(value, out)?;
    }
    out.push(b'}');
    Ok(())
}

/// The SHA-256 of the canonical bytes of the revision without `id`, `stream`
/// and `seq`.
pub fn revision_id(revision: &Revision) -> Result<RevisionId, CodecError> {
    digest_of(&Json::Object(content(revision)?))
}

fn digest_of(content: &Json) -> Result<RevisionId, CodecError> {
    let bytes = canonical_bytes(content)?;
    Ok(RevisionId(Digest(Sha256::digest(bytes).into())))
}

/// Builds a revision and computes its id. Mutation order is kept as given.
pub fn seal(
    replica: ReplicaId,
    actor: &str,
    at: i64,
    mutations: Vec<Mutation>,
) -> Result<Revision, CodecError> {
    let mut revision = Revision {
        id: RevisionId(Digest([0; 32])),
        replica,
        actor: actor.to_owned(),
        at,
        mutations,
        ext: BTreeMap::new(),
    };
    revision.id = revision_id(&revision)?;
    Ok(revision)
}

/// One segment line: the content plus `id`, `stream` and `seq`. Refuses a
/// revision whose `id` is not the digest of its content.
pub fn encode_line(revision: &Revision, placed: &Placed) -> Result<String, CodecError> {
    let mut object = checked_content(revision)?;
    object.insert("id".into(), Json::String(revision.id.to_string()));
    object.insert("stream".into(), Json::String(placed.stream.to_string()));
    object.insert("seq".into(), Json::from(placed.seq));
    let bytes = canonical_bytes(&Json::Object(object))?;
    String::from_utf8(bytes).map_err(malformed)
}

/// The canonical content of a revision without `id`, `stream` and `seq`: the
/// bytes its id is the digest of. Refuses a revision whose id is stale.
pub fn encode_content(revision: &Revision) -> Result<String, CodecError> {
    let bytes = canonical_bytes(&Json::Object(checked_content(revision)?))?;
    String::from_utf8(bytes).map_err(malformed)
}

/// Reads what [`encode_content`] wrote and verifies it against `id`.
pub fn decode_content(text: &str, id: RevisionId) -> Result<Revision, CodecError> {
    let Json::Object(object) = strict::parse(text).map_err(malformed)? else {
        return Err(malformed("a revision is a JSON object"));
    };
    verified(object, id)
}

fn checked_content(revision: &Revision) -> Result<Map<String, Json>, CodecError> {
    let object = content(revision)?;
    let actual = digest_of(&Json::Object(object.clone()))?;
    if actual != revision.id {
        return Err(malformed(format!(
            "stated id {} is not the digest of the content ({actual})",
            revision.id
        )));
    }
    Ok(object)
}

fn content(revision: &Revision) -> Result<Map<String, Json>, CodecError> {
    let mut object = with_ext(&revision.ext, &REVISION_KEYS)?;
    let mut targets = BTreeSet::new();
    let mut mutations = Vec::with_capacity(revision.mutations.len());
    for mutation in &revision.mutations {
        if !targets.insert(&mutation.target) {
            return Err(malformed(format!(
                "two mutations on {}",
                mutation.target.key()
            )));
        }
        mutations.push(Json::Object(mutation_json(mutation)?));
    }
    object.insert("replica".into(), Json::String(revision.replica.to_string()));
    object.insert("actor".into(), Json::String(revision.actor.clone()));
    object.insert("at".into(), Json::from(revision.at));
    object.insert("mutations".into(), Json::Array(mutations));
    Ok(object)
}

fn mutation_json(mutation: &Mutation) -> Result<Map<String, Json>, CodecError> {
    check_mtime(mutation)?;
    let mut object = with_ext(&mutation.ext, &MUTATION_KEYS)?;
    object.insert("target".into(), to_json(&mutation.target)?);
    object.insert("value".into(), to_json(&mutation.value)?);
    let observed = mutation
        .observed
        .iter()
        .map(|id| Json::String(id.to_string()));
    object.insert("observed".into(), Json::Array(observed.collect()));
    object.insert("at".into(), Json::from(mutation.at));
    if let Some(mtime) = mutation.mtime_ms {
        object.insert("mtime_ms".into(), Json::from(mtime));
    }
    Ok(object)
}

fn to_json(value: &impl serde::Serialize) -> Result<Json, CodecError> {
    serde_json::to_value(value).map_err(malformed)
}

fn with_ext(
    ext: &BTreeMap<String, Json>,
    reserved: &[&str],
) -> Result<Map<String, Json>, CodecError> {
    if let Some(key) = ext.keys().find(|key| reserved.contains(&key.as_str())) {
        return Err(malformed(format!("extension key {key:?} is reserved")));
    }
    Ok(ext
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

/// `mtime_ms` belongs to file mutations with a blob value, and only to them.
fn check_mtime(mutation: &Mutation) -> Result<(), CodecError> {
    let file_blob = matches!(
        (&mutation.target, &mutation.value),
        (Target::File(_), Value::Blob { .. })
    );
    if mutation.mtime_ms.is_some() && !file_blob {
        return Err(malformed("mtime_ms on a mutation that is not a file blob"));
    }
    Ok(())
}

/// Parses one segment line and verifies its id. The id is checked against the
/// raw content first, so `Unsupported` always describes an authentic revision.
pub fn decode_line(line: &str) -> Result<(Revision, Placed), CodecError> {
    let json = strict::parse(line).map_err(malformed)?;
    let Json::Object(mut object) = json else {
        return Err(malformed("a revision is a JSON object"));
    };
    let stated: RevisionId = parse_str(&take(&mut object, "id")?, "id")?;
    let stream = parse_str(&take(&mut object, "stream")?, "stream")?;
    let seq = take(&mut object, "seq")?
        .as_u64()
        .filter(|seq| *seq >= 1)
        .ok_or_else(|| malformed("seq is an integer from 1"))?;
    Ok((verified(object, stated)?, Placed { stream, seq }))
}

/// Checks the raw content against the stated id first, so `Unsupported`
/// always describes an authentic revision.
fn verified(object: Map<String, Json>, stated: RevisionId) -> Result<Revision, CodecError> {
    let content = Json::Object(object);
    let actual = digest_of(&content)?;
    if actual != stated {
        return Err(CodecError::Mismatch { stated, actual });
    }
    let Json::Object(object) = content else {
        unreachable!("built as an object above")
    };
    let revision = read_content(object, stated)?;
    if revision_id(&revision)? != stated {
        return Err(malformed("content is not in its canonical form"));
    }
    Ok(revision)
}

fn read_content(mut object: Map<String, Json>, id: RevisionId) -> Result<Revision, CodecError> {
    let replica = parse_str(&take(&mut object, "replica")?, "replica")?;
    let Json::String(actor) = take(&mut object, "actor")? else {
        return Err(malformed("actor is a string"));
    };
    let at = take_i64(&mut object, "at")?;
    let Json::Array(items) = take(&mut object, "mutations")? else {
        return Err(malformed("mutations is an array"));
    };
    let mutations = items
        .into_iter()
        .map(decode_mutation)
        .collect::<Result<_, _>>()?;
    Ok(Revision {
        id,
        replica,
        actor,
        at,
        mutations,
        ext: object.into_iter().collect(),
    })
}

fn decode_mutation(json: Json) -> Result<Mutation, CodecError> {
    let Json::Object(mut object) = json else {
        return Err(malformed("a mutation is an object"));
    };
    let target_json = take(&mut object, "target")?;
    check_kind(
        &target_json,
        "target",
        &[],
        &Target::KINDS,
        Target::fields_of,
    )?;
    let target: Target = serde_json::from_value(target_json).map_err(malformed)?;
    let value_json = take(&mut object, "value")?;
    check_kind(
        &value_json,
        "value",
        &Value::UNIT_KINDS,
        &Value::OBJECT_KINDS,
        Value::fields_of,
    )?;
    let value: Value = serde_json::from_value(value_json).map_err(malformed)?;
    let observed = decode_observed(take(&mut object, "observed")?)?;
    let at = take_i64(&mut object, "at")?;
    let mtime_ms = match object.remove("mtime_ms") {
        None => None,
        Some(json) => Some(
            json.as_i64()
                .ok_or_else(|| malformed("mtime_ms is an integer"))?,
        ),
    };
    let mutation = Mutation {
        target,
        value,
        observed,
        at,
        mtime_ms,
        ext: object.into_iter().collect(),
    };
    check_mtime(&mutation)?;
    Ok(mutation)
}

/// Reports a kind this engine does not know as `Unsupported`, including an
/// unknown key inside a known kind, so a newer writer's additions are never
/// mistaken for corruption.
fn check_kind(
    json: &Json,
    what: &str,
    unit_kinds: &[&str],
    object_kinds: &[&str],
    fields_of: fn(&str) -> Option<&'static [&'static str]>,
) -> Result<(), CodecError> {
    let unsupported = |kind: &str| Err(CodecError::Unsupported(format!("{what} kind {kind:?}")));
    match json {
        Json::String(kind) if !unit_kinds.contains(&kind.as_str()) => unsupported(kind),
        Json::Object(map) if map.len() == 1 => {
            let (kind, inner) = map.iter().next().expect("one entry");
            if !object_kinds.contains(&kind.as_str()) {
                return unsupported(kind);
            }
            match (fields_of(kind), inner) {
                (Some(fields), Json::Object(inner)) => inner
                    .keys()
                    .find(|key| !fields.contains(&key.as_str()))
                    .map_or(Ok(()), |key| unsupported(&format!("{kind}.{key}"))),
                _ => Ok(()),
            }
        }
        Json::String(_) | Json::Object(_) => Ok(()),
        _ => Err(malformed(format!("{what} is a string or a one-key object"))),
    }
}

fn decode_observed(json: Json) -> Result<BTreeSet<RevisionId>, CodecError> {
    let Json::Array(items) = json else {
        return Err(malformed("observed is an array"));
    };
    let ids: Vec<RevisionId> = items
        .iter()
        .map(|item| parse_str(item, "observed"))
        .collect::<Result<_, _>>()?;
    if ids.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(malformed("observed is sorted ascending without duplicates"));
    }
    Ok(ids.into_iter().collect())
}

fn take(object: &mut Map<String, Json>, key: &str) -> Result<Json, CodecError> {
    object
        .remove(key)
        .ok_or_else(|| malformed(format!("missing {key}")))
}

fn take_i64(object: &mut Map<String, Json>, key: &str) -> Result<i64, CodecError> {
    take(object, key)?
        .as_i64()
        .ok_or_else(|| malformed(format!("{key} is an integer")))
}

fn parse_str<T: std::str::FromStr>(json: &Json, what: &str) -> Result<T, CodecError>
where
    T::Err: fmt::Display,
{
    let text = json
        .as_str()
        .ok_or_else(|| malformed(format!("{what} is a string")))?;
    text.parse()
        .map_err(|why| malformed(format!("{what}: {why}")))
}
