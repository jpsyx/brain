//! The interactive log browser for unfiltered `brain logs` runs.
//!
//! Renders on `/dev/tty` so stdout is never claimed, and always restores
//! the terminal on the way out.

use std::fs::File;
use std::path::PathBuf;

use anyhow::{Context as _, Result};
use chrono::{Local, NaiveDate};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};

use crate::logging::index::{LogFileEntry, matches_query};

use super::list::{format_size, format_time_range};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Browse,
    Filter,
    Details,
}

/// A side effect the event loop must perform for the pure key handler.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Effect {
    None,
    Quit,
    Copy(PathBuf),
    Open(PathBuf),
}

/// All browser state. Key handling is pure apart from the returned
/// [`Effect`], so navigation and filtering test without a terminal.
#[derive(Debug)]
struct PickerState {
    entries: Vec<LogFileEntry>,
    query: String,
    selected: usize,
    mode: Mode,
    status: Option<String>,
    today: NaiveDate,
}

impl PickerState {
    fn new(entries: Vec<LogFileEntry>, start_in_filter: bool, today: NaiveDate) -> Self {
        Self {
            entries,
            query: String::new(),
            selected: 0,
            mode: if start_in_filter {
                Mode::Filter
            } else {
                Mode::Browse
            },
            status: None,
            today,
        }
    }

    fn filtered(&self) -> Vec<&LogFileEntry> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_owned).collect();
        self.entries
            .iter()
            .filter(|entry| words.is_empty() || matches_query(entry, &words, self.today))
            .collect()
    }

    fn selected_entry(&self) -> Option<LogFileEntry> {
        let filtered = self.filtered();
        filtered
            .get(self.selected.min(filtered.len().saturating_sub(1)))
            .map(|entry| (*entry).clone())
    }

    fn move_next(&mut self) {
        let len = self.filtered().len();
        if len > 0 {
            self.selected = (self.selected + 1) % len;
        }
    }

    fn move_prev(&mut self) {
        let len = self.filtered().len();
        if len > 0 {
            self.selected = (self.selected + len - 1) % len;
        }
    }

    fn move_first(&mut self) {
        self.selected = 0;
    }

    fn move_last(&mut self) {
        let len = self.filtered().len();
        self.selected = len.saturating_sub(1);
    }

    fn handle_key(&mut self, key: KeyEvent) -> Effect {
        if key.kind == KeyEventKind::Release {
            return Effect::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(key.code, KeyCode::Char('c' | 'C')) {
            return Effect::Quit;
        }
        match self.mode {
            Mode::Browse => self.handle_browse(key, ctrl),
            Mode::Filter => self.handle_filter(key, ctrl),
            Mode::Details => self.handle_details(key, ctrl),
        }
    }

    fn handle_browse(&mut self, key: KeyEvent, ctrl: bool) -> Effect {
        if ctrl {
            return Effect::None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.move_prev(),
            KeyCode::Down | KeyCode::Char('j') => self.move_next(),
            KeyCode::Char('g') => self.move_first(),
            KeyCode::Char('G') => self.move_last(),
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Enter if self.selected_entry().is_some() => {
                self.mode = Mode::Details;
            }
            KeyCode::Char('c') => {
                return self
                    .selected_entry()
                    .map_or(Effect::None, |entry| Effect::Copy(entry.path));
            }
            KeyCode::Char('o') => {
                return self
                    .selected_entry()
                    .map_or(Effect::None, |entry| Effect::Open(entry.path));
            }
            KeyCode::Char('q') | KeyCode::Esc => return Effect::Quit,
            _ => {}
        }
        Effect::None
    }

    fn handle_filter(&mut self, key: KeyEvent, ctrl: bool) -> Effect {
        if ctrl && matches!(key.code, KeyCode::Char('u' | 'U')) {
            self.query.clear();
            self.selected = 0;
            return Effect::None;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.mode = Mode::Browse,
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Up => self.move_prev(),
            KeyCode::Down => self.move_next(),
            KeyCode::Char(ch) if !ctrl => {
                self.query.push(ch);
                self.selected = 0;
            }
            _ => {}
        }
        Effect::None
    }

    fn handle_details(&mut self, key: KeyEvent, ctrl: bool) -> Effect {
        if ctrl {
            return Effect::None;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Enter => self.mode = Mode::Browse,
            KeyCode::Char('q') => return Effect::Quit,
            KeyCode::Up | KeyCode::Char('k') => self.move_prev(),
            KeyCode::Down | KeyCode::Char('j') => self.move_next(),
            KeyCode::Char('g') => self.move_first(),
            KeyCode::Char('G') => self.move_last(),
            KeyCode::Char('c') => {
                return self
                    .selected_entry()
                    .map_or(Effect::None, |entry| Effect::Copy(entry.path));
            }
            KeyCode::Char('o') => {
                return self
                    .selected_entry()
                    .map_or(Effect::None, |entry| Effect::Open(entry.path));
            }
            _ => {}
        }
        Effect::None
    }
}

