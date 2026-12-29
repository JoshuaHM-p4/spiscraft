use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::style::Color;
use spiscraft::config::{Chart, Config, GraphSymbol};
use spiscraft::model::{Item, Kind, MIB, Project, SNAPSHOT_VERSION, Snapshot};
use spiscraft::theme::{self, Theme};
use spiscraft::tui::{App, Effect, Setup};

const ROOT: &str = "/work";
const NOW: i64 = 1_798_560_000;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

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
        theme_warnings: Vec::new(),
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
    let mut h = harness(three_projects(), keys(&[("rescan", "y"), ("quit", "y")]));
    assert!(h.screen(160, 45).last().unwrap().contains("1 warning"));
    assert_eq!(h.press(&["y"]), Some(Effect::Rescan));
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

fn worktree(name: &str, main: &str, branch: &str, mib: u64) -> Project {
    Project {
        worktree_of: Some(main.to_owned()),
        branch: Some(branch.to_owned()),
        ..project(name, &[("", Kind::Other, mib)])
    }
}

fn worktree_snapshot() -> Vec<Snapshot> {
    let mut repo = project("repo", &[("target", Kind::RustTarget, 500)]);
    repo.worktrees.push(spiscraft::model::Worktree {
        path: ".worktrees/spike".to_owned(),
        main_repo: "/work/repo".to_owned(),
        branch: Some("spike".to_owned()),
        bytes: 5 * MIB,
    });
    vec![snapshot(
        NOW - HOUR,
        vec![
            repo,
            worktree("repo-feat", "/work/repo", "feat-x", 50),
            worktree("loner", "/elsewhere/upstream", "fix-y", 400),
            project("plain", &[("", Kind::Other, 300)]),
        ],
    )]
}

/// The screen line holding `text`, and its index.
fn find(lines: &[String], text: &str) -> (usize, String) {
    lines
        .iter()
        .enumerate()
        .find(|(_, l)| l.contains(text))
        .map(|(i, l)| (i, l.clone()))
        .unwrap_or_else(|| panic!("no line with {text:?} in\n{}", lines.join("\n")))
}

#[test]
fn worktrees_hang_under_their_main_repository_in_both_list_modes() {
    let mut h = harness(worktree_snapshot(), Config::default());
    for mode in ["flat", "tree"] {
        let lines = h.screen(160, 45);
        let (repo, _) = find(&lines, "repo ");
        let (feat, feat_line) = find(&lines, "⎇ feat-x");
        let (spike, spike_line) = find(&lines, "⎇ spike");
        assert_eq!((feat, spike), (repo + 1, repo + 2), "{mode}");
        assert!(feat_line.contains(" ├─"), "{mode}: {feat_line}");
        assert!(
            feat_line.contains("⎇ feat-x repo-feat"),
            "{mode}: {feat_line}"
        );
        assert!(
            spike_line.contains("└─⎇ spike .worktrees/spike"),
            "{mode}: {spike_line}"
        );
        let (_, loner) = find(&lines, "loner");
        assert!(
            loner.contains("loner ⎇ fix-y of upstream"),
            "{mode}: {loner}"
        );
        assert!(!loner.contains('─'), "{mode}: {loner}");
        h.press(&["e"]);
    }
}

#[test]
fn in_and_out_without_the_tree() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["l"]);
    assert!(h.selected().starts_with("node_modules"), "{}", h.selected());
    h.press(&["backspace"]);
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    h.press(&["j", "l"]);
    assert!(h.selected().starts_with("target"), "{}", h.selected());
    h.press(&["h"]);
    assert!(h.selected().starts_with("beta"), "{}", h.selected());
}

#[test]
fn in_and_out_with_the_tree() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["e"]);
    assert!(h.selected().starts_with("[+]alpha"), "{}", h.selected());
    h.press(&["l"]);
    assert!(h.selected().starts_with("[-]alpha"), "{}", h.selected());
    h.press(&["l"]);
    assert!(
        h.selected().starts_with("└─node_modules"),
        "{}",
        h.selected()
    );
    h.press(&["h"]);
    assert!(h.selected().starts_with("[-]alpha"), "{}", h.selected());
    h.press(&["backspace"]);
    assert!(h.selected().starts_with("[+]alpha"), "{}", h.selected());
    h.press(&["j"]);
    assert!(h.selected().starts_with("[+]beta"), "{}", h.selected());
}

