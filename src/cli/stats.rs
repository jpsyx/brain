//! `brain stats`: the CLI surface for the workspace snapshot.

use clap::Args;

#[derive(Args, Debug)]
pub struct StatsArgs {
    /// Emit one JSON object instead of a themed summary.
    #[arg(long)]
    pub json: bool,
}
