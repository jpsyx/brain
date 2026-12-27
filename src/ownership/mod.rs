//! Which TUI owns which conversation on this computer.

pub mod decision;
pub mod model;
pub mod process;

#[cfg(test)]
mod decision_tests;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod test_agent;
