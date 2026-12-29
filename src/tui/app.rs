//! The app state. It never touches the terminal or the disk's projects: the run loop feeds
//! it keys, times and scan results, and does the effects it returns.

use std::path::{Path, PathBuf};
use std::time::Instant;

use ratatui::Frame;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph};

use super::keys::{Action, Bindings, GG, Key};
use crate::config::{Baseline, Config};
use crate::diff::{Diff, diff};
use crate::format::{delta, size};
use crate::history::baseline_at;
use crate::model::Snapshot;
use crate::theme::Theme;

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
    cursor: usize,
    scan: ScanState,
    now: i64,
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
            cursor: 0,
            scan: ScanState::Idle,
            now: setup.now,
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
        self.cursor = 0;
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
        let len = self.current().map_or(0, |s| s.projects.len());
        let page = 10;
        match action {
            Action::Down => self.move_by(1, len),
            Action::Up => self.move_by(-1, len),
            Action::HalfDown => self.move_by(page / 2, len),
            Action::HalfUp => self.move_by(-page / 2, len),
            Action::PageDown => self.move_by(page, len),
            Action::PageUp => self.move_by(-page, len),
            Action::Top => self.cursor = 0,
            Action::Bottom => self.cursor = len.saturating_sub(1),
            Action::Baseline => {
                let all = Baseline::ALL;
                let at = all.iter().position(|&b| b == self.config.baseline);
                self.config.baseline = all[at.map_or(0, |i| (i + 1) % all.len())];
                self.compare();
            }
            Action::Rescan => return Some(Effect::Rescan),
            Action::Quit => return Some(self.quit()),
            _ => {}
        }
        None
    }

    fn move_by(&mut self, by: isize, len: usize) {
        self.cursor = self
            .cursor
            .saturating_add_signed(by)
            .min(len.saturating_sub(1));
    }

    fn quit(&mut self) -> Effect {
        let save_error = (self.config != self.saved)
            .then(|| self.config.save(&self.config_path).err())
            .flatten()
            .map(|e| format!("{e:#}"));
        Effect::Quit { save_error }
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        let theme = &self.theme;
        let [body, footer] =
            Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(frame.area());
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(theme.projects_box))
            .title(Span::styled("projects", Style::new().fg(theme.title)));
        let inner = block.inner(body);
        frame.render_widget(block, body);
        let lines: Vec<Line> = self.current().map_or_else(Vec::new, |s| {
            s.projects
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let change = self
                        .diff()
                        .and_then(|d| d.project(&p.name))
                        .map_or(String::new(), |d| delta(d.change.delta()));
                    let text = format!("{:<34} {:>10} {change}", p.name, size(p.total()));
                    let style = if i == self.cursor {
                        Style::new().fg(theme.selected_fg).bg(theme.selected_bg)
                    } else {
                        Style::new().fg(theme.main_fg)
                    };
                    Line::styled(text, style)
                })
                .collect()
        });
        let scroll = self
            .cursor
            .saturating_sub(usize::from(inner.height.max(1)) - 1);
        frame.render_widget(Paragraph::new(lines).scroll((scroll as u16, 0)), inner);
        self.draw_footer(frame, footer);
    }

    fn draw_footer(&self, frame: &mut Frame, area: Rect) {
        let theme = &self.theme;
        let mut spans = Vec::new();
        for (action, word) in [
            (Action::Down, "down"),
            (Action::Up, "up"),
            (Action::Baseline, "baseline"),
            (Action::Rescan, "rescan"),
            (Action::Quit, "quit"),
        ] {
            if let Some(key) = self.bindings.first(action) {
                spans.push(Span::styled(
                    key,
                    Style::new().fg(theme.hi_fg).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled(
                    format!(" {word}  "),
                    Style::new().fg(theme.inactive_fg),
                ));
            }
        }
        let warnings = self.warnings.len() + self.key_warnings.len();
        if warnings > 0 {
            spans.push(Span::styled(
                format!("{warnings} warning{}", if warnings == 1 { "" } else { "s" }),
                Style::new().fg(theme.grow),
            ));
        }
        frame.render_widget(Line::from(spans), area);
    }
}
