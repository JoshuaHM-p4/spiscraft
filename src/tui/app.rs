//! The app state. It never touches the terminal or the disk's projects: the run loop feeds
//! it keys, times and scan results, and does the effects it returns.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ratatui::crossterm::event::KeyEvent;

use super::keys::{Action, Bindings, GG, Key};
use super::list::{self, Fold, ListOptions, Row, RowId, Shape, Sort, Source};
use crate::config::{Baseline, Config, Panel, SPLIT};
use crate::diff::{Diff, diff};
use crate::history::baseline_at;
use crate::model::Snapshot;
use crate::theme::Theme;

mod draw;

const DAY: i64 = 86_400;

/// Everything the app starts from.
pub struct Setup {
    /// The project directory.
    pub root: PathBuf,
    /// Snapshots of `root`, oldest first.
    pub snapshots: Vec<Snapshot>,
    pub config: Config,
    /// Where the config is saved.
    pub config_path: PathBuf,
    /// The name `theme` was loaded under.
    pub theme_name: String,
    pub theme: Theme,
    /// Problems found in the config file and the theme.
    pub warnings: Vec<String>,
    /// Unix seconds.
    pub now: i64,
    /// Seconds the local time is ahead of UTC.
    pub utc_offset: i32,
}

/// Something the app asks the run loop to do.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Leave. `save_error` says why the config could not be saved first.
    Quit {
        save_error: Option<String>,
    },
    Rescan,
    /// Show this project directory: load its history and scan it.
    Open(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanState {
    Idle,
    Running { done: usize, total: usize },
    Failed(String),
}

pub struct App {
    root: PathBuf,
    snapshots: Vec<Snapshot>,
    /// The baseline's index in `snapshots` and the diff against it. `None` while there is
    /// nothing to compare.
    comparison: Option<(usize, Diff)>,
    config: Config,
    /// The config as last loaded or saved, to tell whether quitting must save.
    saved: Config,
    config_path: PathBuf,
    theme: Theme,
    warnings: Vec<String>,
    key_warnings: Vec<String>,
    bindings: Bindings,
    /// The first `g` of `gg` was pressed.
    g_pending: bool,
    source: Source,
    /// The list state of each source, by `Source as usize`.
    views: [View; 2],
    sort: Sort,
    reverse: bool,
    /// List rows that fit in the last frame, for paging.
    page: usize,
    scan: ScanState,
    /// A problem to show in the footer until the next key.
    status: Option<String>,
    now: i64,
    utc_offset: i32,
}

/// Where the user is in one source's list.
#[derive(Default)]
struct View {
    /// The entry gone into while the tree is off.
    inside: Option<String>,
    /// Entries expanded while the tree is on.
    expanded: BTreeSet<String>,
    /// The row under the cursor. When it disappears, `cursor` keeps the position.
    anchor: Option<RowId>,
    cursor: usize,
    /// The first row shown.
    offset: usize,
}

impl App {
    pub fn new(setup: Setup) -> App {
        let (bindings, key_warnings) = Bindings::new(&setup.config.keys);
        let mut app = App {
            root: setup.root,
            snapshots: setup.snapshots,
            comparison: None,
            saved: setup.config.clone(),
            config: setup.config,
            config_path: setup.config_path,
            theme: setup.theme,
            warnings: setup.warnings,
            key_warnings,
            bindings,
            g_pending: false,
            source: Source::Projects,
            views: Default::default(),
            sort: Sort::Size,
            reverse: false,
            page: 10,
            scan: ScanState::Idle,
            status: None,
            now: setup.now,
            utc_offset: setup.utc_offset,
        };
        app.compare();
        app
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn scan_state(&self) -> &ScanState {
        &self.scan
    }

    pub fn set_scan(&mut self, scan: ScanState) {
        self.scan = scan;
    }

    /// A scan finished; `snapshots` are the root's history after it.
    pub fn scanned(&mut self, snapshots: Vec<Snapshot>) {
        self.scan = ScanState::Idle;
        self.snapshots = snapshots;
        self.compare();
    }

    /// Switches to another project directory with its history.
    pub fn open(&mut self, root: PathBuf, snapshots: Vec<Snapshot>) {
        self.root = root;
        self.snapshots = snapshots;
        self.views = Default::default();
        self.compare();
    }

    /// Moves time forward.
    pub fn tick(&mut self, _now: Instant, unix: i64) {
        self.now = unix;
    }

    /// When the app wants to be drawn again without input, or `None` to wait for input.
    pub fn next_frame(&self, _now: Instant) -> Option<Instant> {
        None
    }

    fn current(&self) -> Option<&Snapshot> {
        self.snapshots.last()
    }

    fn diff(&self) -> Option<&Diff> {
        self.comparison.as_ref().map(|(_, d)| d)
    }

    /// Picks the baseline the config asks for and compares the newest snapshot with it.
    fn compare(&mut self) {
        let refs: Vec<&Snapshot> = self.snapshots.iter().collect();
        let newest = refs.len().checked_sub(1);
        let base = match self.config.baseline {
            Baseline::Last => refs.len().checked_sub(2),
            Baseline::Day | Baseline::Week => {
                let days = if self.config.baseline == Baseline::Day {
                    1
                } else {
                    7
                };
                baseline_at(&refs, self.now - days * DAY)
                    .and_then(|b| refs.iter().position(|s| std::ptr::eq(*s, b.snapshot())))
            }
            Baseline::Oldest => newest.map(|_| 0),
        };
        self.comparison = match (base, newest) {
            (Some(base), Some(newest)) if base != newest => {
                Some((base, diff(&self.snapshots[base], &self.snapshots[newest])))
            }
            _ => None,
        };
    }

    pub fn handle_key(&mut self, event: KeyEvent) -> Option<Effect> {
        self.status = None;
        let key = Key::from_event(event);
        let action = self.bindings.action(key);
        if action.is_none() && key == GG && self.bindings.gg() {
            if std::mem::take(&mut self.g_pending) {
                return self.act(Action::Top);
            }
            self.g_pending = true;
            return None;
        }
        self.g_pending = false;
        self.act(action?)
    }

    fn act(&mut self, action: Action) -> Option<Effect> {
        let page = self.page.max(2) as isize;
        match action {
            Action::Down => self.move_by(1),
            Action::Up => self.move_by(-1),
            Action::HalfDown => self.move_by(page / 2),
            Action::HalfUp => self.move_by(-page / 2),
            Action::PageDown => self.move_by(page),
            Action::PageUp => self.move_by(-page),
            Action::Top => self.move_by(isize::MIN),
            Action::Bottom => self.move_by(isize::MAX),
            Action::In => self.go_in(),
            Action::Out => self.go_out(),
            Action::Tree => self.toggle_tree(),
            Action::Sort => self.sort = self.sort.next(),
            Action::Reverse => self.reverse = !self.reverse,
            Action::Baseline => {
                let all = Baseline::ALL;
                let at = all.iter().position(|&b| b == self.config.baseline);
                self.config.baseline = all[at.map_or(0, |i| (i + 1) % all.len())];
                self.compare();
            }
            Action::Disk => self.toggle_panel(Panel::Disk),
            Action::Chart => self.toggle_panel(Panel::Chart),
            Action::Agents => self.toggle_panel(Panel::Agents),
            Action::Projects => self.toggle_panel(Panel::Projects),
            Action::Narrow => {
                self.config.split = self.config.split.saturating_sub(5).max(*SPLIT.start())
            }
            Action::Widen => self.config.split = (self.config.split + 5).min(*SPLIT.end()),
            Action::Rescan => return Some(Effect::Rescan),
            Action::Quit => return Some(self.quit()),
            _ => {}
        }
        None
    }

    fn toggle_panel(&mut self, panel: Panel) {
        let hidden = &mut self.config.hidden_panels;
        match hidden.iter().position(|&p| p == panel) {
            Some(at) => {
                hidden.remove(at);
            }
            None => hidden.push(panel),
        }
    }

    fn shown(&self, panel: Panel) -> bool {
        !self.config.hidden_panels.contains(&panel)
    }

    fn view(&self) -> &View {
        &self.views[self.source as usize]
    }

    fn view_mut(&mut self) -> &mut View {
        &mut self.views[self.source as usize]
    }

    /// The list's rows as they are now.
    fn rows(&self) -> Vec<Row> {
        let Some(current) = self.current() else {
            return Vec::new();
        };
        let view = self.view();
        let shape = if self.config.tree {
            Shape::Tree {
                expanded: &view.expanded,
            }
        } else {
            Shape::Flat {
                inside: view.inside.as_deref(),
            }
        };
        let options = ListOptions {
            source: self.source,
            shape,
            sort: self.sort,
            reverse: self.reverse,
        };
        list::rows(current, self.diff(), &options)
    }

    /// The index of the cursor's row in `rows`.
    fn cursor(&self, rows: &[Row]) -> usize {
        let view = self.view();
        let anchored = view.anchor.as_ref();
        anchored
            .and_then(|id| rows.iter().position(|r| &r.id == id))
            .unwrap_or(view.cursor.min(rows.len().saturating_sub(1)))
    }

    fn select(&mut self, rows: &[Row], index: usize) {
        let view = self.view_mut();
        view.cursor = index;
        view.anchor = rows.get(index).map(|r| r.id.clone());
    }

    fn move_by(&mut self, by: isize) {
        let rows = self.rows();
        let at = self.cursor(&rows).saturating_add_signed(by);
        self.select(&rows, at.min(rows.len().saturating_sub(1)));
    }

    fn go_in(&mut self) {
        let rows = self.rows();
        let at = self.cursor(&rows);
        let Some(row) = rows.get(at) else { return };
        let RowId::Entry(name) = &row.id else {
            return;
        };
        let tree = self.config.tree;
        let first_child = rows
            .get(at + 1)
            .filter(|r| r.parent.as_ref() == Some(&row.id));
        match (tree, row.fold) {
            (false, Fold::Leaf) => {}
            (false, _) if self.view().inside.is_none() => {
                let view = self.view_mut();
                view.inside = Some(name.clone());
                view.anchor = None;
                view.cursor = 0;
            }
            (false, _) => {}
            (true, Fold::Closed) => {
                let name = name.clone();
                self.view_mut().expanded.insert(name);
            }
            (true, _) if first_child.is_some() => self.select(&rows, at + 1),
            (true, _) => {}
        }
    }

    fn go_out(&mut self) {
        if !self.config.tree
            && let Some(inside) = self.view_mut().inside.take()
        {
            self.view_mut().anchor = Some(RowId::Entry(inside));
            return;
        }
        let rows = self.rows();
        let Some(row) = rows.get(self.cursor(&rows)) else {
            return;
        };
        match (&row.id, row.fold, &row.parent) {
            (RowId::Entry(name), Fold::Open, _) => {
                let name = name.clone();
                self.view_mut().expanded.remove(&name);
            }
            (_, _, Some(parent)) => self.view_mut().anchor = Some(parent.clone()),
            _ => {}
        }
    }

    /// Turns the tree on or off, keeping the cursor on its row: an entry gone into becomes an
    /// expanded one and back.
    fn toggle_tree(&mut self) {
        let rows = self.rows();
        let at = self.cursor(&rows);
        self.select(&rows, at);
        self.config.tree = !self.config.tree;
        for view in &mut self.views {
            if self.config.tree {
                view.expanded.extend(view.inside.take());
            } else if let Some(RowId::Item { entry, .. }) = &view.anchor {
                view.inside = Some(entry.clone());
            }
        }
    }

    fn quit(&mut self) -> Effect {
        let save_error = (self.config != self.saved)
            .then(|| self.config.save(&self.config_path).err())
            .flatten()
            .map(|e| format!("{e:#}"));
        Effect::Quit { save_error }
    }
}
