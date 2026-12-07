//! State for the overlay modals the shell can raise over its panels: the
//! confirm dialog (with its intent/kind/choice enums),
//! the brain-input composer, the transient flash line, the help scroller, and
//! the link picker. The `App` shell state itself lives in the `tui` root.
//!
//! Fields are `pub(super)` (visible to `tui` and its submodules) so the
//! per-modal key handlers, constructors, and draw code — all under `tui` —
//! can reach them, without widening the surface to the whole crate.

use std::path::Path;

use ratatui::style::Color;

use crate::logging::SessionLogFile;
use crate::logging::index::LogFileEntry;
use crate::tasks::task::AssignmentUser;
use crate::tui::links::Link;

/// Visual intent of a confirm modal — drives the accent (border, title,
/// focused button) and so signals whether the action is constructive or
/// destructive. `Success` is green (e.g. mark-complete), `Danger` is red
/// (e.g. remove).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ConfirmIntent {
    Success,
    Danger,
}

impl ConfirmIntent {
    /// Accent color for the modal chrome.
    pub(crate) const fn accent(self) -> Color {
        match self {
            // Green — the same accent used for success flashes.
            Self::Success => Color::Rgb(158, 206, 106),
            // Pink-red — destructive.
            Self::Danger => Color::Rgb(247, 118, 142),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ConfirmKind {
    MarkComplete,
    /// Triggered when Ctrl+A finds no agenda for today (the `agenda`
    /// helper exited non-zero). Yes path spawns the brain panel with a
    /// "generate today's agenda" prompt.
    GenerateAgenda,
    /// Triggered at tasks-shell startup when the configured daily-triage habit
    /// has not been completed today. Yes path spawns the brain panel
    /// with a `/triage` prompt; the Skip path marks today's triage habit done
    /// deterministically in-process, no agent (see [`ConfirmChoice::Skip`]).
    RunTriage,
}

/// A button in the confirm modal. Every modal has `Yes` / `No`; only the
/// [`ConfirmKind::RunTriage`] modal additionally offers `Skip`, which marks
/// today's Morning Triage habit done deterministically in-process (native
/// completion, no agent) rather than running a pass. See `App::skip_triage`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ConfirmChoice {
    Yes,
    No,
    Skip,
}

/// State for the confirmation modal. Most modals are Yes/No; the
/// daily-triage modal also offers Skip (see [`ConfirmState::choices`]).
/// Bound to a specific task at open time so subsequent navigation can't
/// change what the confirmation actually operates on.
pub(crate) struct ConfirmState {
    /// Which action this confirmation gates. Determines what runs on Yes.
    pub(super) kind: ConfirmKind,
    /// Whether this confirmation is constructive (`Success`, green) or
    /// destructive (`Danger`, red). Drives the modal accent.
    pub(super) intent: ConfirmIntent,
    /// Modal title (rendered in the block border), e.g. "Confirm" or
    /// "Remove T123".
    pub(super) title: String,
    /// Body line shown above the buttons, e.g. "Mark T123 as complete?".
    pub(super) prompt: String,
    /// Task ID this confirmation operates on. Captured at construction.
    pub(super) task_id: String,
    pub(crate) completion: Option<(crate::tasks::removal::model::Identity, chrono::NaiveDate)>,
    /// Task name, shown in a dimmer second line so the user can sanity-
    /// check what they're about to mutate without context-switching to
    /// the list behind the modal.
    pub(super) task_label: String,
    /// Which button is currently focused. Defaults to `Yes` since the user
    /// explicitly invoked the action — they want to confirm, not back out,
    /// in the common case. Movement is constrained to `self.choices()`.
    pub(super) focus: ConfirmChoice,
}

/// State for the brain-input modal. The buffer is the raw user text; when
/// `about_task` is set, the message that's actually sent to `brain msg`
/// is prefixed with "This message is about <ID>: " so the brain agent
/// has clear context on which task the user is asking about. `task_label`
/// is set in lockstep with `about_task` and is shown as a dim subtitle
/// in the modal so the user can sanity-check the target.
pub(crate) struct BrainInputState {
    pub(super) buffer: String,
    pub(super) about_task: Option<String>,
    pub(super) task_label: Option<String>,
}

/// State for the capture-note input modal. `timestamp` is captured when the
/// modal opens, so the title an empty submission gets is exactly the one the
/// hint under the input line promised — however long the user deliberates.
pub(crate) struct CaptureNoteState {
    pub(super) buffer: String,
    pub(super) timestamp: String,
    pub(super) error: Option<String>,
}

pub(crate) struct ManualSessionRenameState {
    pub(super) buffer: String,
    pub(super) error: Option<String>,
    pub(super) target: crate::tui::model::SessionTabId,
    pub(super) original_title: String,
}

pub(crate) struct SessionRenamePickerState {
    pub(super) rows: Vec<crate::tui::state::SessionRenameEntry>,
    pub(super) selected: usize,
}

pub(crate) struct SessionClosePickerState {
    pub(super) rows: Vec<crate::tui::state::SessionCloseEntry>,
    pub(super) selected: usize,
}

pub(crate) enum FlashKind {
    Info(String),
    Error(String),
}

/// State for the keyboard-shortcuts help modal (opened with `?`). Just a
/// scroll offset — the content is rendered straight off `shortcuts::ALL`.
pub(crate) struct HelpState {
    pub(crate) scroll: u16,
}

/// State for the live sync-log modal (palette: "Show sync status").
///
/// Holds only the scroll position; the body is re-read from the running sync's
/// `current.log` on every frame, so the modal tails a sync in progress instead
/// of showing a snapshot. When no sync is running it says exactly that — an
/// earlier run's transcript is deliberately not offered.
pub(crate) struct SyncLogState {
    pub(crate) scroll: u16,
}

/// State for the link-picker modal. Opened by the Ctrl+O "open" action (or
/// the "open link" palette command) when an entry resolves to more than
/// one openable link — the Linear issue plus one or more URLs in its notes.
/// A single link bypasses the modal and opens directly. Bound to the task's
/// id at open time so later navigation can't change what it operates on.
pub(crate) struct LinkPickerState {
    /// The task whose links these are; shown in the modal title.
    pub(super) task_id: String,
    /// Openable links, Linear first (see `task_links`). Always ≥ 2 when the
    /// modal is shown.
    pub(super) links: Vec<Link>,
    /// Highlighted row.
    pub(super) selected: usize,
}

/// State for the shared-workspace assignee filter picker. The first row is
/// always "All assignees"; portable workspace members follow in registry
/// order.
pub(crate) struct AssigneeFilterState {
    pub(super) users: Vec<AssignmentUser>,
    pub(super) selected: usize,
}

/// Honest outcome of copying one log path to the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LogCopyStatus {
    Copied { detail: String },
    Failed { reason: String },
}

impl LogCopyStatus {
    /// Copy `path` with the smart clipboard and keep the honest outcome.
    pub(crate) fn for_path(path: &Path) -> Self {
        match crate::clipboard::copy_path(path) {
            Ok(report) => Self::Copied {
                detail: report.detail,
            },
            Err(error) => Self::Failed {
                reason: format!("{error:#}"),
            },
        }
    }