/// The project names in the order the list shows them.
fn order(h: &mut Harness, names: &[&str]) -> Vec<String> {
    let lines = h.screen(160, 45);
    let mut found: Vec<(usize, String)> = names
        .iter()
        .map(|n| (find(&lines, &format!("│{n} ")).0, (*n).to_owned()))
        .collect();
    found.sort();
    found.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn every_sort_order_and_its_reverse() {
    let mut old = snapshot(
        NOW - 2 * 86_400,
        vec![
            project("big", &[("", Kind::Other, 900)]),
            project("grower", &[("", Kind::Other, 100)]),
            project("fresh", &[("", Kind::Other, 300)]),
        ],
    );
    old.projects
        .push(project("aardvark", &[("", Kind::Other, 200)]));
    let mut now = snapshot(
        NOW - HOUR,
        vec![
            project("big", &[("", Kind::Other, 900)]),
            project("grower", &[("", Kind::Other, 600)]),
            project("fresh", &[("", Kind::Other, 300)]),
            project("aardvark", &[("", Kind::Other, 210)]),
        ],
    );
    now.projects[2].items[0].modified = NOW - 60;
    now.projects[0].items[0].modified = NOW - 30 * 86_400;
    let mut h = harness(vec![old, now], Config::default());
    let names = ["big", "grower", "fresh", "aardvark"];
    assert_eq!(
        order(&mut h, &names),
        ["big", "grower", "fresh", "aardvark"]
    );
    h.press(&["s"]);
    assert_eq!(
        order(&mut h, &names),
        ["grower", "aardvark", "big", "fresh"]
    );
    h.press(&["s"]);
    assert_eq!(
        order(&mut h, &names),
        ["fresh", "aardvark", "grower", "big"]
    );
    h.press(&["s"]);
    assert_eq!(
        order(&mut h, &names),
        ["aardvark", "big", "fresh", "grower"]
    );
    h.press(&["S"]);
    assert_eq!(
        order(&mut h, &names),
        ["grower", "fresh", "big", "aardvark"]
    );
    h.press(&["s"]);
    assert_eq!(
        order(&mut h, &names),
        ["aardvark", "fresh", "grower", "big"]
    );
}

#[test]
fn columns_sit_close_to_the_longest_name_and_names_stop_at_the_cap() {
    let longest = "a-rather-long-project-name";
    let mut h = harness(
        vec![snapshot(
            NOW - HOUR,
            vec![
                project(longest, &[("", Kind::Other, 4000)]),
                project("x", &[("", Kind::Other, 10)]),
            ],
        )],
        Config::default(),
    );
    let lines = h.screen(200, 45);
    let (_, line) = find(&lines, longest);
    let cells: Vec<char> = line.chars().collect();
    let text: String = cells.iter().collect();
    let name_start = text.chars().position(|c| c == 'a').unwrap();
    let name_end = name_start + longest.len();
    let size_start = (name_end..cells.len()).find(|&x| cells[x] != ' ').unwrap();
    assert_eq!(size_start - name_end, 2, "{line}");
    let size: String = cells[size_start..size_start + 8].iter().collect();
    assert_eq!(size, "3.91 GiB");

    let huge = "n".repeat(60);
    let mut h = harness(
        vec![snapshot(
            NOW - HOUR,
            vec![project(&huge, &[("", Kind::Other, 4000)])],
        )],
        Config::default(),
    );
    let lines = h.screen(200, 45);
    let (_, line) = find(&lines, "nnnn");
    let start = line.chars().position(|c| c == 'n').unwrap();
    let cut = format!("{}…  3.91 GiB", "n".repeat(33));
    assert_eq!(
        line.chars()
            .skip(start)
            .take(cut.chars().count())
            .collect::<String>(),
        cut
    );
}

const PANELS: [&str; 4] = ["┐disk┌", "┐chart", "┐agents┌", "┐projects"];

/// Which panels the screen shows, by their titles.
fn panels(h: &mut Harness, width: u16, height: u16) -> Vec<&'static str> {
    let text = h.screen(width, height).join("\n");
    PANELS.into_iter().filter(|p| text.contains(p)).collect()
}

#[test]
fn each_panel_key_hides_and_shows_its_panel() {
    let mut h = harness(three_projects(), Config::default());
    assert_eq!(panels(&mut h, 160, 45), PANELS);
    for (key, title) in ["d", "c", "a", "p"].into_iter().zip(PANELS) {
        h.press(&[key]);
        assert!(
            !panels(&mut h, 160, 45).contains(&title),
            "{key} hides {title}"
        );
        h.press(&[key]);
        assert!(
            panels(&mut h, 160, 45).contains(&title),
            "{key} shows {title}"
        );
    }
    h.press(&["d", "c", "a", "p"]);
    assert_eq!(panels(&mut h, 160, 45), Vec::<&str>::new());
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("Press d disk, c chart, a agents, p projects to show them again."),
        "{text}"
    );
}

#[test]
fn layouts_by_window_size() {
    let mut h = harness(three_projects(), Config::default());
    assert_eq!(panels(&mut h, 160, 45), PANELS);
    assert_eq!(panels(&mut h, 100, 30), PANELS);
    assert_eq!(panels(&mut h, 80, 24), ["┐disk┌", "┐chart", "┐projects"]);
    let lines = h.screen(80, 24);
    let row = |title: &str| find(&lines, title).0;
    assert!(row("┐projects") < row("┐chart") && row("┐chart") < row("┐disk┌"));
    assert_eq!(panels(&mut h, 60, 15), ["┐projects"]);
    assert_eq!(panels(&mut h, 120, 15), ["┐projects"]);
    assert_eq!(h.screen(1, 1), ["s"]);
    assert_eq!(h.screen(12, 2)[0].trim_end(), "spiscraft");
}

/// The chart panel's title line.
fn chart_title(h: &mut Harness) -> String {
    let lines = h.screen(160, 45);
    let line = find(&lines, "┐chart").1;
    let start = line.find("┐chart").unwrap();
    let end = start + line[start..].find('┌').unwrap();
    line[start + "┐".len()..end].to_owned()
}

#[test]
fn chart_keys_cycle_the_charts_and_the_title_follows_the_cursor_in() {
    let mut h = harness(three_projects(), Config::default());
    assert_eq!(chart_title(&mut h), "chart · bars · all projects");
    for chart in ["growth", "kinds", "age", "timeline", "treemap", "bars"] {
        h.press(&["v"]);
        assert_eq!(
            chart_title(&mut h),
            format!("chart · {chart} · all projects")
        );
    }
    h.press(&["V"]);
    assert_eq!(chart_title(&mut h), "chart · treemap · all projects");
    h.press(&["l"]);
    assert_eq!(chart_title(&mut h), "chart · treemap · alpha");
    h.press(&["h", "e", "j", "l"]);
    assert_eq!(chart_title(&mut h), "chart · treemap · all projects");
    h.press(&["l"]);
    assert_eq!(chart_title(&mut h), "chart · treemap · beta");
}

