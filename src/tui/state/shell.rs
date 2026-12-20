use std::path::{Path, PathBuf};

use crossterm::event::KeyCode;
use ratatui::{Frame, layout::Rect};

use crate::entry::Entry;
use crate::main_view::{Dir, MainView, StartupDestination};
use crate::state::PanelSide;
use crate::tui::logs_view::LogsView;
use crate::tui::model::{BrainTab, Panel, SessionHandle};

pub(crate) mod selection;
mod tree;

pub(crate) struct ShellState {
    main_view: MainView,
    focus: Panel,
    panel_side: PanelSide,
    brain_rect: Option<Rect>,
    last_terminal_area: Option<Rect>,
    search: crate::picker::App,
    brain_dir_view: BrainDirView,
    tree: crate::tree::TreeView,
    logs_view: Option<LogsView>,
    brain_selection: selection::SelectionState,
    navigation_revision: u64,
    /// Set by the palette's "Quit brain" row. The event loop reads and clears
    /// it after every keystroke, so a command leaves the shell through the same
    /// door as the `Ctrl+Q` chord.
    quit_requested: bool,
    /// Set by the palette's "Restart brain" row. Checked after every keystroke
    /// and waits for pending task mutations before shutting down and execing
    /// the updated binary.
    restart_requested: bool,
}

/// The brain-directory main view's effect enum, covering **both** sub-views
/// (fuzzy search and the directory tree). `Open`/`Reveal`/`Quit`/
/// `OpenPalette`/`Refresh` are shared rather than duplicated into a parallel
/// `TreeEffect`, since both sub-views act on the same picked path and the
/// same app-level actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BrainDirEffect {
    None,
    Quit,
    Open(PathBuf),
    Reveal(PathBuf),
    OpenPalette,
    ConfirmPdf(PathBuf),
    Refresh,
    ConfirmDelete(PathBuf),
    /// Switch to the tree sub-view, rooted at the current scope and opened on
    /// this path.
    Explore(PathBuf),
    /// Flip whether the tree shows dotted names, and re-walk for them.
    ToggleHiddenFiles,
    /// Leave the tree sub-view for the search sub-view.
    BackToSearch,
    /// Move the tree's root to this directory and rebuild.
    Reroot(PathBuf),
}

/// Which sub-view the brain-directory main view is showing.
///
/// This is an axis *inside* one main view, like the tasks view's `View`, not a
/// fourth entry in `MainView::CYCLE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BrainDirView {
    Search,
    Tree,
}

impl ShellState {
    pub(crate) fn new(
        search: crate::picker::App,
        panel_side: PanelSide,
        brain_root: &Path,
        show_hidden_files: bool,
    ) -> Self {
        let mut tree = crate::tree::TreeView::empty(brain_root);
        // Seeded from portable config, so the tree opens in the state the
        // workspace chose and the palette toggle flips the same field.
        tree.set_show_hidden(show_hidden_files);
        Self {
            main_view: MainView::Tasks,
            focus: Panel::Tasks,
            panel_side,
            brain_rect: None,
            last_terminal_area: None,
            search,
            brain_dir_view: BrainDirView::Search,
            tree,
            logs_view: None,
            brain_selection: selection::SelectionState::default(),
            navigation_revision: 0,
            quit_requested: false,
            restart_requested: false,
        }
    }

    pub(crate) const fn request_quit(&mut self) {
        self.quit_requested = true;
    }

    /// Whether a command asked to leave, clearing the request as it answers.
    pub(crate) const fn take_quit_request(&mut self) -> bool {
        let requested = self.quit_requested;
        self.quit_requested = false;
        requested
    }

    #[must_use]
    pub(crate) const fn navigation_revision(&self) -> u64 {
        self.navigation_revision
    }

    pub(crate) const fn bump_navigation_revision(&mut self) {
        self.navigation_revision = self.navigation_revision.wrapping_add(1);
    }

    /// Records a request to exit cleanly and re-exec Brain onto the installed binary.
    pub(crate) const fn request_restart(&mut self) {
        self.restart_requested = true;
    }

