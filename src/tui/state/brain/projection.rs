//! Pure tab projection over owned admissions (Main first only when admitted;
//! non-Main tabs ordered strictly by admission generation).
// Wired into live shell projection in Task 10.
#![allow(dead_code)]

use crate::tui::model::SessionHandle;

use super::admission::{AdmissionKind, AdmissionPhase, AdmissionRegistry};

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectedTab {
    pub(crate) handle: SessionHandle,
    pub(crate) title: String,
    pub(crate) phase: AdmissionPhase,
    pub(crate) kind: AdmissionKind,
}

/// Project visible brain-panel tabs strictly from owned admissions.
///
/// Main appears at slot 0 **only** when admitted; non-Main tabs follow in
/// ascending admission generation order. Detached cleanup handles are never
/// projected.
#[must_use]
pub(crate) fn project_tabs(registry: &AdmissionRegistry) -> Vec<ProjectedTab> {
    let mut main_tab: Option<ProjectedTab> = None;
    let mut others: Vec<ProjectedTab> = Vec::new();
    for entry in registry.entries() {
        let projected = ProjectedTab {
            handle: entry.handle,
            title: entry.title.clone(),
            phase: entry.phase,
            kind: entry.kind.clone(),
        };
        if entry.kind == AdmissionKind::Main {
            main_tab = Some(projected);
        } else {
            others.push(projected);
        }
    }
    others.sort_by_key(|tab| tab.handle.generation);
    let mut result = Vec::with_capacity(usize::from(main_tab.is_some()) + others.len());
    if let Some(main) = main_tab {
        result.push(main);
    }
    result.extend(others);
    result
}

/// Project ordered handles from owned admissions.
#[must_use]
pub(crate) fn project_handles(registry: &AdmissionRegistry) -> Vec<SessionHandle> {
    project_tabs(registry)
        .into_iter()
        .map(|tab| tab.handle)
        .collect()
}

/// Optional 0-based index of `handle` in `projected`.
#[must_use]
pub(crate) fn tab_index(projected: &[SessionHandle], handle: SessionHandle) -> Option<usize> {
    projected.iter().position(|item| *item == handle)
}

/// Optional handle at 0-based `slot` in `projected`.
#[must_use]
pub(crate) fn tab_for_slot(projected: &[SessionHandle], slot: usize) -> Option<SessionHandle> {
    projected.get(slot).copied()
}