fn grown() -> Vec<Snapshot> {
    vec![
        snapshot(
            NOW - 2 * 86_400,
            vec![project(
                "alpha",
                &[("node_modules", Kind::NodeModules, 100)],
            )],
        ),
        snapshot(
            NOW - HOUR,
            vec![project(
                "alpha",
                &[("node_modules", Kind::NodeModules, 300)],
            )],
        ),
    ]
}

#[test]
fn a_change_animates_once_and_then_the_app_waits() {
    let start = Instant::now();
    let mut h = harness(grown(), Config::default());
    assert!(h.app.next_frame(start).is_some());
    let first = h.buffer(160, 45);
    h.app.tick(start, NOW);
    let later = start + Duration::from_secs(2);
    h.app.tick(later, NOW);
    assert_eq!(h.app.next_frame(later), None);
    let settled = h.buffer(160, 45);
    assert_ne!(first, settled);

    let still = Config {
        animations: false,
        ..Config::default()
    };
    let mut h = harness(grown(), still);
    assert_eq!(h.app.next_frame(start), None);
    assert_eq!(h.buffer(160, 45), settled);
    h.press(&["."]);
    assert_eq!(h.app.next_frame(start), None);
}

#[test]
fn tab_shows_the_agents_and_says_when_a_snapshot_has_none() {
    let mut with_agents = three_projects();
    with_agents[0].agents = Some(vec![
        project(
            "Claude Code",
            &[("~/.claude/projects", Kind::Sessions, 700)],
        ),
        project("Cursor", &[("~/.cursor/extensions", Kind::Plugins, 90)]),
    ]);
    let mut h = harness(with_agents, Config::default());
    h.press(&["tab"]);
    assert!(h.selected().starts_with("Claude Code"), "{}", h.selected());
    h.press(&["j"]);
    assert!(h.selected().starts_with("Cursor"), "{}", h.selected());
    h.press(&["tab"]);
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());

    let mut h = harness(three_projects(), Config::default());
    h.press(&["tab"]);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("This snapshot did not measure AI agents."),
        "{text}"
    );
    assert!(text.contains("not measured in this snapshot"), "{text}");
}

#[test]
fn the_agents_panel_shows_names_whole_up_to_22_cells() {
    let mut with_agents = three_projects();
    with_agents[0].agents = Some(vec![
        project(
            "Playwright browsers",
            &[("~/.cache/ms-playwright", Kind::Runtime, 900)],
        ),
        project(
            "An agent with a long name",
            &[("~/.long", Kind::Sessions, 100)],
        ),
    ]);
    let mut h = harness(with_agents, Config::default());
    let text = h.screen(160, 45).join("\n");
    assert!(text.contains("Playwright browsers "), "{text}");
    assert!(text.contains("An agent with a long n "), "{text}");
}

#[test]
fn the_menu_previews_a_theme_and_saves_the_config_when_it_closes() {
    let dir = tempfile::tempdir().unwrap();
    let (terminal, _) = theme::load("terminal", dir.path());
    let mut h = harness(three_projects(), Config::default());
    assert_eq!(h.buffer(160, 45)[(0, 0)].fg, default_theme().disk_box);
    h.press(&["esc", "l"]);
    assert_eq!(h.buffer(160, 45)[(0, 0)].fg, terminal.disk_box);
    assert!(!h.config_path.exists());
    h.press(&["esc"]);
    let (saved, warnings) = Config::load(&h.config_path);
    assert_eq!(warnings, Vec::<String>::new());
    assert_eq!(saved.theme, "terminal");
}

#[test]
fn choosing_another_graph_symbol_in_the_menu_redraws_the_bars_in_it() {
    let mut h = harness(three_projects(), Config::default());
    let count = |screen: &[String], glyph: char| {
        screen
            .iter()
            .map(|line| line.chars().filter(|&c| c == glyph).count())
            .sum::<usize>()
    };
    let before = h.screen(160, 45);
    assert!(count(&before, '⣿') > 0);
    assert_eq!(count(&before, '█'), 0);
    h.press(&["esc", "j", "j", "j", "j", "l"]);
    let menu = h.screen(160, 45).join("\n");
    assert!(menu.contains("graph symbol"), "{menu}");
    assert!(menu.contains("block"), "{menu}");
    h.press(&["esc"]);
    let after = h.screen(160, 45);
    assert_eq!(count(&after, '⣿'), 0);
    assert!(count(&after, '█') > 0);
    assert_eq!(
        Config::load(&h.config_path).0.graph_symbol,
        GraphSymbol::Block
    );
}

#[test]
fn the_menu_refuses_a_missing_project_directory_and_says_why() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["esc", "G", "enter"]);
    let typed: Vec<String> = "/no/such/dir".chars().map(String::from).collect();
    let typed: Vec<&str> = typed.iter().map(String::as_str).collect();
    h.press(&typed);
    assert_eq!(h.press(&["enter"]), None);
    let text = h.screen(160, 45).join("\n");
    assert!(text.contains("Cannot open /no/such/dir"), "{text}");
    assert!(text.contains("No such file or directory"), "{text}");
}

#[test]
fn the_menu_refuses_a_key_another_action_has_and_names_it() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["esc", "tab", "enter", "k"]);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("k is already the key of up; choose another"),
        "{text}"
    );
    h.press(&["enter", "n", "esc"]);
    h.press(&["n"]);
    assert!(h.selected().starts_with("beta"), "{}", h.selected());
    assert_eq!(Config::load(&h.config_path).0.keys["down"], "n");
}

#[test]
fn the_menu_shows_the_wordmark_only_when_the_window_is_wide_enough() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["esc"]);
    let wide = h.screen(160, 45).join("\n");
    assert!(wide.contains("▄▄▄▄▄"), "{wide}");
    assert!(!wide.contains(" spiscraft "), "{wide}");
    let narrow = h.screen(140, 45).join("\n");
    assert!(narrow.contains(" spiscraft "), "{narrow}");
    assert!(!narrow.contains("▄▄▄▄▄"), "{narrow}");
}

