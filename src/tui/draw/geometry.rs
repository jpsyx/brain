//! Pure shell geometry shared across drawing, hit-testing, resize handling,
//! and tab-visibility transitions.

use ratatui::layout::{Constraint, Direction, Layout, Rect};

use crate::state::PanelSide;

/// Computed layout regions for one shell frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShellGeometry {
    pub(crate) error_band: Option<Rect>,
    pub(crate) pending_band: Option<Rect>,
    pub(crate) update_band: Option<Rect>,
    pub(crate) content_area: Rect,
    pub(crate) main_area: Rect,
    pub(crate) brain_area: Option<Rect>,
    pub(crate) brain_inner_term: Option<Rect>,
}

/// Compute the global status bands, full-width or 50/50 split regions, and
/// non-zero inner PTY area for the brain panel.
#[must_use]
pub(crate) fn compute_shell_geometry(
    area: Rect,
    error_height: u16,
    has_pending: bool,
    has_update: bool,
    panel_visible: bool,
    panel_side: PanelSide,
    tab_count: usize,
) -> ShellGeometry {
    let (area, error_band) = if error_height > 0 {
        let clamped = error_height.min(area.height);
        let [content, banner] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(clamped)]).areas(area);
        (content, Some(banner))
    } else {
        (area, None)
    };

    let (area, pending_band) = if has_pending {
        let [content, status] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
        (content, Some(status))
    } else {
        (area, None)
    };

    let (content_area, update_band) = if has_update {
        let [content, notice] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
        (content, Some(notice))
    } else {
        (area, None)
    };

    let (main_area, brain_area) = if panel_visible {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(content_area);
        match panel_side {
            PanelSide::Right => (cols[0], Some(cols[1])),
            PanelSide::Left => (cols[1], Some(cols[0])),
        }
    } else {
        (content_area, None)
    };

    let brain_inner_term = brain_area.and_then(|rect| brain_inner_term_area(rect, tab_count));

    ShellGeometry {
        error_band,
        pending_band,
        update_band,
        content_area,
        main_area,
        brain_area,
        brain_inner_term,
    }
}

/// Compute the exact inner PTY area inside the bordered brain panel, returning
/// `None` whenever either dimension is zero so zero-size PTY resizes are
/// suppressed.
#[must_use]
pub(crate) fn brain_inner_term_area(brain_area: Rect, tab_count: usize) -> Option<Rect> {
    // Matches `Block::default().borders(Borders::LEFT | Borders::TOP)`.
    let inner_x = brain_area.x.saturating_add(1);
    let inner_y = brain_area.y.saturating_add(1);
    let inner_w = brain_area.width.saturating_sub(1);
    let inner_h = brain_area.height.saturating_sub(1);

    let has_tabs = tab_count > 1;
    let mut term_y = inner_y;
    let mut body_h = inner_h;
    if has_tabs && body_h > 0 {
        term_y = term_y.saturating_add(1);
        body_h = body_h.saturating_sub(1);
    }
    let footer_h = body_h.min(1);
    let term_h = body_h.saturating_sub(footer_h);
    if inner_w == 0 || term_h == 0 {
        return None;
    }
    Some(Rect {
        x: inner_x,
        y: term_y,
        width: inner_w,
        height: term_h,
    })
}
