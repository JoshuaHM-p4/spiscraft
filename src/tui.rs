use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use anyhow::Result;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};

use spiscraft::diff::{Diff, ProjectDiff, diff};
use spiscraft::format::{age, delta, size};
use spiscraft::history::{self, Baseline, History, baseline_at};
use spiscraft::model::{Kind, Snapshot, unix_now};
use spiscraft::scan::{AgentSpec, Progress, scan};

const DAY: i64 = 86_400;

pub fn run(root: PathBuf, history_path: PathBuf, agents: Option<Vec<AgentSpec>>) -> Result<()> {
    let history = history::load(&history_path)?;
    let mut app = App::new(root, history_path, history, agents);
    app.start_scan();
    let mut terminal = match ratatui::try_init() {
        Ok(terminal) => terminal,
        Err(err) => {
            ratatui::restore();
            return Err(err.into());
        }
    };
    let result = app.run(&mut terminal);
    ratatui::restore();
    result
}

/// What the main area shows. Each variant keeps its own cursor.
enum View {
    Projects {
        selected: usize,
    },
    Items {
        project: String,
        selected: usize,
        projects_selected: usize,
    },
    Changes {
        selected: usize,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Size,
    Change,
}

#[derive(Clone, Copy, PartialEq)]
enum BaselineMode {
    LastScan,
    Day,
    Week,
    Oldest,
}

impl BaselineMode {
    fn next(self) -> Self {
        match self {
            BaselineMode::LastScan => BaselineMode::Day,
            BaselineMode::Day => BaselineMode::Week,
            BaselineMode::Week => BaselineMode::Oldest,
            BaselineMode::Oldest => BaselineMode::LastScan,
        }
    }

    fn label(self) -> &'static str {
        match self {
            BaselineMode::LastScan => "last scan",
            BaselineMode::Day => "1 day",
            BaselineMode::Week => "7 days",
            BaselineMode::Oldest => "oldest",
        }
    }
}

enum ScanState {
    Idle,
    Running {
        progress: Arc<Progress>,
        done: Receiver<Result<History>>,
    },
    Failed(String),
}

/// The comparison currently shown: which snapshot is the baseline and how it was picked.
struct Comparison {
    base: usize,
    /// False when no snapshot is as old as the mode asks, so the oldest one is used.
    exact: bool,
    diff: Diff,
}

struct App {
    root: PathBuf,
    agents: Option<Vec<AgentSpec>>,
    history_path: PathBuf,
    /// Snapshots of this root, oldest first.
    snapshots: Vec<Snapshot>,
    corrupt: usize,
    comparison: Option<Comparison>,
    view: View,
    sort: Sort,
    mode: BaselineMode,
    scan: ScanState,
}

struct ProjectRow<'a> {
    name: &'a str,
    worktree_of: Option<&'a str>,
    total: Option<u64>,
    delta: Option<i64>,
    top: Option<Kind>,
}

struct ItemRow<'a> {
    project: &'a str,
    path: &'a str,
    /// `None` for a nested worktree, whose bytes overlap the items.
    kind: Option<Kind>,
    bytes: Option<u64>,
    delta: Option<i64>,
    note: &'static str,
}

impl App {
    fn new(
        root: PathBuf,
        history_path: PathBuf,
        history: History,
        agents: Option<Vec<AgentSpec>>,
    ) -> Self {
        let mut app = App {
            root,
            agents,
            history_path,
            snapshots: Vec::new(),
            corrupt: 0,
            comparison: None,
            view: View::Projects { selected: 0 },
            sort: Sort::Size,
            mode: BaselineMode::Day,
            scan: ScanState::Idle,
        };
        app.set_history(history);
        app
    }

    fn set_history(&mut self, history: History) {
        let root = self.root.to_string_lossy();
        self.snapshots = history.of_root(&root).into_iter().cloned().collect();
        self.corrupt = history.corrupt;
        self.compare();
    }

    fn current(&self) -> Option<&Snapshot> {
        self.snapshots.last()
    }

    fn compare(&mut self) {
        let Some(current) = self.snapshots.last() else {
            self.comparison = None;
            return;
        };
        let refs: Vec<&Snapshot> = self.snapshots.iter().collect();
        let now = unix_now();
        let picked = match self.mode {
            BaselineMode::LastScan => refs.len().checked_sub(2).map(|i| (refs[i], true)),
            BaselineMode::Day | BaselineMode::Week => {
                let days = if self.mode == BaselineMode::Day { 1 } else { 7 };
                baseline_at(&refs, now - days * DAY).map(|b| match b {
                    Baseline::At(s) => (s, true),
                    Baseline::Oldest(s) => (s, false),
                })
            }
            BaselineMode::Oldest => refs.first().map(|s| (*s, true)),
        };
        self.comparison = picked.map(|(base, exact)| Comparison {
            base: refs
                .iter()
                .position(|s| std::ptr::eq(*s, base))
                .unwrap_or(0),
            exact,
            diff: diff(base, current),
        });
    }

