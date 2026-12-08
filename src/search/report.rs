//! The order, count, and truncation of a search's hits.

use serde::Serialize;

use super::matcher::{Hit, Query};

/// How many hits `brain search` prints when `--limit` is not given.
pub const DEFAULT_LIMIT: usize = 50;

/// What `brain search` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The words searched for, joined by single spaces.
    pub query: String,
    /// Every hit found, printed or not.
    pub total: usize,
    /// Whether the limit left hits out.
    pub truncated: bool,
    pub hits: Vec<Hit>,
}

/// Order `hits` by bucket (active before `archive/`), then path, then line
/// (a path-only hit first), and keep the first `limit`.
#[must_use]
pub fn build(query: &Query, mut hits: Vec<Hit>, limit: usize) -> Report {
    hits.sort_by(|left, right| {
        left.bucket
            .cmp(&right.bucket)
            .then_with(|| left.path.cmp(&right.path))
            .then_with(|| left.line.cmp(&right.line))
    });
    let total = hits.len();
    hits.truncate(limit);
    Report {
        query: query.text().to_owned(),
        total,
        truncated: total > limit,
        hits,
    }
}

#[cfg(test)]
mod tests {
    use super::build;
    use crate::search::{Bucket, Hit, Query};

    fn oil_change() -> Query {
        Query::parse(&["oil change".to_owned()]).expect("two words")
    }

    fn hit(bucket: Bucket, path: &str, line: Option<usize>) -> Hit {
        Hit {
            path: path.to_owned(),
            line,
            text: line.map(|_| "Oil change".to_owned()),
            bucket,
        }
    }

    #[test]
    fn hits_order_by_bucket_then_path_then_line_with_archive_last() {
        let report = build(
            &oil_change(),
            vec![
                hit(Bucket::Archive, "archive/a.md", Some(1)),
                hit(Bucket::Areas, "areas/b.md", Some(9)),
                hit(Bucket::Areas, "areas/b.md", Some(2)),
                hit(Bucket::Projects, "projects/z.md", Some(1)),
                hit(Bucket::Areas, "areas/a.md", None),
            ],
            50,
        );
        let order: Vec<(&str, Option<usize>)> = report
            .hits
            .iter()
            .map(|hit| (hit.path.as_str(), hit.line))
            .collect();
        assert_eq!(
            order,
            [
                ("projects/z.md", Some(1)),
                ("areas/a.md", None),
                ("areas/b.md", Some(2)),
                ("areas/b.md", Some(9)),
                ("archive/a.md", Some(1)),
            ]
        );
        assert!(!report.truncated);
    }

    #[test]
    fn the_limit_truncates_and_says_so_but_total_counts_everything() {
        let hits = (1..=3)
            .map(|line| hit(Bucket::Areas, "areas/a.md", Some(line)))
            .collect();
        let report = build(&oil_change(), hits, 2);
        assert_eq!(
            (report.total, report.hits.len(), report.truncated),
            (3, 2, true)
        );
    }

    #[test]
    fn search_report_json_lists_hits_with_path_line_text_and_bucket() {
        let report = build(
            &oil_change(),
            vec![
                Hit {
                    path: "resources/cars/oil-change-intervals/notes.md".to_owned(),
                    line: None,
                    text: None,
                    bucket: Bucket::Resources,
                },
                Hit {
                    path: "areas/home/car-maintenance.md".to_owned(),
                    line: Some(7),
                    text: Some("| 2026-09-14 | Oil change |".to_owned()),
                    bucket: Bucket::Areas,
                },
            ],
            50,
        );
        assert_eq!(
            serde_json::to_string(&report).expect("serialize"),
            concat!(
                r#"{"query":"oil change","total":2,"truncated":false,"hits":["#,
                r#"{"path":"areas/home/car-maintenance.md","line":7,"text":"| 2026-09-14 | Oil change |","bucket":"areas"},"#,
                r#"{"path":"resources/cars/oil-change-intervals/notes.md","line":null,"text":null,"bucket":"resources"}]}"#
            )
        );
    }
}
