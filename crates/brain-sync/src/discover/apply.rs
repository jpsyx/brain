//! A fetched segment read line by line and inserted with its cursor, and the
//! local files discover downloads into.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use anyhow::Context;

use super::stream::Fetch;
use crate::engine::Ctx;
use crate::model::StreamId;
use crate::publish::remove_if_present;
use crate::publish::segment::{self, Line, unreadable};
use crate::testing::CrashPoint;

/// Reads a downloaded segment line by line and inserts it with its cursor in
/// one transaction. Returns how many revisions were new.
pub(super) fn apply(ctx: &mut Ctx<'_>, stream: StreamId, fetch: &Fetch) -> anyhow::Result<usize> {
    let file = segment_file(ctx, &fetch.key);
    let cursor = ctx.ledger.cursor(stream)?.map_or(0, |cursor| cursor.seq);
    if fetch.first != cursor + 1 {
        return Err(unreadable(format!(
            "segment {} does not follow the cursor at {cursor}",
            fetch.key
        )));
    }
    let inserted = insert_file(ctx, stream, fetch, &file);
    if inserted.is_ok() {
        ctx.hooks.crash(CrashPoint::AfterSegmentInsert)?;
    }
    remove_if_present(&file)?;
    inserted.with_context(|| format!("segment {}", fetch.key))
}

fn insert_file(
    ctx: &mut Ctx<'_>,
    stream: StreamId,
    fetch: &Fetch,
    file: &Path,
) -> anyhow::Result<usize> {
    let input = File::open(file).with_context(|| format!("reading {}", file.display()))?;
    let mut reader = segment::Reader::new(BufReader::new(input), stream, fetch.first, fetch.last);
    let now = ctx.clock.now_ms();
    let mut insert = ctx.ledger.insert_segment(stream)?;
    while let Some((line, seq)) = reader.next_line()? {
        match line {
            Line::Revision(revision) => insert.insert(&revision, seq)?,
            Line::Unsupported(why) => insert.unreadable(seq, &why, now)?,
        }
    }
    reader.finish()?;
    insert.commit(fetch.last)
}

pub(super) fn stream_of(key: &str) -> Option<StreamId> {
    key.strip_prefix("heads/")?
        .strip_suffix(".json")?
        .parse()
        .ok()
}

pub(super) fn head_file(ctx: &Ctx<'_>, stream: StreamId) -> PathBuf {
    ctx.paths.incoming.join(format!("head-{stream}.json"))
}

pub(super) fn segment_file(ctx: &Ctx<'_>, key: &str) -> PathBuf {
    ctx.paths.incoming.join(segment::file_name(key))
}
