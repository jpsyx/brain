//! Pure authority and deadline gating across asynchronous receiver preparation
//! stages so stale claims, disabled intent, generation drift, or expired
//! preparation budgets never advance or mutate durable state.

use std::time::{Duration, Instant};

/// Fixed 120-second preparation budget matching `recovery_policy`.
pub(in crate::tui) const RECEIVER_PREPARATION_BUDGET: Duration = Duration::from_secs(120);

/// Stage-level authority check result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum PreparationGate {
    Authorized,
    IntentDisabled,
    GenerationChanged,
    ClaimExpired,
    PreparationBudgetExpired,
}

/// Pure immutable authority snapshot for one claimed receiver preparation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparationAuthority {
    expected_generation: u64,
    started_at: Instant,
    deadline: Instant,
}

impl PreparationAuthority {
    #[must_use]
    pub(in crate::tui) fn begin(generation: u64, now: Instant) -> Self {
        Self {
            expected_generation: generation,
            started_at: now,
            deadline: now + RECEIVER_PREPARATION_BUDGET,
        }
    }

    #[must_use]
    pub(in crate::tui) fn remaining(&self, now: Instant) -> Duration {
        self.deadline.saturating_duration_since(now)
    }

    #[must_use]
    pub(in crate::tui) fn check(
        &self,
        now: Instant,
        intent_enabled: bool,
        current_generation: u64,
        claim_valid: bool,
    ) -> PreparationGate {
        if !intent_enabled {
            return PreparationGate::IntentDisabled;
        }
        if current_generation != self.expected_generation {
            return PreparationGate::GenerationChanged;
        }
        if !claim_valid {
            return PreparationGate::ClaimExpired;
        }
        if now >= self.deadline || now < self.started_at {
            return PreparationGate::PreparationBudgetExpired;
        }
        PreparationGate::Authorized
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_authority_gates_intent_generation_claim_and_120s_deadline() {
        let start = Instant::now();
        let auth = PreparationAuthority::begin(5, start);

        assert_eq!(
            auth.check(start + Duration::from_secs(119), true, 5, true),
            PreparationGate::Authorized
        );
        assert_eq!(
            auth.check(start + Duration::from_secs(120), true, 5, true),
            PreparationGate::PreparationBudgetExpired
        );
        assert_eq!(
            auth.check(start + Duration::from_secs(10), false, 5, true),
            PreparationGate::IntentDisabled
        );
        assert_eq!(
            auth.check(start + Duration::from_secs(10), true, 6, true),
            PreparationGate::GenerationChanged
        );
        assert_eq!(
            auth.check(start + Duration::from_secs(10), true, 5, false),
            PreparationGate::ClaimExpired
        );
    }
}
