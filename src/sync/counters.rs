//! Out-of-band max-merge for the monotonic id counters
//! (`tasks/.tasks_next_id`, `tasks/.habits_next_id`).
//!
//! These hold the next integer id to hand out for a new task / habit. Line-based
//! bisync would resolve a two-machine divergence by *newer mtime*, which is
//! wrong for a counter: if the machine with the **lower** value wrote more
//! recently, its value would win and it would then re-hand-out ids the other
//! machine already assigned, colliding in the id-keyed CSV merge. So the
//! counters are excluded from bisync (see [`crate::sync::args`]) and reconciled
//! here by taking the highest counter, then flooring it beyond every display
//! ID emitted by semantic CSV reconciliation.
//!
//! This remains stateless (no 3-way counter baseline):
//! `max(local, remote, emitted_max + 1)` is convergent, idempotent, and
//! monotonic, so it never regresses a counter or reissues a reconciled ID.

use std::path::{Path, PathBuf};

use crate::sync::args::Direction;
use crate::sync::run::run_rclone_capture;

/// The two id-counter files reconciled out-of-band, as repo-relative paths.
pub const COUNTERS: [&str; 2] = ["tasks/.tasks_next_id", "tasks/.habits_next_id"];

/// Parse a counter file's contents to an integer (`None` if empty/garbage).
#[must_use]
pub fn parse_counter(text: &str) -> Option<u32> {
    text.trim().parse::<u32>().ok()
}