    fn start_scan(&mut self) {
        if matches!(self.scan, ScanState::Running { .. }) {
            return;
        }
        let progress = Arc::new(Progress::default());
        let (tx, rx) = mpsc::channel();
        let (root, agents, path, shared) = (
            self.root.clone(),
            self.agents.clone(),
            self.history_path.clone(),
            progress.clone(),
        );
        thread::spawn(move || {
            let result = scan(&root, agents.as_deref(), &shared)
                .and_then(|snap| history::save(&path, snap))
                .and_then(|_| history::load(&path));
            let _ = tx.send(result);
        });
        self.scan = ScanState::Running { progress, done: rx };
    }

    fn poll_scan(&mut self) {
        let ScanState::Running { done, .. } = &self.scan else {
            return;
        };
        match done.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Ok(history)) => {
                self.scan = ScanState::Idle;
                self.set_history(history);
            }
            Ok(Err(err)) => self.scan = ScanState::Failed(format!("{err:#}")),
            Err(TryRecvError::Disconnected) => self.scan = ScanState::Failed("scan stopped".into()),
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        loop {
            self.poll_scan();
            terminal.draw(|frame| self.draw(frame))?;
            if event::poll(Duration::from_millis(200))?
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
                && !self.key(key)
            {
                return Ok(());
            }
        }
    }

    /// Handles one key. Returns false to quit.
    fn key(&mut self, key: KeyEvent) -> bool {
        let len = self.row_count();
        match key.code {
            KeyCode::Char('q') => return false,
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => return false,
            KeyCode::Up | KeyCode::Char('k') => self.move_cursor(-1, len),
            KeyCode::Down | KeyCode::Char('j') => self.move_cursor(1, len),
            KeyCode::PageUp => self.move_cursor(-10, len),
            KeyCode::PageDown => self.move_cursor(10, len),
            KeyCode::Home | KeyCode::Char('g') => self.move_cursor(-(len as isize), len),
            KeyCode::End | KeyCode::Char('G') => self.move_cursor(len as isize, len),
            KeyCode::Enter => self.open(),
            KeyCode::Esc => {
                if let View::Items {
                    projects_selected, ..
                } = self.view
                {
                    self.view = View::Projects {
                        selected: projects_selected,
                    };
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.view = match self.view {
                    View::Changes { .. } => View::Projects { selected: 0 },
                    _ => View::Changes { selected: 0 },
                }
            }
            KeyCode::Char('s') => {
                self.sort = if self.sort == Sort::Size {
                    Sort::Change
                } else {
                    Sort::Size
                };
            }
            KeyCode::Char('b') => {
                self.mode = self.mode.next();
                self.compare();
            }
            KeyCode::Char('r') => self.start_scan(),
            _ => {}
        }
        true
    }

    fn selected_mut(&mut self) -> &mut usize {
        match &mut self.view {
            View::Projects { selected }
            | View::Changes { selected }
            | View::Items { selected, .. } => selected,
        }
    }

    fn move_cursor(&mut self, by: isize, len: usize) {
        let selected = self.selected_mut();
        *selected = selected
            .saturating_add_signed(by)
            .min(len.saturating_sub(1));
    }

    fn open(&mut self) {
        let View::Projects { selected } = self.view else {
            return;
        };
        let rows = self.project_rows();
        if let Some(row) = rows.get(selected) {
            let project = row.name.to_owned();
            self.view = View::Items {
                project,
                selected: 0,
                projects_selected: selected,
            };
        }
    }

    fn row_count(&self) -> usize {
        match &self.view {
            View::Projects { .. } => self.project_rows().len(),
            View::Items { project, .. } => self.item_rows(project).len(),
            View::Changes { .. } => self.change_rows().len(),
        }
    }

    fn diff(&self) -> Option<&Diff> {
        self.comparison.as_ref().map(|c| &c.diff)
    }

    fn project_rows(&self) -> Vec<ProjectRow<'_>> {
        let Some(current) = self.current() else {
            return Vec::new();
        };
        let mut rows: Vec<ProjectRow> = match self.diff() {
            Some(d) => d
                .projects
                .iter()
                .map(|p| {
                    let now = current.project(&p.name);
                    ProjectRow {
                        name: &p.name,
                        worktree_of: now.and_then(|n| n.worktree_of.as_deref()),
                        total: p.change.new,
                        delta: Some(p.change.delta()),
                        top: now.and_then(|n| n.top_kind()),
                    }
                })
                .collect(),
            None => current
                .projects
                .iter()
                .map(|p| ProjectRow {
                    name: &p.name,
                    worktree_of: p.worktree_of.as_deref(),
                    total: Some(p.total()),
                    delta: None,
                    top: p.top_kind(),
                })
                .collect(),
        };
        match self.sort {
            Sort::Size => rows.sort_by_key(|r| std::cmp::Reverse(r.total.unwrap_or(0))),
            Sort::Change => {
                rows.sort_by_key(|r| std::cmp::Reverse(r.delta.unwrap_or(0).unsigned_abs()))
            }
        }
        rows
    }

    fn project_diff(&self, name: &str) -> Option<&ProjectDiff> {
        self.diff().and_then(|d| d.project(name))
    }

    fn item_rows<'a>(&'a self, name: &'a str) -> Vec<ItemRow<'a>> {
        let project = self.current().and_then(|c| c.project(name));
        let changes = self.project_diff(name).map_or(&[][..], |p| &p.items[..]);
        let change_of = |path: &str| {
            changes
                .iter()
                .find(|c| c.path == path)
                .map(|c| c.change.delta())
        };
        let mut rows: Vec<ItemRow> = project
            .map_or(&[][..], |p| &p.items[..])
            .iter()
            .map(|i| ItemRow {
                project: name,
                path: &i.path,
                kind: Some(i.kind),
                bytes: Some(i.bytes),
                delta: change_of(&i.path),
                note: if changes
                    .iter()
                    .any(|c| c.path == i.path && c.change.old.is_none())
                {
                    "new"
                } else {
                    ""
                },
            })
            .collect();
        rows.extend(
            changes
                .iter()
                .filter(|c| c.change.new.is_none())
                .map(|c| ItemRow {
                    project: name,
                    path: &c.path,
                    kind: Some(c.kind),
                    bytes: None,
                    delta: Some(c.change.delta()),
                    note: "removed",
                }),
        );
        sort_items(&mut rows, self.sort);
        // Nested worktrees overlap the items above, so they stay last whatever the sort.
        rows.extend(
            project
                .into_iter()
                .flat_map(|p| &p.worktrees)
                .map(|w| ItemRow {
                    project: name,
                    path: &w.path,
                    kind: None,
                    bytes: Some(w.bytes),
                    delta: None,
                    note: "",
                }),
        );
        rows
    }

    fn change_rows(&self) -> Vec<ItemRow<'_>> {
        let Some(d) = self.diff() else {
            return Vec::new();
        };
        let mut rows: Vec<ItemRow> = d
            .projects
            .iter()
            .flat_map(|p| {
                p.items.iter().map(|i| ItemRow {
                    project: &p.name,
                    path: &i.path,
                    kind: Some(i.kind),
                    bytes: i.change.new,
                    delta: Some(i.change.delta()),
                    note: match (i.change.old, i.change.new) {
                        (None, _) => "new",
                        (_, None) => "removed",
                        _ => "",
                    },
                })
            })
            .collect();
        // This view ranks changes, so a removed item is not last for having no size.
        sort_items(&mut rows, Sort::Change);
        rows
    }

    fn draw(&self, frame: &mut Frame) {
        let [header, body, footer] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        frame.render_widget(Paragraph::new(self.header()), header);
        match &self.view {
            _ if self.current().is_none() => self.draw_empty(frame, body),
            View::Projects { selected } => self.draw_projects(frame, body, *selected),
            View::Items {
                project, selected, ..
            } => self.draw_items(frame, body, project, *selected),
            View::Changes { selected } => self.draw_changes(frame, body, *selected),
        }
        let sort = match (&self.view, self.sort) {
            (View::Changes { .. }, _) => "",
            (_, Sort::Size) => "s:sort(size) ",
            (_, Sort::Change) => "s:sort(change) ",
        };
        let keys = format!("↑↓/jk Enter:open Esc:back Tab:view {sort}b:baseline r:rescan q:quit");
        frame.render_widget(
            Paragraph::new(keys).style(Style::new().add_modifier(Modifier::DIM)),
            footer,
        );
    }

    fn header(&self) -> Vec<Line<'_>> {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let warn = Style::new().fg(Color::Yellow);
        let root = self.root.to_string_lossy();
        let root = match history::home_dir()
            .ok()
            .and_then(|h| self.root.strip_prefix(h).ok())
        {
            Some(rel) => format!("~/{}", rel.display()),
            None => root.into_owned(),
        };
        let mut first = vec![Span::styled("spiscraft ", bold), Span::raw(root)];
        let mut second = Vec::new();
        match &self.scan {
            ScanState::Idle => {}
            ScanState::Running { progress, .. } => {
                let text = format!("scanning {}  ", progress_text(progress));
                second.push(Span::styled(text, Style::new().fg(Color::Cyan)));
            }
            ScanState::Failed(err) => second.push(Span::styled(
                format!("scan failed: {err}  "),
                Style::new().fg(Color::Red),
            )),
        }
        let now = unix_now();
        if let Some(current) = self.current() {
            first.push(Span::raw(format!("  free {}", size(current.fs_free))));
            if let Some(c) = &self.comparison {
                let free = current.fs_free as i64 - self.snapshots[c.base].fs_free as i64;
                first.push(Span::styled(
                    format!(" ({})", delta(free)),
                    change_style(-free),
                ));
            }
            first.push(Span::raw(format!(
                "  scanned {} ago",
                age(now - current.last_seen_at)
            )));
            let baseline = match &self.comparison {
                None => format!("baseline {}: none yet", self.mode.label()),
                Some(c) => {
                    let ago = age(now - self.snapshots[c.base].taken_at);
                    match c.exact {
                        true => format!("baseline {}: {ago} ago", self.mode.label()),
                        false => format!("baseline {} → oldest, {ago} ago", self.mode.label()),
                    }
                }
            };
            second.push(Span::raw(baseline));
            if current.unreadable > 0 {
                second.push(Span::styled(
                    format!("  {} unreadable", current.unreadable),
                    warn,
                ));
            }
        }
        if self.corrupt > 0 {
            second.push(Span::styled(
                format!("  {} bad history lines", self.corrupt),
                warn,
            ));
        }
        vec![Line::from(first), Line::from(second)]
    }

    fn draw_empty(&self, frame: &mut Frame, area: Rect) {
        let text = match &self.scan {
            ScanState::Running { progress, .. } => {
                format!(
                    "No history yet. Scanning {}: {}",
                    self.root.display(),
                    progress_text(progress)
                )
            }
            ScanState::Failed(err) => format!("Scan failed: {err}"),
            ScanState::Idle => "No snapshots yet. Press r to scan.".to_owned(),
        };
        frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
    }

    fn draw_projects(&self, frame: &mut Frame, area: Rect, selected: usize) {
        let rows = self.project_rows();
        let total: u64 = rows.iter().filter_map(|r| r.total).sum();
        let title = format!(" Projects: {} in {} ", rows.len(), size(total));
        let body = rows.iter().map(|r| {
            let mut name = vec![Span::raw(r.name)];
            if let Some(main) = r.worktree_of {
                let text = format!("  [worktree of {}]", short_repo(main, &self.root));
                name.push(Span::styled(text, Style::new().fg(Color::Cyan)));
            }
            let style = if r.total.is_none() {
                Style::new().add_modifier(Modifier::DIM)
            } else {
                Style::new()
            };
            Row::new([
                Cell::from(Line::from(name)),
                right(r.total.map_or("removed".to_owned(), size)),
                change_cell(r.delta),
                Cell::from(r.top.map_or("", Kind::label)),
            ])
            .style(style)
        });
        let widths = [
            Constraint::Fill(1),
            Constraint::Length(11),
            Constraint::Length(12),
            Constraint::Length(13),
        ];
        let header = [
            Cell::from("Project"),
            right("Size"),
            right("Change"),
            Cell::from("Largest kind"),
        ];
        render_table(frame, area, title, header, widths, body, selected);
    }

    fn draw_items(&self, frame: &mut Frame, area: Rect, project: &str, selected: usize) {
        let rows = self.item_rows(project);
        let mut title = match (
            self.project_diff(project),
            self.current().and_then(|c| c.project(project)),
        ) {
            (Some(d), _) => {
                let total = d.change.new.map_or("removed".to_owned(), size);
                format!(" {project}: {total} ({}) ", delta(d.change.delta()))
            }
            (None, Some(p)) => format!(" {project}: {} ", size(p.total())),
            (None, None) => format!(" {project} "),
        };
        if rows.iter().any(|r| r.kind.is_none()) {
            title.push_str("· worktree* overlaps the items above ");
        }
        let body = rows.iter().map(|r| {
            let path = if r.path.is_empty() {
                "(other files)"
            } else {
                r.path
            };
            let path = if r.note.is_empty() {
                path.to_owned()
            } else {
                format!("{path} ({})", r.note)
            };
            Row::new([
                Cell::from(path),
                Cell::from(kind_label(r.kind)),
                right(r.bytes.map_or("removed".to_owned(), size)),
                change_cell(r.delta),
            ])
            .style(row_style(r))
        });
        let widths = [
            Constraint::Fill(1),
            Constraint::Length(13),
            Constraint::Length(11),
            Constraint::Length(12),
        ];
        render_table(
            frame,
            area,
            title,
            [
                Cell::from("Path"),
                Cell::from("Kind"),
                right("Size"),
                right("Change"),
            ],
            widths,
            body,
            selected,
        );
    }

    fn draw_changes(&self, frame: &mut Frame, area: Rect, selected: usize) {
        let rows = self.change_rows();
        let title = format!(" Biggest changes: {} items of 1 MiB or more ", rows.len());
        let body = rows.iter().map(|r| {
            let path = if r.path.is_empty() {
                "(other files)"
            } else {
                r.path
            };
            let path = if r.note.is_empty() {
                path.to_owned()
            } else {
                format!("{path} ({})", r.note)
            };
            Row::new([
                Cell::from(r.project),
                Cell::from(path),
                Cell::from(kind_label(r.kind)),
                right(r.bytes.map_or("removed".to_owned(), size)),
                change_cell(r.delta),
            ])
            .style(row_style(r))
        });
        let widths = [
            Constraint::Fill(1),
            Constraint::Fill(2),
            Constraint::Length(12),
            Constraint::Length(11),
            Constraint::Length(12),
        ];
        render_table(
            frame,
            area,
            title,
            [
                Cell::from("Project"),
                Cell::from("Path"),
                Cell::from("Kind"),
                right("Size"),
                right("Change"),
            ],
            widths,
            body,
            selected,
        );
    }
}

