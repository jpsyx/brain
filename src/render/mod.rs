//! Palette + styled line helpers for the picker UI. Tokyo-Night-inspired,
//! tuned to match the `tasks` aesthetic.

pub(crate) mod oklab;

use std::collections::BTreeSet;

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::{screen_text, tree::kind::FileKind};

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

pub const TEXT_PRIMARY: Color = Color::Rgb(192, 202, 245);
pub const TEXT_DIM: Color = Color::Rgb(122, 134, 173);
pub const TEXT_VERY_DIM: Color = Color::Rgb(78, 92, 122);

pub const ACCENT_PURPLE: Color = Color::Rgb(187, 154, 247);
pub const ACCENT_CYAN: Color = Color::Rgb(125, 207, 255);
pub const ACCENT_YELLOW: Color = Color::Rgb(224, 175, 104);
/// Positive-action green (Tokyo-Night). Used for the "Create PDF"
/// confirmation modal — a constructive, non-destructive action.
pub const ACCENT_GREEN: Color = Color::Rgb(158, 206, 106);
/// Destructive-action red (Tokyo-Night). Used for the "Delete" confirmation
/// modal to warn that the action is irreversible-looking (it trashes a file).
pub const ACCENT_RED: Color = Color::Rgb(247, 118, 142);

const MATCH_HIGHLIGHT: Color = Color::Rgb(255, 199, 119);
pub const SELECTED_BG: Color = Color::Rgb(36, 40, 59);

/// How much of its own lightness the cursor's tree row gains.
///
/// Enough to read as lit next to a base style that is already bold, little
/// enough that the hue still says what the row is. Measured against the
/// palette rather than picked: by 0.18 the two commonest rows are far enough
/// outside the sRGB gamut to clip to near-white, throwing away exactly the
/// colour the highlight exists to show off. At 0.125 every kind still reads as
/// itself (a note lands on `226,237,255`, a directory on `158,241,255`) while
/// gaining a clear step of +0.11 in Oklab L.
const SELECTION_LIFT: f32 = 0.125;

// ---------------------------------------------------------------------------
// Reusable styles
// ---------------------------------------------------------------------------

const fn primary_bold() -> Style {
    Style::new().fg(TEXT_PRIMARY).add_modifier(Modifier::BOLD)
}

const fn dim() -> Style {
    Style::new().fg(TEXT_DIM)
}

const fn very_dim() -> Style {
    Style::new().fg(TEXT_VERY_DIM)
}

fn sep_span() -> Span<'static> {
    Span::styled(" · ", very_dim())
}

// ---------------------------------------------------------------------------
// Lines
// ---------------------------------------------------------------------------

#[must_use]
pub fn header_line(scope: &str, total: usize, matched: usize) -> Line<'static> {
    let title = Style::new().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD);
    Line::from(vec![
        Span::raw(" "),
        Span::styled("BRAIN", title),
        sep_span(),
        Span::styled(scope.to_owned(), primary_bold()),
        sep_span(),
        Span::styled(format!("{matched} of {total}"), dim()),
    ])
}

#[must_use]
pub fn input_line(query: &str) -> Line<'static> {
    let prompt = Style::new().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD);
    let text = Style::new().fg(TEXT_PRIMARY);
    // Block cursor: reversed space at the tail of the query.
    let cursor = Style::new().add_modifier(Modifier::REVERSED);
    Line::from(vec![
        Span::styled(" › ", prompt),
        Span::styled(query.to_owned(), text),
        Span::styled(" ", cursor),
    ])
}

#[must_use]
pub fn separator_line(width: usize) -> Line<'static> {
    Line::from(Span::styled("─".repeat(width), very_dim()))
}

/// One-line section heading shown above each bucket's matches.
/// Example: " Projects · 12"
#[must_use]
pub fn section_header_line(label: &str, count: usize) -> Line<'static> {
    Line::from(vec![
        Span::raw(" "),
        Span::styled(
            label.to_owned(),
            Style::new().fg(ACCENT_CYAN).add_modifier(Modifier::BOLD),
        ),
        sep_span(),
        Span::styled(format!("{count}"), very_dim()),
    ])
}