/// The reconciled counter: the highest of whichever sides are present. `None`
/// only when neither side has a usable value (leave the file absent, so id
/// allocation falls back to `max_existing_id + 1`).
#[must_use]
pub fn merge_counter(local: Option<u32>, remote: Option<u32>) -> Option<u32> {
    match (local, remote) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// Reconcile local and remote counter values with a required next-ID floor.
#[must_use]
pub(crate) fn reconcile_counter_value(
    local: Option<u32>,
    remote: Option<u32>,
    floor: u32,
) -> Option<u32> {
    merge_counter(merge_counter(local, remote), (floor > 0).then_some(floor))
}

/// Next counter value required by display IDs already emitted in either CSV.
#[must_use]
pub fn counter_floor_from_csvs(local: &str, remote: &str, prefix: char) -> Option<u32> {
    [local, remote]
        .into_iter()
        .filter_map(|text| {
            crate::sync::csv_merge::parse(text, crate::sync::csv_merge::SchemaStatus::Legacy).ok()
        })
        .flat_map(|table| {
            let display_index = table.header.iter().position(|column| column == "task_id");
            table
                .rows
                .into_values()
                .filter_map(move |row| display_index.and_then(|index| row.get(index).cloned()))
        })
        .filter_map(|display| {
            display
                .trim()
                .strip_prefix(prefix)
                .and_then(|number| number.parse::<u32>().ok())
        })
        .max()
        .and_then(|maximum| maximum.checked_add(1))
}

/// The machine-local path for a counter, given the brain root and repo-relative
/// name.
#[must_use]
pub fn counter_path(root: &Path, rel: &str) -> PathBuf {
    root.join(rel)
}

/// Reconcile ONE counter via max-merge. `fetch`/`push` are injected so the real
/// path uses rclone `copyto` and tests use local values. Returns the reconciled
/// value (if any).
pub fn sync_one_counter(
    local: &Path,
    fetch: impl Fn() -> Option<String>,
    push: impl Fn(&str) -> bool,
) -> Option<u32> {
    sync_one_counter_with_mode(local, fetch, push, true, 0)
}

/// Reconcile one counter while enforcing the next-ID floor required by the
/// collision-reconciled CSV output.
pub fn sync_one_counter_at_least(
    local: &Path,
    fetch: impl Fn() -> Option<String>,
    push: impl Fn(&str) -> bool,
    floor: u32,
) -> Option<u32> {
    sync_one_counter_with_mode(local, fetch, push, true, floor)
}

#[cfg(test)]
fn sync_one_counter_push_only(
    local: &Path,
    fetch: impl Fn() -> Option<String>,
    push: impl Fn(&str) -> bool,
) -> Option<u32> {
    sync_one_counter_with_mode(local, fetch, push, false, 0)
}

fn sync_one_counter_with_mode(
    local: &Path,
    mut fetch: impl FnMut() -> Option<String>,
    mut push: impl FnMut(&str) -> bool,
    download_remote: bool,
    floor: u32,
) -> Option<u32> {
    let ours = match std::fs::read_to_string(local) {
        Ok(text) => {
            let value = parse_counter(&text);
            if value.is_none() && !text.trim().is_empty() {
                crate::logging::log(format!(
                    "sync counters: {} does not hold a counter value; treating it as absent",
                    local.display()
                ));
            }
            value
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            crate::logging::log(format!(
                "sync counters: reading {} failed: {error}; treating it as absent",
                local.display()
            ));
            None
        }
    };
    let theirs = fetch().and_then(|t| {
        let value = parse_counter(&t);
        if value.is_none() && !t.trim().is_empty() {
            crate::logging::log(format!(
                "sync counters: the remote {} does not hold a counter value; treating it as absent",
                local.display()
            ));
        }
        value
    });
    let merged = reconcile_counter_value(ours, theirs, floor);
    let local_value = if download_remote {
        merged
    } else {
        reconcile_counter_value(ours, None, floor)
    };
    if let Some(value) = local_value {
        // Only write when the merged value differs from what each side already
        // holds, so an unchanged counter doesn't churn the file or the remote.
        let text = format!("{value}\n");
        if ours != Some(value) {
            let written = local.parent().map_or_else(
                || std::fs::write(local, &text),
                |dir| std::fs::create_dir_all(dir).and_then(|()| std::fs::write(local, &text)),
            );
            if let Err(error) = written {
                crate::logging::log(format!(
                    "sync counters: writing the reconciled counter {} failed: {error}",
                    local.display()
                ));
            }
        }
    }
    if let Some(value) = merged {
        let text = format!("{value}\n");
        if theirs != Some(value) && !push(&text) {
            crate::logging::log(format!(
                "sync counters: publishing the reconciled counter {} failed",
                local.display()
            ));
        }
    }
    merged
}

/// Max-merge both id counters against the remote and floor each one beyond the
/// reconciled local and remote CSV display IDs.
///
/// Transport uses rclone `copyto` through a temp file. Best-effort: a
/// per-counter failure yields `None` rather than aborting the caller's sync.
#[must_use]
pub(crate) fn sync_counters_with_transport(
    root: &Path,
    direction: Direction,
    floors: crate::sync::csv_sync::DisplayIdFloors,
    mut fetch: impl FnMut(&str) -> Option<String>,
    mut push: impl FnMut(&str, &str) -> bool,
) -> Vec<(String, Option<u32>)> {
    let mut out = Vec::with_capacity(COUNTERS.len());
    for rel in COUNTERS {
        let local = counter_path(root, rel);
        let floor = floors.for_counter(rel);
        let value = sync_one_counter_with_mode(
            &local,
            || fetch(rel),
            |text| push(rel, text),
            direction != Direction::Push,
            floor,
        );
        out.push((rel.to_owned(), value));
    }
    out
}

/// Reconcile counter files using display floors produced by the exact CSV
/// tables published in the same sync operation.
#[must_use]
pub(crate) fn sync_counters(
    verified: crate::sync::identity::VerifiedRemote<'_>,
    root: &Path,
    direction: Direction,
    floors: crate::sync::csv_sync::DisplayIdFloors,
) -> Vec<(String, Option<u32>)> {
    let remote = verified.remote();
    let fetch = |relative: &str| {
        let tag = relative.replace('/', "_");
        let tmp =
            std::env::temp_dir().join(format!("brain-counter-fetch-{}-{tag}", std::process::id()));
        let args = [
            "copyto".to_owned(),
            crate::sync::csv_sync::remote_csv_arg(&remote.arg, relative),
            tmp.to_string_lossy().into_owned(),
        ];
        let (ok, output) = run_rclone_capture(&remote.env, &args);
        let text = if ok {
            match std::fs::read_to_string(&tmp) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => {
                    crate::logging::log(format!(
                        "sync counters: reading the fetched {relative} failed: {error}"
                    ));
                    None
                }
            }
        } else {
            crate::logging::log(format!(
                "sync counters: fetching the remote {relative} failed; rclone tail: {}",
                output.lines().next_back().unwrap_or_default()
            ));
            None
        };
        let _ = std::fs::remove_file(&tmp);
        text
    };
    let push = |relative: &str, text: &str| {
        let tag = relative.replace('/', "_");
        let tmp =
            std::env::temp_dir().join(format!("brain-counter-push-{}-{tag}", std::process::id()));
        if let Err(error) = std::fs::write(&tmp, text) {
            crate::logging::log(format!(
                "sync counters: staging {relative} for upload failed: {error}"
            ));
            return false;
        }
        let args = [
            "copyto".to_owned(),
            tmp.to_string_lossy().into_owned(),
            crate::sync::csv_sync::remote_csv_arg(&remote.arg, relative),
        ];
        let (ok, output) = run_rclone_capture(&remote.env, &args);
        if !ok {
            crate::logging::log(format!(
                "sync counters: uploading {relative} failed; rclone tail: {}",
                output.lines().next_back().unwrap_or_default()
            ));
        }
        let _ = std::fs::remove_file(&tmp);
        ok
    };
    sync_counters_with_transport(root, direction, floors, fetch, push)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_takes_the_highest_present_value() {
        assert_eq!(merge_counter(Some(51), Some(31)), Some(51));
        assert_eq!(merge_counter(Some(31), Some(51)), Some(51));
        assert_eq!(merge_counter(Some(7), Some(7)), Some(7));
    }

    #[test]
    fn merge_uses_whichever_side_is_present_when_one_is_missing() {
        assert_eq!(merge_counter(Some(51), None), Some(51));
        assert_eq!(merge_counter(None, Some(31)), Some(31));
        assert_eq!(merge_counter(None, None), None);
    }

    #[test]
    fn parse_ignores_whitespace_and_garbage() {
        assert_eq!(parse_counter("52\n"), Some(52));
        assert_eq!(parse_counter("  7 "), Some(7));
        assert_eq!(parse_counter(""), None);
        assert_eq!(parse_counter("H31"), None);
    }

    #[test]
    fn bridge_value_max_merges_usable_counters_and_display_floor() {
        let cases = [
            (Some(2), Some(7), 5, Some(7)),
            (None, None, 5, Some(5)),
            (Some(9), None, 5, Some(9)),
            (None, None, 0, None),
        ];

        for (local, remote, floor, expected) in cases {
            assert_eq!(reconcile_counter_value(local, remote, floor), expected);
        }
    }

    #[test]
    fn sync_one_counter_writes_the_max_locally_and_pushes_it() {
        use std::cell::RefCell;
        let dir = std::env::temp_dir().join(format!("brain-counter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join(".habits_next_id");
        std::fs::write(&local, "31\n").unwrap();

        // Remote is higher: local must be raised to it and the same value pushed.
        let pushed: RefCell<Option<String>> = RefCell::new(None);
        let merged = sync_one_counter(
            &local,
            || Some("51\n".to_owned()),
            |t| {
                *pushed.borrow_mut() = Some(t.to_owned());
                true
            },
        );
        assert_eq!(merged, Some(51));
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "51\n");
        // The remote already held the max, so there's nothing to push back up
        // (churn avoidance) — only the lagging local side was raised.
        assert_eq!(pushed.borrow().as_deref(), None);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sync_one_counter_pushes_up_when_local_is_higher() {
        use std::cell::RefCell;
        let dir = std::env::temp_dir().join(format!("brain-counter-up-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join(".tasks_next_id");
        std::fs::write(&local, "99\n").unwrap();

        let pushed: RefCell<Option<String>> = RefCell::new(None);
        let merged = sync_one_counter(
            &local,
            || Some("40\n".to_owned()),
            |t| {
                *pushed.borrow_mut() = Some(t.to_owned());
                true
            },
        );
        assert_eq!(merged, Some(99));
        // Local already held the max, so it isn't rewritten needlessly, but the
        // higher value is pushed up to the lagging remote.
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "99\n");
        assert_eq!(pushed.borrow().as_deref(), Some("99\n"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn push_only_counter_does_not_download_a_higher_remote_value() {
        let dir =
            std::env::temp_dir().join(format!("brain-counter-push-only-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let local = dir.join(".tasks_next_id");
        std::fs::write(&local, "40\n").unwrap();

        let merged = sync_one_counter_push_only(&local, || Some("99\n".to_owned()), |_| true);

        assert_eq!(merged, Some(99));
        assert_eq!(std::fs::read_to_string(&local).unwrap(), "40\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn emitted_display_ids_advance_counter_past_the_merged_maximum() {
        use std::cell::RefCell;

        let directory = tempfile::tempdir().unwrap();
        let local = directory.path().join(".tasks_next_id");
        std::fs::write(&local, "11\n").unwrap();
        let pushed = RefCell::new(Vec::new());

        let first = sync_one_counter_at_least(
            &local,
            || Some("12\n".to_owned()),
            |text| {
                pushed.borrow_mut().push(text.to_owned());
                true
            },
            14,
        );
        let second = sync_one_counter_at_least(
            &local,
            || Some("14\n".to_owned()),
            |text| {
                pushed.borrow_mut().push(text.to_owned());
                true
            },
            14,
        );

        assert_eq!(first, Some(14));
        assert_eq!(second, Some(14));
        assert_eq!(std::fs::read_to_string(local).unwrap(), "14\n");
        assert_eq!(pushed.into_inner(), vec!["14\n"]);
    }

    #[test]
    fn counter_floor_scans_name_aligned_local_and_remote_display_ids() {
        let local = "task_uuid,task_id,status\na,T13,open\nb,T2,open\n";
        let remote = "status,task_id,task_uuid\nopen,T21,c\n";

        assert_eq!(counter_floor_from_csvs(local, remote, 'T'), Some(22));
        assert_eq!(counter_floor_from_csvs(local, remote, 'H'), None);
    }
}
