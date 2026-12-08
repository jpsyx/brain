//! The pure half of `brain search`: what a query is, which lines and paths
//! it matches, and the hits one file yields.

use serde::Serialize;

use super::bucket::Bucket;

/// The longest excerpt a hit carries; a longer line is cut and ends in `...`.
pub const MAX_TEXT_CHARS: usize = 200;

/// The words searched for. Every word must appear, case-insensitively, on one
/// line, or all of them in a file's workspace-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    text: String,
    terms: Vec<String>,
}

impl Query {
    /// Split every argument on whitespace; `None` when no word is left.
    #[must_use]
    pub fn parse(raw: &[String]) -> Option<Self> {
        let words: Vec<&str> = raw
            .iter()
            .flat_map(|part| part.split_whitespace())
            .collect();
        if words.is_empty() {
            return None;
        }
        let text = words.join(" ");
        let terms = words.into_iter().map(str::to_lowercase).collect();
        Some(Self { text, terms })
    }

    /// The words as typed, joined by single spaces.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether every word appears in `haystack`, ignoring case.
    #[must_use]
    pub fn matches(&self, haystack: &str) -> bool {
        let haystack = haystack.to_lowercase();
        self.terms
            .iter()
            .all(|term| haystack.contains(term.as_str()))
    }
}

/// One search result. `line` and `text` are `None` for a path-only match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Hit {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    /// 1-based.
    pub line: Option<usize>,
    pub text: Option<String>,
    pub bucket: Bucket,
}

/// Every matching line of one file, or one path-only hit when no line
/// matches but the path does.
#[must_use]
pub fn file_hits(query: &Query, bucket: Bucket, path: &str, contents: &str) -> Vec<Hit> {
    let mut hits: Vec<Hit> = contents
        .lines()
        .enumerate()
        .filter(|(_, line)| query.matches(line))
        .map(|(index, line)| Hit {
            path: path.to_owned(),
            line: Some(index + 1),
            text: Some(excerpt(line)),
            bucket,
        })
        .collect();
    if hits.is_empty() && query.matches(path) {
        hits.push(Hit {
            path: path.to_owned(),
            line: None,
            text: None,
            bucket,
        });
    }
    hits
}

/// A line trimmed, and cut to `MAX_TEXT_CHARS` characters with `...` when
/// longer.
#[must_use]
pub fn excerpt(line: &str) -> String {
    let line = line.trim();
    if line.chars().count() <= MAX_TEXT_CHARS {
        return line.to_owned();
    }
    let cut: String = line.chars().take(MAX_TEXT_CHARS).collect();
    format!("{cut}...")
}

#[cfg(test)]
mod tests {
    use super::{Hit, MAX_TEXT_CHARS, Query, excerpt, file_hits};
    use crate::search::Bucket;

    fn query(raw: &[&str]) -> Query {
        let raw: Vec<String> = raw.iter().map(|word| (*word).to_owned()).collect();
        Query::parse(&raw).expect("at least one word")
    }

    #[test]
    fn every_word_must_be_on_one_line_in_any_case() {
        let oil_change = query(&["oil", "change"]);
        assert!(oil_change.matches("| 2026-09-14 | Oil change | 80 |"));
        assert!(oil_change.matches("CHANGE the OIL"));
        assert!(!oil_change.matches("Oil filter"));
    }

    #[test]
    fn arguments_split_into_words_and_blank_input_is_no_query() {
        assert_eq!(
            query(&["  oil change ", "intervals"]).text(),
            "oil change intervals"
        );
        assert_eq!(Query::parse(&[]), None);
        assert_eq!(Query::parse(&["   ".to_owned()]), None);
    }

    #[test]
    fn a_file_yields_its_matching_lines_numbered_from_one() {
        let hits = file_hits(
            &query(&["oil", "change"]),
            Bucket::Areas,
            "areas/home/car-maintenance.md",
            "# Car maintenance\n\n  | 2026-09-14 | Oil change | 80 |  \nOil only\n",
        );
        assert_eq!(
            hits,
            [Hit {
                path: "areas/home/car-maintenance.md".to_owned(),
                line: Some(3),
                text: Some("| 2026-09-14 | Oil change | 80 |".to_owned()),
                bucket: Bucket::Areas,
            }]
        );
    }

    #[test]
    fn a_path_match_is_reported_only_when_no_line_matches() {
        let oil_change = query(&["oil", "change"]);
        let path = "resources/cars/oil-change-intervals/notes.md";
        assert_eq!(
            file_hits(&oil_change, Bucket::Resources, path, "Every 10,000 km.\n"),
            [Hit {
                path: path.to_owned(),
                line: None,
                text: None,
                bucket: Bucket::Resources,
            }]
        );
        let both = file_hits(
            &oil_change,
            Bucket::Resources,
            path,
            "Oil change every year\n",
        );
        assert_eq!(both.len(), 1);
        assert_eq!(both[0].line, Some(1));
    }

    #[test]
    fn a_long_line_is_cut_to_the_excerpt_limit() {
        let long = "oil change ".repeat(40);
        let cut = excerpt(&long);
        assert!(cut.ends_with("..."), "{cut}");
        assert_eq!(cut.chars().count(), MAX_TEXT_CHARS + 3);
        assert_eq!(excerpt("  short line  "), "short line");
    }
}
