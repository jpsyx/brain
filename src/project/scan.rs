//! Every project record at once, for listings and counts.
//!
//! Records are read the way the lookup rebuild reads them
//! (`reindex::projects`): a record missing a field still lists, with that
//! field empty and a missing `due` reading `none`, because a hand-written
//! `.METADATA.json` is still a project. A file that cannot be read or is not JSON is reported
//! back instead of failing the scan.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

/// One project as a listing shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectRecord {
    /// The folder name, `<namespace>__<outcome>`.
    pub slug: String,
    pub title: String,
    pub status: String,
    pub priority: String,
    /// `YYYY-MM-DD`, or `none`.
    pub due: String,
    /// Whether it lives under `archive/projects/`.
    pub archived: bool,
}

/// What one scan found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectScan {
    /// Active projects first, then archived ones, each group by slug.
    pub records: Vec<ProjectRecord>,
    /// Root-relative paths of `.METADATA.json` files that cannot be read or are not JSON.
    pub unreadable: Vec<String>,
}

/// "Open" is any status other than `done`; the tally is per stored status.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct StatusCounts {
    pub open: usize,
    pub by_status: BTreeMap<String, usize>,
}

impl StatusCounts {
    #[must_use]
    pub fn of(records: &[ProjectRecord]) -> Self {
        let mut counts = Self::default();
        for record in records {
            if record.status != "done" {
                counts.open += 1;
            }
            *counts.by_status.entry(record.status.clone()).or_insert(0) += 1;
        }
        counts
    }
}

/// One record from its folder name and metadata text; `None` when the text
/// is not JSON.
#[must_use]
pub fn record_from_json(slug: &str, json: &str, archived: bool) -> Option<ProjectRecord> {
    let metadata = crate::reindex::projects::parse_project_meta(json)?;
    let due = metadata.due.trim();
    Some(ProjectRecord {
        slug: slug.to_owned(),
        title: metadata.title.trim().to_owned(),
        status: metadata.status.trim().to_owned(),
        priority: metadata.priority.trim().to_owned(),
        due: if due.is_empty() {
            super::model::NO_DUE.to_owned()
        } else {
            due.to_owned()
        },
        archived,
    })
}

/// Every project under `projects/`, plus `archive/projects/` when
/// `include_archived` is set. Dotted names and folders without a
/// `.METADATA.json` are not projects and are skipped.
pub fn scan(root: &Path, include_archived: bool) -> Result<ProjectScan> {
    let mut found = ProjectScan::default();
    let places: &[(&str, bool)] = if include_archived {
        &[("projects", false), ("archive/projects", true)]
    } else {
        &[("projects", false)]
    };
    for &(relative, archived) in places {
        let directory = root.join(relative);
        if !directory.is_dir() {
            continue;
        }
        let entries = std::fs::read_dir(&directory)
            .with_context(|| format!("read {}", directory.display()))?;
        for entry in entries {
            let entry = entry.with_context(|| format!("read {}", directory.display()))?;
            let Some(slug) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if slug.starts_with('.') || !entry.path().is_dir() {
                continue;
            }
            let text = match std::fs::read_to_string(super::model::metadata_path(&entry.path())) {
                Ok(text) => Some(text),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => None,
            };
            if let Some(record) = text.and_then(|text| record_from_json(&slug, &text, archived)) {
                found.records.push(record);
                continue;
            }
            found
                .unreadable
                .push(format!("{relative}/{slug}/.METADATA.json"));
        }
    }
    found.records.sort_by(|left, right| {
        left.archived
            .cmp(&right.archived)
            .then_with(|| left.slug.cmp(&right.slug))
    });
    found.unreadable.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ProjectRecord, ProjectScan, StatusCounts, record_from_json, scan};

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, body).expect("file");
    }

    fn record(slug: &str, status: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: format!("Title of {slug}"),
            status: status.to_owned(),
            priority: "p2".to_owned(),
            due: "none".to_owned(),
            archived: false,
        }
    }

    #[test]
    fn a_record_keeps_its_fields_and_a_missing_due_reads_none() {
        let found = record_from_json(
            "home__launch-newsletter",
            r#"{"name":"home__launch-newsletter","title":" Launch the newsletter ","status":"in-progress","priority":"p1","tasks":[]}"#,
            false,
        )
        .expect("valid JSON");
        assert_eq!(
            found,
            ProjectRecord {
                slug: "home__launch-newsletter".to_owned(),
                title: "Launch the newsletter".to_owned(),
                status: "in-progress".to_owned(),
                priority: "p1".to_owned(),
                due: "none".to_owned(),
                archived: false,
            }
        );
    }

    #[test]
    fn text_that_is_not_json_is_no_record() {
        assert_eq!(record_from_json("home__broken", "{", false), None);
    }

    #[test]
    fn open_is_every_status_but_done_and_the_tally_is_per_status() {
        let counts = StatusCounts::of(&[
            record("home__a", "in-progress"),
            record("home__b", "done"),
            record("home__c", "in-progress"),
        ]);
        assert_eq!(counts.open, 2);
        assert_eq!(
            counts.by_status.into_iter().collect::<Vec<_>>(),
            vec![("done".to_owned(), 1), ("in-progress".to_owned(), 2)]
        );
    }

    #[test]
    fn a_scan_lists_active_projects_by_slug_and_archived_ones_only_when_asked() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let metadata = |title: &str, status: &str| {
            format!(r#"{{"title":"{title}","status":"{status}","priority":"p2","due":"none"}}"#)
        };
        write(
            root,
            "projects/home__paint-the-shed/.METADATA.json",
            &metadata("Paint the shed", "done"),
        );
        write(
            root,
            "projects/home__fix-the-gate/.METADATA.json",
            &metadata("Fix the garden gate", "not-started"),
        );
        write(
            root,
            "archive/projects/home__old-blog/.METADATA.json",
            &metadata("Retire the old blog", "done"),
        );
        write(root, "projects/home__broken/.METADATA.json", "{");
        write(
            root,
            "projects/.drafts/.METADATA.json",
            &metadata("Hidden draft", "done"),
        );
        write(
            root,
            "projects/home__no-record/README.md",
            "# Not a project yet\n",
        );
        write(
            root,
            "projects/projects-lookup.csv",
            "name,namespace,title,status,priority,due,directory\n",
        );
        let slugs = |found: &ProjectScan| {
            found
                .records
                .iter()
                .map(|record| record.slug.clone())
                .collect::<Vec<_>>()
        };

        let active = scan(root, false).expect("scan");
        assert_eq!(
            slugs(&active),
            ["home__fix-the-gate", "home__paint-the-shed"]
        );
        assert_eq!(active.unreadable, ["projects/home__broken/.METADATA.json"]);

        let all = scan(root, true).expect("scan with the archive");
        assert_eq!(
            slugs(&all),
            [
                "home__fix-the-gate",
                "home__paint-the-shed",
                "home__old-blog"
            ]
        );
        assert!(all.records[2].archived);
    }

    #[test]
    fn a_record_that_cannot_be_read_is_reported_not_skipped() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let path = root.join("projects/home__binary/.METADATA.json");
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directory");
        std::fs::write(path, [0xff, 0xfe, 0xfd]).expect("file");

        let found = scan(root, false).expect("scan");
        assert_eq!(found.records, Vec::new());
        assert_eq!(found.unreadable, ["projects/home__binary/.METADATA.json"]);
    }

    #[test]
    fn a_workspace_without_projects_scans_empty() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert_eq!(
            scan(temp.path(), true).expect("scan"),
            ProjectScan::default()
        );
    }
}
