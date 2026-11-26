//! Comparing two replicas' trees (plan unit M6.6) by path, size and
//! SHA-256, leaving out what the engine never syncs: the configured and
//! built-in excludes, Brain's own names, files over `max_size`, and
//! anything that is not a regular file with a UTF-8 name.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use brain::sync::config::SyncConfig;
use brain::sync::v2::config::{LARGE_THRESHOLD, excludes, max_size};
use brain_sync::{EngineConfig, RelPath, SkipRules};
use sha2::Digest as _;

/// The paths capture leaves alone under one root.
pub struct Rules {
    skip: SkipRules,
    max_size: Option<u64>,
}

impl Rules {
    /// The rules of the bound `sync` block for `root`, with `state` the
    /// Mac's engine state directory.
    pub fn new(sync: &serde_json::Value, root: &Path, state: &Path) -> Self {
        let sync: SyncConfig = serde_json::from_value(sync.clone()).expect("a sync block");
        let max_size = max_size(&sync.max_size).expect("a valid max_size");
        let config = EngineConfig {
            workspace: brain_sync::WorkspaceId(uuid::Uuid::nil()),
            root: root.to_path_buf(),
            state_dir: state.to_path_buf(),
            staging_dir: state.join("staging"),
            hardware: String::new(),
            actor: String::new(),
            excludes: excludes(&sync),
            max_size,
            max_delete_percent: sync.max_delete_percent,
            large_threshold: LARGE_THRESHOLD,
            legacy_reuse: false,
            join_base: None,
        };
        Self {
            skip: SkipRules::new(&config),
            max_size,
        }
    }

    fn skips(&self, path: &str, is_directory: bool) -> bool {
        RelPath::new(path).map_or(true, |path| self.skip.skips(&path, is_directory))
    }
}

/// One tree's synced files by path, with their size and SHA-256.
pub struct Digest {
    pub files: BTreeMap<String, (u64, [u8; 32])>,
    /// Entries left out: excluded, too large, or not a regular file.
    pub left_out: u64,
}

impl Digest {
    pub fn bytes(&self) -> u64 {
        self.files.values().map(|(size, _)| size).sum()
    }
}

/// The digest of every synced file below `root`.
pub fn digest(root: &Path, rules: &Rules) -> Digest {
    let mut found = Vec::new();
    let mut left_out = 0;
    let mut pending = vec![(root.to_path_buf(), String::new())];
    while let Some((directory, prefix)) = pending.pop() {
        for entry in std::fs::read_dir(&directory)
            .expect("a directory")
            .flatten()
        {
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                left_out += 1;
                continue;
            };
            let path = format!("{prefix}{name}");
            let kind = entry.file_type().expect("an entry's type");
            if kind.is_dir() {
                if rules.skips(&path, true) {
                    left_out += 1;
                } else {
                    pending.push((entry.path(), format!("{path}/")));
                }
                continue;
            }
            let size = entry.metadata().map_or(0, |metadata| metadata.len());
            if !kind.is_file()
                || rules.skips(&path, false)
                || rules.max_size.is_some_and(|max| size > max)
            {
                left_out += 1;
            } else {
                found.push((path, entry.path()));
            }
        }
    }
    Digest {
        files: hash_all(&found),
        left_out,
    }
}

/// Hashes `files` on a few threads.
fn hash_all(files: &[(String, PathBuf)]) -> BTreeMap<String, (u64, [u8; 32])> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let chunk = files.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .map(|(path, full)| (path.clone(), hash(full)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let mut out = BTreeMap::new();
        for worker in workers {
            out.extend(worker.join().expect("a hashing thread"));
        }
        out
    })
}

fn hash(path: &Path) -> (u64, [u8; 32]) {
    let mut file = std::fs::File::open(path).expect("a file to hash");
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    let mut size = 0;
    loop {
        let read = file.read(&mut buffer).expect("a file's bytes");
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size += read as u64;
    }
    (size, hasher.finalize().into())
}

/// How many of `digest`'s files `root` lacks, and how many it holds at
/// another size: what a Mac's start-up wrote into its clone.
pub fn changed_from(digest: &Digest, root: &Path) -> (u64, u64) {
    let mut out = (0, 0);
    for (path, (size, _)) in &digest.files {
        match std::fs::metadata(root.join(path)) {
            Ok(metadata) if metadata.len() == *size => {}
            Ok(_) => out.1 += 1,
            Err(_) => out.0 += 1,
        }
    }
    out
}

/// Where two digests disagree.
#[derive(Default)]
pub struct Differences {
    pub only_left: Vec<String>,
    pub only_right: Vec<String>,
    pub differing: Vec<String>,
    /// `.METADATA.json` documents whose bytes differ but whose JSON is
    /// equal: the adapter writes a document it installs in its own layout,
    /// since key order and spacing are not synced (design 4.6).
    pub relaid: Vec<String>,
}

impl Differences {
    pub fn is_empty(&self) -> bool {
        self.only_left.is_empty() && self.only_right.is_empty() && self.differing.is_empty()
    }
}

/// The paths where `left`, the digest of `left_root`, and `right`, of
/// `right_root`, disagree.
pub fn compare(
    (left, left_root): (&Digest, &Path),
    (right, right_root): (&Digest, &Path),
) -> Differences {
    let mut out = Differences::default();
    for (path, value) in &left.files {
        match right.files.get(path) {
            None => out.only_left.push(path.clone()),
            Some(other) if other == value => {}
            Some(_) if same_document(path, left_root, right_root) => out.relaid.push(path.clone()),
            Some(_) => out.differing.push(path.clone()),
        }
    }
    out.only_right = right
        .files
        .keys()
        .filter(|path| !left.files.contains_key(*path))
        .cloned()
        .collect();
    out
}

/// True when `path` is a `.METADATA.json` holding equal JSON under both
/// roots.
fn same_document(path: &str, left_root: &Path, right_root: &Path) -> bool {
    let json = |root: &Path| {
        std::fs::read(root.join(path))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
    };
    path.rsplit('/').next() == Some(".METADATA.json")
        && json(left_root).is_some_and(|left| Some(left) == json(right_root))
}