fn sort_items(rows: &mut [ItemRow], sort: Sort) {
    match sort {
        Sort::Size => rows.sort_by_key(|r| std::cmp::Reverse(r.bytes.unwrap_or(0))),
        Sort::Change => {
            rows.sort_by_key(|r| std::cmp::Reverse(r.delta.unwrap_or(0).unsigned_abs()))
        }
    }
}

fn render_table<'a, const N: usize>(
    frame: &mut Frame,
    area: Rect,
    title: String,
    header: [Cell<'a>; N],
    widths: [Constraint; N],
    rows: impl IntoIterator<Item = Row<'a>>,
    selected: usize,
) {
    let header = Row::new(header).style(Style::new().add_modifier(Modifier::BOLD));
    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::new().borders(Borders::TOP).title(title))
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .column_spacing(1);
    let mut state = TableState::default().with_selected(Some(selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn progress_text(progress: &Progress) -> String {
    let done = progress.done.load(Ordering::Relaxed);
    let total = progress.total.load(Ordering::Relaxed);
    format!("{done} of {total} projects")
}

/// Growth in red, shrinkage in green. The sign in the text carries the same meaning without colour.
fn change_style(delta: i64) -> Style {
    match delta {
        d if d > 0 => Style::new().fg(Color::Red),
        d if d < 0 => Style::new().fg(Color::Green),
        _ => Style::new(),
    }
}

fn change_cell(d: Option<i64>) -> Cell<'static> {
    match d {
        Some(d) => {
            Cell::from(Line::from(delta(d)).alignment(Alignment::Right)).style(change_style(d))
        }
        None => Cell::from(""),
    }
}

fn kind_label(kind: Option<Kind>) -> &'static str {
    kind.map_or("worktree*", Kind::label)
}

fn right<'a>(text: impl Into<std::borrow::Cow<'a, str>>) -> Cell<'a> {
    Cell::from(Line::from(text.into()).alignment(Alignment::Right))
}

fn row_style(row: &ItemRow) -> Style {
    if row.bytes.is_none() || row.kind.is_none() {
        Style::new().add_modifier(Modifier::DIM)
    } else {
        Style::new()
    }
}

/// The main repository relative to the root when it lives there, otherwise the full path.
fn short_repo<'a>(main: &'a str, root: &Path) -> std::borrow::Cow<'a, str> {
    match Path::new(main).strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => rel.to_string_lossy(),
        _ => main.into(),
    }
}