    /// The one-line status the modal shows for this outcome.
    pub(crate) fn line(&self) -> String {
        match self {
            Self::Copied { detail } => format!("Copied via {detail}"),
            Self::Failed { reason } => format!("Could not copy: {reason}"),
        }
    }
}

/// State for the Copy-current-log-path modal: every file this session owns,
/// with the file still being written selected by default.
pub(crate) struct LogPathModalState {
    pub(crate) files: Vec<SessionLogFile>,
    pub(crate) selected: usize,
    pub(crate) copy_status: LogCopyStatus,
    pub(crate) feedback: Option<String>,
}

impl LogPathModalState {
    pub(crate) fn new(mut files: Vec<SessionLogFile>, copy_status: LogCopyStatus) -> Self {
        files.sort_by(|left, right| {
            right
                .is_current
                .cmp(&left.is_current)
                .then_with(|| right.started_at.cmp(&left.started_at))
        });
        let selected = files.iter().position(|file| file.is_current).unwrap_or(0);
        Self {
            files,
            selected,
            copy_status,
            feedback: None,
        }
    }

    pub(crate) fn files(&self) -> &[SessionLogFile] {
        &self.files
    }

    pub(crate) const fn selected(&self) -> usize {
        self.selected
    }

    pub(crate) const fn copy_status(&self) -> &LogCopyStatus {
        &self.copy_status
    }

