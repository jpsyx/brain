//! The five invariants checked at quiescence (plan unit M3.5).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::bail;
use sha2::{Digest as _, Sha256};

use super::workspace::TABLE;
use super::world::{Node, World, table_path};
use crate::model::{Revision, RevisionId, StreamId, Target, Value, decode_line};
use crate::register::{Candidate, winner};
use crate::table::{self, Cells, TableAdapter};
use crate::testing::{LineTable, MemoryRemote, oracle};

/// Every revision in the remote's segments, with how often each appears
/// and every stream's sequences.
struct RemoteLog {
    revisions: Vec<Revision>,
    copies: BTreeMap<RevisionId, usize>,
    streams: BTreeMap<StreamId, Vec<u64>>,
}

impl RemoteLog {
    fn read(remote: &MemoryRemote) -> anyhow::Result<Self> {
        let mut log = Self {
            revisions: Vec::new(),
            copies: BTreeMap::new(),
            streams: BTreeMap::new(),
        };
        for key in remote
            .keys()
            .into_iter()
            .filter(|key| key.starts_with("logs/"))
        {
            let bytes = remote.object(&key).unwrap_or_default();
            for line in String::from_utf8(bytes)?.lines() {
                let (revision, placed) = decode_line(line)?;
                log.streams
                    .entry(placed.stream)
                    .or_default()
                    .push(placed.seq);
                *log.copies.entry(revision.id).or_default() += 1;
                log.revisions.push(revision);
            }
        }
        Ok(log)
    }
}

/// Every invariant; the error names each that failed.
pub(super) fn check(world: &World) -> anyhow::Result<()> {
    let log = RemoteLog::read(&world.remote)?;
    let mut failed = String::new();
    let checks: [(&str, anyhow::Result<()>); 5] = [
        ("1 (identical trees showing the winners)", trees(world)),
        (
            "2 (identical candidates equal to the oracle)",
            candidates(world, &log),
        ),
        (
            "3 (every revision published exactly once)",
            published_once(world, &log),
        ),
        ("4 (no saved edit lost)", no_edit_lost(world, &log)),
        ("5 (nothing resurrected)", nothing_resurrected(world, &log)),
    ];
    for (name, result) in checks {
        if let Err(error) = result {
            let _ = write!(failed, "\n  invariant {name}: {error:#}");
        }
    }
    if failed.is_empty() {
        return Ok(());
    }
    for (index, node) in world.nodes.iter().enumerate() {
        let pending = engine(node).pending()?;
        if !pending.is_empty() {
            let _ = write!(failed, "\n  replica {index} pending: {pending:?}");
        }
    }
    bail!("{failed}")
}

fn engine(node: &Node) -> &crate::engine::Engine {
    node.engine.as_ref().expect("an open engine")
}

/// A replica's files other than the table, by path, and the table's cells.
fn tree(node: &Node) -> anyhow::Result<(BTreeMap<String, Vec<u8>>, Cells)> {
    let mut files = BTreeMap::new();
    walk(node.root(), node.root(), &mut files)?;
    files.remove(TABLE);
    let cells = LineTable::new(table_path())
        .read(node.root(), &table_path())?
        .unwrap_or_default();
    Ok((files, cells))
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> anyhow::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if fs::symlink_metadata(&path)?.is_dir() {
            walk(root, &path, out)?;
        } else {
            let rel = path.strip_prefix(root)?.to_string_lossy().into_owned();
            out.insert(rel, fs::read(&path)?);
        }
    }
    Ok(())
}

fn digest(bytes: &[u8]) -> crate::model::Digest {
    crate::model::Digest(Sha256::digest(bytes).into())
}

/// Invariant 1: every replica's tree is the same (files byte for byte, the
/// table by its cells, since an adapter keeps each replica's line order),
/// and shows the winners.
fn trees(world: &World) -> anyhow::Result<()> {
    let first = tree(&world.nodes[0])?;
    for (index, node) in world.nodes.iter().enumerate().skip(1) {
        let other = tree(node)?;
        if other.0 != first.0 {
            let paths = |files: &BTreeMap<String, Vec<u8>>| -> Vec<(String, String)> {
                files
                    .iter()
                    .map(|(path, bytes)| (path.clone(), digest(bytes).to_string()[..8].to_owned()))
                    .collect()
            };
            bail!(
                "replica {index} files {:?} differ from replica 0 {:?}",
                paths(&other.0),
                paths(&first.0)
            );
        }
        if other.1 != first.1 {
            bail!(
                "replica {index} table {:?} differs from replica 0 {:?}",
                other.1,
                first.1
            );
        }
    }
    let ledger = engine(&world.nodes[0]).ledger();
    let (files, cells) = first;
    let mut shown = BTreeSet::new();
    for (target, candidates) in ledger.all_candidates()? {
        let Target::File(path) = &target else {
            continue;
        };
        let Some(win) = winner(&candidates) else {
            continue;
        };
        let on_disk = files.get(path.as_str());
        shown.insert(path.as_str().to_owned());
        match (&win.value, on_disk) {
            (Value::Blob { sha256, .. }, Some(bytes)) if digest(bytes) == *sha256 => {}
            (Value::Deleted, None) => {}
            (value, bytes) => bail!(
                "{path} shows {:?} but its winner is {value:?}",
                bytes.map(|bytes| digest(bytes))
            ),
        }
    }
    if let Some(stray) = files.keys().find(|path| !shown.contains(*path)) {
        bail!("{stray} is on disk with no candidate");
    }
    let desired = table::desired(&ledger.doc_candidates(&table_path())?);
    if desired != cells {
        bail!("the table holds {cells:?} but the winners want {desired:?}");
    }
    Ok(())
}

