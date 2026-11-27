//! Comparing two trees by content (plan unit M6.7c, decision R). Bytes
//! decide, except for the files an adapter lays out. A Mac that installs a
//! `.METADATA.json` or a claimed task table may lay it out differently from
//! the Mac that wrote it: merging is cell by cell, and no Brain code gives
//! key, row or column order meaning. Such a pair is equal in content when
//! its JSON values are equal, or its columns and its rows, as cells by
//! column name, are the same multisets. A side that does not parse makes
//! the pair differ, never layout only.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};

/// The file name of a metadata document, which the metadata adapter claims.
pub const METADATA: &str = ".METADATA.json";

/// The task tables the table adapter claims.
pub const TABLES: [&str; 2] = ["tasks/tasks.csv", "tasks/habits.csv"];

/// How two versions of one file compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
    /// The same bytes.
    Identical,
    /// Other bytes, the same content: a metadata document or a claimed
    /// table laid out differently.
    LayoutOnly,
    /// Other content, or a side that does not parse.
    Differing,
}

/// How `left` and `right`, two versions of the file at `path`, compare.
pub fn compare_file(path: &str, left: &[u8], right: &[u8]) -> Comparison {
    if left == right {
        return Comparison::Identical;
    }
    let equal = if path.rsplit('/').next() == Some(METADATA) {
        json(left).zip(json(right)).is_some_and(|(a, c)| a == c)
    } else if TABLES.contains(&path) {
        table(left).zip(table(right)).is_some_and(|(a, c)| a == c)
    } else {
        false
    };
    if equal {
        Comparison::LayoutOnly
    } else {
        Comparison::Differing
    }
}

/// Where two trees disagree, by path.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Differences {
    pub only_left: Vec<String>,
    pub only_right: Vec<String>,
    pub differing: Vec<String>,
    /// Pairs whose bytes differ and whose content is equal.
    pub layout_only: Vec<String>,
}

impl Differences {
    /// True when both trees hold the same paths with the same content,
    /// however each lays a document or a table out.
    pub fn equal_in_content(&self) -> bool {
        self.only_left.is_empty() && self.only_right.is_empty() && self.differing.is_empty()
    }

    /// The record's counts for `compared` files: no path, no content.
    pub fn summary(&self, compared: usize) -> String {
        format!(
            "{compared} files compared, {} only on A, {} only on C, {} differing, {} layout only",
            self.only_left.len(),
            self.only_right.len(),
            self.differing.len(),
            self.layout_only.len()
        )
    }
}

/// Where `left` and `right` disagree. Each maps a path to what stands for
/// its bytes (the bytes, or a size and hash); `bytes` reads a path's bytes
/// on both sides when those differ, and `None` makes the pair differ.
pub fn compare_trees<V: PartialEq>(
    left: &BTreeMap<String, V>,
    right: &BTreeMap<String, V>,
    mut bytes: impl FnMut(&str) -> Option<(Vec<u8>, Vec<u8>)>,
) -> Differences {
    let mut out = Differences::default();
    for (path, value) in left {
        match right.get(path) {
            None => out.only_left.push(path.clone()),
            Some(other) if other == value => {}
            Some(_) => match bytes(path).map(|(a, c)| compare_file(path, &a, &c)) {
                Some(Comparison::Identical) => {}
                Some(Comparison::LayoutOnly) => out.layout_only.push(path.clone()),
                Some(Comparison::Differing) | None => out.differing.push(path.clone()),
            },
        }
    }
    out.only_right = right
        .keys()
        .filter(|path| !left.contains_key(*path))
        .cloned()
        .collect();
    out
}

/// A document's JSON value. `None` when it does not parse or a key repeats
/// at any depth, which the metadata adapter refuses too.
fn json(bytes: &[u8]) -> Option<Value> {
    serde_json::from_slice::<Strict>(bytes)
        .ok()
        .map(|strict| strict.0)
}

/// A table without its order: its column names sorted, and its rows, each
/// as its cells in that column order, sorted, duplicates kept. `None` when
/// it does not parse, a row has another number of cells than the header,
/// or a column name repeats.
fn table(bytes: &[u8]) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(false)
        .from_reader(bytes);
    let mut records = reader.records();
    let header: Vec<String> = match records.next() {
        Some(record) => record.ok()?.iter().map(str::to_owned).collect(),
        None => Vec::new(),
    };
    let mut order: Vec<usize> = (0..header.len()).collect();
    order.sort_by(|a, b| header[*a].cmp(&header[*b]));
    if order
        .windows(2)
        .any(|pair| header[pair[0]] == header[pair[1]])
    {
        return None;
    }
    let mut rows = Vec::new();
    for record in records {
        let record = record.ok()?;
        let cells = order
            .iter()
            .map(|at| record.get(*at).map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        rows.push(cells);
    }
    rows.sort();
    let columns = order.into_iter().map(|at| header[at].clone()).collect();
    Some((columns, rows))
}

/// A JSON value whose objects have distinct keys at every depth.
struct Strict(Value);

impl<'de> serde::Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StrictVisitor)
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Strict, E> {
        Ok(Strict(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Strict, E> {
        Ok(Strict(Value::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Strict, E> {
        Ok(Strict(Value::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Strict, E> {
        Ok(Strict(Value::from(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Strict, E> {
        Ok(Strict(Value::from(value)))
    }

    fn visit_string<E>(self, value: String) -> Result<Strict, E> {
        Ok(Strict(Value::String(value)))
    }

    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut items = Vec::new();
        while let Some(Strict(item)) = seq.next_element()? {
            items.push(item);
        }
        Ok(Strict(Value::Array(items)))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut object = Map::new();
        while let Some((key, Strict(value))) = map.next_entry::<String, Strict>()? {
            if object.insert(key, value).is_some() {
                return Err(de::Error::custom("a key repeats"));
            }
        }
        Ok(Strict(Value::Object(object)))
    }
}

#[cfg(test)]
#[path = "content_tests.rs"]
mod tests;