#[must_use]
pub fn empty_line(query_empty: bool) -> Line<'static> {
    let msg = if query_empty {
        "  No entries found in this workspace."
    } else {
        "  No matches. Try a different query."
    };
    Line::from(Span::styled(
        msg,
        Style::new().fg(TEXT_DIM).add_modifier(Modifier::ITALIC),
    ))
}

/// Render one entry with fuzzy-match highlights.
///
/// `match_byte_positions` are byte offsets into `display` (nucleo-matcher
/// returns char positions over a `Utf32Str`; callers convert them to byte
/// offsets before passing in here).
#[must_use]
pub fn entry_line(
    display: &str,
    match_byte_positions: &BTreeSet<usize>,
    selected: bool,
) -> Line<'static> {
    let base = if selected {
        Style::new()
            .fg(TEXT_PRIMARY)
            .bg(SELECTED_BG)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(TEXT_DIM)
    };
    let hl = if selected {
        Style::new()
            .fg(MATCH_HIGHLIGHT)
            .bg(SELECTED_BG)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new()
            .fg(MATCH_HIGHLIGHT)
            .add_modifier(Modifier::BOLD)
    };

    let arrow_style = if selected {
        Style::new()
            .fg(ACCENT_CYAN)
            .bg(SELECTED_BG)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(TEXT_VERY_DIM)
    };
    let arrow = if selected { " ❯ " } else { "   " };

    let mut spans: Vec<Span<'static>> = Vec::with_capacity(display.len() + 1);
    spans.push(Span::styled(arrow.to_owned(), arrow_style));

    // Coalesce runs of same-style chars to keep the span count modest.
    let mut current_style = base;
    let mut current_text = String::new();
    for (byte_idx, ch) in display.char_indices() {
        // A mark split from its letter is not drawn, so it takes its style.
        let style = if !current_text.is_empty() && screen_text::is_mark(ch) {
            current_style
        } else if match_byte_positions.contains(&byte_idx) {
            hl
        } else {
            base
        };
        if style != current_style && !current_text.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut current_text),
                current_style,
            ));
        }
        current_style = style;
        current_text.push(ch);
    }
    if !current_text.is_empty() {
        spans.push(Span::styled(current_text, current_style));
    }

    Line::from(spans)
}

/// The tree sub-view's fallback highlight, for when no row is selected.
///
/// Unlike the other line builders this returns a bare `Style` rather than a
/// `Line`, because `tui_tree_widget::Tree`'s builder API takes a `Style`
/// directly and the palette still has to be handed across as one. It sets **no
/// foreground** on purpose: the widget paints the highlight over the row it
/// already drew, so naming a colour here would repaint whatever row the
/// widget picked one hue and throw away what `tree_row_style` just said that
/// row is. With a row actually selected there *is* a kind to work from, and
/// `tree_row_selected_style` names a foreground derived from it.
#[must_use]
pub const fn selected_row_background() -> Style {
    Style::new().bg(SELECTED_BG).add_modifier(Modifier::BOLD)
}

/// The style for a tree row of `kind`.
///
/// Hidden rows keep their kind's hue and are dimmed, so the colour still says
/// what the thing is while the dimming says it is normally out of sight.
#[must_use]
pub(crate) fn tree_row_style(kind: FileKind, hidden: bool) -> Style {
    let base = match kind {
        FileKind::ParentRow => very_dim(),
        FileKind::Directory => Style::new().fg(ACCENT_CYAN).add_modifier(Modifier::BOLD),
        FileKind::Runnable => Style::new().fg(ACCENT_GREEN),
        FileKind::Note => Style::new().fg(TEXT_PRIMARY),
        FileKind::Data => Style::new().fg(ACCENT_YELLOW),
        FileKind::Rendered => Style::new().fg(ACCENT_PURPLE),
        FileKind::Archive => Style::new().fg(ACCENT_RED),
        FileKind::Other => dim(),
    };
    if hidden {
        base.add_modifier(Modifier::DIM)
    } else {
        base
    }
}

