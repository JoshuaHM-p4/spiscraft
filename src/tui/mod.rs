//! The terminal UI. [`App`] holds the state and draws it; [`run`] owns the terminal, the
//! background scan and the effects the app asks for.

mod app;
pub mod keys;
pub mod list;
pub mod plot;
mod table;
mod wordmark;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyEventKind, MouseEventKind,
};
use ratatui::crossterm::execute;

pub use app::{App, Effect, ScanState, Setup};

use crate::agents;
use crate::config::Config;
use crate::history::{self, History};
use crate::model::{Snapshot, unix_now};
use crate::scan::{Progress, scan};
use crate::theme;

/// How often a running scan's progress is shown.
const PROGRESS_EVERY: Duration = Duration::from_millis(200);
/// How often an idle screen is redrawn, so times such as `scanned 2m ago` stay current.
const IDLE_REDRAW: Duration = Duration::from_secs(20);

/// What the terminal UI needs from the command line.
pub struct Start {
    pub root: PathBuf,
    pub history_path: PathBuf,
    pub config: Config,
    pub config_path: PathBuf,
    pub warnings: Vec<String>,
    pub home: PathBuf,
}

/// Snapshots of `root`, oldest first.
fn of_root(history: &History, root: &Path) -> Vec<Snapshot> {
    let root = root.to_string_lossy();
    history.of_root(&root).into_iter().cloned().collect()
}

/// Opens the terminal UI, scans in the background and returns when the user quits.
pub fn run(start: Start) -> Result<()> {
    let history = history::load(&start.history_path)?;
    let config_dir = start.config_path.parent().unwrap_or(Path::new("."));
    let colorterm = std::env::var("COLORTERM").ok();
    let theme_name = theme::effective_name(&start.config.theme, colorterm.as_deref()).to_owned();
    let (theme, theme_warnings) = theme::load(&theme_name, config_dir);
    let mut app = App::new(Setup {
        snapshots: of_root(&history, &start.root),
        root: start.root,
        config: start.config,
        config_path: start.config_path.clone(),
        theme_name,
        theme,
        warnings: start.warnings,
        theme_warnings,
        now: unix_now(),
        utc_offset: utc_offset(),
    });
    let mut terminal = match ratatui::try_init() {
        Ok(terminal) => terminal,
        Err(err) => {
            ratatui::restore();
            return Err(err.into());
        }
    };
    release_mouse_on_panic();
    let mut mouse = false;
    let result = event_loop(
        &mut terminal,
        &mut app,
        &mut mouse,
        &start.history_path,
        &start.home,
    );
    if mouse {
        let _ = execute!(io::stdout(), DisableMouseCapture);
    }
    ratatui::restore();
    match result? {
        Some(save_error) => bail!("{save_error}"),
        None => Ok(()),
    }
}

/// Releases the mouse before the panic hook that `ratatui::try_init` installed restores the
/// terminal. Releasing a mouse that was never captured does nothing.
fn release_mouse_on_panic() {
    let restore = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        restore(info);
    }));
}

/// Captures or releases the mouse when the app's wish changed. `captured` is whether the
/// mouse is captured now.
fn follow_mouse(app: &App, captured: &mut bool) -> io::Result<()> {
    match (app.captures_mouse(), *captured) {
        (true, false) => execute!(io::stdout(), EnableMouseCapture)?,
        (false, true) => execute!(io::stdout(), DisableMouseCapture)?,
        _ => return Ok(()),
    }
    *captured = !*captured;
    Ok(())
}

/// The local time's offset from UTC in seconds, now.
fn utc_offset() -> i32 {
    chrono::Local::now().offset().local_minus_utc()
}

/// A scan running on its own thread.
struct Scanner {
    progress: Arc<Progress>,
    done: Receiver<Result<History>>,
    /// Another scan was asked for while this one ran.
    again: bool,
}

impl Scanner {
    /// Starts a scan of the app's root and tells the app.
    fn start(app: &mut App, history_path: &Path, home: &Path) -> Scanner {
        let config = app.config();
        let specs = config
            .agents
            .then(|| agents::specs(home, &config.custom_agents));
        let progress = Arc::new(Progress::default());
        let (tx, rx) = mpsc::channel();
        let (root, path, shared) = (
            app.root().to_path_buf(),
            history_path.to_path_buf(),
            progress.clone(),
        );
        thread::spawn(move || {
            let result = scan(&root, specs.as_deref(), &shared)
                .and_then(|snapshot| history::save(&path, snapshot))
                .and_then(|_| history::load(&path));
            let _ = tx.send(result);
        });
        app.set_scan(ScanState::Running { done: 0, total: 0 });
        Scanner {
            progress,
            done: rx,
            again: false,
        }
    }

    fn counts(&self) -> (usize, usize) {
        (
            self.progress.done.load(Ordering::Relaxed),
            self.progress.total.load(Ordering::Relaxed),
        )
    }
}

/// Returns a config save error to print once the terminal is restored. `mouse` is whether
/// the mouse is captured.
fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    mouse: &mut bool,
    history_path: &Path,
    home: &Path,
) -> Result<Option<String>> {
    let mut scanner = Some(Scanner::start(app, history_path, home));
    let mut dirty = true;
    let mut drawn_at = Instant::now();
    loop {
        follow_mouse(app, mouse)?;
        let now = Instant::now();
        app.tick(now, unix_now());
        let animating = app.next_frame(now);
        if dirty || animating.is_some() || now - drawn_at >= IDLE_REDRAW {
            terminal.draw(|frame| app.draw(frame))?;
            dirty = false;
            drawn_at = now;
        }
        let wait = match (animating, &scanner) {
            (Some(at), _) => at.saturating_duration_since(now),
            (None, Some(_)) => PROGRESS_EVERY,
            (None, None) => IDLE_REDRAW,
        };
        if event::poll(wait)? {
            let effect = match event::read()? {
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    dirty = true;
                    app.handle_key(key)
                }
                Event::Mouse(event) if !matches!(event.kind, MouseEventKind::Moved) => {
                    dirty = true;
                    app.handle_mouse(event)
                }
                Event::Resize(..) => {
                    dirty = true;
                    None
                }
                _ => None,
            };
            let rescan = match effect {
                Some(Effect::Quit { save_error }) => return Ok(save_error),
                Some(Effect::Rescan) => true,
                Some(Effect::Open(root)) => {
                    let snapshots = history::load(history_path)
                        .map(|history| of_root(&history, &root))
                        .unwrap_or_default();
                    app.open(root, snapshots);
                    true
                }
                None => false,
            };
            match &mut scanner {
                Some(running) => running.again |= rescan,
                None if rescan => scanner = Some(Scanner::start(app, history_path, home)),
                None => {}
            }
        }
        let Some(running) = &scanner else { continue };
        let finished = match running.done.try_recv() {
            Err(TryRecvError::Empty) => {
                let (done, total) = running.counts();
                if app.scan_state() != &(ScanState::Running { done, total }) {
                    app.set_scan(ScanState::Running { done, total });
                    dirty = true;
                }
                continue;
            }
            Ok(result) => result,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("the scan stopped")),
        };
        let again = running.again;
        scanner = None;
        dirty = true;
        match finished {
            Ok(history) => {
                let snapshots = of_root(&history, app.root());
                app.scanned(snapshots);
            }
            Err(err) => app.set_scan(ScanState::Failed(format!("{err:#}"))),
        }
        if again {
            scanner = Some(Scanner::start(app, history_path, home));
        }
    }
}
