//! Editor protection in the engine (plan unit M5.8, design 4.9): the probe
//! that judges process leases, and the check that ends leases.

use super::Engine;
use crate::lease::ProcessProbe;
use crate::model::RelPath;

impl Engine {
    /// Judges process leases with `probe` instead of `ps`.
    pub fn set_probe(&mut self, probe: Box<dyn ProcessProbe>) {
        self.leases.set_probe(probe);
    }

    /// Ends every lease whose process is gone, and the protection of every
    /// path with a `protected` row and no lease left. Each such path is
    /// hinted and its targets made dirty, so a save made under the lease is
    /// captured and the change the lease held back is resolved against it.
    /// Returns those paths. The runner calls it every 5 s and before each
    /// pass.
    pub fn check_leases(&mut self) -> anyhow::Result<Vec<RelPath>> {
        let ended = self.leases.check(&mut self.ledger)?;
        for path in &ended {
            self.ledger.redirty_path(path)?;
        }
        self.hints.extend(ended.iter().cloned());
        Ok(ended)
    }
}
