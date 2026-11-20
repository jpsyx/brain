//! Brain's side of the v2 sync engine (`crates/brain-sync`, plan
//! `docs/superpowers/plans/2026-11-18-sync-engine.md`). The engine knows
//! files and cells; this module teaches it Brain's own stores.

pub mod table;
pub mod watch;
