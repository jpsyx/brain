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
    /// The engine was switched off; the runner was asked to stop, and
    /// `then` starts on the first poll whose status shows no runner.
    Draining { then: SyncMode },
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
    /// Drop the runner's lease, any engine freshness request and the
    /// engine's footer slots.
    StopEngine,
    /// Ask the runner to stop, without waiting for it.
    AskRunnerToStop,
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
/// `runner_alive` is the status's answer while a drain waits: a drain
/// starts its target only once it is false, so the legacy services never
/// run beside the new engine's runner.
#[must_use]
pub(crate) fn plan(
    from: Routing,
    to: SyncMode,
    runner_alive: bool,
    startup: bool,
) -> (Routing, Vec<Change>) {
    match from {
        Routing::Draining { .. } if to == SyncMode::Engine => (
            Routing::Steady(SyncMode::Engine),
            vec![Change::StartEngine { startup }],
        ),
        Routing::Draining { .. } if runner_alive => (Routing::Draining { then: to }, Vec::new()),
        Routing::Steady(now) if now == to => (from, Vec::new()),
        // A drain whose runner is gone starts its target as `Off` would.
        Routing::Draining { .. } | Routing::Steady(SyncMode::Off) => {
            (Routing::Steady(to), start(to, startup))
        }
        Routing::Steady(SyncMode::Legacy) => {
            let mut changes = vec![Change::StopLegacy];
            if to == SyncMode::Engine {
                changes.extend([Change::RouteReceiverToEngine, Change::StartEngine { startup }]);
            } else {
                changes.push(Change::ReleaseReceiverWait);
            }
            (Routing::Steady(to), changes)
        }
        Routing::Steady(SyncMode::Engine) => {
            let changes = vec![Change::StopEngine, Change::AskRunnerToStop];
            if to == SyncMode::Legacy {
                (Routing::Draining { then: SyncMode::Legacy }, changes)
            } else {
                (Routing::Steady(SyncMode::Off), changes)
            }
        }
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

    #[test]
    fn plan_engine_to_off_stops_the_engine_and_asks_the_runner_to_stop() {
        assert_eq!(
            plan(Routing::Steady(SyncMode::Engine), SyncMode::Off, true, false),
            (
                Routing::Steady(SyncMode::Off),
                vec![Change::StopEngine, Change::AskRunnerToStop]
            )
        );
    }

    #[test]
    fn plan_engine_to_legacy_drains_first() {
        for runner_alive in [true, false] {
            assert_eq!(
                plan(Routing::Steady(SyncMode::Engine), SyncMode::Legacy, runner_alive, false),
                (
                    Routing::Draining { then: SyncMode::Legacy },
                    vec![Change::StopEngine, Change::AskRunnerToStop]
                )
            );
        }
    }

    #[test]
    fn plan_a_drain_waits_while_the_runner_lives_then_starts_its_target() {
        let draining = Routing::Draining { then: SyncMode::Legacy };
        assert_eq!(plan(draining, SyncMode::Legacy, true, false), (draining, Vec::new()));
        assert_eq!(
            plan(draining, SyncMode::Legacy, false, false),
            (
                Routing::Steady(SyncMode::Legacy),
                vec![Change::StartLegacy { startup: false }]
            )
        );
    }

    #[test]
    fn plan_a_new_target_replaces_the_drain_target() {
        let draining = Routing::Draining { then: SyncMode::Legacy };
        assert_eq!(
            plan(draining, SyncMode::Off, true, false),
            (Routing::Draining { then: SyncMode::Off }, Vec::new())
        );
        assert_eq!(
            plan(Routing::Draining { then: SyncMode::Off }, SyncMode::Off, false, false),
            (Routing::Steady(SyncMode::Off), Vec::new())
        );
    }

    #[test]
    fn plan_the_engine_cancels_a_drain() {
        for runner_alive in [true, false] {
            assert_eq!(
                plan(Routing::Draining { then: SyncMode::Legacy }, SyncMode::Engine, runner_alive, false),
                (
                    Routing::Steady(SyncMode::Engine),
                    vec![Change::StartEngine { startup: false }]
                )
            );
        }
    }
}
