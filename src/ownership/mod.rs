//! Which TUI owns which conversation on this computer.

pub mod decision;
pub mod guard;
pub mod handle;
pub mod lease;
pub mod model;
pub mod process;
pub mod recovery;
pub mod schema;
pub mod store;
mod witness;

#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod race_tests;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod test_agent;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod witness_tests;
