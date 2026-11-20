//! A JSON object read as an ordered list of top-level pairs, each value kept
//! byte for byte, and written back pretty with the keys in that order. The
//! project task lists (plan unit M3.3) and the metadata adapter (M3.4) change
//! one key of a `.METADATA.json` and leave the rest of the file as it was.

use std::fmt;

use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;

/// The top-level pairs of an object, in file order.
pub(super) type Pairs = Vec<(String, Box<RawValue>)>;

/// The top-level pairs of `bytes`, which must hold one JSON object whose
/// keys do not repeat.
pub(super) fn parse_object(bytes: &[u8]) -> Result<Pairs, serde_json::Error> {
    serde_json::from_slice::<Ordered>(bytes).map(|ordered| ordered.0)
}

/// `pairs` as a pretty object with a trailing newline: one key per line,
/// indented two spaces, each value as its raw text.
pub(super) fn render_object(pairs: &[(String, Box<RawValue>)]) -> Vec<u8> {
    if pairs.is_empty() {
        return b"{}\n".to_vec();
    }
    let lines: Vec<String> = pairs
        .iter()
        .map(|(key, value)| format!("  {}: {}", quote(key), value.get()))
        .collect();
    format!("{{\n{}\n}}\n", lines.join(",\n")).into_bytes()
}

/// `value` as pretty raw text for a top-level pair, nested lines indented
/// one level.
pub(super) fn pretty(value: &serde_json::Value) -> Box<RawValue> {
    let text = serde_json::to_string_pretty(value)
        .expect("a JSON value always serializes")
        .replace('\n', "\n  ");
    RawValue::from_string(text).expect("serde_json writes valid JSON")
}

fn quote(key: &str) -> String {
    serde_json::to_string(key).expect("a string always serializes")
}

struct Ordered(Pairs);

impl<'de> serde::Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(OrderedVisitor)
    }
}

struct OrderedVisitor;

impl<'de> Visitor<'de> for OrderedVisitor {
    type Value = Ordered;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered, A::Error> {
        let mut pairs = Pairs::new();
        while let Some((key, value)) = map.next_entry::<String, Box<RawValue>>()? {
            if pairs.iter().any(|(seen, _)| *seen == key) {
                return Err(de::Error::custom(format!("the key {key:?} repeats")));
            }
            pairs.push((key, value));
        }
        Ok(Ordered(pairs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pretty_object_round_trips_byte_for_byte() {
        let text = "{\n  \"b\": 1,\n  \"a\": {\"z\": [1, 2], \"y\": null},\n  \"tasks\": [\n    \"T1\"\n  ]\n}\n";
        let pairs = parse_object(text.as_bytes()).expect("an object");
        let keys: Vec<&str> = pairs.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["b", "a", "tasks"]);
        assert_eq!(render_object(&pairs), text.as_bytes());
        assert_eq!(
            pretty(&serde_json::json!(["T1"])).get(),
            "[\n    \"T1\"\n  ]"
        );
        assert_eq!(render_object(&[]), b"{}\n");
    }

    #[test]
    fn anything_but_an_object_with_distinct_keys_is_refused() {
        for bad in ["[1]", "\"a\"", "{\"a\":1,\"a\":2}", "{", ""] {
            assert!(parse_object(bad.as_bytes()).is_err(), "{bad:?}");
        }
    }
}
