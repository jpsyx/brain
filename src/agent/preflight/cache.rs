//! Identity-keyed, per-key single-flight capability cache.
//!
//! Only successful executable capability reports live here. Policy layers,
//! model catalogs, auth status, hooks, session history, receiver claims, and
//! probe errors are never cached.

use std::{
    collections::HashMap,
    fmt::{Debug, Formatter},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use crate::agent::{AgentError, command_probe::CancelToken};

mod identity;

pub(in crate::agent) use identity::{FileIdentity, IdentityError, hash_open_file_identity};

const WAIT_SLICE: Duration = Duration::from_millis(25);

/// Exact capability-cache key covering normalized argv, prefix, binary identity,
/// expanded forwarder chain, and expected frontend version.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(in crate::agent) struct CapabilityKey {
    pub(super) kind: &'static str,
    pub(super) assignments: Vec<(String, String)>,
    pub(super) executable: PathBuf,
    pub(super) args: Vec<String>,
    pub(super) identity: FileIdentity,
    pub(super) forwarder_chain: Vec<(PathBuf, FileIdentity)>,
    pub(super) expected_version: Option<String>,
}

impl CapabilityKey {
    #[must_use]
    fn with_expected_version(&self, version: String) -> Self {
        let mut cloned = self.clone();
        cloned.expected_version = Some(version);
        cloned
    }

    #[cfg(test)]
    #[must_use]
    pub(in crate::agent) fn synthetic_for_test(
        kind: &'static str,
        label: &str,
        args: Vec<String>,
    ) -> Self {
        use sha2::{Digest as _, Sha256};
        let digest: [u8; 32] = Sha256::digest(label.as_bytes()).into();
        Self {
            kind,
            assignments: Vec::new(),
            executable: PathBuf::from(label),
            args,
            identity: FileIdentity {
                device: 1,
                inode: 1,
                len: 0,
                modified_secs: 0,
                modified_nanos: 0,
                mode: 0o700,
                sha256: digest,
            },
            forwarder_chain: Vec::new(),
            expected_version: None,
        }
    }
}

impl Debug for CapabilityKey {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CapabilityKey")
            .field("kind", &self.kind)
            .field("assignments_n", &self.assignments.len())
            .field("args_n", &self.args.len())
            .field("forwarders_n", &self.forwarder_chain.len())
            .field("expected_version", &self.expected_version)
            .finish_non_exhaustive()
    }
}

/// One successful cached capability value and its observed version label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::agent) struct CacheEntry<V> {
    pub(in crate::agent) version: Option<String>,
    pub(in crate::agent) value: V,
}

/// Outcome failure from `CapabilityCache::get_or_compute`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::agent) enum CacheError<E> {
    Cancelled,
    TimedOut,
    Inner(E),
}

enum FlightState<V, E> {
    Running,
    Succeeded(CacheEntry<V>),
    Failed(E),
    Aborted,
}

struct Flight<V, E> {
    state: Mutex<FlightState<V, E>>,
    ready: Condvar,
}

impl<V, E> Flight<V, E> {
    const fn new() -> Self {
        Self {
            state: Mutex::new(FlightState::Running),
            ready: Condvar::new(),
        }
    }
}

struct CacheState<V, E> {
    entries: HashMap<CapabilityKey, CacheEntry<V>>,
    in_flight: HashMap<CapabilityKey, Arc<Flight<V, E>>>,
}

/// Process-local, per-key single-flight cache for successful capability reports.
pub(in crate::agent) struct CapabilityCache<V, E = AgentError> {
    state: Mutex<CacheState<V, E>>,
}

impl<V, E> Default for CapabilityCache<V, E> {
    fn default() -> Self {
        Self {
            state: Mutex::new(CacheState {
                entries: HashMap::new(),
                in_flight: HashMap::new(),
            }),
        }
    }
}

enum Slot<V, E> {
    Hit(CacheEntry<V>),
    Leader(Arc<Flight<V, E>>),
    Wait(Arc<Flight<V, E>>),
}

struct FlightGuard<'a, V, E> {
    cache: &'a CapabilityCache<V, E>,
    key: CapabilityKey,
    flight: Arc<Flight<V, E>>,
    finished: bool,
}

impl<V, E> Drop for FlightGuard<'_, V, E> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Ok(mut state) = self.cache.state.lock() {
            if state
                .in_flight
                .get(&self.key)
                .is_some_and(|active| Arc::ptr_eq(active, &self.flight))
            {
                state.in_flight.remove(&self.key);
            }
            drop(state);
        }
        if let Ok(mut flight_state) = self.flight.state.lock() {
            *flight_state = FlightState::Aborted;
            drop(flight_state);
            self.flight.ready.notify_all();
        }
    }
}