/// The style for the selected tree row of `kind`.
///
/// The cursor brightens the row's own colour rather than only bolding it: a
/// directory's base style is already bold, so bold alone left the one row the
/// reader is looking at visually unchanged. A hidden row stays dimmed under
/// the cursor, because being hidden is a fact about the file rather than about
/// where the cursor is; the lift is measured against the row's own unselected
/// colour, so a dimmed row still brightens relative to itself.
#[must_use]
pub(crate) fn tree_row_selected_style(kind: FileKind, hidden: bool) -> Style {
    let base = tree_row_style(kind, hidden);
    let Some(foreground) = base.fg else {
        return selected_row_background();
    };
    base.fg(oklab::lighten(foreground, SELECTION_LIFT))
        .bg(SELECTED_BG)
        .add_modifier(Modifier::BOLD)
}

/// The tree sub-view's header: ` BRAIN · tree · projects · 42 items`.
#[must_use]
pub fn tree_header_line(scope: &str, count: usize) -> Line<'static> {
    let title = Style::new().fg(ACCENT_PURPLE).add_modifier(Modifier::BOLD);
    Line::from(vec![
        Span::raw(" "),
        Span::styled("BRAIN", title),
        sep_span(),
        Span::styled(scope.to_owned(), primary_bold()),
        sep_span(),
        Span::styled(
            format!("{count} {}", if count == 1 { "item" } else { "items" }),
            dim(),
        ),
    ])
}

/// The tree sub-view's footer.
///
/// It names navigation rather than filtering, because the tree has no query
/// line. Only the four keys a reader needs to get moving fit: `hjkl` stands in
/// for the arrows it aliases, and reveal, expand and the explorer itself stay
/// discoverable through `Alt+S` and the palette.
#[must_use]
pub fn tree_footer_line() -> Line<'static> {
    let key = primary_bold();
    let lbl = dim();
    let dot = very_dim();
    Line::from(vec![
        Span::raw(" "),
        Span::styled("hjkl", key),
        Span::styled(" move", lbl),
        Span::styled("   ", dot),
        Span::styled("↵", key),
        Span::styled(" open", lbl),
        Span::styled("   ", dot),
        Span::styled(".", key),
        Span::styled(" hidden", lbl),
        Span::styled("   ", dot),
        Span::styled("esc", key),
        Span::styled(" search", lbl),
    ])
}