/// The distinct foreground colours of the wordmark's glyphs in the menu at 160x45, and the
/// distinct backgrounds other than the terminal's behind them, each sorted.
fn wordmark_colors(h: &mut Harness) -> (Vec<Color>, Vec<Color>) {
    let buf = h.buffer(160, 45);
    let screen = lines(&buf);
    let top = screen.iter().position(|l| l.contains("▄▄▄▄▄")).unwrap() as u16;
    // The wordmark is 144 columns wide and centred.
    let left = (160 - 144) / 2;
    let (mut fgs, mut bgs) = (Vec::new(), Vec::new());
    for y in top..top + 12 {
        for x in left..left + 144 {
            let cell = &buf[(x, y)];
            if cell.symbol() == " " {
                continue;
            }
            fgs.push(cell.fg);
            if cell.bg != Color::Reset {
                bgs.push(cell.bg);
            }
        }
    }
    for colors in [&mut fgs, &mut bgs] {
        colors.sort_by_key(|c| format!("{c:?}"));
        colors.dedup();
    }
    (fgs, bgs)
}

#[test]
fn the_wordmark_takes_its_colours_from_the_theme_and_follows_a_theme_change() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["esc"]);
    let lit = Color::Rgb(0x56, 0xd3, 0x64);
    let edge = Color::Rgb(0x3c, 0x94, 0x46);
    let unlit = Color::Rgb(0x48, 0x4f, 0x58);
    assert_eq!(
        wordmark_colors(&mut h),
        (vec![edge, unlit, lit], vec![edge])
    );
    // The next theme is terminal, which draws it in the ANSI colours the art was made in.
    h.press(&["l"]);
    assert_eq!(
        wordmark_colors(&mut h),
        (
            vec![Color::DarkGray, Color::Green, Color::LightGreen],
            vec![Color::Green]
        )
    );
}

/// A project whose items are `(path, MiB, modified)`, all of kind other.
fn dated(name: &str, items: &[(&str, u64, i64)]) -> Project {
    let mut p = project(
        name,
        &items
            .iter()
            .map(|&(path, mib, _)| (path, Kind::Other, mib))
            .collect::<Vec<_>>(),
    );
    for (item, &(_, _, modified)) in p.items.iter_mut().zip(items) {
        item.modified = modified;
    }
    p
}

/// The app comparing `now`, scanned an hour ago, with `base`, scanned two days ago, settled.
fn compared(base: Vec<Project>, now: Vec<Project>) -> Harness {
    let still = Config {
        animations: false,
        ..Config::default()
    };
    harness(
        vec![snapshot(NOW - 2 * DAY, base), snapshot(NOW - HOUR, now)],
        still,
    )
}

/// The caption under the bar labelled `label` in the chart, `None` when the bar has none.
fn caption(h: &mut Harness, label: &str) -> Option<String> {
    let lines = h.screen(160, 45);
    let row = lines
        .iter()
        .position(|l| l.starts_with(&format!("│{label} ")))
        .unwrap_or_else(|| panic!("no bar {label:?} in\n{}", lines.join("\n")));
    let chart = lines[row + 2].split('│').nth(1).unwrap().trim_end();
    chart.contains(" → ").then(|| chart.to_owned())
}

#[test]
fn each_changed_bar_is_captioned_with_when_its_own_project_last_changed() {
    let mut h = compared(
        vec![
            dated("alpha", &[("src", 100, NOW - 3 * DAY)]),
            dated("beta", &[("src", 300, NOW - 4 * DAY)]),
            dated("same", &[("src", 70, NOW - 6 * DAY)]),
            dated("unknown", &[("src", 10, 0)]),
            dated("gone", &[("src", 50, NOW - 5 * DAY)]),
            dated("stale", &[("src", 10, NOW - 6 * DAY)]),
            dated("backwards", &[("src", 10, NOW - 90 * 60)]),
        ],
        vec![
            dated("alpha", &[("src", 300, NOW - 2 * HOUR)]),
            dated("beta", &[("src", 100, NOW - 3 * HOUR)]),
            dated("same", &[("src", 70, NOW - 6 * DAY)]),
            dated("unknown", &[("src", 30, NOW - 5 * HOUR)]),
            dated("fresh", &[("src", 20, NOW - 4 * HOUR)]),
            dated("stale", &[("src", 30, 0)]),
            dated("backwards", &[("src", 30, NOW - 6 * HOUR)]),
        ],
    );
    let expected = [
        ("alpha", Some("Dec 26 16:00:00 → Dec 29 14:00:00")),
        ("beta", Some("Dec 25 16:00:00 → Dec 29 13:00:00")),
        ("same", None),
        ("unknown", Some("Dec 27 16:00:00 → Dec 29 11:00:00")),
        ("fresh", Some("Dec 27 16:00:00 → Dec 29 12:00:00")),
        ("gone", Some("Dec 24 16:00:00 → Dec 29 15:00:00")),
        ("stale", Some("Dec 23 16:00:00 → Dec 29 15:00:00")),
        ("backwards", Some("Dec 29 14:30:00 → Dec 29 15:00:00")),
    ];
    for (label, want) in expected {
        assert_eq!(caption(&mut h, label).as_deref(), want, "{label}");
    }
}

