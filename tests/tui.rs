use std::collections::BTreeMap;
use std::path::PathBuf;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use spiscraft::config::Config;
use spiscraft::model::{Item, Kind, MIB, Project, SNAPSHOT_VERSION, Snapshot};
use spiscraft::theme::{self, Theme};
use spiscraft::tui::{App, Effect, Setup};

const ROOT: &str = "/work";
const NOW: i64 = 1_798_560_000;
const HOUR: i64 = 3_600;

fn project(name: &str, items: &[(&str, Kind, u64)]) -> Project {
    Project {
        name: name.to_owned(),
        worktree_of: None,
        branch: None,
        items: items
            .iter()
            .map(|&(path, kind, mib)| Item {
                path: path.to_owned(),
                kind,
                bytes: mib * MIB,
                modified: NOW - HOUR,
            })
            .collect(),
        worktrees: Vec::new(),
    }
}

fn snapshot(taken_at: i64, projects: Vec<Project>) -> Snapshot {
    Snapshot {
        version: SNAPSHOT_VERSION,
        taken_at,
        last_seen_at: taken_at,
        root: ROOT.to_owned(),
        fs_free: 50 * 1024 * MIB,
        fs_total: 200 * 1024 * MIB,
        unreadable: 0,
        projects,
        agents: None,
    }
}

fn default_theme() -> Theme {
    theme::load("default", &std::env::temp_dir().join("spiscraft-no-config")).0
}

struct Harness {
    app: App,
    _dir: tempfile::TempDir,
    config_path: PathBuf,
}

fn harness(snapshots: Vec<Snapshot>, config: Config) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let app = App::new(Setup {
        root: PathBuf::from(ROOT),
        snapshots,
        config,
        config_path: config_path.clone(),
        theme_name: "default".to_owned(),
        theme: default_theme(),
        warnings: Vec::new(),
        now: NOW,
        utc_offset: 0,
    });
    Harness {
        app,
        _dir: dir,
        config_path,
    }
}

fn key_event(name: &str) -> KeyEvent {
    let (code, modifiers) = match name {
        "enter" => (KeyCode::Enter, KeyModifiers::NONE),
        "backspace" => (KeyCode::Backspace, KeyModifiers::NONE),
        "tab" => (KeyCode::Tab, KeyModifiers::NONE),
        "esc" => (KeyCode::Esc, KeyModifiers::NONE),
        _ if name.starts_with("ctrl+") => (
            KeyCode::Char(name.chars().last().unwrap()),
            KeyModifiers::CONTROL,
        ),
        _ => {
            let c = name.chars().next().unwrap();
            let shift = if c.is_ascii_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            (KeyCode::Char(c), shift)
        }
    };
    KeyEvent::new(code, modifiers)
}

impl Harness {
    fn press(&mut self, keys: &[&str]) -> Option<Effect> {
        keys.iter()
            .map(|k| self.app.handle_key(key_event(k)))
            .last()
            .flatten()
    }

    fn buffer(&mut self, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| self.app.draw(frame)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn screen(&mut self, width: u16, height: u16) -> Vec<String> {
        lines(&self.buffer(width, height))
    }

    /// The text of the row drawn with the selection colour.
    fn selected(&mut self) -> String {
        let buf = self.buffer(160, 45);
        let selected_bg = default_theme().selected_bg;
        let area = buf.area;
        (0..area.height)
            .find_map(|y| {
                let cells = (0..area.width).map(|x| &buf[(x, y)]);
                let hits = cells.filter(|c| c.bg == selected_bg).count();
                (hits > 20).then(|| {
                    let line: String = (0..area.width)
                        .filter(|&x| buf[(x, y)].bg == selected_bg)
                        .map(|x| buf[(x, y)].symbol())
                        .collect();
                    line.trim().to_owned()
                })
            })
            .unwrap_or_default()
    }
}

fn lines(buf: &Buffer) -> Vec<String> {
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn three_projects() -> Vec<Snapshot> {
    vec![snapshot(
        NOW - HOUR,
        vec![
            project("alpha", &[("node_modules", Kind::NodeModules, 300)]),
            project("beta", &[("target", Kind::RustTarget, 200)]),
            project("gamma", &[("", Kind::Other, 100)]),
        ],
    )]
}

fn keys(pairs: &[(&str, &str)]) -> Config {
    Config {
        keys: pairs
            .iter()
            .map(|&(a, k)| (a.to_owned(), k.to_owned()))
            .collect::<BTreeMap<_, _>>(),
        ..Config::default()
    }
}

#[test]
fn a_key_from_the_config_replaces_the_default() {
    let mut h = harness(three_projects(), keys(&[("down", "n")]));
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    h.press(&["j"]);
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    h.press(&["n"]);
    assert!(h.selected().starts_with("beta"), "{}", h.selected());
}

#[test]
fn two_actions_on_one_key_warn_and_the_later_loses_it() {
    let mut h = harness(three_projects(), keys(&[("rescan", "x"), ("quit", "x")]));
    assert!(h.screen(160, 45).last().unwrap().contains("1 warning"));
    assert_eq!(h.press(&["x"]), Some(Effect::Rescan));
    assert_eq!(h.press(&["q"]), None);
}

#[test]
fn gg_goes_to_the_top_and_quit_leaves() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["G"]);
    assert!(h.selected().starts_with("gamma"), "{}", h.selected());
    h.press(&["g", "g"]);
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    assert_eq!(h.press(&["q"]), Some(Effect::Quit { save_error: None }));
    assert!(!h.config_path.exists());
}
