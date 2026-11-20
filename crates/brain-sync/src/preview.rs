//! What a sync would do, without doing it (plan unit M5.2, `brain check`).
//!
//! A stat-only walk of the root against the read-only ledger: it hashes no
//! file, records nothing, touches no remote and starts nothing.

use std::collections::BTreeSet;

use crate::capture::scan::walk;
use crate::capture::{Policy, Stat};
use crate::config::EngineConfig;
use crate::ledger::Ledger;
use crate::model::{RelPath, Target, Value};
use crate::register::winner;
use crate::table::TableAdapter;

/// What the next sync would publish and apply.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    /// False when no engine has bound the ledger yet: every file is new.
    pub prepared: bool,
    /// Paths whose `lstat` differs from the index, or that it lacks.
    pub publish: Vec<String>,
    /// Paths the index tracks that are gone.
    pub gone: Vec<String>,
    /// Paths (files, or the documents of cells) whose winner differs from
    /// the value on disk.
    pub apply: Vec<String>,
}

/// Previews the workspace `config` names. Paths one of `adapters` claims
/// are documents, as the engine treats them.
///
/// # Errors
///
/// When the root cannot be listed or the ledger cannot be read.
pub fn preview(
    config: &EngineConfig,
    adapters: &[Box<dyn TableAdapter>],
) -> anyhow::Result<Preview> {
    let policy = Policy::new(config);
    let claims = |path: &RelPath| adapters.iter().any(|adapter| adapter.claims(path));
    let walked = walk(&config.root, &policy, &claims).map_err(anyhow::Error::msg)?;
    let Some(ledger) = Ledger::open_read_only(&config.state_dir)? else {
        return Ok(Preview {
            publish: walked
                .files
                .keys()
                .map(|path| path.as_str().to_owned())
                .collect(),
            ..Preview::default()
        });
    };
    let mut publish = Vec::new();
    for (path, meta) in &walked.files {
        let known = ledger.entry(path)?;
        if !known.is_some_and(|entry| Stat::of(meta).matches(&entry)) {
            publish.push(path.as_str().to_owned());
        }
    }
    let gone = ledger
        .entry_paths()?
        .into_iter()
        .filter(|path| !walked.files.contains_key(path) && !walked.blocks(path))
        .map(|path| path.as_str().to_owned())
        .collect();
    Ok(Preview {
        prepared: true,
        publish,
        gone,
        apply: to_apply(&ledger)?,
    })
}

/// The paths whose winner differs from the disk value. A field of a row
/// whose winner is a deletion is left out: the row is not written.
fn to_apply(ledger: &Ledger) -> anyhow::Result<Vec<String>> {
    let all = ledger.all_candidates()?;
    let deleted_row = |table: &RelPath, row: &str| {
        let target = Target::Row {
            table: table.clone(),
            row: row.to_owned(),
        };
        all.get(&target)
            .and_then(|candidates| winner(candidates))
            .is_some_and(|won| won.value == Value::Deleted)
    };
    let mut out = BTreeSet::new();
    for (target, candidates) in &all {
        let Some(won) = winner(candidates) else {
            continue;
        };
        if let Target::Field { table, row, .. } = target {
            if deleted_row(table, row) {
                continue;
            }
        }
        let disk = ledger.disk(target)?;
        let differs = match (&disk, &won.value) {
            (None, Value::Deleted) => false,
            (Some(disk), wanted) => disk != wanted,
            (None, _) => true,
        };
        if differs {
            let path = match target {
                Target::File(path) => Some(path),
                other => other.doc(),
            };
            out.extend(path.map(|path| path.as_str().to_owned()));
        }
    }
    Ok(out.into_iter().collect())
}
