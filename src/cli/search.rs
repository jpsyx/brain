//! `brain search`: the CLI surface for finding notes by content and path.

use clap::Args;

#[derive(Args, Debug)]
pub struct NotesSearchArgs {
    /// Words to find. Every word must appear on one line of a note, or all of
    /// them in its path. Omit them at a terminal to be asked.
    pub terms: Vec<String>,

    /// Emit one JSON object instead of grouped, themed rows.
    #[arg(long)]
    pub json: bool,

    /// Print at most this many hits; the total is still reported.
    #[arg(
        long,
        default_value_t = crate::search::DEFAULT_LIMIT,
        value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..)
    )]
    pub limit: usize,

    /// Only search this place; repeat it for several. Default: all of them.
    #[arg(long = "in", value_enum, value_name = "BUCKET")]
    pub buckets: Vec<crate::search::Bucket>,
}
