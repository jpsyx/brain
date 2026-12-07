//! Picker state and pure key handling for the interactive log browser.

use super::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, LogFileEntry, NaiveDate, PathBuf, format_size,
    format_time_range, matches_query,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Browse,
    Filter,
    Details,
}

/// A side effect the event loop must perform for the pure key handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Effect {
    None,
    Quit,
    Copy(PathBuf),
    Open(PathBuf),
}

/// All browser state. Key handling is pure apart from the returned
/// [`Effect`], so navigation and filtering test without a terminal.
#[derive(Debug)]
pub(super) struct PickerState {
    pub(super) entries: Vec<LogFileEntry>,
    pub(super) query: String,
    pub(super) selected: usize,
    pub(super) mode: Mode,
    pub(super) status: Option<String>,
    pub(super) today: NaiveDate,
}

impl PickerState {
    pub(super) fn new(entries: Vec<LogFileEntry>, start_in_filter: bool, today: NaiveDate) -> Self {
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

    pub(super) fn filtered(&self) -> Vec<&LogFileEntry> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_owned).collect();
        self.entries
            .iter()
            .filter(|entry| words.is_empty() || matches_query(entry, &words, self.today))
            .collect()
    }

    pub(super) fn selected_entry(&self) -> Option<LogFileEntry> {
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

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Effect {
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
