use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use super::*;

/// One named change applied to a fixture.
type Edit<T> = Box<dyn Fn(&mut T)>;

pub(super) const GOLDEN_ID: &str =
    "b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c";
pub(super) const GOLDEN_BLOB: &str =
    "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
const REPLICA: &str = "11111111-1111-4111-8111-111111111111";
/// A valid UUID in uppercase, which the wire refuses.
const UPPER_UUID: &str = "ABCDEF01-1111-4111-8111-111111111111";
pub(super) const STREAM: &str = "22222222-2222-4222-8222-222222222222";

pub(super) fn golden_mutation() -> Mutation {
    let blob: Digest = GOLDEN_BLOB.parse().unwrap();
    Mutation {
        target: Target::File(RelPath::new("notes/a.md").unwrap()),
        value: Value::Blob {
            sha256: blob,
            len: 6,
        },
        observed: BTreeSet::new(),
        at: 1_763_499_990_000,
        mtime_ms: Some(1_763_499_990_000),
        ext: BTreeMap::new(),
    }
}

pub(super) fn replica() -> ReplicaId {
    ReplicaId(REPLICA.parse().unwrap())
}

pub(super) fn placed(seq: u64) -> Placed {
    Placed {
        stream: StreamId(STREAM.parse().unwrap()),
        seq,
    }
}

pub(super) fn golden_revision() -> Revision {
    seal(
        replica(),
        "member",
        1_763_500_000_000,
        vec![golden_mutation()],
    )
    .unwrap()
}

/// Recomputes the id of a hand-edited line so only the edit under test fails.
pub(super) fn reseal_line(mut object: serde_json::Value) -> String {
    let map = object.as_object_mut().unwrap();
    for key in ["id", "stream", "seq"] {
        map.remove(key);
    }
    let digest = sha2_hex(&canonical_bytes(&object).unwrap());
    let map = object.as_object_mut().unwrap();
    map.insert("id".into(), json!(digest));
    map.insert("stream".into(), json!(STREAM));
    map.insert("seq".into(), json!(1));
    String::from_utf8(canonical_bytes(&object).unwrap()).unwrap()
}

fn sha2_hex(bytes: &[u8]) -> String {
    use sha2::{Digest as _, Sha256};
    Digest(Sha256::digest(bytes).into()).to_string()
}

#[test]
fn golden_revision_has_the_documented_id() {
    let revision = golden_revision();
    assert_eq!(revision.id.to_string(), GOLDEN_ID);
    let line = encode_line(&revision, &placed(1)).unwrap();
    assert_eq!(
        line,
        concat!(
            r#"{"actor":"member","at":1763500000000,"#,
            r#""id":"b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c","#,
            r#""mutations":[{"at":1763499990000,"mtime_ms":1763499990000,"observed":[],"#,
            r#""target":{"file":"notes/a.md"},"value":{"blob":{"len":6,"#,
            r#""sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"}}}],"#,
            r#""replica":"11111111-1111-4111-8111-111111111111","seq":1,"#,
            r#""stream":"22222222-2222-4222-8222-222222222222"}"#
        )
    );
    let (decoded, at) = decode_line(&line).unwrap();
    assert_eq!(decoded, revision);
    assert_eq!(at.seq, 1);
}

#[test]
fn id_ignores_stream_and_seq() {
    let revision = golden_revision();
    let other = Placed {
        stream: StreamId("33333333-3333-4333-8333-333333333333".parse().unwrap()),
        seq: 42,
    };
    let (first, first_at) = decode_line(&encode_line(&revision, &placed(1)).unwrap()).unwrap();
    let (second, second_at) = decode_line(&encode_line(&revision, &other).unwrap()).unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(first_at, placed(1));
    assert_eq!(second_at, other);
}

#[test]
fn id_changes_when_any_content_field_changes() {
    let base = golden_revision();
    let other_id: RevisionId = RevisionId(GOLDEN_BLOB.parse().unwrap());
    let edits: Vec<(&str, Edit<Revision>)> = vec![
        ("actor", Box::new(|r| r.actor = "other".into())),
        ("revision at", Box::new(|r| r.at += 1)),
        (
            "replica",
            Box::new(|r| {
                r.replica = ReplicaId("33333333-3333-4333-8333-333333333333".parse().unwrap());
            }),
        ),
        (
            "value",
            Box::new(|r| {
                r.mutations[0].value = Value::Deleted;
                r.mutations[0].mtime_ms = None;
            }),
        ),
        ("mutation at", Box::new(|r| r.mutations[0].at += 1)),
        (
            "observed",
            Box::new(move |r| {
                r.mutations[0].observed.insert(other_id);
            }),
        ),
        (
            "unknown revision key",
            Box::new(|r| {
                r.ext.insert("future".into(), json!(1));
            }),
        ),
        (
            "unknown mutation key",
            Box::new(|r| {
                r.mutations[0].ext.insert("future".into(), json!("x"));
            }),
        ),
    ];
    for (name, edit) in edits {
        let mut changed = base.clone();
        edit(&mut changed);
        assert_ne!(revision_id(&changed).unwrap(), base.id, "{name}");
    }
}

