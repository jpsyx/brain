//! `job/status` replies read as a stream (M7.5): the job's state and, for a
//! finished listing job, each listed path, handed over as it is read. The
//! output is never held, neither as the reply's bytes nor as a JSON tree, so
//! a stream's whole log costs one name at a time. Every poll reads its
//! status this way, so polling a finished listing holds nothing either.

use std::fmt;
use std::io::Read;

use serde::de::{DeserializeSeed, Deserializer as _, IgnoredAny, MapAccess, SeqAccess, Visitor};

/// What `job/status` says of a job, its output aside.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub finished: bool,
    pub success: bool,
    pub error: String,
}

/// Reads one `job/status` reply. With `names`, each `output.list[].Path` is
/// handed to it; without, the output is skipped.
pub fn read(
    reader: impl Read,
    names: Option<&mut dyn FnMut(&str)>,
) -> Result<Status, serde_json::Error> {
    let mut reply = serde_json::Deserializer::from_reader(reader);
    let status = (&mut reply).deserialize_map(Reply { names })?;
    reply.end()?;
    Ok(status)
}

struct Reply<'a> {
    names: Option<&'a mut dyn FnMut(&str)>,
}

impl<'de> Visitor<'de> for Reply<'_> {
    type Value = Status;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a job/status object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Status, A::Error> {
        let mut names = self.names;
        let mut status = Status::default();
        while let Some(key) = map.next_key::<String>()? {
            match (key.as_str(), names.as_deref_mut()) {
                ("finished", _) => {
                    status.finished = map.next_value::<Option<bool>>()? == Some(true);
                }
                ("success", _) => {
                    status.success = map.next_value::<Option<bool>>()? == Some(true);
                }
                ("error", _) => {
                    status.error = map.next_value::<Option<String>>()?.unwrap_or_default();
                }
                ("output", Some(each)) => map.next_value_seed(Output { each })?,
                _ => {
                    map.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(status)
    }
}

/// `output`: `null`, or an object whose `list` holds the items.
struct Output<'a> {
    each: &'a mut dyn FnMut(&str),
}

impl<'de> DeserializeSeed<'de> for Output<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Output<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a listing's output")
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let each = self.each;
        while let Some(key) = map.next_key::<String>()? {
            if key == "list" {
                map.next_value_seed(Items { each: &mut *each })?;
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

/// `output.list`: `null`, or the items, one at a time.
struct Items<'a> {
    each: &'a mut dyn FnMut(&str),
}

impl<'de> DeserializeSeed<'de> for Items<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        input.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Items<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of items")
    }

    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let each = self.each;
        while seq.next_element_seed(Item { each: &mut *each })?.is_some() {}
        Ok(())
    }
}

/// One item: its `Path` is handed over, the rest skipped.
struct Item<'a> {
    each: &'a mut dyn FnMut(&str),
}

impl<'de> DeserializeSeed<'de> for Item<'_> {
    type Value = ();

    fn deserialize<D: serde::Deserializer<'de>>(self, input: D) -> Result<(), D::Error> {
        input.deserialize_map(self)
    }
}

impl<'de> Visitor<'de> for Item<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a listed item")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while let Some(key) = map.next_key::<String>()? {
            if key == "Path" {
                (self.each)(&map.next_value::<String>()?);
            } else {
                map.next_value::<IgnoredAny>()?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(json: &str) -> (Status, Vec<String>) {
        let mut names = Vec::new();
        let status = read(
            json.as_bytes(),
            Some(&mut |name: &str| names.push(name.to_owned())),
        )
        .expect("a status");
        (status, names)
    }

    /// As rclone 1.76 answers for an async `operations/list`: keys sorted,
    /// so the output comes before `success`.
    const LISTED: &str = r#"{
        "duration": 0.003, "endTime": "2026-12-02T12:03:09.971572-05:00", "error": "",
        "executeId": "282722c8", "finished": true, "group": "job/1", "id": 1,
        "output": {"list": [
            {"IsDir": false, "ModTime": "", "Name": "a.jsonl", "Path": "logs/s/a.jsonl", "Size": 2},
            {"IsDir": false, "ModTime": "", "Name": "b.jsonl", "Path": "logs/s/b.jsonl", "Size": 2}
        ]},
        "startTime": "2026-12-02T12:03:09.968381-05:00", "success": true
    }"#;

    #[test]
    fn a_listing_hands_over_each_path_and_its_state() {
        let (status, names) = read_all(LISTED);
        assert_eq!(
            status,
            Status {
                finished: true,
                success: true,
                error: String::new()
            }
        );
        assert_eq!(names, vec!["logs/s/a.jsonl", "logs/s/b.jsonl"]);
    }

    #[test]
    fn without_a_reader_for_names_the_output_is_skipped() {
        let status = read(LISTED.as_bytes(), None).expect("a status");
        assert!(status.finished && status.success);
        let copied = r#"{"finished": true, "success": true, "error": "", "output": {"x": [1, {"y": null}]}}"#;
        assert!(read(copied.as_bytes(), None).expect("a status").success);
    }

    #[test]
    fn a_failed_or_running_job_names_nothing() {
        let failed = r#"{"error": "error in ListJSON: directory not found", "finished": true, "output": {}, "success": false}"#;
        let (status, names) = read_all(failed);
        assert_eq!(status.error, "error in ListJSON: directory not found");
        assert!(status.finished && !status.success);
        assert_eq!(names.len(), 0);
        let (running, names) = read_all(r#"{"finished": false, "output": null, "success": false}"#);
        assert!(!running.finished);
        assert_eq!(names.len(), 0);
        let (empty, names) =
            read_all(r#"{"finished": true, "output": {"list": null}, "success": true}"#);
        assert!(empty.success);
        assert_eq!(names.len(), 0);
    }

    #[test]
    fn a_reply_that_is_not_a_status_is_an_error() {
        assert!(read(&b"[1, 2]"[..], None).is_err());
        assert!(read(&br#"{"finished": true"#[..], None).is_err());
        assert!(read(&br#"{"finished": true} trailing"#[..], None).is_err());
    }
}