#[must_use]
pub fn footer_line() -> Line<'static> {
    let key = primary_bold();
    let lbl = dim();
    let dot = very_dim();
    Line::from(vec![
        Span::raw(" "),
        Span::styled("type", key),
        Span::styled(" filter", lbl),
        Span::styled("   ", dot),
        Span::styled("↑↓", key),
        Span::styled(" / ", dot),
        Span::styled("C-k C-n", key),
        Span::styled(" move", lbl),
        Span::styled("   ", dot),
        Span::styled("Enter", key),
        Span::styled(" open file", lbl),
        Span::styled("   ", dot),
        Span::styled("C-Enter", key),
        Span::styled(" reveal in Finder", lbl),
        Span::styled("   ", dot),
        Span::styled("C-p", key),
        Span::styled(" palette", lbl),
        Span::styled("   ", dot),
        Span::styled("Esc", key),
        Span::styled(" quit", lbl),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Concatenate a line's span contents back into a plain string.
    fn text_of(line: &Line<'_>) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn header_shows_scope_and_match_counts() {
        let line = header_line("search · 'rust'", 120, 7);
        let text = text_of(&line);
        assert!(text.contains("BRAIN"));
        assert!(text.contains("search · 'rust'"));
        assert!(text.contains("7 of 120"));
    }

    #[test]
    fn input_line_carries_query_and_a_cursor_cell() {
        let line = input_line("borrow");
        let text = text_of(&line);
        assert!(text.contains("borrow"));
        // A trailing reversed-space cursor cell is appended.
        let has_cursor = line
            .spans
            .iter()
            .any(|s| s.style.add_modifier.contains(Modifier::REVERSED));
        assert!(has_cursor);
    }

    #[test]
    fn section_header_shows_label_and_count() {
        let text = text_of(&section_header_line("Projects", 12));
        assert!(text.contains("Projects"));
        assert!(text.contains("12"));
    }

    #[test]
    fn empty_line_differs_for_empty_vs_no_match() {
        assert_eq!(
            text_of(&empty_line(true)),
            "  No entries found in this workspace."
        );
        assert!(text_of(&empty_line(false)).contains("No matches"));
    }

    #[test]
    fn entry_line_preserves_the_full_display_text() {
        let display = "~/brain/projects/ann-afloat/plan.md";
        let line = entry_line(display, &BTreeSet::new(), false);
        let text = text_of(&line);
        assert!(text.ends_with(display), "got: {text}");
    }

    #[test]
    fn highlighted_bytes_get_the_match_color() {
        let display = "afloat";
        // Highlight the first two bytes ('a','f').
        let hl: BTreeSet<usize> = [0usize, 1].into_iter().collect();
        let line = entry_line(display, &hl, false);
        // Find a span whose text is the highlighted run and confirm its fg.
        let highlighted = line
            .spans
            .iter()
            .find(|s| s.content.as_ref() == "af")
            .expect("the highlighted run should be coalesced into one span");
        assert_eq!(highlighted.style.fg, Some(MATCH_HIGHLIGHT));
    }

    #[test]
    fn selected_entry_uses_the_selection_background() {
        let line = entry_line("note.md", &BTreeSet::new(), true);
        assert!(
            line.spans.iter().any(|s| s.style.bg == Some(SELECTED_BG)),
            "selected rows should paint the selection background"
        );
    }

    /// The first cell after the arrow, as a frame draws `display`.
    fn first_drawn_cell(display: &str, highlighted: &[usize]) -> String {
        let highlighted = highlighted.iter().copied().collect();
        let line = crate::screen_text::line(entry_line(display, &highlighted, false));
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 1)).expect("a terminal");
        terminal
            .draw(|frame| frame.render_widget(ratatui::widgets::Paragraph::new(line), frame.area()))
            .expect("a frame");
        terminal.backend().buffer()[(3, 0)].symbol().to_owned()
    }

    #[test]
    fn a_mark_is_drawn_with_its_letter_whichever_of_the_two_is_highlighted() {
        for (letter, mark) in [
            ('\u{1703}', '\u{1715}'),
            ('\u{a90a}', '\u{a953}'),
            ('\u{a98f}', '\u{a9c0}'),
        ] {
            let display = format!("{letter}{mark}X.md");
            let (on_letter, on_mark) = (0, letter.len_utf8());
            let after = on_mark + mark.len_utf8();
            for highlighted in [
                &[on_letter][..],
                &[on_mark],
                &[on_letter, on_mark],
                &[after],
                &[],
            ] {
                assert_eq!(
                    first_drawn_cell(&display, highlighted),
                    format!("{letter}{mark}"),
                    "{highlighted:?}"
                );
            }
        }
    }

    /// A file name can hold a tab, which has no width to ask ratatui for. This
    /// can fail only in a debug build, where ratatui asserts that none is asked.
    #[test]
    fn a_tab_in_a_highlighted_name_is_not_measured() {
        assert!(text_of(&entry_line("a\tb", &BTreeSet::new(), false)).ends_with("a\tb"));
    }

    /// Every kind, so a new variant cannot be added without deciding its hue.
    const EVERY_KIND: [FileKind; 8] = [
        FileKind::ParentRow,
        FileKind::Directory,
        FileKind::Runnable,
        FileKind::Note,
        FileKind::Data,
        FileKind::Rendered,
        FileKind::Archive,
        FileKind::Other,
    ];

    #[test]
    fn every_tree_row_kind_gets_its_own_colour() {
        let colours: std::collections::HashSet<Option<Color>> = EVERY_KIND
            .into_iter()
            .map(|kind| tree_row_style(kind, false).fg)
            .collect();

        assert_eq!(
            colours.len(),
            EVERY_KIND.len(),
            "two kinds sharing a hue would make the colouring say less than it claims"
        );
    }

    #[test]
    fn a_hidden_row_keeps_its_kind_colour_and_only_gains_dimming() {
        for kind in EVERY_KIND {
            let plain = tree_row_style(kind, false);
            let hidden = tree_row_style(kind, true);

            assert_eq!(hidden.fg, plain.fg, "{kind:?} changed hue when hidden");
            assert!(
                hidden.add_modifier.contains(Modifier::DIM),
                "{kind:?} was not dimmed when hidden"
            );
            assert!(
                !plain.add_modifier.contains(Modifier::DIM),
                "{kind:?} was dimmed while visible"
            );
        }
    }

    #[test]
    fn a_directory_is_bold_whether_or_not_it_is_hidden() {
        assert!(
            tree_row_style(FileKind::Directory, false)
                .add_modifier
                .contains(Modifier::BOLD)
        );
        assert!(
            tree_row_style(FileKind::Directory, true)
                .add_modifier
                .contains(Modifier::BOLD),
            "dimming a hidden directory must not cost it its weight"
        );
    }

    #[test]
    fn the_no_selection_fallback_names_no_foreground() {
        let style = selected_row_background();

        assert_eq!(
            style.fg, None,
            "with no kind to work from, a colour here would repaint whatever row \
             the widget picked"
        );
        assert_eq!(style.bg, Some(SELECTED_BG));
        assert!(style.add_modifier.contains(Modifier::BOLD));
    }

    /// The perceived lightness of a style's foreground.
    fn lightness_of(style: Style) -> f64 {
        oklab::to_oklab(style.fg.expect("every kind names a foreground"))
            .expect("the palette is all RGB")
            .lightness
    }

    #[test]
    fn the_cursor_brightens_every_kind_of_row() {
        for kind in EVERY_KIND {
            let plain = tree_row_style(kind, false);
            let selected = tree_row_selected_style(kind, false);

            assert!(
                lightness_of(selected) > lightness_of(plain),
                "{kind:?} was not brightened: {} -> {}",
                lightness_of(plain),
                lightness_of(selected)
            );
        }
    }

    #[test]
    fn a_selected_directory_differs_from_an_unselected_one_in_colour() {
        // The whole point of the change: a directory is bold either way, so
        // bold was doing nothing to say where the cursor was.
        let plain = tree_row_style(FileKind::Directory, false);
        let selected = tree_row_selected_style(FileKind::Directory, false);

        assert_eq!(plain.fg, Some(ACCENT_CYAN));
        assert_ne!(
            selected.fg, plain.fg,
            "a highlighted directory must not look like an unhighlighted one"
        );
        assert!(plain.add_modifier.contains(Modifier::BOLD));
        assert!(selected.add_modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn a_selected_row_carries_the_selection_background_and_bold() {
        for kind in EVERY_KIND {
            let selected = tree_row_selected_style(kind, false);

            assert_eq!(selected.bg, Some(SELECTED_BG), "{kind:?}");
            assert!(selected.add_modifier.contains(Modifier::BOLD), "{kind:?}");
        }
    }

    #[test]
    fn a_hidden_row_stays_dimmed_under_the_cursor() {
        // Hiddenness describes the file, not the cursor. Dropping the dimming
        // on highlight would make a dotted row you are about to act on look
        // like an ordinary one — the one moment it matters most that it does
        // not. The lift is measured from the row's own dimmed colour, so it
        // still brightens relative to itself.
        for kind in EVERY_KIND {
            let hidden = tree_row_selected_style(kind, true);

            assert!(
                hidden.add_modifier.contains(Modifier::DIM),
                "{kind:?} lost its dimming when highlighted"
            );
            assert!(
                lightness_of(hidden) > lightness_of(tree_row_style(kind, true)),
                "{kind:?} was not brightened while hidden"
            );
        }
    }

    #[test]
    fn the_tree_header_pluralises_its_item_count() {
        let one = tree_header_line("tree · projects", 1);
        assert!(
            one.spans.iter().any(|span| span.content == "1 item"),
            "{one:?}"
        );
        let many = tree_header_line("tree · projects", 42);
        assert!(
            many.spans.iter().any(|span| span.content == "42 items"),
            "{many:?}"
        );
    }
}