#[test]
fn canonical_bytes_sort_keys_at_every_depth() {
    // `serde_json::Map` already iterates sorted, so hand the writer its
    // entries in reverse order to prove it sorts them itself.
    let nested = json!({"z": 1, "m": [{"y": 2, "b": 1}], "a": 1});
    let text = json!("é\"\n");
    let mut out = Vec::new();
    codec::write_object(vec![("z", &nested), ("m", &nested), ("a", &text)], &mut out).unwrap();
    let nested = r#"{"a":1,"m":[{"b":1,"y":2}],"z":1}"#;
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!(r#"{{"a":"é\"\n","m":{nested},"z":{nested}}}"#)
    );
}

#[test]
fn canonical_bytes_reject_floats() {
    for value in [json!(1.5), json!({"a": 1.5}), json!([1, [2, {"b": 1.5}]])] {
        assert!(
            matches!(canonical_bytes(&value), Err(CodecError::Malformed(_))),
            "{value}"
        );
    }
}

#[test]
fn unknown_fields_survive_a_round_trip_and_keep_the_id() {
    let line = encode_line(&golden_revision(), &placed(1)).unwrap();
    let mut object: serde_json::Value = serde_json::from_str(&line).unwrap();
    object["future"] = json!({"nested": [1, "two"]});
    object["mutations"][0]["hint"] = json!("kept");
    let line = reseal_line(object);
    let (decoded, at) = decode_line(&line).unwrap();
    assert_eq!(decoded.ext["future"], json!({"nested": [1, "two"]}));
    assert_eq!(decoded.mutations[0].ext["hint"], json!("kept"));
    assert_eq!(revision_id(&decoded).unwrap(), decoded.id);
    assert_eq!(encode_line(&decoded, &at).unwrap(), line);
}

