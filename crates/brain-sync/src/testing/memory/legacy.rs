//! The legacy tree beside the in-memory store (plan unit M6.2): tests seed
//! it, genesis lists it, copies from it, and reads and writes its workspace
//! manifest.

use std::collections::BTreeMap;
use std::path::Path;

use sha1::{Digest as _, Sha1};

use super::MemoryRemote;
use super::store::{Object, Store, download};
use crate::genesis::hex;
use crate::remote::{JobState, RemoteEntry, RemoteError};

/// One file of the legacy tree, and whether its listing carries a SHA-1.
#[derive(Clone, Debug)]
pub(super) struct Legacy {
    pub(super) object: Object,
    pub(super) hashed: bool,
}

impl MemoryRemote {
    /// Puts a file in the legacy tree whose listing carries its SHA-1, as B2
    /// lists most files. Counts no call.
    pub fn seed_legacy(&self, key: &str, bytes: &[u8], mod_time_ms: i64) {
        self.seed(key, bytes, mod_time_ms, true);
    }

    /// Puts a file in the legacy tree whose listing has no SHA-1, as a crypt
    /// remote lists every file. Counts no call.
    pub fn seed_legacy_unhashed(&self, key: &str, bytes: &[u8], mod_time_ms: i64) {
        self.seed(key, bytes, mod_time_ms, false);
    }

    /// Every file of the legacy tree with its bytes, read directly.
    #[must_use]
    pub fn legacy(&self) -> BTreeMap<String, Vec<u8>> {
        self.lock()
            .legacy
            .iter()
            .map(|(key, legacy)| (key.clone(), legacy.object.bytes.clone()))
            .collect()
    }

    /// The next `n` copies from the legacy tree fail when they would finish,
    /// writing nothing.
    pub fn fail_copies(&self, n: u32) {
        self.lock().failing_copies = n;
    }

    fn seed(&self, key: &str, bytes: &[u8], mod_time_ms: i64, hashed: bool) {
        let object = Object {
            bytes: bytes.to_vec(),
            mod_time_ms,
        };
        self.lock()
            .legacy
            .insert(key.to_owned(), Legacy { object, hashed });
    }
}

/// The key a job on the legacy tree holds, so a test can hold `legacy:`. A
/// listing holds `legacy:` itself.
pub(super) fn key(legacy_key: &str) -> String {
    format!("legacy:{legacy_key}")
}

/// Every legacy file, sorted by key.
pub(super) fn list(store: &Store) -> Vec<RemoteEntry> {
    store
        .legacy
        .iter()
        .map(|(key, legacy)| entry(key, legacy))
        .collect()
}

pub(super) fn stat(store: &Store, key: &str) -> Option<RemoteEntry> {
    store.legacy.get(key).map(|legacy| entry(key, legacy))
}

fn entry(key: &str, legacy: &Legacy) -> RemoteEntry {
    let object = &legacy.object;
    RemoteEntry {
        key: key.to_owned(),
        size: object.bytes.len() as u64,
        mod_time_ms: object.mod_time_ms,
        sha1: legacy.hashed.then(|| hex(&Sha1::digest(&object.bytes))),
    }
}

/// Copies `from` to the store key `to`, as an immutable server-side copy.
pub(super) fn copy(store: &mut Store, from: &str, to: &str) -> Result<JobState, RemoteError> {
    if store.failing_copies > 0 {
        store.failing_copies -= 1;
        return Ok(JobState::Failed("injected copy failure".to_owned()));
    }
    let Some(source) = store.legacy.get(from) else {
        return Ok(JobState::Failed(format!("{from}: object not found")));
    };
    let object = source.object.clone();
    if store
        .objects
        .get(to)
        .is_some_and(|held| held.bytes != object.bytes)
    {
        return Err(RemoteError::Immutable(to.to_owned()));
    }
    store.objects.entry(to.to_owned()).or_insert(object);
    store.counts.copies += 1;
    Ok(JobState::Done)
}

pub(super) fn get(store: &Store, key: &str, dest: &Path) -> JobState {
    store.legacy.get(key).map_or_else(
        || JobState::Failed(format!("{key}: object not found")),
        |legacy| download(&legacy.object, dest),
    )
}

/// Replaces `key`, which a hashing backend lists with a SHA-1.
pub(super) fn put(store: &mut Store, key: &str, object: &Object) {
    store.legacy.insert(
        key.to_owned(),
        Legacy {
            object: object.clone(),
            hashed: true,
        },
    );
}
