use std::path::{Path, PathBuf};

use crate::sync::args::Direction;
use crate::sync::csv_merge::{
    RemoteCsvState, SchemaStatus, Table, classify_remote_csvs, merge, parse, remote_schema_status,
    schema_status, serialize, validate_for_merge,
};

use super::metadata::{MetadataPublishError, prepare_project_metadata, publish_project_metadata};
use super::{CSVS, CsvMergeOutcome, CsvSyncError, CsvSyncResult, DisplayIdFloors, baseline_path};

struct CsvGeneration {
    relative: &'static str,
    local: PathBuf,
    baseline: PathBuf,
    baseline_text: String,
    local_text: String,
    remote_text: String,
    base: Table,
    local_table: Table,
    remote_table: Table,
}

struct PreparedCsv {
    generation: CsvGeneration,
    merged: Table,
    text: String,
    outcome: CsvMergeOutcome,
}

fn display_floor(table: &Table, prefix: char) -> u32 {
    let Some(index) = table.header.iter().position(|column| column == "task_id") else {
        return 0;
    };
    table
        .rows
        .values()
        .filter_map(|row| row.get(index))
        .filter_map(|display| display.trim().strip_prefix(prefix))
        .filter_map(|number| number.parse::<u32>().ok())
        .max()
        .and_then(|maximum| maximum.checked_add(1))
        .unwrap_or(0)
}

/// Read `path` as a merge generation; a missing file is empty, and any
/// other read failure is logged before it degrades to empty, so an
/// unreadable baseline or local CSV never merges as silence.
fn read_generation(path: &Path, what: &str) -> String {
    match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => {
            crate::logging::log(format!(
                "csv sync: reading the {what} {} failed: {error}; treating it as empty",
                path.display()
            ));
            String::new()
        }
    }
}

fn write_checked(path: &Path, text: &str) -> Result<(), CsvSyncError> {
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory).map_err(|error| {
            CsvSyncError::LocalWrite(format!("creating {}: {error}", directory.display()))
        })?;
    }
    std::fs::write(path, text).map_err(|error| {
        crate::logging::log(format!(
            "csv sync: writing {} failed: {error}",
            path.display()
        ));
        CsvSyncError::LocalWrite(format!("writing {}: {error}", path.display()))
    })
}

/// Reconcile a schema-status mismatch by publishing the document, or refuse.
///
/// One asymmetry is safe to heal and was previously a dead end: this machine
/// declares the current schema, the remote has **no** document at all, and the
/// remote's CSVs hold no legacy rows. The document is excluded from bisync and
/// was published only by `sync setup`, whose own guard then refused because CSV
/// files merely *existed* — so neither `brain sync` nor `brain sync setup`
/// worked. Publishing it here is exactly what setup would have done.
///
/// Everything else still refuses: a remote carrying a real pre-v2 document, or
/// legacy rows, means data that a current document would misdescribe.
fn heal_or_refuse(
    local: SchemaStatus,
    remote: SchemaStatus,
    remote_manifest: Option<&str>,
    remote_texts: &[Option<String>; CSVS.len()],
    local_manifest: Option<&str>,
    push: &mut impl FnMut(&str, &str) -> bool,
) -> Result<(), CsvSyncError> {
    let refuse = |detail: &str| {
        crate::logging::log(format!(
            "csv sync: refusing the merge: remote task schema is {remote:?}, local is {local:?}; {detail}"
        ));
        CsvSyncError::Preflight(format!(
            "remote task schema is {remote:?}, but local task schema is {local:?}; {detail}"
        ))
    };
    if local != SchemaStatus::Current || remote_manifest.is_some() {
        return Err(refuse(&format!(
            "run `{}` so both sides share one task schema",
            crate::workspace::suggest("workspace migrate")
        )));
    }
    let Some(document) = local_manifest else {
        return Err(refuse(
            "this machine has no task schema document to publish",
        ));
    };
    let state = classify_remote_csvs(remote_texts[0].as_deref(), remote_texts[1].as_deref())
        .map_err(|error| CsvSyncError::Preflight(format!("remote task CSVs: {error:#}")))?;
    if state == RemoteCsvState::Legacy {
        return Err(refuse(&format!(
            "the remote holds legacy task rows; run `{}` to reconcile them first",
            crate::workspace::suggest("workspace migrate")
        )));
    }
    if !push(crate::sync::csv_sync::TASK_SCHEMA, document) {
        crate::logging::log(
            "csv sync: publishing the task schema document the remote is missing failed",
        );
        return Err(CsvSyncError::Preflight(
            "could not publish the task schema document the remote is missing".to_owned(),
        ));
    }
    crate::logging::log(
        "csv sync: healed the schema mismatch by publishing the task schema document the remote was missing",
    );
    Ok(())
}

pub fn sync_csvs_with_transport(
    workspace: &crate::workspace::WorkspaceContext,
    direction: Direction,
    fetch: impl FnMut(&str) -> Option<String>,
    push: impl FnMut(&str, &str) -> bool,
) -> Result<CsvSyncResult, CsvSyncError> {
    let owner = crate::tasks::store_lock::TaskStoreOwner::acquire(workspace)
        .map_err(|error| CsvSyncError::Preflight(format!("task-store recovery: {error:#}")))?;
    sync_csvs_with_transport_owned(workspace, &owner, direction, fetch, push)
}