    pub(crate) fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    pub(crate) fn selected_file(&self) -> Option<&SessionLogFile> {
        self.files.get(self.selected)
    }

    pub(crate) fn selected_path(&self) -> Option<&Path> {
        self.selected_file().map(|file| file.path.as_path())
    }

    pub(crate) const fn move_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub(crate) fn move_down(&mut self) {
        self.selected = (self.selected + 1).min(self.files.len().saturating_sub(1));
    }

    pub(crate) const fn jump_first(&mut self) {
        self.selected = 0;
    }

    pub(crate) fn jump_last(&mut self) {
        self.selected = self.files.len().saturating_sub(1);
    }

    /// Jump straight to the 1-based row `row_number`, when it exists.
    pub(crate) fn select_number(&mut self, row_number: usize) -> bool {
        if row_number >= 1 && row_number <= self.files.len() {
            self.selected = row_number - 1;
            true
        } else {
            false
        }
    }
}

/// State for the Search-brain-logs modal: every discovered log file behind a
/// live multi-word filter.
pub(crate) struct LogSearchState {
    pub(crate) query: String,
    pub(crate) entries: Vec<LogFileEntry>,
    pub(crate) selected: usize,
    pub(crate) feedback: Option<String>,
}

impl LogSearchState {
    pub(crate) fn new(entries: Vec<LogFileEntry>) -> Self {
        Self {
            query: String::new(),
            entries,
            selected: 0,
            feedback: None,
        }
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn entries(&self) -> &[LogFileEntry] {
        &self.entries
    }

    /// The entries the current query keeps, in discovery order.
    pub(crate) fn filtered_entries(&self) -> Vec<&LogFileEntry> {
        let words: Vec<String> = self.query.split_whitespace().map(str::to_owned).collect();
        let today = chrono::Local::now().date_naive();
        self.entries
            .iter()
            .filter(|entry| crate::logging::index::matches_query(entry, &words, today))
            .collect()
    }

    pub(crate) const fn selected(&self) -> usize {
        self.selected
    }

    pub(crate) fn selected_entry(&self) -> Option<&LogFileEntry> {
        self.filtered_entries().into_iter().nth(self.selected)
    }

    pub(crate) fn selected_path(&self) -> Option<&Path> {
        self.selected_entry().map(|entry| entry.path.as_path())
    }

    pub(crate) fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    pub(crate) fn push_char(&mut self, character: char) {
        self.query.push(character);
        self.selected = 0;
        self.feedback = None;
    }

    pub(crate) fn pop_char(&mut self) {
        self.query.pop();
        self.selected = 0;
        self.feedback = None;
    }

    pub(crate) fn clear_query(&mut self) {
        self.query.clear();
        self.selected = 0;
        self.feedback = None;
    }

    /// Delete the last word, like readline's `Ctrl+W`.
    pub(crate) fn delete_word(&mut self) {
        while self.query.chars().last().is_some_and(char::is_whitespace) {
            self.query.pop();
        }
        while self
            .query
            .chars()
            .last()
            .is_some_and(|character| !character.is_whitespace())
        {
            self.query.pop();
        }
        self.selected = 0;
        self.feedback = None;
    }

    pub(crate) const fn move_up(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub(crate) fn move_down(&mut self) {
        let last = self.filtered_entries().len().saturating_sub(1);
        self.selected = (self.selected + 1).min(last);
    }

    pub(crate) const fn page_up(&mut self) {
        self.selected = self.selected.saturating_sub(10);
    }

    pub(crate) fn page_down(&mut self) {
        let last = self.filtered_entries().len().saturating_sub(1);
        self.selected = (self.selected + 10).min(last);
    }
}
