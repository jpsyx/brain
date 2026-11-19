//! Segment encoding and naming (plan contract 5.5): one revision per line,
//! named by its sequence span and the start of the SHA-256 of its bytes.

use anyhow::{Context, bail, ensure};
use sha2::{Digest as _, Sha256};

use crate::layout;
use crate::model::{Digest, Placed, Revision, StreamId, decode_line, encode_line};

/// A segment holds at most this many mutations (C18). It is cut on revision
/// boundaries.
pub(crate) const MAX_MUTATIONS: usize = 5_000;

/// A segment ready to upload.
pub(crate) struct Encoded {
    pub bytes: Vec<u8>,
    /// The remote key, `logs/<stream>/<first>-<last>.<hex>.jsonl`.
    pub key: String,
    pub first: u64,
    pub last: u64,
}

impl Encoded {
    /// The key's last component, used as the local file name.
    pub fn file_name(&self) -> &str {
        file_name(&self.key)
    }
}

pub(crate) fn file_name(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

/// Places `revisions` at sequences `first, first + 1, ...` of `stream`. The
/// same revisions at the same sequences always give the same bytes and key.
pub(crate) fn encode(
    stream: StreamId,
    first: u64,
    revisions: &[Revision],
) -> anyhow::Result<Encoded> {
    ensure!(
        !revisions.is_empty(),
        "a segment holds at least one revision"
    );
    let mut bytes = Vec::new();
    let mut seq = first;
    for revision in revisions {
        bytes.extend_from_slice(encode_line(revision, &Placed { stream, seq })?.as_bytes());
        bytes.push(b'\n');
        seq += 1;
    }
    let last = seq - 1;
    let digest = Digest(Sha256::digest(&bytes).into());
    Ok(Encoded {
        key: layout::segment(&stream, first, last, &digest),
        bytes,
        first,
        last,
    })
}

/// The `(first, last)` span a segment key or file name states.
pub(crate) fn span(key: &str) -> Option<(u64, u64)> {
    let name = file_name(key).strip_suffix(".jsonl")?;
    let (range, hex) = name.split_once('.')?;
    let (first, last) = range.split_once('-')?;
    let valid = first.len() == 16 && last.len() == 16 && hex.len() == 16;
    let first: u64 = first.parse().ok()?;
    let last: u64 = last.parse().ok()?;
    (valid && first >= 1 && first <= last).then_some((first, last))
}

/// The revisions of a downloaded segment with their sequences. Every line
/// must decode, belong to `stream`, and the sequences must run from `first`
/// to `last` without a gap.
pub(crate) fn decode(
    text: &str,
    stream: StreamId,
    first: u64,
    last: u64,
) -> anyhow::Result<Vec<(Revision, u64)>> {
    let mut out = Vec::new();
    let mut expected = first;
    for (index, line) in text.lines().enumerate() {
        let (revision, placed) =
            decode_line(line).with_context(|| format!("line {} of the segment", index + 1))?;
        if placed.stream != stream || placed.seq != expected {
            bail!(
                "line {} is {}:{}, expected {stream}:{expected}",
                index + 1,
                placed.stream,
                placed.seq
            );
        }
        out.push((revision, placed.seq));
        expected += 1;
    }
    ensure!(
        expected == last + 1,
        "the segment ends at {} instead of {last}",
        expected - 1
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Value;
    use crate::testing::{edit, file, replica, revision};

    fn stream() -> StreamId {
        StreamId(uuid::Uuid::from_u128(
            0x2222_2222_2222_4222_8222_2222_2222_2222,
        ))
    }

    fn revisions() -> Vec<Revision> {
        (0..3)
            .map(|n| {
                revision(
                    replica(1),
                    n,
                    vec![edit(file("a.md"), Value::Text(n.to_string()), &[], n)],
                )
            })
            .collect()
    }

    #[test]
    fn a_segment_round_trips_and_names_its_span() {
        let encoded = encode(stream(), 4, &revisions()).unwrap();
        assert_eq!((encoded.first, encoded.last), (4, 6));
        assert_eq!(span(&encoded.key), Some((4, 6)));
        let text = String::from_utf8(encoded.bytes.clone()).unwrap();
        let decoded = decode(&text, stream(), 4, 6).unwrap();
        let seqs: Vec<u64> = decoded.iter().map(|(_, seq)| *seq).collect();
        assert_eq!(seqs, vec![4, 5, 6]);
        assert_eq!(encode(stream(), 4, &revisions()).unwrap().key, encoded.key);
    }

    #[test]
    fn a_segment_with_a_gap_or_another_span_is_refused() {
        let text = String::from_utf8(encode(stream(), 1, &revisions()).unwrap().bytes).unwrap();
        assert!(decode(&text, stream(), 2, 4).is_err());
        assert!(decode(&text, stream(), 1, 5).is_err());
        let other = StreamId(uuid::Uuid::from_u128(9));
        assert!(decode(&text, other, 1, 3).is_err());
    }

    #[test]
    fn span_refuses_names_that_are_not_segments() {
        assert_eq!(
            span("logs/s/0000000000000001-0000000000000002.0123456789abcdef.jsonl"),
            Some((1, 2))
        );
        assert_eq!(
            span("logs/s/0000000000000002-0000000000000001.0123456789abcdef.jsonl"),
            None
        );
        assert_eq!(span("logs/s/1-2.0123456789abcdef.jsonl"), None);
        assert_eq!(span("logs/s/notes.txt"), None);
    }
}