#[test]
fn decode_rejects_a_line_whose_id_does_not_match() {
    let line = encode_line(&golden_revision(), &placed(1)).unwrap();
    let tampered = line.replace(r#""actor":"member""#, r#""actor":"mallory""#);
    assert!(matches!(
        decode_line(&tampered),
        Err(CodecError::Mismatch { .. })
    ));
}

#[test]
fn decode_reports_an_unknown_target_kind() {
    let line = encode_line(&golden_revision(), &placed(1)).unwrap();
    let mut object: serde_json::Value = serde_json::from_str(&line).unwrap();
    object["mutations"][0]["target"] = json!({"folder": "x"});
    object["mutations"][0]
        .as_object_mut()
        .unwrap()
        .remove("mtime_ms");
    let line = reseal_line(object);
    assert!(matches!(
        decode_line(&line),
        Err(CodecError::Unsupported(_))
    ));
}

#[test]
fn decode_reports_an_unknown_value_kind() {
    let line = encode_line(&golden_revision(), &placed(1)).unwrap();
    let mut object: serde_json::Value = serde_json::from_str(&line).unwrap();
    object["mutations"][0]["value"] = json!({"link": "x"});
    object["mutations"][0]
        .as_object_mut()
        .unwrap()
        .remove("mtime_ms");
    let line = reseal_line(object);
    assert!(matches!(
        decode_line(&line),
        Err(CodecError::Unsupported(_))
    ));
}

#[test]
fn decode_rejects_malformed_lines() {
    let line = encode_line(&golden_revision(), &placed(1)).unwrap();
    let base: serde_json::Value = serde_json::from_str(&line).unwrap();
    let edits: Vec<(&str, Edit<serde_json::Value>)> = vec![
        ("float at", Box::new(|o| o["at"] = json!(1.5))),
        (
            "missing actor",
            Box::new(|o| {
                o.as_object_mut().unwrap().remove("actor");
            }),
        ),
        (
            "uppercase replica",
            Box::new(|o| o["replica"] = json!(UPPER_UUID)),
        ),
        (
            "unsorted observed",
            Box::new(|o| {
                o["mutations"][0]["observed"] = json!([GOLDEN_ID, GOLDEN_BLOB]);
            }),
        ),
        (
            "missing observed",
            Box::new(|o| {
                o["mutations"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("observed");
            }),
        ),
        (
            "unsafe path",
            Box::new(|o| o["mutations"][0]["target"] = json!({"file": "../a"})),
        ),
        (
            "mtime on a deletion",
            Box::new(|o| o["mutations"][0]["value"] = json!("deleted")),
        ),
        ("float in ext", Box::new(|o| o["future"] = json!(2.5))),
    ];
    for (name, edit) in edits {
        let mut object = base.clone();
        edit(&mut object);
        let line = reseal_line_lenient(object);
        assert!(
            matches!(decode_line(&line), Err(CodecError::Malformed(_))),
            "{name}: {:?}",
            decode_line(&line)
        );
    }
    let zero_seq = line.replace(r#""seq":1"#, r#""seq":0"#);
    assert!(matches!(
        decode_line(&zero_seq),
        Err(CodecError::Malformed(_))
    ));
    assert!(matches!(
        decode_line("not json"),
        Err(CodecError::Malformed(_))
    ));
}

/// Like `reseal_line`, but tolerates content the canonical writer refuses.
pub(super) fn reseal_line_lenient(object: serde_json::Value) -> String {
    if canonical_bytes(&object).is_ok() {
        reseal_line(object)
    } else {
        object.to_string()
    }
}

#[test]
fn seal_rejects_two_mutations_on_one_target() {
    let mut second = golden_mutation();
    second.value = Value::Deleted;
    second.mtime_ms = None;
    assert!(seal(replica(), "member", 1, vec![golden_mutation(), second]).is_err());
}

#[test]
fn seal_keeps_mutation_order() {
    let mut second = golden_mutation();
    second.target = Target::File(RelPath::new("a.md").unwrap());
    let revision = seal(
        replica(),
        "member",
        1,
        vec![golden_mutation(), second.clone()],
    )
    .unwrap();
    assert_eq!(revision.mutations[1], second);
}

#[test]
fn rel_path_rejects_unsafe_paths() {
    for bad in ["", "/a", "a/../b", "a//b", "./a", "a/", "..", "."] {
        assert!(RelPath::new(bad).is_err(), "{bad:?}");
    }
    for good in ["notes/a b.md", "notas/canción.md", "a"] {
        assert_eq!(RelPath::new(good).unwrap().as_str(), good);
    }
    let path = RelPath::new("notes/a.md").unwrap();
    assert_eq!(
        path.under(std::path::Path::new("/root")),
        std::path::PathBuf::from("/root/notes/a.md")
    );
}

#[test]
fn target_key_is_canonical() {
    let target = Target::Field {
        table: RelPath::new("tasks/tasks.csv").unwrap(),
        row: "10000000-0000-4000-8000-000000000001".into(),
        field: "status".into(),
    };
    assert_eq!(
        target.key(),
        r#"{"field":{"field":"status","row":"10000000-0000-4000-8000-000000000001","table":"tasks/tasks.csv"}}"#
    );
    assert_eq!(target.doc().unwrap().as_str(), "tasks/tasks.csv");
    assert_eq!(Target::File(RelPath::new("a").unwrap()).doc(), None);
}

#[test]
fn ids_round_trip_as_lowercase_strings() {
    let digest: Digest = GOLDEN_BLOB.parse().unwrap();
    assert_eq!(digest.to_string(), GOLDEN_BLOB);
    assert!(GOLDEN_BLOB.to_uppercase().parse::<Digest>().is_err());
    assert!("abc".parse::<Digest>().is_err());
    assert_eq!(serde_json::to_value(digest).unwrap(), json!(GOLDEN_BLOB));
    assert_eq!(serde_json::to_value(replica()).unwrap(), json!(REPLICA));
    assert!(UPPER_UUID.parse::<ReplicaId>().is_err());
    assert!(UPPER_UUID.to_lowercase().parse::<ReplicaId>().is_ok());
    let workspace: WorkspaceId = REPLICA.parse().unwrap();
    assert_eq!(workspace.to_string(), REPLICA);
}

#[test]
fn decode_reports_an_unknown_key_inside_a_known_kind() {
    let line = encode_line(&golden_revision(), &placed(1)).unwrap();
    let mut object: serde_json::Value = serde_json::from_str(&line).unwrap();
    object["mutations"][0]["value"]["blob"]["codec"] = json!("zstd");
    let line = reseal_line(object);
    assert!(matches!(
        decode_line(&line),
        Err(CodecError::Unsupported(_))
    ));
}

#[test]
fn encode_refuses_an_extension_key_that_shadows_a_wire_field() {
    let mut revision = golden_revision();
    revision.ext.insert("seq".into(), json!(9));
    assert!(matches!(
        revision_id(&revision),
        Err(CodecError::Malformed(_))
    ));
    let mut revision = golden_revision();
    revision.mutations[0]
        .ext
        .insert("observed".into(), json!([]));
    assert!(matches!(
        revision_id(&revision),
        Err(CodecError::Malformed(_))
    ));
}
