//! What differs between two JSON documents (plan unit M6.7a): keys only on
//! one side, values that differ, and the layout. A top-level key is named
//! only when Brain's own schemas define it; any other is "other key".

use std::fmt;

use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::Value;

use super::Label;

/// Top-level `.METADATA.json` keys Brain's schemas define: a project's
/// (`project::model::Metadata`, the backlog purge's breadcrumb) and a
/// resource's (`reindex::resources`).
const KEYS: [&str; 17] = [
    "name",
    "namespace",
    "title",
    "status",
    "priority",
    "due",
    "directory",
    "tasks",
    "deleted_backlog_tasks",
    "zotero_key",
    "authors",
    "year",
    "item_type",
    "type",
    "collection",
    "tags",
    "attachments",
];
const OTHER_KEY: &str = "other key";

/// The name a report may print for a top-level key.
fn key_label(key: &str) -> &'static str {
    KEYS.iter()
        .find(|known| **known == key)
        .copied()
        .unwrap_or(OTHER_KEY)
}

/// What differs between two JSON documents: keys only on one side, values
/// that differ, and the layout.
pub(super) fn json(left: &[u8], right: &[u8]) -> Vec<Label> {
    let (Some(a), Some(c)) = (object(left), object(right)) else {
        return vec![("json", "not one object on A or C")];
    };
    let mut out = Vec::new();
    for (key, value) in &a {
        match c.iter().find(|(other, _)| other == key) {
            None => out.push(("key only on A", key_label(key))),
            Some((_, other)) if other != value => out.push(("value differs", key_label(key))),
            Some(_) => {}
        }
    }
    for (key, _) in &c {
        if !a.iter().any(|(other, _)| other == key) {
            out.push(("key only on C", key_label(key)));
        }
    }
    let order = |of: &[(String, Value)], among: &[(String, Value)]| -> Vec<String> {
        of.iter()
            .filter(|(key, _)| among.iter().any(|(other, _)| other == key))
            .map(|(key, _)| key.clone())
            .collect()
    };
    let mut layout = Vec::new();
    if order(&a, &c) != order(&c, &a) {
        layout.push(("layout", "key order differs"));
    }
    if indentation(left) != indentation(right) {
        layout.push(("layout", "indentation differs"));
    }
    if left.ends_with(b"\n") != right.ends_with(b"\n") {
        layout.push(("layout", "trailing newline differs"));
    }
    if layout.is_empty() && out.is_empty() {
        layout.push(("layout", "other spacing or escapes differ"));
    }
    out.extend(layout);
    out
}

/// The leading whitespace of the first indented line.
fn indentation(bytes: &[u8]) -> &[u8] {
    bytes
        .split(|byte| *byte == b'\n')
        .map(|line| {
            let end = line
                .iter()
                .position(|byte| *byte != b' ' && *byte != b'\t')
                .unwrap_or(line.len());
            &line[..end]
        })
        .find(|lead| !lead.is_empty())
        .unwrap_or_default()
}

/// A JSON object's top-level pairs in file order.
fn object(bytes: &[u8]) -> Option<Vec<(String, Value)>> {
    serde_json::from_slice::<Ordered>(bytes)
        .ok()
        .map(|ordered| ordered.0)
}

struct Ordered(Vec<(String, Value)>);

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
        let mut pairs = Vec::new();
        while let Some(pair) = map.next_entry::<String, Value>()? {
            pairs.push(pair);
        }
        Ok(Ordered(pairs))
    }
}