/// The full metadata block the details view shows for one log.
#[must_use]
pub(crate) fn details_text(entry: &LogFileEntry) -> String {
    let pid = entry
        .pid
        .map_or_else(|| "unknown".to_owned(), |pid| pid.to_string());
    let ended = entry.ended_at.map_or_else(
        || "now (active)".to_owned(),
        |ended| ended.format("%Y-%m-%d %H:%M:%S").to_string(),
    );
    format!(
        "Path:      {}\nDate:      {}\nStarted:   {}\nEnded:     {}\nTime:      {}\nRole:      {}\nWorkspace: {}\nPID:       {}\nSize:      {}\nActive:    {}",
        entry.path.display(),
        entry.date.format("%Y-%m-%d"),
        entry.started_at.format("%Y-%m-%d %H:%M:%S"),
        ended,
        format_time_range(entry),
        entry.role.as_str(),
        entry.workspace,
        pid,
        format_size(entry.size_bytes),
        if entry.active { "yes" } else { "no" },
    )
}

/// Open the browser over `entries`. `start_in_filter` focuses the live
/// filter input immediately (the `brain logs search` form).
pub fn run(entries: Vec<LogFileEntry>, start_in_filter: bool) -> Result<()> {
    enable_raw_mode().context("enable terminal raw mode for the log browser")?;
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty");
    let mut tty = match tty {
        Ok(tty) => tty,
        Err(error) => {
            let _ = disable_raw_mode();
            return Err(error).context("open /dev/tty for the log browser");
        }
    };
    if let Err(error) = execute!(tty, EnterAlternateScreen) {
        let _ = disable_raw_mode();
        return Err(error).context("enter the log browser screen");
    }
    let backend_file = tty.try_clone().context("clone /dev/tty for rendering")?;
    let mut terminal = Terminal::new(CrosstermBackend::new(backend_file))
        .context("create the log browser terminal")?;
    let mut state = PickerState::new(entries, start_in_filter, Local::now().date_naive());
    let loop_result = run_loop(&mut terminal, &mut state);
    let _ = disable_raw_mode();
    let _ = execute!(tty, LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    loop_result
}

fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<File>>,
    state: &mut PickerState,
) -> Result<()> {
    loop {
        terminal
            .draw(|frame| draw(frame, state))
            .context("draw the log browser")?;
        let Event::Key(key) = crossterm::event::read().context("read a log browser key")? else {
            continue;
        };
        match state.handle_key(key) {
            Effect::None => {}
            Effect::Quit => return Ok(()),
            Effect::Copy(path) => {
                state.status = Some(match crate::clipboard::copy_path(&path) {
                    Ok(report) => {
                        format!("✓ Copied {} via {}", path.display(), report.detail)
                    }
                    Err(error) => format!(
                        "❌ Could not copy log path: {}",
                        crate::logging::format_error_chain(error.as_ref())
                    ),
                });
            }
            Effect::Open(path) => {
                state.status = Some(match crate::open_target::open_text_file(&path) {
                    Ok(()) => format!("✓ Opened {}", path.display()),
                    Err(error) => format!(
                        "❌ Could not open log file: {}",
                        crate::logging::format_error_chain(error.as_ref())
                    ),
                });
            }
        }
    }
}

fn draw(frame: &mut ratatui::Frame<'_>, state: &PickerState) {
    let areas = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(3),
    ])
    .split(frame.area());

    let filtered = state.filtered();
    let title = format!("Brain logs ({}/{})", filtered.len(), state.entries.len());
    let filter_line = if state.mode == Mode::Filter || !state.query.is_empty() {
        Line::from(vec![
            Span::styled("/", Style::default().fg(Color::LightCyan)),
            Span::raw(state.query.clone()),
            Span::styled(
                if state.mode == Mode::Filter { "_" } else { "" },
                Style::default().fg(Color::LightGreen),
            ),
        ])
    } else {
        Line::from("Press / to filter by date, role, workspace, filename, or pid")
    };
    frame.render_widget(
        Paragraph::new(filter_line).block(Block::default().borders(Borders::ALL).title(title)),
        areas[0],
    );

    if state.mode == Mode::Details {
        let text = state.selected_entry().map_or_else(
            || "No log selected.".to_owned(),
            |entry| details_text(&entry),
        );
        frame.render_widget(
            Paragraph::new(text)
                .block(Block::default().borders(Borders::ALL).title("Log details"))
                .wrap(Wrap { trim: false }),
            areas[1],
        );
    } else {
        let items: Vec<ListItem<'_>> = filtered
            .iter()
            .map(|entry| {
                ListItem::new(Line::from(format!(
                    "{}  {}  {:<9} {:<16} {:>9}  {}",
                    entry.date.format("%Y-%m-%d"),
                    format_time_range(entry),
                    entry.role.as_str(),
                    entry.workspace,
                    format_size(entry.size_bytes),
                    entry.path.display()
                )))
            })
            .collect();
        let list = List::new(items)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title("Date  Time Range  Role  Workspace  Size  Path"),
            )
            .highlight_style(
                Style::default()
                    .fg(Color::LightGreen)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("> ");
        let mut list_state = ListState::default();
        if !filtered.is_empty() {
            list_state.select(Some(state.selected.min(filtered.len() - 1)));
        }
        frame.render_stateful_widget(list, areas[1], &mut list_state);
    }

    let hints = match state.mode {
        Mode::Browse => {
            "↑/↓ j/k move · g/G first/last · / filter · Enter details · c copy path · o open · q quit"
        }
        Mode::Filter => {
            "Type to filter · ↑/↓ move · Enter done · Esc done · Ctrl+U clear · Ctrl+C quit"
        }
        Mode::Details => "↑/↓ j/k move · c copy path · o open · Esc back · q quit",
    };
    let footer = state.status.as_deref().unwrap_or(hints);
    frame.render_widget(
        Paragraph::new(footer).block(Block::default().borders(Borders::ALL)),
        areas[2],
    );
}

