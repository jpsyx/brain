//! First-come turns for a slot several pumps share (M7.6 B11): today
//! `Slot::Listing`, used by a genesis, catch-ups and repair.

use std::collections::BTreeMap;

use super::{Slot, Transfers};

#[derive(Debug, Default)]
pub(super) struct Turns {
    /// Each slot's waiters in arrival order, and whether each asked during
    /// the current step.
    waiting: BTreeMap<Slot, Vec<(String, bool)>>,
}

impl Turns {
    /// A new step: a waiter that did not ask during the last one leaves, so
    /// a pump that stopped running never holds the queue.
    pub(super) fn begin_step(&mut self) {
        for waiters in self.waiting.values_mut() {
            waiters.retain(|(_, asked)| *asked);
            for (_, asked) in waiters.iter_mut() {
                *asked = false;
            }
        }
    }

    pub(super) fn leave(&mut self, slot: Slot, label: &str) {
        if let Some(waiters) = self.waiting.get_mut(&slot) {
            waiters.retain(|(waiting, _)| waiting != label);
        }
    }
}

impl Transfers {
    /// Waits for a turn at `slot` under `label`. Asking again keeps the
    /// place; ask on every step the slot is still wanted.
    // used from M7.6 Task 10
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn queue(&mut self, slot: Slot, label: &str) {
        let waiters = self.turns.waiting.entry(slot).or_default();
        match waiters.iter_mut().find(|(waiting, _)| waiting == label) {
            Some((_, asked)) => *asked = true,
            None => waiters.push((label.to_owned(), true)),
        }
    }

    /// True when `slot` is free and `label` is the first waiter whose retry
    /// delay has passed: a waiter in its delay does not block those behind it.
    // used from M7.6 Task 10
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn turn(&self, slot: Slot, label: &str, now_ms: i64) -> bool {
        self.free(slot)
            && self
                .turns
                .waiting
                .get(&slot)
                .and_then(|waiters| {
                    waiters
                        .iter()
                        .find(|(waiting, _)| self.may_start(waiting, now_ms))
                })
                .is_some_and(|(first, _)| first == label)
    }

    /// Leaves the queue, for a waiter that no longer wants the slot.
    // used from M7.6 Task 10
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn leave(&mut self, slot: Slot, label: &str) {
        self.turns.leave(slot, label);
    }
}

#[cfg(test)]
mod tests {
    use crate::remote::RemoteError;
    use crate::testing::MemoryRemote;
    use crate::transfer::{Poll, Slot, Transfers};

    #[test]
    fn listing_slot_turns_are_first_come() {
        let remote = MemoryRemote::new();
        remote.hold("list:");
        let mut transfers = Transfers::new(1024);
        transfers.set_unpaced(true);
        for label in ["genesis", "catch-up", "repair", "genesis"] {
            transfers.queue(Slot::Listing, label);
        }
        assert!(
            transfers.turn(Slot::Listing, "genesis", 0),
            "asking again keeps a place"
        );
        assert!(!transfers.turn(Slot::Listing, "catch-up", 0));

        transfers.failed(["genesis"], 0);
        assert!(
            transfers.turn(Slot::Listing, "catch-up", 500),
            "a waiter in its delay does not block"
        );
        assert!(!transfers.turn(Slot::Listing, "genesis", 500));
        assert!(
            transfers.turn(Slot::Listing, "genesis", 1_000),
            "first again once its delay passed"
        );

        transfers.leave(Slot::Listing, "genesis");
        assert!(transfers.turn(Slot::Listing, "catch-up", 1_000));
        let job = transfers
            .start(&remote, Slot::Listing, "catch-up".to_owned(), None, |remote| {
                remote.start_list_names("logs/s")
            })
            .expect("start")
            .expect("a free slot");
        assert!(
            !transfers.turn(Slot::Listing, "repair", 1_000),
            "a busy slot is nobody's turn"
        );
        remote.release("list:");
        assert!(matches!(transfers.poll(&remote, job), Poll::Done));
        assert!(
            transfers.turn(Slot::Listing, "repair", 1_000),
            "starting left the queue"
        );
    }

    #[test]
    fn a_waiter_that_stops_asking_leaves_the_queue() {
        let mut transfers = Transfers::new(1024);
        transfers.queue(Slot::Listing, "genesis");
        transfers.queue(Slot::Listing, "repair");
        transfers.begin_step();
        transfers.queue(Slot::Listing, "repair");
        assert!(
            transfers.turn(Slot::Listing, "genesis", 0),
            "a waiter keeps its place through the step after it asked"
        );
        transfers.begin_step();
        assert!(
            transfers.turn(Slot::Listing, "repair", 0),
            "a waiter that did not ask for a whole step left"
        );
    }

    #[test]
    fn a_stopping_job_is_nobodys_turn() {
        let remote = MemoryRemote::new();
        remote.hold("list:");
        let mut transfers = Transfers::new(1024);
        transfers.set_unpaced(true);
        let job = transfers
            .start(&remote, Slot::Listing, "catch-up".to_owned(), None, |remote| {
                remote.start_list_names("logs/s")
            })
            .expect("start")
            .expect("a free slot");
        remote.fail_polls("list:", 1, RemoteError::Other("garbled".to_owned()));
        remote.fail_cancels(1);
        assert!(matches!(transfers.poll(&remote, job), Poll::Failed(_)));
        transfers.queue(Slot::Listing, "repair");
        assert!(
            !transfers.turn(Slot::Listing, "repair", 0),
            "a job told to stop keeps the slot until it ended"
        );
        transfers.stop_failed(&remote);
        assert!(
            transfers.turn(Slot::Listing, "repair", 0),
            "the stopped job ended"
        );
    }
}