pub(crate) fn sync_csvs_with_transport_owned(
    workspace: &crate::workspace::WorkspaceContext,
    owner: &crate::tasks::store_lock::TaskStoreOwner,
    direction: Direction,
    mut fetch: impl FnMut(&str) -> Option<String>,
    mut push: impl FnMut(&str, &str) -> bool,
) -> Result<CsvSyncResult, CsvSyncError> {
    owner
        .recover(workspace)
        .map_err(|error| CsvSyncError::Preflight(format!("task-store recovery: {error:#}")))?;
    let paths = workspace.paths();
    let root = workspace.root();
    let manifest_path = root.join("tasks/SCHEMA.json");
    let manifest = match std::fs::read_to_string(&manifest_path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            crate::logging::log(format!(
                "csv sync: reading the task schema {} failed: {error}; treating it as absent",
                manifest_path.display()
            ));
            None
        }
    };
    let local_schema_status = schema_status(manifest.as_deref())
        .map_err(|error| CsvSyncError::Preflight(format!("{error:#}")))?;
    let remote_manifest = fetch(crate::sync::csv_sync::TASK_SCHEMA);
    let remote_schema_status = remote_schema_status(remote_manifest.as_deref())
        .map_err(|error| CsvSyncError::Preflight(format!("remote {error:#}")))?;
    // Fetched once here and reused below: the merge needs them anyway, and the
    // heal decision must read what the remote CSVs actually contain.
    let remote_texts = CSVS.map(fetch);
    if remote_schema_status != local_schema_status {
        heal_or_refuse(
            local_schema_status,
            remote_schema_status,
            remote_manifest.as_deref(),
            &remote_texts,
            manifest.as_deref(),
            &mut push,
        )?;
    }
    let mut generations = Vec::with_capacity(CSVS.len());
    for (index, relative) in CSVS.into_iter().enumerate() {
        let local = root.join(relative);
        let name = Path::new(relative)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(relative);
        let baseline = baseline_path(paths, name);
        let baseline_text = read_generation(&baseline, "baseline");
        let local_text = read_generation(&local, "local CSV");
        let remote_text = remote_texts[index].clone().unwrap_or_default();
        let parse_generation = |generation: &str, text: &str| {
            parse(text, local_schema_status).map_err(|error| {
                crate::logging::log(format!(
                    "csv sync: parsing the {generation} {relative} failed: {error}"
                ));
                CsvSyncError::Preflight(format!("{generation} {relative}: {error}"))
            })
        };
        generations.push(CsvGeneration {
            relative,
            local,
            baseline,
            base: parse_generation("baseline", &baseline_text)?,
            local_table: parse_generation("local", &local_text)?,
            remote_table: parse_generation("remote", &remote_text)?,
            baseline_text,
            local_text,
            remote_text,
        });
    }

    let tables = generations
        .iter()
        .flat_map(|generation| {
            [
                &generation.base,
                &generation.local_table,
                &generation.remote_table,
            ]
        })
        .collect::<Vec<_>>();
    validate_for_merge(manifest.as_deref(), &tables)
        .map_err(|error| CsvSyncError::Preflight(format!("{error:#}")))?;

    let mut prepared = Vec::with_capacity(generations.len());
    for generation in generations {
        let (merged, report) = merge(
            &generation.base,
            &generation.local_table,
            &generation.remote_table,
        );
        let text = serialize(&merged);
        crate::logging::log(format!(
            "csv sync: merged {} added={} deleted={} merged_rows={} soft_conflicts={}",
            generation.relative,
            report.added,
            report.deleted,
            report.merged,
            report.soft_conflicts.len()
        ));
        let name = Path::new(generation.relative)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(generation.relative)
            .to_owned();
        prepared.push(PreparedCsv {
            generation,
            merged,
            text,
            outcome: CsvMergeOutcome {
                name,
                added: report.added,
                deleted: report.deleted,
                merged: report.merged,
                soft_conflicts: report.soft_conflicts.len(),
            },
        });
    }

    let merged_tables = prepared
        .iter()
        .map(|csv| csv.merged.clone())
        .collect::<Vec<_>>();
    let metadata = prepare_project_metadata(root, &merged_tables)
        .map_err(|error| CsvSyncError::Preflight(format!("{error:#}")))?;
    let floors = DisplayIdFloors {
        tasks: prepared
            .first()
            .map_or(0, |csv| display_floor(&csv.merged, 'T')),
        habits: prepared
            .get(1)
            .map_or(0, |csv| display_floor(&csv.merged, 'H')),
    };

    for csv in &prepared {
        let generation = &csv.generation;
        if direction != Direction::Push && generation.local_text != csv.text {
            write_checked(&generation.local, &csv.text)?;
        }
        if generation.remote_text != csv.text && !push(generation.relative, &csv.text) {
            return Err(CsvSyncError::RemotePublish(generation.relative.to_owned()));
        }
        if direction != Direction::Push && generation.baseline_text != csv.text {
            write_checked(&generation.baseline, &csv.text)?;
        }
    }
    publish_project_metadata(&metadata, direction != Direction::Push, |relative, text| {
        push(relative, text)
    })
    .map_err(|error| match error {
        MetadataPublishError::Local(message) => CsvSyncError::LocalWrite(message),
        MetadataPublishError::Remote(relative) => CsvSyncError::RemotePublish(relative),
    })?;

    Ok(CsvSyncResult {
        outcomes: prepared.into_iter().map(|csv| csv.outcome).collect(),
        floors,
    })
}
