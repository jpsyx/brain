//! What differs between two versions of a file no adapter claims (plan
//! units M6.7a and M6.7d): whether Brain's own writers name it, how many
//! bytes differ, and whether only whitespace or line endings do. Every label
//! is a fixed string of the test; a path is printed only when it is one of
//! the fixed names below.

use super::Label;

/// The files Brain writes into a workspace root under a fixed name, from
/// its writers in `src/`, each printed as itself. `CLAUDE.md` has no writer
/// in Brain; it is listed because the owner names it beside `AGENTS.md`.
const MANAGED: [&str; 18] = [
    // The managed instructions: `workspace::templates::seed_documents` and
    // the skill package (`skills::install_transaction`).
    "AGENTS.md",
    "CLAUDE.md",
    // Portable config: the access mode (`access::store`), the users and
    // persona stores, and the empty-root seed.
    ".config/config.json",
    ".config/users.json",
    ".config/personalization.json",
    "projects/projects-lookup.csv",
    "resources/zotero-lookup.csv",
    // The agent lifecycle integrations (`agent::registry::contract`,
    // `startup_migration::lifecycle`), written at every start.
    ".claude/settings.json",
    ".codex/hooks.json",
    ".opencode/plugins/brain.js",
    ".brain/hooks/agent_session_start_hook.py",
    ".brain/hooks/agent_session_stop_hook.py",
    ".brain/hooks/receiver_observation_bridge.py",
    ".brain/hooks/pi_brain_extension.ts",
    ".claude/brain-hooks/agent_session_start_hook.py",
    ".claude/brain-hooks/agent_turn_complete_hook.py",
    ".claude/brain-hooks/claude_session_start_hook.py",
    ".claude/brain-hooks/claude_stop_hook.py",
];

/// Directories whose files Brain's skill pipeline reads, each a fixed label;
/// the file names in them are the user's own and never printed.
const SOURCES: [(&str, &str); 2] = [
    (".config/extensions/", "a skill extension source"),
    (".config/plugins/", "a skill plugin file"),
];

const OTHER_FILE: &str = "other file";

/// The label a report may print for the file at `path`.
pub(super) fn managed(path: &str) -> &'static str {
    MANAGED
        .iter()
        .find(|name| **name == path)
        .copied()
        .or_else(|| {
            SOURCES
                .iter()
                .find(|(directory, _)| path.starts_with(directory))
                .map(|(_, label)| *label)
        })
        .unwrap_or(OTHER_FILE)
}

/// What differs between two versions of a file no adapter claims.
pub(super) fn file(left: &[u8], right: &[u8]) -> Vec<Label> {
    let endings = if crlf(left) == crlf(right) {
        "same"
    } else {
        "differ"
    };
    vec![
        (
            "bytes that differ",
            bytes_bucket(differing_bytes(left, right)),
        ),
        ("line endings", endings),
    ]
}

/// Whether two files differ only in whitespace.
pub(super) fn text(left: &[u8], right: &[u8]) -> &'static str {
    let squeeze = |bytes: &[u8]| -> Vec<u8> {
        bytes
            .iter()
            .copied()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect()
    };
    if squeeze(left) == squeeze(right) {
        "differs only in whitespace"
    } else {
        "differs"
    }
}

/// The bytes that differ at the same offset, plus the bytes one side has
/// past the other's end.
pub(super) fn differing_bytes(left: &[u8], right: &[u8]) -> usize {
    let at_same_offset = left.iter().zip(right).filter(|(a, c)| a != c).count();
    at_same_offset + left.len().abs_diff(right.len())
}

/// A count of differing bytes, in fixed buckets.
pub(super) fn bytes_bucket(bytes: usize) -> &'static str {
    match bytes {
        0 => "none",
        1 => "1",
        2..16 => "under 16",
        16..1024 => "under 1 KiB",
        _ => "1 KiB or more",
    }
}

/// How many lines end in a carriage return and a line feed.
fn crlf(bytes: &[u8]) -> usize {
    bytes.windows(2).filter(|pair| pair == b"\r\n").count()
}
