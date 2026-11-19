//! Segment encoding and naming (plan contract 5.5): one revision per line,
//! named by its sequence span and the start of the SHA-256 of its bytes.
//!
//! Segments are written and read one line at a time (design D4): neither
//! side ever holds a whole segment.

use std::io::{BufRead, Write};

use anyhow::{Context, bail, ensure};
use sha2::{Digest as _, Sha256};

use crate::layout;
use crate::model::{Digest, Placed, Revision, StreamId, decode_line, encode_line};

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

/// Reads a downloaded segment one line at a time. Every line must decode and
/// belong to `stream`, and the sequences must run from `first` without a
/// gap; [`Reader::finish`] then checks they reached `last`.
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

    /// The next revision and its sequence, or `None` at the end.
    pub fn next_revision(&mut self) -> anyhow::Result<Option<(Revision, u64)>> {
        self.line.clear();
        if self.input.read_line(&mut self.line)? == 0 {
            return Ok(None);
        }
        self.index += 1;
        let index = self.index;
        let text = self.line.strip_suffix('\n').unwrap_or(&self.line);
        let text = text.strip_suffix('\r').unwrap_or(text);
        let (revision, placed) =
            decode_line(text).with_context(|| format!("line {index} of the segment"))?;
        if placed.stream != self.stream || placed.seq != self.seq {
            bail!(
                "line {index} is {}:{}, expected {}:{}",
                placed.stream,
                placed.seq,
                self.stream,
                self.seq
            );
        }
        self.seq += 1;
        Ok(Some((revision, placed.seq)))
    }

    /// Every line was read: the segment must have ended at `last`.
    pub fn finish(&self) -> anyhow::Result<()> {
        ensure!(
            self.seq == self.last + 1,
            "the segment ends at {} instead of {}",
            self.seq - 1,
            self.last
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io;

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
        while let Some((_, seq)) = reader.next_revision()? {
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
