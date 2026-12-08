use super::{
    LEGACY_PROTOCOL_FENCE_TIMEOUT, STARTUP_TIMEOUT, retry_after_starter_wait,
    retry_winner_election,
};
use std::time::{Duration, Instant};

#[test]
fn startup_timeout_accommodates_loaded_hosts() {
    assert!(
        STARTUP_TIMEOUT >= Duration::from_secs(10),
        "STARTUP_TIMEOUT={STARTUP_TIMEOUT:?} is too tight for loaded hosts"
    );
    assert!(
        LEGACY_PROTOCOL_FENCE_TIMEOUT < STARTUP_TIMEOUT
            && LEGACY_PROTOCOL_FENCE_TIMEOUT <= Duration::from_secs(3),
        "legacy protocol fence ({LEGACY_PROTOCOL_FENCE_TIMEOUT:?}) must stay fast and shorter than STARTUP_TIMEOUT ({STARTUP_TIMEOUT:?})"
    );
}

#[test]
fn owner_cleanup_while_waiting_returns_the_loser_to_election() {
    let now = Instant::now();
    assert!(retry_winner_election(
        false,
        now,
        now + Duration::from_secs(1)
    ));
}

#[test]
fn starter_failure_before_publication_returns_the_owner_to_election() {
    let now = Instant::now();
    assert!(retry_after_starter_wait(
        true,
        now,
        now + Duration::from_secs(1)
    ));
}