/// Invariant 2: every replica's candidates are the same, and equal the
/// oracle over every revision in the remote.
fn candidates(world: &World, log: &RemoteLog) -> anyhow::Result<()> {
    let expected: BTreeMap<Target, Vec<Candidate>> = oracle::reduce(&log.revisions);
    for (index, node) in world.nodes.iter().enumerate() {
        let found = engine(node).ledger().all_candidates()?;
        if found != expected {
            let differ: Vec<&Target> = expected
                .keys()
                .chain(found.keys())
                .filter(|target| found.get(*target) != expected.get(*target))
                .collect();
            bail!("replica {index} differs from the oracle on {differ:?}");
        }
    }
    Ok(())
}

/// Invariant 3: every revision any replica recorded is in the remote
/// exactly once, and every stream's sequences run from 1 without a gap.
fn published_once(world: &World, log: &RemoteLog) -> anyhow::Result<()> {
    if let Some((id, copies)) = log.copies.iter().find(|(_, copies)| **copies != 1) {
        bail!("revision {id} is in the remote {copies} times");
    }
    for (stream, seqs) in &log.streams {
        let mut sorted = seqs.clone();
        sorted.sort_unstable();
        if sorted != (1..=sorted.len() as u64).collect::<Vec<_>>() {
            bail!("stream {stream} holds sequences {sorted:?}");
        }
    }
    for (index, node) in world.nodes.iter().enumerate() {
        let ledger = engine(node).ledger();
        if let Some(id) = ledger
            .revision_ids()?
            .into_iter()
            .find(|id| !log.copies.contains_key(id))
        {
            bail!("replica {index} recorded revision {id}, which is not in the remote");
        }
    }
    Ok(())
}

/// Invariant 4: the history holds every saved edit that was not replaced
/// before capture saw it.
fn no_edit_lost(world: &World, log: &RemoteLog) -> anyhow::Result<()> {
    let mut held: BTreeMap<&Target, Vec<&Value>> = BTreeMap::new();
    for mutation in log
        .revisions
        .iter()
        .flat_map(|revision| &revision.mutations)
    {
        held.entry(&mutation.target)
            .or_default()
            .push(&mutation.value);
    }
    let lost: Vec<String> = world
        .edits
        .log
        .iter()
        .filter(|edit| {
            !edit.exempt
                && !held
                    .get(&edit.target)
                    .is_some_and(|values| values.contains(&&edit.value))
        })
        .map(|edit| {
            format!(
                "operation {} on replica {}: {:?} = {:?}",
                edit.op, edit.replica, edit.target, edit.value
            )
        })
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    bail!("lost {lost:?}")
}

/// Invariant 5: a file whose winner is a deletion exists on no replica, and
/// no candidate is observed by a known mutation on its target.
fn nothing_resurrected(world: &World, log: &RemoteLog) -> anyhow::Result<()> {
    let observed: BTreeSet<(&Target, RevisionId)> = log
        .revisions
        .iter()
        .flat_map(|revision| &revision.mutations)
        .flat_map(|mutation| mutation.observed.iter().map(|id| (&mutation.target, *id)))
        .collect();
    for (index, node) in world.nodes.iter().enumerate() {
        for (target, candidates) in engine(node).ledger().all_candidates()? {
            if let Some(stale) = candidates
                .iter()
                .find(|candidate| observed.contains(&(&target, candidate.rev)))
            {
                bail!(
                    "replica {index}: candidate {} of {target:?} was observed",
                    stale.rev
                );
            }
            let Target::File(path) = &target else {
                continue;
            };
            if winner(&candidates).is_some_and(|win| win.value == Value::Deleted) {
                if let Some(holder) = world
                    .nodes
                    .iter()
                    .position(|node| path.under(node.root()).exists())
                {
                    bail!("{path} is deleted but replica {holder} has it");
                }
            }
        }
    }
    Ok(())
}
