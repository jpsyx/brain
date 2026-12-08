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

/// The engine a drain waits on to stop syncing the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outgoing {
    /// The new engine's runner: gone once a readable status shows none.
    Engine,
    /// The legacy sync: gone once no live legacy sync is recorded.
    Legacy,
}

impl Outgoing {
    /// What the footer and "Sync brain now" say while it drains.
    #[must_use]
    pub(crate) const fn notice(self) -> &'static str {
        match self {
            Self::Engine => "waiting for the new engine's runner to stop",
            Self::Legacy => "waiting for the legacy sync to finish",
        }
    }
}

/// Where the TUI routes sync now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Routing {
    Steady(SyncMode),
    /// `outgoing` was switched away from and its services stopped; `then`
    /// starts on the first poll that shows it no longer syncs the tree, so
    /// two engines never sync it at once.
    Draining {
        outgoing: Outgoing,
        then: SyncMode,
    },
}

/// One step of a change of routing, in the order `plan` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Route to the engine, hold the runner open, ask for one check; at
    /// startup also defer the daily-triage nudge on the engine. Drops any
    /// legacy receiver gate.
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
/// Leaving an engine stops it and drains: `outgoing_alive` is whether a
/// drain's outgoing engine still syncs the tree, and the target starts only
/// once it is false, so two engines never sync the tree at once.
#[must_use]
pub(crate) fn plan(
    from: Routing,
    to: SyncMode,
    outgoing_alive: bool,
    startup: bool,
) -> (Routing, Vec<Change>) {
    match from {
        Routing::Draining { outgoing, .. } if outgoing_alive => {
            (Routing::Draining { outgoing, then: to }, Vec::new())
        }
        Routing::Steady(now) if now == to => (from, Vec::new()),
        // A drain whose outgoing engine is gone starts its target as `Off`
        // would.
        Routing::Draining { .. } | Routing::Steady(SyncMode::Off) => {
            (Routing::Steady(to), start(to, startup))
        }
        Routing::Steady(SyncMode::Legacy) => (
            Routing::Draining {
                outgoing: Outgoing::Legacy,
                then: to,
            },
            vec![Change::StopLegacy, Change::ReleaseReceiverWait],
        ),
        Routing::Steady(SyncMode::Engine) => (
            Routing::Draining {
                outgoing: Outgoing::Engine,
                then: to,
            },
            vec![Change::StopEngine, Change::AskRunnerToStop],
        ),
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
        assert_eq!(
            SyncMode::of(&block(true, Some(2), "fixture")),
            SyncMode::Engine
        );
        assert_eq!(
            SyncMode::of(&block(true, Some(1), "fixture")),
            SyncMode::Legacy
        );
        assert_eq!(
            SyncMode::of(&block(true, None, "fixture")),
            SyncMode::Legacy
        );
        assert_eq!(
            SyncMode::of(&block(false, Some(2), "fixture")),
            SyncMode::Off,
            "a switched-off protocol 2 block binds nothing"
        );
        assert_eq!(
            SyncMode::of(&block(true, Some(2), " ")),
            SyncMode::Off,
            "no bucket"
        );
        assert_eq!(SyncMode::of(&SyncConfig::default()), SyncMode::Off);
    }

    #[test]
    fn plan_off_starts_the_mode_it_is_given() {
        for startup in [true, false] {
            assert_eq!(
                plan(
                    Routing::Steady(SyncMode::Off),
                    SyncMode::Engine,
                    false,
                    startup
                ),
                (
                    Routing::Steady(SyncMode::Engine),
                    vec![Change::StartEngine { startup }]
                )
            );
            assert_eq!(
                plan(
                    Routing::Steady(SyncMode::Off),
                    SyncMode::Legacy,
                    false,
                    startup
                ),
                (
                    Routing::Steady(SyncMode::Legacy),
                    vec![Change::StartLegacy { startup }]
                )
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
    fn plan_leaving_legacy_stops_it_and_drains() {
        for to in [SyncMode::Off, SyncMode::Engine] {
            assert_eq!(
                plan(Routing::Steady(SyncMode::Legacy), to, false, false),
                (
                    Routing::Draining {
                        outgoing: Outgoing::Legacy,
                        then: to
                    },
                    vec![Change::StopLegacy, Change::ReleaseReceiverWait]
                ),
                "{to:?}"
            );
        }
    }

    #[test]
    fn plan_leaving_the_engine_stops_it_and_asks_the_runner_to_stop() {
        for to in [SyncMode::Off, SyncMode::Legacy] {
            for alive in [true, false] {
                assert_eq!(
                    plan(Routing::Steady(SyncMode::Engine), to, alive, false),
                    (
                        Routing::Draining {
                            outgoing: Outgoing::Engine,
                            then: to
                        },
                        vec![Change::StopEngine, Change::AskRunnerToStop]
                    ),
                    "{to:?}"
                );
            }
        }
    }

    #[test]
    fn plan_a_drain_waits_while_the_outgoing_engine_lives_and_takes_the_latest_target() {
        for outgoing in [Outgoing::Engine, Outgoing::Legacy] {
            for to in [SyncMode::Off, SyncMode::Legacy, SyncMode::Engine] {
                let draining = Routing::Draining {
                    outgoing,
                    then: SyncMode::Off,
                };
                assert_eq!(
                    plan(draining, to, true, false),
                    (Routing::Draining { outgoing, then: to }, Vec::new()),
                    "{outgoing:?} {to:?}"
                );
            }
        }
    }

    #[test]
    fn plan_a_drain_starts_its_target_once_the_outgoing_engine_is_gone() {
        for outgoing in [Outgoing::Engine, Outgoing::Legacy] {
            let draining = Routing::Draining {
                outgoing,
                then: SyncMode::Off,
            };
            assert_eq!(
                plan(draining, SyncMode::Off, false, false),
                (Routing::Steady(SyncMode::Off), Vec::new())
            );
            assert_eq!(
                plan(draining, SyncMode::Legacy, false, false),
                (
                    Routing::Steady(SyncMode::Legacy),
                    vec![Change::StartLegacy { startup: false }]
                )
            );
            assert_eq!(
                plan(draining, SyncMode::Engine, false, false),
                (
                    Routing::Steady(SyncMode::Engine),
                    vec![Change::StartEngine { startup: false }]
                ),
                "{outgoing:?}: the engine starts only once nothing else syncs"
            );
        }
    }

    #[test]
    fn each_drain_says_what_it_waits_for() {
        assert_eq!(
            Outgoing::Engine.notice(),
            "waiting for the new engine's runner to stop"
        );
        assert_eq!(
            Outgoing::Legacy.notice(),
            "waiting for the legacy sync to finish"
        );
    }
}
