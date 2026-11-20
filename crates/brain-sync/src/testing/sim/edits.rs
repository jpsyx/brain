//! The log of every saved edit, for invariant 4: no saved edit is lost.
//!
//! An edit is exempt when a later operation on the same replica replaced its
//! target before that replica next ran capture. For a file the target is the
//! path; for a table cell it is the cell (a table edit rewrites the file but
//! keeps every other cell), and deleting a row replaces the row and each of
//! its fields.

use std::collections::BTreeMap;

use crate::model::{Target, Value};

/// One saved edit.
#[derive(Clone, Debug)]
pub(super) struct Edit {
    /// The operation that made it.
    pub op: usize,
    pub replica: usize,
    pub target: Target,
    pub value: Value,
    /// Replaced before capture saw it: the history need not hold it.
    pub exempt: bool,
}

/// An edit capture has not seen yet.
#[derive(Clone, Copy, Debug)]
struct Uncaptured {
    edit: usize,
    /// Its path was hinted to the engine that is open now. A restart loses
    /// hints, so only a reconcile finds the edit after one.
    hinted: bool,
}

#[derive(Debug)]
pub(super) struct Edits {
    pub log: Vec<Edit>,
    /// Per replica, by target.
    uncaptured: Vec<BTreeMap<Target, Uncaptured>>,
}

impl Edits {
    pub fn new(replicas: usize) -> Self {
        Self {
            log: Vec::new(),
            uncaptured: vec![BTreeMap::new(); replicas],
        }
    }

    /// An operation on `replica` replaced `target`: an uncaptured edit of it
    /// is exempt.
    pub fn replace(&mut self, replica: usize, target: &Target) {
        if let Some(earlier) = self.uncaptured[replica].remove(target) {
            self.log[earlier.edit].exempt = true;
        }
    }

    /// Operation `op` on `replica` saved `value` at `target`.
    pub fn save(&mut self, op: usize, replica: usize, target: Target, value: Value) {
        self.replace(replica, &target);
        self.uncaptured[replica].insert(
            target.clone(),
            Uncaptured {
                edit: self.log.len(),
                hinted: true,
            },
        );
        self.log.push(Edit {
            op,
            replica,
            target,
            value,
            exempt: false,
        });
    }

    /// Capture ran on `replica`: over every path with `all`, otherwise over
    /// the hinted ones.
    pub fn captured(&mut self, replica: usize, all: bool) {
        self.uncaptured[replica].retain(|_, edit| !all && !edit.hinted);
    }

    /// `replica` restarted: the hints of its uncaptured edits are gone.
    pub fn reopened(&mut self, replica: usize) {
        for edit in self.uncaptured[replica].values_mut() {
            edit.hinted = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::file;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn an_edit_replaced_before_capture_is_exempt() {
        let mut edits = Edits::new(2);
        edits.save(0, 0, file("a.md"), text("1"));
        edits.save(1, 1, file("a.md"), text("2"));
        edits.save(2, 0, file("a.md"), text("3"));
        assert!(edits.log[0].exempt);
        assert!(!edits.log[1].exempt, "another replica's edit stands");
        edits.captured(0, false);
        edits.replace(0, &file("a.md"));
        assert!(!edits.log[2].exempt, "captured before it was replaced");
    }

    #[test]
    fn after_a_restart_only_a_reconcile_sees_an_edit() {
        let mut edits = Edits::new(1);
        edits.save(0, 0, file("a.md"), text("1"));
        edits.reopened(0);
        edits.captured(0, false);
        edits.replace(0, &file("a.md"));
        assert!(
            edits.log[0].exempt,
            "a hinted capture after a restart missed it"
        );

        edits.save(1, 0, file("b.md"), text("1"));
        edits.reopened(0);
        edits.captured(0, true);
        edits.replace(0, &file("b.md"));
        assert!(!edits.log[1].exempt);
    }
}