#[test]
fn item_bars_are_captioned_with_when_their_own_item_last_changed() {
    let mut h = compared(
        vec![dated(
            "app",
            &[("src", 10, NOW - 3 * DAY), ("target", 100, NOW - 4 * DAY)],
        )],
        vec![dated(
            "app",
            &[("src", 40, NOW - 2 * HOUR), ("target", 300, NOW - 3 * HOUR)],
        )],
    );
    h.press(&["l"]);
    assert_eq!(
        caption(&mut h, "src").as_deref(),
        Some("Dec 26 16:00:00 → Dec 29 14:00:00")
    );
    assert_eq!(
        caption(&mut h, "target").as_deref(),
        Some("Dec 25 16:00:00 → Dec 29 13:00:00")
    );
}

fn menu_open(h: &mut Harness) -> bool {
    h.screen(160, 45).join("\n").contains("┐menu┌")
}

#[test]
fn escape_opens_the_menu_from_the_top_and_from_inside_an_entry_and_m_does_nothing() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["m"]);
    assert!(!menu_open(&mut h));
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    h.press(&["esc"]);
    assert!(menu_open(&mut h));
    h.press(&["esc"]);
    assert!(!menu_open(&mut h));
    h.press(&["l", "esc"]);
    assert!(menu_open(&mut h));
    h.press(&["esc"]);
    assert!(h.selected().starts_with("node_modules"), "{}", h.selected());
    h.press(&["h"]);
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    h.press(&["l", "backspace"]);
    assert!(h.selected().starts_with("alpha"), "{}", h.selected());
    let footer = h.screen(160, 45).pop().unwrap();
    assert!(footer.contains("esc menu"), "{footer}");
}

#[test]
fn escape_closes_help_and_cancels_the_directory_field_and_a_key_capture() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["?"]);
    assert!(h.screen(160, 45).join("\n").contains("┐help┌"));
    h.press(&["esc"]);
    assert!(!h.screen(160, 45).join("\n").contains("┐help┌"));

    h.press(&["esc", "G", "enter", "/"]);
    assert!(h.screen(160, 45).join("\n").contains("/▏"));
    h.press(&["esc"]);
    let text = h.screen(160, 45).join("\n");
    assert!(text.contains("┐menu┌") && text.contains("/work"), "{text}");

    h.press(&["tab", "enter"]);
    assert!(h.screen(160, 45).join("\n").contains("press a key…"));
    h.press(&["esc"]);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("┐menu┌") && !text.contains("press a key…"),
        "{text}"
    );
    h.press(&["esc"]);
    assert!(!menu_open(&mut h));
}

fn showing(chart: Chart) -> Config {
    Config {
        chart,
        animations: false,
        ..Config::default()
    }
}

/// The text of the chart panel's lines, between its borders, from its title down.
fn chart_lines(h: &mut Harness) -> Vec<String> {
    let lines = h.screen(160, 45);
    let (top, _) = find(&lines, "┐chart");
    lines[top + 1..]
        .iter()
        .take_while(|l| !l.starts_with('╰'))
        .map(|l| {
            l.split('│')
                .nth(1)
                .unwrap_or_default()
                .trim_end()
                .to_owned()
        })
        .collect()
}

