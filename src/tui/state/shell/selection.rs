//! Pure selection repair and optional brain-tab selection state.

use crate::tui::model::{BrainTab, SessionHandle};

/// Pure selection repair: keep `selected` if still present, else prefer the
/// nearest surviving neighbor to the right in `old`, then to the left, then the
/// first handle in `new`, or `None` when `new` is empty.
#[must_use]
pub(crate) fn repair(
    old: &[SessionHandle],
    new: &[SessionHandle],
    selected: Option<SessionHandle>,
) -> Option<SessionHandle> {
    if let Some(handle) = selected {
        if new.contains(&handle) {
            return Some(handle);
        }
        if let Some(index) = old.iter().position(|item| *item == handle) {
            return old[index + 1..]
                .iter()
                .chain(old[..index].iter().rev())
                .find(|item| new.contains(item))
                .copied()
                .or_else(|| new.first().copied());
        }
    }
    new.first().copied()
}

/// Optional selection over currently projected brain-panel handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SelectionState {
    selected: Option<SessionHandle>,
}

impl SelectionState {
    #[cfg(test)]
    #[must_use]
    pub(crate) const fn selected(&self) -> Option<SessionHandle> {
        self.selected
    }

    pub(crate) fn reconcile(
        &mut self,
        old: &[SessionHandle],
        new: &[SessionHandle],
    ) -> Option<SessionHandle> {
        self.selected = repair(old, new, self.selected);
        self.selected
    }

    pub(crate) fn select(&mut self, handle: SessionHandle, visible: &[SessionHandle]) -> bool {
        if visible.contains(&handle) {
            self.selected = Some(handle);
            true
        } else {
            false
        }
    }

    pub(crate) fn select_tab(&mut self, tab: BrainTab, visible: &[SessionHandle]) -> bool {
        let Some(handle) = visible.iter().copied().find(|item| item.tab == tab) else {
            return false;
        };
        self.selected = Some(handle);
        true
    }

    #[must_use]
    pub(crate) fn effective(&self, visible: &[SessionHandle]) -> Option<SessionHandle> {
        if let Some(handle) = self.selected
            && visible.contains(&handle)
        {
            return Some(handle);
        }
        visible.first().copied()
    }

    pub(crate) fn select_slot(
        &mut self,
        visible: &[SessionHandle],
        slot: usize,
    ) -> Option<SessionHandle> {
        let target = visible.get(slot).copied()?;
        self.selected = Some(target);
        Some(target)
    }

    pub(crate) fn cycle(
        &mut self,
        visible: &[SessionHandle],
        forward: bool,
    ) -> Option<SessionHandle> {
        if visible.is_empty() {
            self.selected = None;
            return None;
        }
        let next = self
            .selected
            .and_then(|current| visible.iter().position(|item| *item == current))
            .map_or(0, |index| {
                if forward {
                    (index + 1) % visible.len()
                } else if index == 0 {
                    visible.len() - 1
                } else {
                    index - 1
                }
            });
        let target = visible[next];
        self.selected = Some(target);
        Some(target)
    }

    pub(crate) const fn clear(&mut self) {
        self.selected = None;
    }
}
