//! Brain-panel controller ownership and orchestration.

pub(crate) mod launch;
mod lifecycle;
pub(in crate::tui) mod receiver;

#[cfg(test)]
mod tests;
