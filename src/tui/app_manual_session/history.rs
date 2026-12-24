//! Distinct Main session history states and single-owner open planning.

use crate::manual_session::ManualSessionRecord;
use crate::state::MainReservation;

pub(crate) const MAIN_STILL_CLOSING: &str = "Main is still closing. Retry when it finishes.";
pub(crate) const MAIN_REOPEN_MISSING_HISTORY: &str =
    "Main’s saved conversation could not be reopened. Starting a new conversation.";
pub(crate) const MAIN_CLOSED_UNBOUND_FRESH: &str =
    "Main was closed before its conversation started. Starting a new conversation.";

/// Lifecycle history state of Main within this TUI process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum MainHistoryState {
    /// Main has not yet been bound or closed-unbound in this TUI; eligible for
    /// first-adoption recency scan when no saved Main row exists.
    #[default]
    FirstAdoption,
    /// First opening of Main was closed/canceled before an accepted binding
    /// existed and no prior saved/reserved Main existed. The next explicit open
    /// starts fresh with an explanation and skips recency scan.
    ClosedUnbound,
    /// Main had an accepted binding and was closed into a process-owned
    /// reservation (keeping `locked_pid` until TUI quit). Reopening reuses only
    /// this exact reservation.
    Reserved(MainReservation),
}

/// Deterministic open plan for Main.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MainOpenPlan {
    ReuseReserved(MainReservation),
    ResumeSaved(ManualSessionRecord),
    FirstAdoptionScan,
    FreshAfterClosedUnbound,
}

/// Decide how Main should open without leaking recency scan into saved,
/// reserved, or closed-unbound reopen paths.
#[must_use]
pub(crate) fn plan_main_open(
    history: &MainHistoryState,
    saved: Option<&ManualSessionRecord>,
) -> MainOpenPlan {
    match history {
        MainHistoryState::Reserved(reservation) => MainOpenPlan::ReuseReserved(reservation.clone()),
        MainHistoryState::ClosedUnbound => saved.map_or(
            MainOpenPlan::FreshAfterClosedUnbound,
            |record| MainOpenPlan::ResumeSaved(record.clone()),
        ),
        MainHistoryState::FirstAdoption => saved.map_or(
            MainOpenPlan::FirstAdoptionScan,
            |record| MainOpenPlan::ResumeSaved(record.clone()),
        ),
    }
}
