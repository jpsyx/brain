//! Which engine the TUI routes sync to, and what changing it takes (M7.6
//! B2, spec 3.1 and 3.2). Pure: `follow.rs` applies the changes, and the
//! runtime applies the legacy requests.

use crate::sync::config::SyncConfig;
use crate::sync::v2::{Protocol, engine_active};

/// The engine a workspace's `sync` block asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncMode {
    /// Not configured or switched off: nothing syncs.
    Off,
    /// Configured on protocol 1: the legacy watcher, puller and pulls.
    Legacy,
    /// Switched on, configured, protocol 2: the runner.
    Engine,
}

impl SyncMode {
    #[must_use]
    pub(crate) fn of(config: &SyncConfig) -> Self {
        if engine_active(config) {
            Self::Engine
        } else if config.is_configured() && Protocol::of(config) == Protocol::Legacy {
            Self::Legacy
        } else {
            Self::Off
        }
    }
}

/// Where the TUI routes sync now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Routing {
    Steady(SyncMode),
}

/// One step of a change of routing, in the order `plan` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Route to the engine, hold the runner open, ask for one check; at
    /// startup also defer the daily-triage nudge on the engine.
    StartEngine { startup: bool },
    /// Ask the runtime for the legacy services; at startup also defer the
    /// nudge on the sync journal.
    StartLegacy { startup: bool },
    /// Ask the runtime to drop the legacy watcher and puller.
    StopLegacy,
    /// Drop an armed legacy receiver gate: the claimed job's next freshness
    /// tick asks the engine for a check instead, with no error flash.
    RouteReceiverToEngine,
    /// Drop the legacy receiver gate and any engine freshness request: the
    /// waiting job starts on local state at its next tick.
    ReleaseReceiverWait,
}

/// What the app asks the runtime to do with the legacy services, which the
/// runtime owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LegacyRequest {
    Start,
    Stop,
}

/// The routing after a move from `from` to `to`, and the changes it takes.
/// `runner_alive` is the status's answer while a drain waits (M7.6 Task 8).
#[must_use]
pub(crate) fn plan(
    from: Routing,
    to: SyncMode,
    _runner_alive: bool,
    startup: bool,
) -> (Routing, Vec<Change>) {
    match from {
        Routing::Steady(now) if now == to => (from, Vec::new()),
        Routing::Steady(SyncMode::Off) => (Routing::Steady(to), start(to, startup)),
        Routing::Steady(SyncMode::Legacy) => {
            let mut changes = vec![Change::StopLegacy];
            if to == SyncMode::Engine {
                changes.extend([Change::RouteReceiverToEngine, Change::StartEngine { startup }]);
            } else {
                changes.push(Change::ReleaseReceiverWait);
            }
            (Routing::Steady(to), changes)
        }
        // Leaving Engine (M7.6 Task 8): until then the routing stays.
        Routing::Steady(_) => (from, Vec::new()),
    }
}

fn start(mode: SyncMode, startup: bool) -> Vec<Change> {
    match mode {
        SyncMode::Off => Vec::new(),
        SyncMode::Legacy => vec![Change::StartLegacy { startup }],
        SyncMode::Engine => vec![Change::StartEngine { startup }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(enabled: bool, protocol: Option<u32>, bucket: &str) -> SyncConfig {
        SyncConfig {
            enabled,
            b2_bucket: bucket.to_owned(),
            protocol,
            ..SyncConfig::default()
        }
    }

    #[test]
    fn the_mode_comes_from_the_sync_block() {
        assert_eq!(SyncMode::of(&block(true, Some(2), "fixture")), SyncMode::Engine);
        assert_eq!(SyncMode::of(&block(true, Some(1), "fixture")), SyncMode::Legacy);
        assert_eq!(SyncMode::of(&block(true, None, "fixture")), SyncMode::Legacy);
        assert_eq!(
            SyncMode::of(&block(false, Some(2), "fixture")),
            SyncMode::Off,
            "a switched-off protocol 2 block binds nothing"
        );
        assert_eq!(SyncMode::of(&block(true, Some(2), " ")), SyncMode::Off, "no bucket");
        assert_eq!(SyncMode::of(&SyncConfig::default()), SyncMode::Off);
    }

    #[test]
    fn plan_off_starts_the_mode_it_is_given() {
        for startup in [true, false] {
            assert_eq!(
                plan(Routing::Steady(SyncMode::Off), SyncMode::Engine, false, startup),
                (Routing::Steady(SyncMode::Engine), vec![Change::StartEngine { startup }])
            );
            assert_eq!(
                plan(Routing::Steady(SyncMode::Off), SyncMode::Legacy, false, startup),
                (Routing::Steady(SyncMode::Legacy), vec![Change::StartLegacy { startup }])
            );
        }
    }

    #[test]
    fn plan_the_same_mode_changes_nothing() {
        for mode in [SyncMode::Off, SyncMode::Legacy, SyncMode::Engine] {
            assert_eq!(
                plan(Routing::Steady(mode), mode, false, false),
                (Routing::Steady(mode), Vec::new())
            );
        }
    }

    #[test]
    fn plan_legacy_to_off_stops_legacy_and_releases_the_receiver() {
        assert_eq!(
            plan(Routing::Steady(SyncMode::Legacy), SyncMode::Off, false, false),
            (
                Routing::Steady(SyncMode::Off),
                vec![Change::StopLegacy, Change::ReleaseReceiverWait]
            )
        );
    }

    #[test]
    fn plan_legacy_to_engine_hands_the_receiver_to_the_engine() {
        assert_eq!(
            plan(Routing::Steady(SyncMode::Legacy), SyncMode::Engine, false, false),
            (
                Routing::Steady(SyncMode::Engine),
                vec![
                    Change::StopLegacy,
                    Change::RouteReceiverToEngine,
                    Change::StartEngine { startup: false }
                ]
            )
        );
    }
}
