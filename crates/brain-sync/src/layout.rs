//! Remote key names (plan contract 5.5). Keys are relative to the v2 root.

use crate::model::{Digest, StreamId};

/// The store's format document, written once and never overwritten.
pub const FORMAT: &str = "format.json";

/// `objects/<first two hex>/<64 hex>`
#[must_use]
pub fn object(digest: &Digest) -> String {
    let hex = digest.to_string();
    format!("objects/{}/{hex}", &hex[..2])
}

/// Whether `key` is an object's key. Its name is the SHA-256 of its bytes, so
/// a stored copy under it holds those bytes (contract 5.7).
#[must_use]
pub fn is_object(key: &str) -> bool {
    key.starts_with("objects/")
}

/// `heads/<uuid>.json`
#[must_use]
pub fn head(stream: &StreamId) -> String {
    format!("heads/{stream}.json")
}

/// `logs/<uuid>/<first:016>-<last:016>.<first 16 hex of the segment's SHA-256>.jsonl`
#[must_use]
pub fn segment(stream: &StreamId, first: u64, last: u64, bytes_sha256: &Digest) -> String {
    let hex = bytes_sha256.to_string();
    format!("logs/{stream}/{first:016}-{last:016}.{}.jsonl", &hex[..16])
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = "22222222-2222-4222-8222-222222222222";
    const SHA: &str = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";

    #[test]
    fn layout_names_match_the_contract() {
        let stream: StreamId = STREAM.parse().expect("a stream id");
        let digest: Digest = SHA.parse().expect("a digest");
        assert_eq!(FORMAT, "format.json");
        assert_eq!(object(&digest), format!("objects/58/{SHA}"));
        assert_eq!(head(&stream), format!("heads/{STREAM}.json"));
        assert_eq!(
            segment(&stream, 40, 42, &digest),
            format!("logs/{STREAM}/0000000000000040-0000000000000042.5891b5b522d5df08.jsonl")
        );
    }

    #[test]
    fn only_the_object_keys_are_content_addressed() {
        let stream: StreamId = STREAM.parse().expect("a stream id");
        let digest: Digest = SHA.parse().expect("a digest");
        assert!(is_object(&object(&digest)));
        assert!(!is_object(&head(&stream)));
        assert!(!is_object(&segment(&stream, 40, 42, &digest)));
        assert!(!is_object(FORMAT));
    }
}
