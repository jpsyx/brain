//! `brain project list`: which projects to show and how to count them.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::scan::{ProjectRecord, StatusCounts};

/// What `brain project list` prints. The counts describe exactly `projects`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectList {
    pub total: usize,
    /// Listed projects whose status is not `done`.
    pub open: usize,
    pub by_status: BTreeMap<String, usize>,
    pub projects: Vec<ProjectRecord>,
}

/// Validate each `--status`, keeping the order given and dropping repeats.
pub fn parse_statuses(raw: &[String]) -> Result<Vec<String>> {
    let mut statuses = Vec::new();
    for value in raw {
        let status = super::model::validate_status(value)?;
        if !statuses.contains(&status) {
            statuses.push(status);
        }
    }
    Ok(statuses)
}

/// Keep the records whose status is one of `statuses` (every record when it
/// is empty) and count what is kept.
#[must_use]
pub fn list(records: Vec<ProjectRecord>, statuses: &[String]) -> ProjectList {
    let projects: Vec<ProjectRecord> = records
        .into_iter()
        .filter(|record| statuses.is_empty() || statuses.contains(&record.status))
        .collect();
    let counts = StatusCounts::of(&projects);
    ProjectList {
        total: projects.len(),
        open: counts.open,
        by_status: counts.by_status,
        projects,
    }
}

#[cfg(test)]
mod tests {
    use super::{list, parse_statuses};
    use crate::project::scan::ProjectRecord;

    fn record(slug: &str, title: &str, status: &str, priority: &str) -> ProjectRecord {
        ProjectRecord {
            slug: slug.to_owned(),
            title: title.to_owned(),
            status: status.to_owned(),
            priority: priority.to_owned(),
            due: "none".to_owned(),
            archived: false,
        }
    }

    fn records() -> Vec<ProjectRecord> {
        vec![
            record(
                "home__fix-the-gate",
                "Fix the garden gate",
                "not-started",
                "p3",
            ),
            record(
                "home__launch-newsletter",
                "Launch the newsletter",
                "in-progress",
                "p1",
            ),
            record("home__paint-the-shed", "Paint the shed", "done", "p2"),
        ]
    }

    #[test]
    fn with_no_status_every_project_lists_and_counts() {
        let listed = list(records(), &[]);
        assert_eq!(
            (listed.total, listed.open, listed.projects.len()),
            (3, 2, 3)
        );
        assert_eq!(listed.by_status.get("done"), Some(&1));
    }

    #[test]
    fn statuses_narrow_the_list_and_the_counts_describe_what_is_listed() {
        let listed = list(records(), &["done".to_owned(), "not-started".to_owned()]);
        assert_eq!(
            listed
                .projects
                .iter()
                .map(|project| project.slug.as_str())
                .collect::<Vec<_>>(),
            ["home__fix-the-gate", "home__paint-the-shed"]
        );
        assert_eq!((listed.total, listed.open), (2, 1));
        assert_eq!(listed.by_status.len(), 2);
    }

    #[test]
    fn project_list_json_has_total_open_by_status_then_projects() {
        let listed = list(
            vec![record(
                "home__fix-the-gate",
                "Fix the garden gate",
                "not-started",
                "p3",
            )],
            &[],
        );
        assert_eq!(
            serde_json::to_string(&listed).expect("serialize"),
            r#"{"total":1,"open":1,"by_status":{"not-started":1},"projects":[{"slug":"home__fix-the-gate","title":"Fix the garden gate","status":"not-started","priority":"p3","due":"none","archived":false}]}"#
        );
    }

    #[test]
    fn statuses_are_validated_and_repeats_dropped() {
        assert_eq!(
            parse_statuses(&["done".to_owned(), " done ".to_owned(), "blocked".to_owned()])
                .expect("valid statuses"),
            ["done", "blocked"]
        );
        let error = parse_statuses(&["paused".to_owned()])
            .expect_err("an unknown status")
            .to_string();
        assert!(
            error.contains("not-started, in-progress, blocked, extracting-ips, done"),
            "{error}"
        );
    }
}