    /// Whether a command asked to restart Brain in place, clearing the request.
    pub(crate) const fn take_restart_request(&mut self) -> bool {
        let requested = self.restart_requested;
        self.restart_requested = false;
        requested
    }

    pub(crate) const fn main_view(&self) -> MainView {
        self.main_view
    }

    pub(crate) const fn focus(&self) -> Panel {
        self.focus
    }

    pub(crate) const fn focus_tasks(&mut self) {
        self.focus = Panel::Tasks;
        self.bump_navigation_revision();
    }

    pub(crate) const fn apply_startup_destination(&mut self, destination: StartupDestination) {
        match destination {
            StartupDestination::Tasks => {
                self.main_view = MainView::Tasks;
                self.focus = Panel::Tasks;
            }
            StartupDestination::BrainDirectory => {
                self.main_view = MainView::BrainSearch;
                self.focus = Panel::Tasks;
            }
            StartupDestination::BrainLlm => {
                self.main_view = MainView::Tasks;
                self.focus = Panel::Brain;
            }
            StartupDestination::BrainLlmEmpty => {
                self.main_view = MainView::BrainSearch;
                self.focus = Panel::Brain;
            }
        }
    }

    pub(crate) const fn panel_side(&self) -> PanelSide {
        self.panel_side
    }

    pub(crate) const fn brain_rect(&self) -> Option<Rect> {
        self.brain_rect
    }

    pub(crate) const fn record_terminal_area(&mut self, area: Rect) {
        self.last_terminal_area = Some(area);
    }

    pub(crate) const fn terminal_area(&self) -> Option<Rect> {
        self.last_terminal_area
    }