/// The text the chart draws in the selection colour.
fn chart_selected(h: &mut Harness) -> String {
    let buf = h.buffer(160, 45);
    let selected_bg = default_theme().selected_bg;
    (0..45)
        .map(|y| {
            (1..71)
                .filter(|&x| buf[(x, y)].bg == selected_bg)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn changed() -> Harness {
    let still = showing(Chart::Growth);
    harness(
        vec![
            snapshot(
                NOW - 2 * DAY,
                vec![
                    project("alpha", &[("node_modules", Kind::NodeModules, 100)]),
                    project(
                        "beta",
                        &[("target", Kind::RustTarget, 300), (".git", Kind::Git, 10)],
                    ),
                    project("gone", &[("", Kind::Other, 40)]),
                ],
            ),
            snapshot(
                NOW - HOUR,
                vec![
                    project("alpha", &[("node_modules", Kind::NodeModules, 400)]),
                    project(
                        "beta",
                        &[("target", Kind::RustTarget, 100), (".git", Kind::Git, 30)],
                    ),
                    project("fresh", &[("", Kind::Other, 60)]),
                ],
            ),
        ],
        still,
    )
}

#[test]
fn the_growth_chart_ranks_what_moved_with_its_totals_in_the_border() {
    let mut h = changed();
    let lines = h.screen(160, 45);
    let (_, title) = find(&lines, "┐chart");
    assert!(title.contains("┐+360.0 MiB -220.0 MiB┌"), "{title}");
    let chart = chart_lines(&mut h);
    let names: Vec<String> = chart
        .iter()
        .filter(|l| l.contains(" MiB"))
        .map(|l| l.split_whitespace().next().unwrap().to_owned())
        .collect();
    assert_eq!(names, ["alpha", "beta", "fresh", "gone"]);
    let beta = &chart[2];
    assert!(beta.ends_with("-180.0 MiB 130.0 MiB"), "{beta}");
    let alpha = chart_selected(&mut h);
    assert!(
        alpha.starts_with("alpha ") && alpha.ends_with(" +300.0 MiB 400.0 MiB"),
        "{alpha}"
    );
    h.press(&["j"]);
    assert!(
        chart_selected(&mut h).starts_with("beta"),
        "{}",
        chart_selected(&mut h)
    );
}

#[test]
fn the_growth_chart_says_when_nothing_moved_or_there_is_nothing_to_compare() {
    let mut h = harness(three_projects(), showing(Chart::Growth));
    let chart = chart_lines(&mut h).join("\n");
    assert!(
        chart.contains("growth needs a second snapshot to compare with"),
        "{chart}"
    );

    let mut same = three_projects();
    same.insert(0, snapshot(NOW - 2 * DAY, same[0].projects.clone()));
    let mut h = harness(same, showing(Chart::Growth));
    let chart = chart_lines(&mut h).join("\n");
    assert!(
        chart.contains("nothing moved by 1 MiB or more since 1 day (Dec 27 16:00:00)"),
        "{chart}"
    );
}

#[test]
fn the_age_chart_buckets_the_bytes_and_selects_the_cursors_bucket() {
    let mut h = harness(
        vec![snapshot(
            NOW - HOUR,
            vec![
                dated("fresh", &[("src", 300, NOW - HOUR)]),
                dated("stale", &[("src", 200, NOW - 100 * DAY)]),
            ],
        )],
        showing(Chart::Age),
    );
    let chart = chart_lines(&mut h);
    let bucket = |name: &str| {
        chart
            .iter()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("no {name} in\n{}", chart.join("\n")))
            .clone()
    };
    assert!(bucket("under a week").ends_with("300.0 MiB · 0.0 MiB rebuildable"));
    assert!(bucket("3 to 12 months").ends_with("200.0 MiB · 0.0 MiB rebuildable"));
    assert!(bucket("over a year").ends_with("0.0 MiB · 0.0 MiB rebuildable"));
    assert!(!chart.iter().any(|l| l.starts_with("unknown")));
    assert!(
        chart
            .iter()
            .any(|l| l == "200.0 MiB untouched for 90 days or more, 0.0 MiB of it rebuildable"),
        "{}",
        chart.join("\n")
    );
    assert!(chart_selected(&mut h).starts_with("under a week"));
    h.press(&["j"]);
    assert!(chart_selected(&mut h).starts_with("3 to 12 months"));
}

/// Twenty projects listed p00 to p19 by size, where only p03 grew and p05 shrank since the
/// baseline, and only p19 was last touched more than a week ago.
fn twenty_projects() -> Harness {
    let projects = |p03: u64, p05: u64| -> Vec<Project> {
        (0..20u64)
            .map(|i| {
                let mib = match i {
                    3 => p03,
                    5 => p05,
                    _ => 2000 - 50 * i,
                };
                let modified = if i == 19 { NOW - 10 * DAY } else { NOW - HOUR };
                dated(&format!("p{i:02}"), &[("src", mib, modified)])
            })
            .collect()
    };
    compared(projects(1350, 1850), projects(1850, 1750))
}

fn chart_has(h: &mut Harness, start: &str) -> bool {
    chart_lines(h).iter().any(|l| l.starts_with(start))
}

#[test]
fn growth_and_age_open_from_their_first_row_after_the_bars_scrolled() {
    let mut h = twenty_projects();
    h.press(&["G"]);
    assert!(chart_selected(&mut h).starts_with("p19"));
    assert!(!chart_has(&mut h, "p00"));

    // p19 did not move, so growth selects nothing and shows its ranking from the top.
    h.press(&["v"]);
    let chart = chart_lines(&mut h).join("\n");
    assert!(
        chart_has(&mut h, "p03") && chart_has(&mut h, "p05"),
        "{chart}"
    );
    assert_eq!(chart_selected(&mut h), "");

    // p19 is in the second bucket, and every bucket fits.
    h.press(&["v", "v"]);
    assert!(
        chart_has(&mut h, "under a week"),
        "{}",
        chart_lines(&mut h).join("\n")
    );
    assert!(chart_selected(&mut h).starts_with("a week to a month"));
}

#[test]
fn the_bars_reopen_from_their_first_row_when_the_selection_fits_there() {
    let mut h = twenty_projects();
    h.press(&["G"]);
    assert!(!chart_has(&mut h, "p00"));
    h.press(&["V"]);
    assert_eq!(chart_title(&mut h), "chart · treemap · all projects");
    h.press(&["g", "g", "j", "j", "j", "v"]);
    assert!(chart_selected(&mut h).starts_with("p03"));
    assert!(
        chart_has(&mut h, "p00"),
        "{}",
        chart_lines(&mut h).join("\n")
    );
}

/// The left column at 160 columns: the disk, chart and agents panels.
const LEFT: std::ops::Range<u16> = 0..72;
/// The right column at 160 columns: the list.
const RIGHT: std::ops::Range<u16> = 72..160;

/// The cell where `text` first starts on row `y` within `columns`.
fn start_in_row(buf: &Buffer, y: u16, text: &str, columns: &std::ops::Range<u16>) -> Option<u16> {
    let mut line = String::new();
    let mut starts = Vec::new();
    for x in columns.clone() {
        starts.push((line.len(), x));
        line.push_str(buf[(x, y)].symbol());
    }
    let at = line.find(text)?;
    starts
        .iter()
        .find(|&&(byte, _)| byte == at)
        .map(|&(_, x)| x)
}

/// The cell where `text` first starts, top to bottom, within `columns` of a 160x45 screen.
fn spot(buf: &Buffer, text: &str, columns: std::ops::Range<u16>) -> (u16, u16) {
    (0..buf.area.height)
        .find_map(|y| start_in_row(buf, y, text, &columns).map(|x| (x, y)))
        .unwrap_or_else(|| panic!("no {text:?} in\n{}", lines(buf).join("\n")))
}

fn mouse(kind: MouseEventKind, (column, row): (u16, u16)) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

const LEFT_CLICK: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

impl Harness {
    /// Draws a 160x45 screen and clicks the first cell of `text` within `columns`.
    fn click(&mut self, text: &str, columns: std::ops::Range<u16>) -> Option<Effect> {
        let at = spot(&self.buffer(160, 45), text, columns);
        self.app.handle_mouse(mouse(LEFT_CLICK, at))
    }

    /// Draws a 160x45 screen and sends `kind` at `at`.
    fn mouse_at(&mut self, kind: MouseEventKind, at: (u16, u16)) -> Option<Effect> {
        self.buffer(160, 45);
        self.app.handle_mouse(mouse(kind, at))
    }

    /// The list row in the selection colour.
    fn list_selected(&mut self) -> String {
        let buf = self.buffer(160, 45);
        let selected_bg = default_theme().selected_bg;
        (0..45)
            .map(|y| {
                RIGHT
                    .filter(|&x| buf[(x, y)].bg == selected_bg)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .find(|line| !line.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .to_owned()
    }
}

#[test]
fn a_click_on_a_list_row_selects_it_and_a_second_click_goes_in() {
    let mut h = harness(three_projects(), Config::default());
    h.click("beta", RIGHT);
    assert!(
        h.list_selected().starts_with("beta"),
        "{}",
        h.list_selected()
    );
    h.click("beta", RIGHT);
    assert!(
        h.list_selected().starts_with("target"),
        "{}",
        h.list_selected()
    );
    assert_eq!(chart_title(&mut h), "chart · bars · beta");
}

#[test]
fn a_click_on_a_fold_marker_expands_and_collapses_its_row() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["e"]);
    h.click("[+]beta", RIGHT);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("[-]beta") && text.contains("└─target"),
        "{text}"
    );
    assert!(
        h.list_selected().starts_with("[-]beta"),
        "{}",
        h.list_selected()
    );
    h.click("[-]beta", RIGHT);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("[+]beta") && !text.contains("└─target"),
        "{text}"
    );
}

fn spread() -> Vec<Snapshot> {
    vec![snapshot(
        NOW - HOUR,
        vec![
            project("zed", &[("", Kind::Other, 300)]),
            project("alpha", &[("", Kind::Other, 100)]),
            project("mid", &[("", Kind::Other, 200)]),
        ],
    )]
}

#[test]
fn a_click_on_a_column_header_sorts_by_it_and_again_reverses() {
    let mut h = harness(spread(), Config::default());
    let names = ["zed", "alpha", "mid"];
    assert_eq!(order(&mut h, &names), ["zed", "mid", "alpha"]);
    h.click("Name", RIGHT);
    assert_eq!(order(&mut h, &names), ["alpha", "mid", "zed"]);
    h.click("Name", RIGHT);
    assert_eq!(order(&mut h, &names), ["zed", "mid", "alpha"]);
    assert!(h.screen(160, 45)[0].contains("sort name ↑"));
    h.click("Size", RIGHT);
    assert_eq!(order(&mut h, &names), ["zed", "mid", "alpha"]);
    assert!(h.screen(160, 45)[0].contains("sort size┌"));
    h.click("Size", RIGHT);
    assert_eq!(order(&mut h, &names), ["alpha", "mid", "zed"]);
}

fn with_agents() -> Vec<Snapshot> {
    let mut snapshots = three_projects();
    snapshots[0].agents = Some(vec![
        project(
            "Claude Code",
            &[("~/.claude/projects", Kind::Sessions, 700)],
        ),
        project("Cursor", &[("~/.cursor/extensions", Kind::Plugins, 90)]),
    ]);
    snapshots
}

#[test]
fn a_click_on_projects_or_agents_in_the_list_title_shows_that_source() {
    let mut h = harness(with_agents(), Config::default());
    h.click("agents┌", RIGHT);
    assert!(
        h.list_selected().starts_with("Claude Code"),
        "{}",
        h.list_selected()
    );
    h.click("projects agents", RIGHT);
    assert!(
        h.list_selected().starts_with("alpha"),
        "{}",
        h.list_selected()
    );
}

#[test]
fn a_click_on_a_border_label_does_what_its_key_does() {
    let mut h = harness(three_projects(), Config::default());
    h.click("tree┌", RIGHT);
    assert!(
        h.list_selected().starts_with("[+]alpha"),
        "{}",
        h.list_selected()
    );
    h.click("sort size", RIGHT);
    assert!(h.screen(160, 45)[0].contains("sort change"));
    h.click("since 1 day", RIGHT);
    assert!(h.screen(160, 45)[0].contains("since 7 days"));
    h.click("scale each", LEFT);
    assert!(h.screen(160, 45).join("\n").contains("scale shared"));
    h.click("bars", LEFT);
    assert_eq!(chart_title(&mut h), "chart · growth · all projects");
}

#[test]
fn a_click_on_a_panel_title_does_not_hide_the_panel() {
    let mut h = harness(three_projects(), Config::default());
    h.click("disk", LEFT);
    h.click("chart", LEFT);
    assert_eq!(panels(&mut h, 160, 45), PANELS);
}

#[test]
fn a_click_on_a_chart_row_or_tile_selects_that_entry_in_the_list() {
    let mut h = harness(three_projects(), Config::default());
    let (_, title) = spot(&h.buffer(160, 45), "┐chart", LEFT);
    let (x, y) = spot(&h.buffer(160, 45), "gamma", LEFT);
    assert!(y > title);
    h.app.handle_mouse(mouse(LEFT_CLICK, (x, y)));
    assert!(
        h.list_selected().starts_with("gamma"),
        "{}",
        h.list_selected()
    );

    let mut h = changed();
    h.click("fresh", LEFT);
    assert!(
        h.list_selected().starts_with("fresh"),
        "{}",
        h.list_selected()
    );

    let mut h = harness(three_projects(), showing(Chart::Treemap));
    h.click("beta", LEFT);
    assert!(
        h.list_selected().starts_with("beta"),
        "{}",
        h.list_selected()
    );
}

#[test]
fn a_click_on_an_agent_shows_the_agents_with_it_selected() {
    let mut h = harness(with_agents(), Config::default());
    h.press(&["l"]);
    h.click("Cursor", LEFT);
    assert!(
        h.list_selected().starts_with("Cursor"),
        "{}",
        h.list_selected()
    );
}

#[test]
fn a_click_on_a_footer_hint_runs_its_action_and_a_hidden_panel_can_be_clicked_back() {
    let mut h = harness(three_projects(), Config::default());
    h.click("v chart", 0..160);
    assert_eq!(chart_title(&mut h), "chart · growth · all projects");
    h.press(&["d"]);
    assert!(!panels(&mut h, 160, 45).contains(&"┐disk┌"));
    h.click("d show disk", 0..160);
    assert!(panels(&mut h, 160, 45).contains(&"┐disk┌"));
    assert!(!h.screen(160, 45)[44].contains("show disk"));
    h.click("j", 0..1);
    assert!(
        h.list_selected().starts_with("beta"),
        "{}",
        h.list_selected()
    );
}

#[test]
fn the_wheel_moves_the_list_three_rows_and_stops_at_the_ends() {
    let many: Vec<Project> = (0..10)
        .map(|i| project(&format!("p{i}"), &[("", Kind::Other, 100 - i)]))
        .collect();
    let mut h = harness(vec![snapshot(NOW - HOUR, many)], Config::default());
    let down = MouseEventKind::ScrollDown;
    let up = MouseEventKind::ScrollUp;
    h.mouse_at(down, (100, 10));
    assert!(h.list_selected().starts_with("p3"), "{}", h.list_selected());
    h.mouse_at(down, (10, 20));
    assert!(h.list_selected().starts_with("p6"), "{}", h.list_selected());
    h.mouse_at(down, (100, 10));
    h.mouse_at(down, (100, 10));
    assert!(h.list_selected().starts_with("p9"), "{}", h.list_selected());
    h.mouse_at(up, (100, 10));
    assert!(h.list_selected().starts_with("p6"), "{}", h.list_selected());
    for _ in 0..3 {
        h.mouse_at(up, (100, 10));
    }
    assert!(h.list_selected().starts_with("p0"), "{}", h.list_selected());
}

#[test]
fn right_clicks_and_drags_do_nothing() {
    let mut h = harness(three_projects(), Config::default());
    let at = spot(&h.buffer(160, 45), "beta", RIGHT);
    h.mouse_at(MouseEventKind::Down(MouseButton::Right), at);
    h.mouse_at(MouseEventKind::Drag(MouseButton::Left), at);
    h.mouse_at(MouseEventKind::Up(MouseButton::Left), at);
    assert!(
        h.list_selected().starts_with("alpha"),
        "{}",
        h.list_selected()
    );
}

/// The menu's row in the selection colour.
fn menu_selected(h: &mut Harness) -> String {
    let buf = h.buffer(160, 45);
    let selected_bg = default_theme().selected_bg;
    let (_, top) = spot(&buf, "┐menu┌", 0..160);
    (top + 1..45)
        .map(|y| {
            (0..160)
                .filter(|&x| buf[(x, y)].bg == selected_bg)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .find(|line| line.len() > 30)
        .unwrap_or_default()
        .trim()
        .to_owned()
}

#[test]
fn in_the_menu_a_click_selects_a_row_and_a_second_click_changes_it() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["esc"]);
    h.click("animations", 0..160);
    assert!(
        menu_selected(&mut h).starts_with("animations"),
        "{}",
        menu_selected(&mut h)
    );
    assert!(menu_selected(&mut h).ends_with("on"));
    h.click("animations", 0..160);
    assert!(
        menu_selected(&mut h).ends_with("off"),
        "{}",
        menu_selected(&mut h)
    );
    let animations = spot(&h.buffer(160, 45), "animations", 0..160);
    h.mouse_at(MouseEventKind::ScrollDown, animations);
    assert!(
        menu_selected(&mut h).starts_with("mouse"),
        "{}",
        menu_selected(&mut h)
    );
    h.click(" keys ", 0..160);
    assert!(h.screen(160, 45).join("\n").contains("go to the first row"));
    h.mouse_at(LEFT_CLICK, (0, 0));
    assert!(!menu_open(&mut h));
    assert!(!Config::load(&h.config_path).0.animations);
}

#[test]
fn during_a_key_capture_clicks_inside_the_menu_do_nothing_and_outside_cancel_it() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["esc", "tab"]);
    h.click("move up", 0..160);
    assert!(
        menu_selected(&mut h).contains("move up"),
        "{}",
        menu_selected(&mut h)
    );
    h.click("move up", 0..160);
    assert!(h.screen(160, 45).join("\n").contains("press a key…"));
    h.click("move down", 0..160);
    h.click(" options ", 0..160);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("press a key…") && text.contains("move down"),
        "{text}"
    );
    h.mouse_at(LEFT_CLICK, (0, 0));
    let text = h.screen(160, 45).join("\n");
    assert!(
        menu_open(&mut h) && !text.contains("press a key…"),
        "{text}"
    );
}

#[test]
fn any_click_closes_help_and_help_says_how_to_select_text() {
    let mut h = harness(three_projects(), Config::default());
    h.press(&["?"]);
    let text = h.screen(160, 45).join("\n");
    assert!(
        text.contains("While the mouse is on, hold Shift to select text."),
        "{text}"
    );
    h.click("help", 0..160);
    assert!(!h.screen(160, 45).join("\n").contains("┐help┌"));
}

#[test]
fn the_run_loop_captures_the_mouse_unless_the_config_turns_it_off() {
    let h = harness(three_projects(), Config::default());
    assert!(h.app.captures_mouse());
    let off = Config {
        mouse: false,
        ..Config::default()
    };
    let mut h = harness(three_projects(), off);
    assert!(!h.app.captures_mouse());
    h.press(&["esc"]);
    h.click("mouse", 0..160);
    h.click("mouse", 0..160);
    assert!(h.app.captures_mouse());
}
