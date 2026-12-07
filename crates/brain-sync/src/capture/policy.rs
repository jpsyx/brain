//! Which paths capture and materialize leave alone (plan unit M2.1): Brain's
//! own names and the staging directory, the configured excludes, and files
//! over `max_size`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::glob::{self, Pattern};
use crate::config::EngineConfig;
use crate::model::RelPath;

/// Names starting with this are Brain's own and never captured.
pub(crate) const OWN_PREFIX: &str = ".brain-";

/// The skip rules of one engine.
#[derive(Debug)]
pub(crate) struct Policy {
    root: PathBuf,
    staging: PathBuf,
    excludes: Vec<Pattern>,
    max_size: Option<u64>,
    /// Why each refused pattern was refused. A refused pattern excludes
    /// nothing.
    invalid: Vec<String>,
    /// The configuration the rules come from, as one line.
    fingerprint: String,
}

impl Policy {
    pub fn new(config: &EngineConfig) -> Self {
        let mut excludes = Vec::new();
        let mut invalid = Vec::new();
        for pattern in &config.excludes {
            match glob::compile(pattern) {
                Ok(compiled) => excludes.push(compiled),
                Err(why) => invalid.push(why),
            }
        }
        let fingerprint = serde_json::json!({
            "excludes": config.excludes,
            "max_size": config.max_size,
            "staging": config.staging_dir.to_string_lossy(),
        })
        .to_string();
        Self {
            root: config.root.clone(),
            staging: config.staging_dir.clone(),
            excludes,
            max_size: config.max_size,
            invalid,
            fingerprint,
        }
    }

    /// The configuration the rules come from. When it changes, a target
    /// resolve skipped may need writing.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// True when `path` is never captured, tombstoned or installed over:
    /// it is the staging directory or inside it, a component starts with
    /// `.brain-`, or an exclude matches it.
    pub fn skips(&self, path: &RelPath, is_directory: bool) -> bool {
        if path
            .as_str()
            .split('/')
            .any(|component| component.starts_with(OWN_PREFIX))
            || path.under(&self.root).starts_with(&self.staging)
        {
            return true;
        }
        if self.excludes.is_empty() {
            return false;
        }
        let chars: Vec<char> = path.as_str().chars().collect();
        self.excludes
            .iter()
            .any(|pattern| pattern.matches(&chars, is_directory))
    }

    /// True when a file of `size` bytes is over `max_size`.
    pub fn too_large(&self, size: u64) -> bool {
        self.max_size.is_some_and(|max| size > max)
    }

    pub const fn limits_size(&self) -> bool {
        self.max_size.is_some()
    }

    /// One line naming every refused pattern, if any was refused.
    pub fn invalid(&self) -> Option<String> {
        (!self.invalid.is_empty()).then(|| self.invalid.join("; "))
    }
}

/// The rules capture uses to leave a path alone, for a caller that filters
/// paths the same way, such as a watcher dropping hints (M5.1).
#[derive(Debug)]
pub struct SkipRules(Policy);

impl SkipRules {
    #[must_use]
    pub fn new(config: &EngineConfig) -> Self {
        Self(Policy::new(config))
    }

    /// True when capture never looks at `path`, a directory when
    /// `is_directory`: Brain's own names, the staging directory, and the
    /// configured excludes.
    #[must_use]
    pub fn skips(&self, path: &RelPath, is_directory: bool) -> bool {
        self.0.skips(path, is_directory)
    }
}

/// The names of one directory that equal another of its names under
/// `to_lowercase`. Each of them is unsupported.
pub(crate) fn case_collisions<'a>(names: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let mut by_folded: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for name in names {
        by_folded.entry(name.to_lowercase()).or_default().push(name);
    }
    by_folded
        .into_values()
        .filter(|names| names.len() > 1)
        .flatten()
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::WorkspaceId;

    fn policy(excludes: &[&str], max_size: Option<u64>) -> Policy {
        Policy::new(&policy_config(excludes, max_size))
    }

    fn policy_config(excludes: &[&str], max_size: Option<u64>) -> EngineConfig {
        EngineConfig {
            workspace: WorkspaceId(uuid::Uuid::from_u128(1)),
            root: PathBuf::from("/w"),
            state_dir: PathBuf::from("/state"),
            staging_dir: PathBuf::from("/w/stage"),
            hardware: "hw".to_owned(),
            actor: "member".to_owned(),
            excludes: excludes
                .iter()
                .map(|pattern| (*pattern).to_owned())
                .collect(),
            max_size,
            max_delete_percent: 50,
            large_threshold: 1024,
            legacy_reuse: false,
            join_base: None,
            log: crate::log::noop_sink(),
        }
    }

    fn rel(path: &str) -> RelPath {
        RelPath::new(path).unwrap()
    }

    #[test]
    fn two_names_differing_only_by_case_collide() {
        let names = [
            "Notes.md", "notes.md", "other.md", "NOTES.md", "Ä.md", "ä.md",
        ];
        let expected: BTreeSet<String> = ["Notes.md", "notes.md", "NOTES.md", "Ä.md", "ä.md"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(case_collisions(names), expected);
        assert!(case_collisions(["a.md", "b.md"]).is_empty());
    }

    #[test]
    fn own_names_staging_and_excludes_are_skipped() {
        let policy = policy(&["drafts/**", "*.tmp"], Some(10));
        for path in [
            "stage/objects/aa/x",
            ".brain-sync-staging/x",
            "a/.brain-tmp",
            "drafts/a.md",
            "x/drafts/b.md",
            "a.tmp",
        ] {
            assert!(policy.skips(&rel(path), false), "{path}");
        }
        for path in ["stages.md", "draft.md", "a.tmp.md"] {
            assert!(!policy.skips(&rel(path), false), "{path}");
        }
        assert!(policy.too_large(11));
        assert!(!policy.too_large(10));
        assert_eq!(policy.invalid(), None);
    }

    #[test]
    fn skip_rules_answer_as_the_policy_does() {
        let config = EngineConfig {
            excludes: vec![".git/**".to_owned()],
            ..policy_config(&[], None)
        };
        let rules = SkipRules::new(&config);
        assert!(rules.skips(&rel(".git"), true));
        assert!(!rules.skips(&rel(".git"), false));
        assert!(rules.skips(&rel(".git/HEAD"), false));
        assert!(rules.skips(&rel("a/.brain-tmp"), false));
        assert!(rules.skips(&rel("stage/objects/aa/x"), false));
        assert!(!rules.skips(&rel("notes/a.md"), false));
    }

    #[test]
    fn an_invalid_pattern_excludes_nothing_and_is_reported() {
        let policy = policy(&["{a", "*.tmp"], None);
        assert!(!policy.skips(&rel("{a"), false));
        assert!(!policy.skips(&rel("a.md"), false));
        assert!(policy.skips(&rel("b.tmp"), false));
        assert!(policy.invalid().is_some_and(|why| why.contains("{a")));
        assert!(!policy.too_large(u64::MAX));
    }
}
