//! Keeps the column an agent's U+FFFD takes.
//!
//! `vt100` reports U+FFFD as unhandled and draws nothing, so the rest of the row
//! moves left. The bytes are handed to it with a placeholder it does draw, and
//! whatever reads the screen maps the placeholder back.

/// A noncharacter: one column wide, and not something a program prints.
pub const PLACEHOLDER: char = '\u{fdd0}';

/// The state of one PTY stream, which may split a character between reads.
#[derive(Default)]
pub struct ReplacementFilter {
    pending: Vec<u8>,
}

impl ReplacementFilter {
    /// The bytes to give the emulator for the next read.
    pub fn filter(&mut self, chunk: &[u8]) -> Vec<u8> {
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(chunk);
        let mut rest = bytes.as_slice();
        let mut out = Vec::with_capacity(rest.len());
        loop {
            let Err(error) = std::str::from_utf8(rest) else {
                push_text(&mut out, rest);
                return out;
            };
            let (text, after) = rest.split_at(error.valid_up_to());
            push_text(&mut out, text);
            let Some(length) = error.error_len() else {
                self.pending = after.to_vec();
                return out;
            };
            let (invalid, after) = after.split_at(length);
            // Only a sequence cut short ever took a column. A byte that cannot
            // start one is dropped by the emulator, as it always was.
            if matches!(invalid.first(), Some(0xc2..=0xf4)) {
                push_placeholder(&mut out);
            } else {
                out.extend_from_slice(invalid);
            }
            rest = after;
        }
    }

    /// What is still owed once the stream has ended: the placeholder for a
    /// sequence the end cut short.
    pub fn finish(self) -> Vec<u8> {
        let mut out = Vec::new();
        if !self.pending.is_empty() {
            push_placeholder(&mut out);
        }
        out
    }
}

/// Appends valid UTF-8, with the placeholder for each U+FFFD.
fn push_text(out: &mut Vec<u8>, mut text: &[u8]) {
    const REPLACEMENT: &[u8] = "\u{fffd}".as_bytes();
    while let Some(at) = text
        .windows(REPLACEMENT.len())
        .position(|window| window == REPLACEMENT)
    {
        out.extend_from_slice(&text[..at]);
        push_placeholder(out);
        text = &text[at + REPLACEMENT.len()..];
    }
    out.extend_from_slice(text);
}

fn push_placeholder(out: &mut Vec<u8>) {
    out.extend_from_slice(PLACEHOLDER.encode_utf8(&mut [0; 4]).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filtered(chunks: &[&[u8]]) -> Vec<u8> {
        let mut filter = ReplacementFilter::default();
        chunks
            .iter()
            .flat_map(|chunk| filter.filter(chunk))
            .collect()
    }

    fn kept(text: &str) -> Vec<u8> {
        text.replace('|', &PLACEHOLDER.to_string()).into_bytes()
    }

    #[test]
    fn a_character_split_across_reads_arrives_whole() {
        let mut filter = ReplacementFilter::default();

        assert_eq!(filter.filter(b"a\xf0\x9f"), b"a");
        assert_eq!(filter.filter(b"\x98"), b"");
        assert_eq!(filter.filter(b"\x80b"), "\u{1f600}b".as_bytes());
    }

    #[test]
    fn a_literal_replacement_character_takes_the_placeholder() {
        assert_eq!(filtered(&[b"a\xef\xbf\xbdb"]), kept("a|b"));
        assert_eq!(filtered(&[b"a\xef", b"\xbf", b"\xbdb"]), kept("a|b"));
    }

    #[test]
    fn a_truncated_sequence_takes_one_placeholder_and_keeps_what_follows() {
        assert_eq!(filtered(&[b"a\xe2\x82bcd"]), kept("a|bcd"));
        assert_eq!(filtered(&[b"a\xc3", b"\x1b[1mb"]), kept("a|\x1b[1mb"));
        assert_eq!(filtered(&[b"a\xc3\xc3\xa9"]), kept("a|\u{e9}"));
    }

    #[test]
    fn a_stray_byte_stays_as_it_is_for_the_emulator_to_drop() {
        assert_eq!(filtered(&[b"a\x80\xa0\xc0\xffb"]), b"a\x80\xa0\xc0\xffb");
    }

    /// The filter does not track escape sequences.
    #[test]
    fn a_replacement_inside_an_escape_sequence_takes_the_placeholder_too() {
        assert_eq!(
            filtered(&[b"\x1b]0;a\xef\xbf\xbdb\xe2\x82\x07"]),
            kept("\x1b]0;a|b|\x07")
        );
    }

    #[test]
    fn the_end_of_the_stream_owes_nothing_after_whole_characters() {
        assert_eq!(ReplacementFilter::default().finish(), b"");
        for character in ["\u{e9}", "\u{20ac}", "\u{1f600}"] {
            let bytes = character.as_bytes();
            for at in 0..=bytes.len() {
                let mut filter = ReplacementFilter::default();
                let mut out = filter.filter(&bytes[..at]);
                out.extend(filter.filter(&bytes[at..]));
                out.extend(filter.finish());

                assert_eq!(out, bytes, "{character} split at {at}");
            }
        }
    }

    #[test]
    fn the_end_of_the_stream_gives_one_placeholder_for_a_cut_character() {
        for cut in [&b"\xc3"[..], b"\xe2\x82", b"\xf0\x9f\x98"] {
            let mut filter = ReplacementFilter::default();

            assert_eq!(filter.filter(cut), b"");
            assert_eq!(filter.finish(), kept("|"), "{cut:?}");
        }
    }

    #[test]
    fn escape_sequences_pass_through_unchanged() {
        let bytes = b"\x1b[38;2;1;2;3mred\x1b]0;title\x07\x1bP1$r\x1b\\";

        assert_eq!(filtered(&[bytes]), bytes);
    }
}
