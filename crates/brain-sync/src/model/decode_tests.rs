//! Codec hardening: ids that do not match, duplicate keys, the integer rule.

use serde_json::json;

use super::tests::{GOLDEN_ID, golden_revision, placed, reseal_line};
use super::*;

fn golden_line() -> String {
    encode_line(&golden_revision(), &placed(1)).unwrap()
}

fn is_malformed(line: &str) -> bool {
    matches!(decode_line(line), Err(CodecError::Malformed(_)))
}

#[test]
fn encode_refuses_a_revision_whose_id_is_stale() {
    let mut revision = golden_revision();
    revision.actor = "edited after sealing".into();
    assert!(matches!(
        encode_line(&revision, &placed(1)),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn decode_rejects_duplicate_keys_at_every_depth() {
    let line = golden_line();
    let duplicates = [
        line.replacen(
            r#""actor":"member""#,
            r#""actor":"member","actor":"member""#,
            1,
        ),
        line.replacen(
            r#""at":1763499990000"#,
            r#""at":1763499990000,"at":1763499990000"#,
            1,
        ),
        line.replacen(r#""len":6"#, r#""len":6,"len":6"#, 1),
        line.replacen(
            r#""actor":"member""#,
            r#""actor":"member","actor":"member""#,
            1,
        ),
    ];
    for duplicate in duplicates {
        assert_ne!(duplicate, line);
        assert!(is_malformed(&duplicate), "{duplicate}");
    }
}

#[test]
fn decode_rejects_two_mutations_on_one_target() {
    let mut object: serde_json::Value = serde_json::from_str(&golden_line()).unwrap();
    let mut second = object["mutations"][0].clone();
    second["value"] = json!("deleted");
    second.as_object_mut().unwrap().remove("mtime_ms");
    object["mutations"].as_array_mut().unwrap().push(second);
    assert!(is_malformed(&reseal_line(object)));
}

#[test]
fn an_unknown_kind_with_a_wrong_id_is_a_mismatch() {
    let mut object: serde_json::Value = serde_json::from_str(&golden_line()).unwrap();
    object["mutations"][0]["target"] = json!({"folder": "x"});
    let line = object.to_string();
    assert!(line.contains(GOLDEN_ID));
    assert!(matches!(
        decode_line(&line),
        Err(CodecError::Mismatch { .. })
    ));
}

#[test]
fn integers_must_be_plain_and_in_range() {
    let line = golden_line();
    for number in [
        "1.0",
        "1e3",
        "1E3",
        "18446744073709551616",
        "-9223372036854775809",
    ] {
        let edited = line.replacen("1763500000000", number, 1);
        assert!(is_malformed(&edited), "{number}");
        let ext = line.replacen(r#""actor""#, &format!(r#""future":{number},"actor""#), 1);
        assert!(is_malformed(&ext), "{number} in ext");
    }
    for number in [json!(u64::MAX), json!(i64::MIN)] {
        let mut object: serde_json::Value = serde_json::from_str(&line).unwrap();
        object["future"] = number;
        let line = reseal_line(object);
        let (revision, at) = decode_line(&line).unwrap();
        assert_eq!(encode_line(&revision, &at).unwrap(), line);
    }
    assert!(matches!(
        canonical_bytes(&json!(1.0)),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn content_round_trips_and_is_checked_against_the_id() {
    let revision = golden_revision();
    let content = encode_content(&revision).unwrap();
    assert_eq!(
        content,
        concat!(
            r#"{"actor":"member","at":1763500000000,"#,
            r#""mutations":[{"at":1763499990000,"mtime_ms":1763499990000,"observed":[],"#,
            r#""target":{"file":"notes/a.md"},"value":{"blob":{"len":6,"#,
            r#""sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"}}}],"#,
            r#""replica":"11111111-1111-4111-8111-111111111111"}"#
        )
    );
    assert_eq!(decode_content(&content, revision.id).unwrap(), revision);

    let other = RevisionId(Digest([0; 32]));
    assert!(matches!(
        decode_content(&content, other),
        Err(CodecError::Mismatch { .. })
    ));
    let mut stale = revision;
    stale.actor = "edited after sealing".into();
    assert!(matches!(
        encode_content(&stale),
        Err(CodecError::Malformed(_))
    ));
}
