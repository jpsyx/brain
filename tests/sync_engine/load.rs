//! How many worlds run at once (plan unit M5.10).
//!
//! Every world runs debug `brain` processes, runners and rclone daemons, and
//! some open a TUI, whose shared server must come up within 2 s. With one
//! world per test thread the machine is loaded far past what a person's Mac
//! sees, so worlds take turns beyond a few at a time.

use std::sync::{Condvar, Mutex, PoisonError};

const AT_ONCE: usize = 6;

static RUNNING: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

/// One world's turn; dropping it lets the next world start.
pub struct Turn(());

impl Turn {
    /// Waits until fewer than [`AT_ONCE`] worlds run.
    pub fn take() -> Self {
        let mut running = FREED
            .wait_while(
                RUNNING.lock().unwrap_or_else(PoisonError::into_inner),
                |running| *running >= AT_ONCE,
            )
            .unwrap_or_else(PoisonError::into_inner);
        *running += 1;
        drop(running);
        Self(())
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        *running -= 1;
        drop(running);
        FREED.notify_one();
    }
}
