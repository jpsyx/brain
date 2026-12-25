//! The `test-leases` build: receiver recovery waits cut to seconds for the
//! live acceptance matrices (docs/testing.md, "The test-lease build").
//!
//! The choice is made at compile time. A shipped Brain holds neither the short
//! waits nor any way to ask for them.

const ENABLED: bool = cfg!(feature = "test-leases");
/// `tests/fixtures/m1/lease_build.py` looks for these bytes in a binary.
const MARKER: &str = "brain-build: test-leases";

/// `shipped`, or `test` in a test-lease build.
#[must_use]
pub const fn lease_ms(shipped: u64, test: u64) -> u64 {
    if ENABLED { test } else { shipped }
}

/// Records in the log that this process runs with shortened waits.
pub fn log_build() {
    if ENABLED {
        crate::logging::log(MARKER);
    }
}
