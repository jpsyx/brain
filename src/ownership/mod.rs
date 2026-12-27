//! Which TUI owns which conversation on this computer.

pub mod decision;
pub mod guard;
pub mod model;
pub mod process;
pub mod schema;
pub mod store;
mod witness;

#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod schema_tests;
#[cfg(test)]
mod store_tests;
#[cfg(test)]
mod test_agent;
#[cfg(test)]
mod witness_tests;
