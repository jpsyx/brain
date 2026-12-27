//! Short transactions on the ownership record. No probe or wait runs in here.

mod claims;
mod launches;
mod read;
mod tuis;

pub use claims::{ClaimOutcome, Expected};
pub use read::Contents;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}
