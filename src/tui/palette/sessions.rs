//! The per-session rows the catalog splices in after the static session block.
//!
//! These are *data* rows, not declared commands: one per skill session the
//! workspace configures and one per open brain-panel tab. The static session
//! commands (start, rename, close, new conversation, show main) live in the
//! catalog and are always listed.

use crate::skill_session::SkillSessionKey;
use crate::tui::action::GlobalAction;
use crate::tui::state::SessionPaletteEntry;

/// The dimmed `⌥1`..`⌥9` shortcut hint for a 1-based projected tab slot.
pub(crate) const fn slot_shortcut_hint(slot: Option<usize>) -> Option<&'static str> {
    match slot {
        Some(1) => Some("⌥1"),
        Some(2) => Some("⌥2"),
        Some(3) => Some("⌥3"),
        Some(4) => Some("⌥4"),
        Some(5) => Some("⌥5"),
        Some(6) => Some("⌥6"),
        Some(7) => Some("⌥7"),
        Some(8) => Some("⌥8"),
        Some(9) => Some("⌥9"),
        _ => None,
    }
}

/// The runnable skill sessions followed by one Show row per open tab, in the
/// tab strip's own order so the palette and the strip agree.
pub(crate) fn session_rows(
    runnable: &[(SkillSessionKey, String)],
    open: &[SessionPaletteEntry],
) -> Vec<(String, GlobalAction, Option<&'static str>)> {
    let mut rows: Vec<(String, GlobalAction, Option<&'static str>)> = runnable
        .iter()
        .map(|(key, label)| (label.clone(), GlobalAction::RunSkillSession(*key), None))
        .collect();
    rows.extend(open.iter().map(|entry| {
        (
            format!("Show {} session", entry.title),
            GlobalAction::ShowSessionTab(entry.id),
            slot_shortcut_hint(entry.slot),
        )
    }));
    rows
}