impl<V: Clone, E: Clone> CapabilityCache<V, E> {
    /// Return a cached entry or coordinate one in-flight probe for `key`.
    ///
    /// The outer map lock is never held while `compute` executes or while
    /// callers wait on an in-flight probe.
    pub(in crate::agent) fn get_or_compute(
        &self,
        key: &CapabilityKey,
        deadline: Instant,
        cancel: &CancelToken,
        compute: impl FnOnce() -> Result<CacheEntry<V>, E>,
    ) -> Result<CacheEntry<V>, CacheError<E>> {
        let mut compute = Some(compute);
        loop {
            if cancel.is_cancelled() {
                return Err(CacheError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(CacheError::TimedOut);
            }
            match self.acquire_slot(key) {
                Slot::Hit(entry) => return Ok(entry),
                Slot::Leader(flight) => {
                    let mut guard = FlightGuard {
                        cache: self,
                        key: key.clone(),
                        flight: Arc::clone(&flight),
                        finished: false,
                    };
                    let producer = compute.take().expect("leader invokes compute once");
                    let result = producer();
                    if result.is_err() && (cancel.is_cancelled() || Instant::now() >= deadline) {
                        drop(guard);
                        return if cancel.is_cancelled() {
                            Err(CacheError::Cancelled)
                        } else {
                            Err(CacheError::TimedOut)
                        };
                    }
                    self.complete_flight(key, &flight, &result);
                    guard.finished = true;
                    return result.map_err(CacheError::Inner);
                }
                Slot::Wait(flight) => match wait_for_flight(&flight, deadline, cancel) {
                    Ok(Some(entry)) => return Ok(entry),
                    Ok(None) => {}
                    Err(error) => return Err(error),
                },
            }
        }
    }

    #[cfg(test)]
    pub(in crate::agent) fn insert_for_test(
        &self,
        key: CapabilityKey,
        entry: CacheEntry<V>,
    ) -> bool {
        let mut state = self.state.lock().expect("capability cache lock");
        let previous = state.entries.insert(key, entry);
        drop(state);
        previous.is_none()
    }

    fn acquire_slot(&self, key: &CapabilityKey) -> Slot<V, E> {
        let mut state = self.state.lock().expect("capability cache lock");
        if let Some(entry) = state.entries.get(key).cloned() {
            return Slot::Hit(entry);
        }
        if let Some(flight) = state.in_flight.get(key).cloned() {
            return Slot::Wait(flight);
        }
        let flight = Arc::new(Flight::new());
        state.in_flight.insert(key.clone(), Arc::clone(&flight));
        drop(state);
        Slot::Leader(flight)
    }

    fn complete_flight(
        &self,
        key: &CapabilityKey,
        flight: &Arc<Flight<V, E>>,
        result: &Result<CacheEntry<V>, E>,
    ) {
        let mut state = self.state.lock().expect("capability cache lock");
        if state
            .in_flight
            .get(key)
            .is_some_and(|active| Arc::ptr_eq(active, flight))
        {
            state.in_flight.remove(key);
        }
        if let Ok(entry) = result {
            state.entries.insert(key.clone(), entry.clone());
            if key.expected_version.is_none()
                && let Some(version) = &entry.version
            {
                state
                    .entries
                    .insert(key.with_expected_version(version.clone()), entry.clone());
            }
        }
        drop(state);

        let mut flight_state = flight.state.lock().expect("flight state lock");
        *flight_state = match result {
            Ok(entry) => FlightState::Succeeded(entry.clone()),
            Err(error) => FlightState::Failed(error.clone()),
        };
        drop(flight_state);
        flight.ready.notify_all();
    }
}

fn wait_for_flight<V: Clone, E: Clone>(
    flight: &Flight<V, E>,
    deadline: Instant,
    cancel: &CancelToken,
) -> Result<Option<CacheEntry<V>>, CacheError<E>> {
    let mut guard = flight.state.lock().expect("flight state lock");
    loop {
        match &*guard {
            FlightState::Succeeded(entry) => return Ok(Some(entry.clone())),
            FlightState::Failed(error) => return Err(CacheError::Inner(error.clone())),
            FlightState::Aborted => return Ok(None),
            FlightState::Running => {}
        }
        if cancel.is_cancelled() {
            return Err(CacheError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(CacheError::TimedOut);
        }
        let slice = deadline.saturating_duration_since(now).min(WAIT_SLICE);
        let (next, _) = flight
            .ready
            .wait_timeout(guard, slice)
            .expect("flight condvar wait");
        guard = next;
    }
}
