//! Segment encoding and naming (plan contract 5.5): one revision per line,
//! named by its sequence span and the start of the SHA-256 of its bytes.
//!
//! Segments are written and read one line at a time (design D4): neither
//! side ever holds a whole segment.

use std::fmt;
use std::io::{self, BufRead, Write};

use anyhow::ensure;
use sha2::{Digest as _, Sha256};

use crate::layout;
use crate::model::{CodecError, Digest, Placed, Revision, StreamId, decode_line, encode_line};

/// A segment holds at most this many mutations (C18). It is cut on revision
/// boundaries.
pub(crate) const MAX_MUTATIONS: usize = 5_000;

/// What a finished segment is called and which sequences it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    /// The remote key, `logs/<stream>/<first>-<last>.<hex>.jsonl`.
    pub key: String,
    pub first: u64,
    pub last: u64,
}

/// Writes revisions as segment lines to `out` while hashing them, so the
/// segment's name is known once the last line is written. Pass `io::sink()`
/// to learn the name without writing anything.
pub(crate) struct Writer<W: Write> {
    out: W,
    hasher: Sha256,
    stream: StreamId,
    first: u64,
    next: u64,
    mutations: usize,
}

impl<W: Write> Writer<W> {
    /// A segment of `stream` whose first line gets sequence `first`.
    pub fn new(out: W, stream: StreamId, first: u64) -> Self {
        Self {
            out,
            hasher: Sha256::new(),
            stream,
            first,
            next: first,
            mutations: 0,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.next == self.first
    }

    /// The mutations written so far.
    pub const fn mutations(&self) -> usize {
        self.mutations
    }

    /// The sequence the next line gets.
    pub const fn next_seq(&self) -> u64 {
        self.next
    }

    /// Writes `revision` at the next sequence and returns that sequence.
    pub fn push(&mut self, revision: &Revision) -> anyhow::Result<u64> {
        let seq = self.next;
        let mut line = encode_line(
            revision,
            &Placed {
                stream: self.stream,
                seq,
            },
        )?;
        line.push('\n');
        self.out.write_all(line.as_bytes())?;
        self.hasher.update(line.as_bytes());
        self.next += 1;
        self.mutations += revision.mutations.len();
        Ok(seq)
    }

    /// The segment's span and the writer it was written to, flushed.
    pub fn finish(mut self) -> anyhow::Result<(Span, W)> {
        ensure!(!self.is_empty(), "a segment holds at least one revision");
        self.out.flush()?;
        let digest = Digest(self.hasher.finalize().into());
        let last = self.next - 1;
        let span = Span {
            key: layout::segment(&self.stream, self.first, last, &digest),
            first: self.first,
            last,
        };
        Ok((span, self.out))
    }
}

/// The key's last component, used as the local file name.
pub(crate) fn file_name(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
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

/// Why a segment, or its stream's head, cannot be read: the stream stops for
/// the cycle and is reported, never the step's error (plan unit M2.6).
#[derive(Debug)]
pub(crate) struct Unreadable(pub String);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

/// An [`Unreadable`] error.
pub(crate) fn unreadable(why: impl fmt::Display) -> anyhow::Error {
    anyhow::Error::new(Unreadable(why.to_string()))
}

/// One line of a segment.
pub(crate) enum Line {
    Revision(Revision),
    /// An authentic revision with a target or value kind this engine does
    /// not know (C11), and why.
    Unsupported(String),
}

/// Reads a downloaded segment one line at a time. Every line must belong to
/// `stream`, and the sequences must run from `first` without a gap;
/// [`Reader::finish`] then checks they reached `last`. A line that does not
/// decode, a gap or a short segment is [`Unreadable`]; a line of an unknown
/// kind is [`Line::Unsupported`] and keeps its place.
pub(crate) struct Reader<R: BufRead> {
    input: R,
    line: String,
    stream: StreamId,
    /// The sequence the next line must carry.
    seq: u64,
    last: u64,
    index: usize,
}

impl<R: BufRead> Reader<R> {
    pub fn new(input: R, stream: StreamId, first: u64, last: u64) -> Self {
        Self {
            input,
            line: String::new(),
            stream,
            seq: first,
            last,
            index: 0,
        }
    }

    /// The next line and its sequence, or `None` at the end.
    pub fn next_line(&mut self) -> anyhow::Result<Option<(Line, u64)>> {
        self.line.clear();
        match self.input.read_line(&mut self.line) {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                return Err(unreadable(format!(
                    "line {} of the segment is not UTF-8",
                    self.index + 1
                )));
            }
            Err(error) => return Err(error.into()),
        }
        self.index += 1;
        let index = self.index;
        let text = self.line.strip_suffix('\n').unwrap_or(&self.line);
        let text = text.strip_suffix('\r').unwrap_or(text);
        let (line, placed) = match decode_line(text) {
            Ok((revision, placed)) => (Line::Revision(revision), placed),
            Err(CodecError::Unsupported(why)) => {
                let placed = placement(text).ok_or_else(|| {
                    unreadable(format!("line {index} of the segment has no placement"))
                })?;
                (Line::Unsupported(why), placed)
            }
            Err(error) => {
                return Err(unreadable(format!("line {index} of the segment: {error}")));
            }
        };
        if placed.stream != self.stream || placed.seq != self.seq {
            return Err(unreadable(format!(
                "line {index} is {}:{}, expected {}:{}",
                placed.stream, placed.seq, self.stream, self.seq
            )));
        }
        self.seq += 1;
        Ok(Some((line, placed.seq)))
    }

    /// Every line was read: the segment must have ended at `last`.
    pub fn finish(&self) -> anyhow::Result<()> {
        if self.seq == self.last + 1 {
            return Ok(());
        }
        Err(unreadable(format!(
            "the segment ends at {} instead of {}",
            self.seq - 1,
            self.last
        )))
    }
}

/// The stream and sequence of a line [`decode_line`] reported as
/// `Unsupported`, which it parsed and verified before it looked at kinds.
fn placement(text: &str) -> Option<Placed> {
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    Some(Placed {
        stream: json.get("stream")?.as_str()?.parse().ok()?,
        seq: json.get("seq")?.as_u64()?,
    })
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

    fn encode(first: u64) -> (Span, Vec<u8>) {
        let mut writer = Writer::new(Vec::new(), stream(), first);
        for revision in revisions() {
            writer.push(&revision).unwrap();
        }
        writer.finish().unwrap()
    }

    fn decode(bytes: &[u8], stream: StreamId, first: u64, last: u64) -> anyhow::Result<Vec<u64>> {
        let mut reader = Reader::new(bytes, stream, first, last);
        let mut seqs = Vec::new();
        while let Some((_, seq)) = reader.next_line()? {
            seqs.push(seq);
        }
        reader.finish()?;
        Ok(seqs)
    }

    #[test]
    fn a_segment_round_trips_and_names_its_span() {
        let (span, bytes) = encode(4);
        assert_eq!((span.first, span.last), (4, 6));
        assert_eq!(super::span(&span.key), Some((4, 6)));
        assert_eq!(decode(&bytes, stream(), 4, 6).unwrap(), vec![4, 5, 6]);
        assert_eq!(encode(4).0, span);
    }

    #[test]
    fn a_sink_names_the_segment_without_writing_it() {
        let mut writer = Writer::new(io::sink(), stream(), 4);
        for revision in revisions() {
            writer.push(&revision).unwrap();
        }
        assert_eq!(writer.mutations(), 3);
        assert_eq!(writer.next_seq(), 7);
        assert_eq!(writer.finish().unwrap().0, encode(4).0);
    }

    #[test]
    fn a_segment_with_a_gap_or_another_span_is_refused() {
        let (_, bytes) = encode(1);
        assert!(decode(&bytes, stream(), 2, 4).is_err());
        assert!(decode(&bytes, stream(), 1, 5).is_err());
        let other = StreamId(uuid::Uuid::from_u128(9));
        assert!(decode(&bytes, other, 1, 3).is_err());
    }

    #[test]
    fn an_empty_segment_is_refused() {
        let writer = Writer::new(io::sink(), stream(), 1);
        assert!(writer.finish().is_err());
        assert!(decode(b"", stream(), 1, 1).is_err());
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