#[cfg(test)]
mod tests {
    use chrono::{Local, NaiveDate, TimeZone as _};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::*;
    use crate::logging::ProcessRole;

    fn entry(name: &str, role: ProcessRole, workspace: &str, hour: u32) -> LogFileEntry {
        let started = Local
            .with_ymd_and_hms(2026, 12, 6, hour, 0, 0)
            .single()
            .expect("local time");
        LogFileEntry {
            path: PathBuf::from(format!("/logs/{name}")),
            date: started.date_naive(),
            started_at: started,
            ended_at: Some(started),
            active: false,
            role,
            workspace: workspace.to_owned(),
            pid: Some(111),
            size_bytes: 42,
        }
    }

    fn state(start_in_filter: bool) -> PickerState {
        PickerState::new(
            vec![
                entry("a.log", ProcessRole::Tui, "brain", 9),
                entry("b.log", ProcessRole::Server, "family", 10),
                entry("c.log", ProcessRole::Cli, "brain", 11),
            ],
            start_in_filter,
            NaiveDate::from_ymd_opt(2026, 12, 6).expect("date"),
        )
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn navigation_wraps_and_jumps_to_the_ends() {
        let mut picker = state(false);
        picker.handle_key(key(KeyCode::Char('k')));
        assert_eq!(
            picker.selected, 2,
            "up from the first row wraps to the last"
        );
        picker.handle_key(key(KeyCode::Char('j')));
        assert_eq!(
            picker.selected, 0,
            "down from the last row wraps to the first"
        );
        picker.handle_key(key(KeyCode::Down));
        assert_eq!(picker.selected, 1);
        picker.handle_key(key(KeyCode::Char('G')));
        assert_eq!(picker.selected, 2);
        picker.handle_key(key(KeyCode::Char('g')));
        assert_eq!(picker.selected, 0);
    }

    #[test]
    fn search_starts_filtering_and_letters_type_instead_of_acting() {
        let mut picker = state(true);
        assert_eq!(picker.mode, Mode::Filter);
        for ch in "server".chars() {
            assert_eq!(picker.handle_key(key(KeyCode::Char(ch))), Effect::None);
        }
        assert_eq!(picker.query, "server");
        let filtered = picker.filtered();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].role, ProcessRole::Server);
        // `j` is text while filtering, never a navigation or quit key.
        picker.handle_key(key(KeyCode::Backspace));
        assert_eq!(picker.query, "serve");
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.mode, Mode::Browse);
    }

    #[test]
    fn enter_shows_details_and_copy_open_quit_return_effects() {
        let mut picker = state(false);
        picker.handle_key(key(KeyCode::Enter));
        assert_eq!(picker.mode, Mode::Details);
        let first = PathBuf::from("/logs/a.log");
        assert_eq!(
            picker.handle_key(key(KeyCode::Char('c'))),
            Effect::Copy(first.clone())
        );
        assert_eq!(
            picker.handle_key(key(KeyCode::Char('o'))),
            Effect::Open(first)
        );
        picker.handle_key(key(KeyCode::Esc));
        assert_eq!(picker.mode, Mode::Browse);
        assert_eq!(picker.handle_key(key(KeyCode::Char('q'))), Effect::Quit);
        assert_eq!(
            picker.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Effect::Quit
        );
        let details = details_text(&entry("a.log", ProcessRole::Tui, "brain", 9));
        assert!(details.contains("Path:      /logs/a.log"), "{details}");
        assert!(details.contains("Role:      tui"), "{details}");
    }
}
