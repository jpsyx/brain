//! The places `brain search` covers.

use serde::Serialize;

/// One place a search covers. Declaration order is the result order: the
/// active places first, `archive/` last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Bucket {
    Projects,
    Areas,
    Resources,
    Capture,
    Scratch,
    Archive,
}

impl Bucket {
    /// Every place, in result order.
    pub const ALL: [Self; 6] = [
        Self::Projects,
        Self::Areas,
        Self::Resources,
        Self::Capture,
        Self::Scratch,
        Self::Archive,
    ];

    /// The name `--in` takes and the JSON `bucket` field carries.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Projects => "projects",
            Self::Areas => "areas",
            Self::Resources => "resources",
            Self::Capture => "capture",
            Self::Scratch => "scratch",
            Self::Archive => "archive",
        }
    }

    /// Where the place lives under the workspace root: a directory, or for
    /// `Scratch` the single file `scratch.md`.
    #[must_use]
    pub const fn relative_path(self) -> &'static str {
        match self {
            Self::Scratch => "scratch.md",
            other => other.label(),
        }
    }

    /// The places a search covers: every one when none was named, else the
    /// named ones in result order without repeats.
    #[must_use]
    pub fn selected(requested: &[Self]) -> Vec<Self> {
        if requested.is_empty() {
            return Self::ALL.to_vec();
        }
        let mut places = requested.to_vec();
        places.sort_unstable();
        places.dedup();
        places
    }
}

#[cfg(test)]
mod tests {
    use super::Bucket;

    #[test]
    fn result_order_puts_archive_last() {
        let mut buckets = [
            Bucket::Archive,
            Bucket::Scratch,
            Bucket::Projects,
            Bucket::Capture,
            Bucket::Resources,
            Bucket::Areas,
        ];
        buckets.sort_unstable();
        assert_eq!(buckets, Bucket::ALL);
        assert_eq!(Bucket::ALL[5], Bucket::Archive);
    }

    #[test]
    fn labels_are_the_names_in_json_and_on_the_command_line() {
        for bucket in Bucket::ALL {
            assert_eq!(
                serde_json::to_value(bucket).expect("serialize"),
                serde_json::Value::from(bucket.label())
            );
            assert_eq!(
                <Bucket as clap::ValueEnum>::from_str(bucket.label(), false),
                Ok(bucket)
            );
        }
        assert_eq!(Bucket::Scratch.relative_path(), "scratch.md");
        assert_eq!(Bucket::Areas.relative_path(), "areas");
    }

    #[test]
    fn selected_defaults_to_every_place_and_orders_named_ones() {
        assert_eq!(Bucket::selected(&[]), Bucket::ALL);
        assert_eq!(
            Bucket::selected(&[Bucket::Archive, Bucket::Areas, Bucket::Archive]),
            [Bucket::Areas, Bucket::Archive]
        );
    }
}