    /// Scroll the currently visible non-Tasks main view (`BrainSearch` list/tree
    /// or `Logs`) for mouse wheel (`half_page = false`) or `Alt+U`/`Alt+D`
    /// (`half_page = true`). Never mutates Tasks state.
    pub(crate) fn scroll_main_view_step(&mut self, up: bool, half_page: bool) {
        match self.main_view {
            MainView::Tasks => {}
            MainView::BrainSearch => match self.brain_dir_view {
                BrainDirView::Search => match (up, half_page) {
                    (true, false) => self.search.move_up(),
                    (false, false) => self.search.move_down(),
                    (true, true) => self.search.page_up(),
                    (false, true) => self.search.page_down(),
                },
                BrainDirView::Tree => {
                    let key = match (up, half_page) {
                        (true, false) => KeyCode::Up,
                        (false, false) => KeyCode::Down,
                        (true, true) => KeyCode::PageUp,
                        (false, true) => KeyCode::PageDown,
                    };
                    let _ = self.handle_tree_input(key, false, false);
                }
            },
            MainView::Logs => {
                let delta = match (up, half_page) {
                    (true, false) => -3,
                    (false, false) => 3,
                    (true, true) => -10,
                    (false, true) => 10,
                };
                self.scroll_logs(delta);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn search_query(&self) -> &str {
        &self.search.query
    }

    #[cfg(test)]
    pub(crate) fn search_entries(&self) -> &[Entry] {
        self.search.entries()
    }

    pub(crate) fn logs_view_mut(&mut self) -> Option<&mut LogsView> {
        self.logs_view.as_mut()
    }

    #[cfg(test)]
    pub(crate) const fn logs_view(&self) -> Option<&LogsView> {
        self.logs_view.as_ref()
    }

    pub(crate) fn replace_search_entries(&mut self, entries: &[Entry]) {
        self.search.set_entries(entries);
    }

    pub(crate) fn reload_search_entries(&mut self, entries: &[Entry]) {
        self.search.reload_entries(entries);
    }

    pub(crate) fn selected_search_path(&self) -> Option<PathBuf> {
        self.search.selected_path()
    }

    /// The highlighted brain-directory entry as palette context.
    pub(crate) fn selected_entry_context(&self) -> Option<crate::tui::palette::EntryContext> {
        self.search.selected_entry_context()
    }

    pub(crate) fn render_search(&mut self, frame: &mut Frame, area: Rect) {
        crate::picker::draw_into(frame, &mut self.search, area);
    }

    pub(crate) fn handle_search_input(
        &mut self,
        code: KeyCode,
        ctrl: bool,
        alt: bool,
    ) -> BrainDirEffect {
        match code {
            KeyCode::Esc => BrainDirEffect::Quit,
            KeyCode::Char('c') if ctrl => BrainDirEffect::Quit,
            KeyCode::Enter => self
                .search
                .selected_path()
                .map_or(BrainDirEffect::None, |path| {
                    if alt {
                        BrainDirEffect::Explore(path)
                    } else if ctrl {
                        BrainDirEffect::Reveal(path)
                    } else {
                        BrainDirEffect::Open(path)
                    }
                }),
            KeyCode::Char('p') if ctrl => BrainDirEffect::OpenPalette,
            // Cursor-free, so it is the same key in both sub-views: the
            // explorer at the brain root, however the query happens to be
            // filtered.
            KeyCode::Char('g') if ctrl => self
                .search
                .selected_markdown_path()
                .map_or(BrainDirEffect::None, BrainDirEffect::ConfirmPdf),
            KeyCode::Char('r') if ctrl => BrainDirEffect::Refresh,
            KeyCode::Char('d') if ctrl => self
                .search
                .selected_path()
                .map_or(BrainDirEffect::None, BrainDirEffect::ConfirmDelete),
            KeyCode::Up | KeyCode::Char('k') if code == KeyCode::Up || ctrl => {
                self.search.move_up();
                BrainDirEffect::None
            }
            KeyCode::Down | KeyCode::Char('j') if code == KeyCode::Down || ctrl => {
                self.search.move_down();
                BrainDirEffect::None
            }
            KeyCode::PageUp => {
                self.search.page_up();
                BrainDirEffect::None
            }
            KeyCode::PageDown => {
                self.search.page_down();
                BrainDirEffect::None
            }
            KeyCode::Home => {
                self.search.jump_first();
                BrainDirEffect::None
            }
            KeyCode::End => {
                self.search.jump_last();
                BrainDirEffect::None
            }
            KeyCode::Backspace => {
                self.search.pop_query();
                BrainDirEffect::None
            }
            KeyCode::Char('u') if ctrl => {
                self.search.clear_query();
                BrainDirEffect::None
            }
            KeyCode::Char('w') if ctrl => {
                self.search.delete_word();
                BrainDirEffect::None
            }
            KeyCode::Char(character) if !ctrl && !alt => {
                self.search.push_query(character);
                BrainDirEffect::None
            }
            _ => BrainDirEffect::None,
        }
    }

    pub(crate) fn cycle_main_view(&mut self, direction: Dir) {
        self.main_view = self.main_view.step(direction);
        self.bump_navigation_revision();
    }

    pub(crate) const fn show_main_view(&mut self, main_view: MainView) {
        self.main_view = main_view;
        self.bump_navigation_revision();
    }

    pub(crate) const fn focus_brain(&mut self) {
        self.focus = Panel::Brain;
        self.bump_navigation_revision();
    }

    pub(crate) fn toggle_panel_side(&mut self) {
        self.panel_side = self.panel_side.flipped();
    }

    pub(crate) const fn record_brain_rect(&mut self, area: Option<Rect>) {
        self.brain_rect = area;
    }

    pub(crate) fn show_logs(&mut self, logs: LogsView) {
        self.logs_view = Some(logs);
        self.main_view = MainView::Logs;
    }

    pub(crate) fn scroll_logs(&mut self, amount: i16) {
        if let Some(logs) = self.logs_view.as_mut() {
            logs.scroll_by(amount);
        }
    }

    pub(crate) fn scroll_logs_to_start(&mut self) {
        if let Some(logs) = self.logs_view.as_mut() {
            logs.scroll = 0;
        }
    }

    pub(crate) fn scroll_logs_to_end(&mut self) {
        if let Some(logs) = self.logs_view.as_mut() {
            logs.scroll = u16::MAX;
        }
    }

    #[must_use]
    pub(crate) fn active_brain_handle(&self, visible: &[SessionHandle]) -> Option<SessionHandle> {
        self.brain_selection.effective(visible)
    }

    #[must_use]
    pub(crate) fn active_brain_tab(&self, visible: &[SessionHandle]) -> Option<BrainTab> {
        self.active_brain_handle(visible).map(|handle| handle.tab)
    }

    #[must_use]
    pub(crate) fn active_brain_tab_index(&self, visible: &[SessionHandle]) -> Option<usize> {
        let active = self.active_brain_handle(visible)?;
        visible.iter().position(|item| *item == active)
    }

    #[cfg(test)]
    pub(crate) fn select_brain_handle(
        &mut self,
        handle: SessionHandle,
        visible: &[SessionHandle],
    ) -> bool {
        if !self.brain_selection.select(handle, visible) {
            return false;
        }
        self.focus = Panel::Brain;
        self.bump_navigation_revision();
        true
    }

    /// Select and focus a newly admitted user-requested launch WITHOUT bumping
    /// `navigation_revision` so rollback can still detect whether the user
    /// navigated while the launch was in flight.
    pub(crate) fn focus_explicit_launch(
        &mut self,
        handle: SessionHandle,
        visible: &[SessionHandle],
    ) -> bool {
        if !self.brain_selection.select(handle, visible) {
            return false;
        }
        self.focus = Panel::Brain;
        true
    }

    pub(crate) fn select_brain_tab(
        &mut self,
        requested: BrainTab,
        visible: &[SessionHandle],
    ) -> bool {
        if !self.brain_selection.select_tab(requested, visible) {
            return false;
        }
        self.focus = Panel::Brain;
        self.bump_navigation_revision();
        true
    }

    pub(crate) fn select_brain_tab_slot(
        &mut self,
        slot: usize,
        visible: &[SessionHandle],
    ) -> bool {
        if self.brain_selection.select_slot(visible, slot).is_none() {
            return false;
        }
        self.focus = Panel::Brain;
        self.bump_navigation_revision();
        true
    }

    pub(crate) fn cycle_brain_tab(&mut self, visible: &[SessionHandle], forward: bool) -> bool {
        if self.brain_selection.cycle(visible, forward).is_none() {
            return false;
        }
        self.focus = Panel::Brain;
        self.bump_navigation_revision();
        true
    }

    /// Single-transition reconciliation after any admission insertion or removal.
    /// Clears focus, selection, and brain hit rect on final removal even under a modal.
    pub(crate) fn reconcile_brain_tabs(&mut self, old: &[SessionHandle], new: &[SessionHandle]) {
        self.brain_selection.reconcile(old, new);
        if new.is_empty() {
            self.brain_selection.clear();
            self.focus = Panel::Tasks;
            self.brain_rect = None;
        }
    }

    /// Restore saved selection & focus after a failed explicit launch if the
    /// user did not navigate while the launch was in flight; otherwise repair.
    pub(crate) fn restore_after_failed_launch(
        &mut self,
        old: &[SessionHandle],
        new: &[SessionHandle],
        prev_selection: Option<SessionHandle>,
        prev_focus: Panel,
        saved_revision: u64,
    ) {
        if new.is_empty() {
            self.brain_selection.clear();
            self.focus = Panel::Tasks;
            self.brain_rect = None;
            return;
        }
        if self.navigation_revision == saved_revision {
            if let Some(prev) = prev_selection
                && new.contains(&prev)
            {
                let _ = self.brain_selection.select(prev, new);
                self.focus = prev_focus;
                return;
            }
            if prev_selection.is_none() {
                self.brain_selection.reconcile(old, new);
                self.focus = prev_focus;
                return;
            }
        }
        self.brain_selection.reconcile(old, new);
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crossterm::event::KeyCode;
    use ratatui::layout::Rect;

    use super::{BrainDirEffect, BrainDirView, ShellState};
    use crate::main_view::{Dir, MainView, StartupDestination};
    use crate::state::PanelSide;
    use crate::tui::logs_view::{LogKind, LogsView};
    use crate::tui::model::{BrainTab, Panel, SessionHandle, SessionTabId};

    const MAIN: SessionHandle = SessionHandle {
        tab: BrainTab::Main,
        generation: 1,
    };
    const SESSION: SessionTabId = SessionTabId(7);
    const SESSION_HANDLE: SessionHandle = SessionHandle {
        tab: BrainTab::Session(SESSION),
        generation: 2,
    };
    const SECOND_SESSION: SessionTabId = SessionTabId(8);
    const SECOND_HANDLE: SessionHandle = SessionHandle {
        tab: BrainTab::Session(SECOND_SESSION),
        generation: 3,
    };

    #[test]
    fn construction_owns_main_view_focus_layout_search_and_logs() {
        let mut state = ShellState::new(
            crate::picker::App::new(&[], ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        );

        assert_eq!(state.main_view(), MainView::Tasks);
        assert_eq!(state.focus(), Panel::Tasks);
        assert_eq!(state.panel_side(), PanelSide::Right);
        assert_eq!(state.brain_rect(), None);
        assert_eq!(state.active_brain_tab(&[]), None);

        state.cycle_main_view(Dir::Right);
        state.focus_brain();
        state.toggle_panel_side();
        state.record_brain_rect(Some(Rect::new(40, 0, 40, 24)));
        state.handle_search_input(KeyCode::Char('x'), false, false);
        state.show_logs(LogsView {
            kind: LogKind::Brain,
            text: "one\ntwo".to_owned(),
            scroll: 0,
        });
        state.scroll_logs(1);

        assert_eq!(state.main_view(), MainView::Logs);
        assert_eq!(state.focus(), Panel::Brain);
        assert_eq!(state.panel_side(), PanelSide::Left);
        assert_eq!(state.brain_rect(), Some(Rect::new(40, 0, 40, 24)));
        assert_eq!(state.search_query(), "x");
        assert_eq!(state.logs_view().map(|logs| logs.scroll), Some(1));
    }

    #[test]
    fn startup_destination_sets_the_main_view_and_panel_focus_together() {
        let cases = [
            (StartupDestination::Tasks, MainView::Tasks, Panel::Tasks),
            (
                StartupDestination::BrainDirectory,
                MainView::BrainSearch,
                Panel::Tasks,
            ),
            (StartupDestination::BrainLlm, MainView::Tasks, Panel::Brain),
            (
                StartupDestination::BrainLlmEmpty,
                MainView::BrainSearch,
                Panel::Brain,
            ),
        ];

        for (destination, main_view, focus) in cases {
            let mut state = ShellState::new(
                crate::picker::App::new(&[], ""),
                PanelSide::Right,
                Path::new("/brain"),
                false,
            );
            state.apply_startup_destination(destination);
            assert_eq!(state.main_view(), main_view, "{destination:?}");
            assert_eq!(state.focus(), focus, "{destination:?}");
        }
    }

    #[test]
    fn active_tab_selection_resolves_only_open_tabs_and_focuses_the_panel() {
        let mut state = ShellState::new(
            crate::picker::App::new(&[], ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        );

        assert!(!state.select_brain_tab(BrainTab::Session(SESSION), &[]));
        assert!(state.select_brain_tab(BrainTab::Session(SESSION), &[MAIN, SESSION_HANDLE]));
        assert_eq!(
            state.active_brain_tab(&[MAIN, SESSION_HANDLE]),
            Some(BrainTab::Session(SESSION))
        );
        assert_eq!(state.focus(), Panel::Brain);

        assert!(!state.select_brain_tab(BrainTab::Session(SECOND_SESSION), &[MAIN, SESSION_HANDLE]));
        assert_eq!(
            state.active_brain_tab(&[MAIN, SESSION_HANDLE]),
            Some(BrainTab::Session(SESSION))
        );
    }

    #[test]
    fn tab_order_and_slots_stay_inside_shell_navigation() {
        let mut state = ShellState::new(
            crate::picker::App::new(&[], ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        );
        assert_eq!(state.active_brain_tab(&[]), None);
        assert_eq!(state.active_brain_tab_index(&[]), None);
        assert!(!state.select_brain_tab_slot(0, &[]));

        let visible = [MAIN, SESSION_HANDLE, SECOND_HANDLE];
        assert!(state.select_brain_tab_slot(0, &visible));
        assert_eq!(state.active_brain_tab(&visible), Some(BrainTab::Main));
        assert!(state.select_brain_tab_slot(1, &visible));
        assert_eq!(
            state.active_brain_tab(&visible),
            Some(BrainTab::Session(SESSION))
        );
        assert!(!state.select_brain_tab_slot(3, &visible));
    }

    #[test]
    fn search_input_stays_local_and_returns_only_external_effects() {
        let mut state = ShellState::new(
            crate::picker::App::new(&[], ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        );

        assert_eq!(
            state.handle_search_input(KeyCode::Char('x'), false, false),
            BrainDirEffect::None
        );
        assert_eq!(state.search_query(), "x");
        assert_eq!(
            state.handle_search_input(KeyCode::Char('r'), true, false),
            BrainDirEffect::Refresh
        );
        assert_eq!(
            state.handle_search_input(KeyCode::Esc, false, false),
            BrainDirEffect::Quit
        );
    }

    fn entries_fixture() -> Vec<crate::entry::Entry> {
        vec![crate::entry::Entry {
            path: PathBuf::from("/brain/projects/plan.md"),
            display: "~/brain/projects/plan.md".to_owned(),
            bucket: crate::entry::Bucket::Projects,
            is_dir: false,
            is_hidden: false,
        }]
    }

    fn shell_state_with_entries() -> ShellState {
        ShellState::new(
            crate::picker::App::new(&entries_fixture(), ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        )
    }

    /// A scope holding one other bucket, the shape a rescope leaves behind.
    fn capture_entries() -> Vec<crate::entry::Entry> {
        vec![crate::entry::Entry {
            path: PathBuf::from("/brain/capture/inbox.md"),
            display: "~/brain/capture/inbox.md".to_owned(),
            bucket: crate::entry::Bucket::Capture,
            is_dir: false,
            is_hidden: false,
        }]
    }

    #[test]
    fn the_brain_directory_starts_on_search_and_toggles_to_the_tree() {
        let mut state = shell_state_with_entries();
        assert_eq!(state.brain_dir_view(), BrainDirView::Search);

        state.show_tree(Path::new("/brain/projects/plan.md"));
        assert_eq!(state.brain_dir_view(), BrainDirView::Tree);

        state.show_search();
        assert_eq!(state.brain_dir_view(), BrainDirView::Search);
    }

    #[test]
    fn exploring_carries_the_search_scope_into_the_tree() {
        // The tree is built from the picker's own entries, so a search scoped
        // to one bucket opens a tree rooted at that bucket -- which is what
        // puts a `../` row at the top to widen back out. Rebuilding from a
        // fresh all-buckets walk instead would root at the brain root, and the
        // `../` row would never appear at all.
        let mut state = shell_state_with_entries();

        state.show_tree(Path::new("/brain/projects/plan.md"));

        assert_eq!(state.tree_root(), Path::new("/brain/projects"));
    }

    #[test]
    fn a_target_outside_the_scope_is_opened_from_a_wider_entry_set() {
        // The palette's target picker walks every bucket, so it hands back
        // paths the current scope does not hold. Built from the picker's own
        // entries, such a tree would root at the scoped bucket -- which the
        // target is not under, so nothing would be selected and a tree scoped
        // to an empty bucket would render blank.
        let mut state = ShellState::new(
            crate::picker::App::new(&capture_entries(), ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        );

        assert!(state.scope_covers(Path::new("/brain/capture/inbox.md")));
        assert!(!state.scope_covers(Path::new("/brain/projects/plan.md")));

        let mut wide = capture_entries();
        wide.extend(entries_fixture());
        state.show_tree_from(&wide, Path::new("/brain/projects/plan.md"));

        assert_eq!(state.brain_dir_view(), BrainDirView::Tree);
        assert_eq!(state.tree_root(), Path::new("/brain"));
        assert_eq!(
            state.selected_tree_path(),
            Some(PathBuf::from("/brain/projects/plan.md")),
            "the chosen path is what the tree opens to and selects"
        );
    }

    #[test]
    fn rescoping_the_search_moves_the_tree_to_the_new_scope() {
        // Rescoping is a palette row and Ctrl+P works from the tree, so a
        // rescope with the tree showing must change what is on screen.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));
        assert_eq!(state.tree_root(), Path::new("/brain/projects"));

        state.replace_search_entries(&capture_entries());
        state.resync_tree();

        assert_eq!(state.tree_root(), Path::new("/brain/capture"));
    }

    #[test]
    fn a_refresh_moves_the_tree_root_when_the_walk_widened_the_scope() {
        // `Ctrl+R` re-walks every bucket, so the picker widens to the whole
        // brain. The tree has to follow: leaving it on the old narrow root was
        // the one place the two sub-views could disagree about what is loaded.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));
        assert_eq!(state.tree_root(), Path::new("/brain/projects"));

        let mut wide = entries_fixture();
        wide.extend(capture_entries());
        state.reload_search_entries(&wide);
        state.resync_tree();

        assert_eq!(state.tree_root(), Path::new("/brain"));
    }

    #[test]
    fn a_refresh_that_does_not_move_the_scope_keeps_the_cursor() {
        // The common refresh: same scope, so the highlight must survive rather
        // than dumping the reader back at the top of the tree.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));

        state.reload_search_entries(&entries_fixture());
        state.resync_tree();

        assert_eq!(state.tree_root(), Path::new("/brain/projects"));
        assert_eq!(
            state.selected_tree_path(),
            Some(PathBuf::from("/brain/projects/plan.md"))
        );
    }

    #[test]
    fn the_parent_row_is_not_an_entry_target() {
        // Highlighting `../` must leave the palette's entry commands without a
        // target, so none of them can act on a row that is really navigation.
        let mut state = shell_state_with_entries();

        state.show_tree(Path::new("/brain/projects/plan.md"));
        state.select_tree_path(Path::new("/brain"));

        assert_eq!(state.selected_tree_path(), Some(PathBuf::from("/brain")));
        assert!(state.selected_tree_entry_context().is_none());
    }

    #[test]
    fn ctrl_e_is_left_to_the_app_and_never_types_into_the_query() {
        // Opening the explorer is an app-level view jump, claimed upstream by
        // `main_view::ctrl_opens_explorer`. The search sub-view's job is only
        // to not swallow it as a printable character.
        let mut state = shell_state_with_entries();

        assert_eq!(
            state.handle_search_input(KeyCode::Char('e'), true, false),
            BrainDirEffect::None
        );
        assert_eq!(state.search_query(), "");
    }

    #[test]
    fn the_explorer_opens_at_the_brain_root_whatever_the_scope_was() {
        // `Ctrl+E` depends on nothing: not the cursor, and not the scope the
        // search happens to be narrowed to.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));
        assert_eq!(state.tree_root(), Path::new("/brain/projects"));

        state.show_tree_collapsed(&entries_fixture());

        assert_eq!(state.brain_dir_view(), BrainDirView::Tree);
        assert_eq!(state.tree_root(), Path::new("/brain"));
    }

    #[test]
    fn the_hidden_files_choice_is_the_trees_and_outlives_reopening_it() {
        let mut state = shell_state_with_entries();
        assert!(!state.tree_show_hidden());
        assert_eq!(state.tree_hidden_mode(), crate::entry::Hidden::Skip);

        state.set_tree_show_hidden(true);
        assert_eq!(
            state.tree_hidden_mode(),
            crate::entry::Hidden::Include,
            "the walk mode follows the choice, so a re-walk brings the rows"
        );

        state.show_tree(Path::new("/brain/projects/plan.md"));
        assert!(state.tree_show_hidden(), "exploring keeps the choice");
        state.show_tree_collapsed(&entries_fixture());
        assert!(state.tree_show_hidden(), "so does the explorer");
    }

    #[test]
    fn the_startup_config_seeds_the_trees_hidden_files_choice() {
        // The CLI half of the toggle: `brain config set show_hidden_files=true`
        // has to reach the same field the palette row flips.
        let state = ShellState::new(
            crate::picker::App::new(&[], ""),
            PanelSide::Right,
            Path::new("/brain"),
            true,
        );

        assert!(state.tree_show_hidden());
    }

    #[test]
    fn rebuilding_the_tree_keeps_its_root_and_its_cursor() {
        // What a hidden-files re-walk does: the entries are replaced, but the
        // reader stays where they were.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));

        state.rebuild_tree(&entries_fixture());

        assert_eq!(state.tree_root(), Path::new("/brain/projects"));
        assert_eq!(
            state.selected_tree_path(),
            Some(PathBuf::from("/brain/projects/plan.md"))
        );
    }

    #[test]
    fn jumping_to_the_brain_directory_lands_on_search_even_from_the_tree() {
        // Ctrl+B names the search sub-view, so pressing it while the tree is
        // showing has to leave the tree. Ctrl+E is the jump that names the
        // tree; each of the two jumps says which surface it means.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));
        assert_eq!(state.brain_dir_view(), BrainDirView::Tree);

        state.show_brain_search();

        assert_eq!(state.main_view(), MainView::BrainSearch);
        assert_eq!(state.brain_dir_view(), BrainDirView::Search);
    }

    #[test]
    fn cycling_the_main_views_leaves_the_brain_directory_sub_view_alone() {
        // Cycling is about which main view is showing, not which sub-view, so
        // the tree is still there when the cycle comes back around to it.
        let mut state = shell_state_with_entries();
        state.show_tree(Path::new("/brain/projects/plan.md"));
        state.show_main_view(MainView::BrainSearch);

        // All the way round: brain directory -> logs -> tasks -> back.
        state.cycle_main_view(Dir::Right);
        state.cycle_main_view(Dir::Right);
        state.cycle_main_view(Dir::Right);

        assert_eq!(state.main_view(), MainView::BrainSearch);
        assert_eq!(state.brain_dir_view(), BrainDirView::Tree);
    }

    #[test]
    fn the_tree_sub_view_does_not_add_a_main_view() {
        // The tree replaces the search panel in the same slot; Ctrl+L / Ctrl+H
        // must keep cycling exactly three main views.
        assert_eq!(crate::main_view::MainView::CYCLE.len(), 3);
    }

    #[test]
    fn alt_enter_explores_the_highlighted_entry() {
        let mut state = shell_state_with_entries();

        assert_eq!(
            state.handle_search_input(KeyCode::Enter, false, true),
            BrainDirEffect::Explore(PathBuf::from("/brain/projects/plan.md"))
        );
    }

    #[test]
    fn alt_enter_with_nothing_highlighted_does_nothing() {
        let mut state = ShellState::new(
            crate::picker::App::new(&[], ""),
            PanelSide::Right,
            Path::new("/brain"),
            false,
        );

        assert_eq!(
            state.handle_search_input(KeyCode::Enter, false, true),
            BrainDirEffect::None
        );
    }

    #[test]
    fn plain_and_ctrl_enter_keep_their_meanings() {
        // Alt is the only new modifier: Enter still opens and Ctrl+Enter still
        // reveals, so exploring cannot have stolen an existing binding.
        let mut state = shell_state_with_entries();

        assert_eq!(
            state.handle_search_input(KeyCode::Enter, false, false),
            BrainDirEffect::Open(PathBuf::from("/brain/projects/plan.md"))
        );
        assert_eq!(
            state.handle_search_input(KeyCode::Enter, true, false),
            BrainDirEffect::Reveal(PathBuf::from("/brain/projects/plan.md"))
        );
    }
}
