//! The menu and help overlays: settings that apply at once, key bindings, and help.

use std::path::Path;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Widget, Wrap};

use super::draw::{PanelBox, group};
use super::mouse::{Hits, Target};
use super::{App, Effect, cycle};
use crate::config::{Baseline, Chart, GraphSymbol, Panel, SPLIT, Scale};
use crate::history::home_dir;
use crate::model::Kind;
use crate::setup::resolve_dir;
use crate::theme;
use crate::tui::keys::{ACTIONS, Action, Bindings, Key};
use crate::tui::wordmark;

/// Rows the menu needs besides its title: borders, tabs, the settings, the note and hints.
const MENU_ROWS: u16 = 2 + 3 + SETTINGS.len() as u16 + 4;

/// What a key does inside an overlay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    Up,
    Down,
    Top,
    Bottom,
    Less,
    More,
    Activate,
    Section,
    Restore,
    Close,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Section {
    Options,
    Keys,
}

/// One row of the options section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Setting {
    Theme,
    ThemeBackground,
    Chart,
    Scale,
    GraphSymbol,
    BarNames,
    Baseline,
    Tree,
    Animations,
    Mouse,
    MeasureAgents,
    Split,
    Show(Panel),
    Root,
}

const SETTINGS: [Setting; 17] = [
    Setting::Theme,
    Setting::ThemeBackground,
    Setting::Chart,
    Setting::Scale,
    Setting::GraphSymbol,
    Setting::BarNames,
    Setting::Baseline,
    Setting::Tree,
    Setting::Animations,
    Setting::Mouse,
    Setting::MeasureAgents,
    Setting::Split,
    Setting::Show(Panel::Disk),
    Setting::Show(Panel::Chart),
    Setting::Show(Panel::Agents),
    Setting::Show(Panel::Projects),
    Setting::Root,
];

impl Setting {
    fn label(self) -> &'static str {
        match self {
            Setting::Theme => "theme",
            Setting::ThemeBackground => "theme background",
            Setting::Chart => "chart",
            Setting::Scale => "bar scale",
            Setting::GraphSymbol => "graph symbol",
            Setting::BarNames => "names in bars",
            Setting::Baseline => "compare with",
            Setting::Tree => "tree view",
            Setting::Animations => "animations",
            Setting::Mouse => "mouse",
            Setting::MeasureAgents => "measure agents",
            Setting::Split => "left column width",
            Setting::Show(Panel::Disk) => "disk panel",
            Setting::Show(Panel::Chart) => "chart panel",
            Setting::Show(Panel::Agents) => "agents panel",
            Setting::Show(Panel::Projects) => "projects panel",
            Setting::Root => "project directory",
        }
    }
}

/// What the menu is doing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Browse,
    /// Typing a project directory.
    Editing {
        text: String,
    },
    /// Waiting for the key to bind to `action`.
    Binding {
        action: Action,
    },
}

#[derive(Clone, Debug)]
pub(super) struct Menu {
    section: Section,
    /// The cursor in each section, by `Section as usize`.
    cursors: [usize; 2],
    mode: Mode,
    /// Every theme name, as the menu opened.
    themes: Vec<String>,
    /// The answer to the last thing tried, such as why a directory was refused.
    note: Option<Note>,
}

#[derive(Clone, Debug)]
struct Note {
    text: String,
    refused: bool,
}

impl Menu {
    pub(super) fn new(themes: Vec<String>) -> Menu {
        Menu {
            section: Section::Options,
            cursors: [0, 0],
            mode: Mode::Browse,
            themes,
            note: None,
        }
    }

    fn len(&self) -> usize {
        match self.section {
            Section::Options => SETTINGS.len(),
            Section::Keys => ACTIONS.len(),
        }
    }

    /// The selected row of the section shown.
    pub(super) fn cursor(&self) -> usize {
        self.cursors[self.section as usize]
    }

    fn set_cursor(&mut self, at: usize) {
        let last = self.len() - 1;
        self.cursors[self.section as usize] = at.min(last);
    }

    pub(super) fn select(&mut self, row: usize) {
        self.note = None;
        self.set_cursor(row);
    }

    /// Moves the selection `by` rows, stopping at the ends.
    pub(super) fn step(&mut self, by: isize) {
        self.select(self.cursor().saturating_add_signed(by));
    }

    pub(super) fn show(&mut self, section: Section) {
        self.note = None;
        self.section = section;
    }

    /// Whether a key or a directory is awaited.
    pub(super) fn waiting(&self) -> bool {
        self.mode != Mode::Browse
    }

    /// Stops waiting for a key or a directory.
    pub(super) fn browse(&mut self) {
        self.mode = Mode::Browse;
    }
}

/// The help overlay's scroll position.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Help {
    scroll: u16,
}

impl Help {
    /// Scrolls `lines` lines down per step of `by`, or up when it is negative. Drawing keeps
    /// it inside the text.
    pub(super) fn scroll_by(&mut self, by: isize, lines: u16) {
        let lines = lines.saturating_mul(by.unsigned_abs() as u16);
        self.scroll = if by < 0 {
            self.scroll.saturating_sub(lines)
        } else {
            self.scroll.saturating_add(lines)
        };
    }
}

fn chart_description(chart: Chart) -> &'static str {
    match chart {
        Chart::Bars => "the size of each entry by kind, with its baseline when it moved",
        Chart::Growth => "what grew or shrank most since the baseline, by kind",
        Chart::Kinds => "the kinds that take the space",
        Chart::Age => "the bytes by how long since they were modified, and what is rebuildable",
        Chart::Timeline => "the bytes of each kind over every snapshot",
        Chart::Treemap => "each entry as a tile sized by its bytes",
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

impl App {
    fn nav(&self, key: Key) -> Nav {
        let code = key.key_code();
        if code == KeyCode::Esc {
            return Nav::Close;
        }
        match self.bindings.action(key) {
            Some(Action::Down) => Nav::Down,
            Some(Action::Up) => Nav::Up,
            Some(Action::Top) => Nav::Top,
            Some(Action::Bottom) => Nav::Bottom,
            Some(Action::Out) if code == KeyCode::Backspace => Nav::Close,
            Some(Action::Out) => Nav::Less,
            Some(Action::In) if code == KeyCode::Enter => Nav::Activate,
            Some(Action::In) => Nav::More,
            Some(Action::Source) => Nav::Section,
            Some(Action::Restore) => Nav::Restore,
            Some(Action::Menu | Action::Help | Action::Quit) => Nav::Close,
            _ => match code {
                KeyCode::Down => Nav::Down,
                KeyCode::Up => Nav::Up,
                KeyCode::Left => Nav::Less,
                KeyCode::Right => Nav::More,
                KeyCode::Enter | KeyCode::Char(' ') => Nav::Activate,
                KeyCode::BackTab => Nav::Section,
                _ => Nav::Other,
            },
        }
    }

    /// Opens the menu on the options.
    pub(super) fn open_menu(&mut self) {
        let themes = theme::available(&self.config_dir());
        self.overlay = super::Overlay::Menu(Menu::new(themes));
    }

    fn config_dir(&self) -> std::path::PathBuf {
        self.config_path
            .parent()
            .unwrap_or(Path::new("."))
            .to_path_buf()
    }

    /// Closes the menu and saves the config. A failed save shows in the footer.
    pub(super) fn close_menu(&mut self) {
        self.overlay = super::Overlay::None;
        self.save_config();
    }

    pub(super) fn save_config(&mut self) {
        match self.config.save(&self.config_path) {
            Ok(()) => self.saved = self.config.clone(),
            Err(e) => self.status = Some(format!("{e:#}")),
        }
    }

    pub(super) fn menu_key(&mut self, mut menu: Menu, key: Key) -> Option<Effect> {
        let mut effect = None;
        let mut open = true;
        match menu.mode.clone() {
            Mode::Editing { mut text } => {
                match key.key_code() {
                    KeyCode::Esc => menu.mode = Mode::Browse,
                    KeyCode::Enter => match self.accept_root(&text) {
                        Ok(root) => {
                            menu.note = Some(Note {
                                text: format!("Showing {}", root.display()),
                                refused: false,
                            });
                            menu.mode = Mode::Browse;
                            effect = Some(Effect::Open(root));
                        }
                        Err(why) => {
                            menu.note = Some(Note {
                                text: why,
                                refused: true,
                            })
                        }
                    },
                    KeyCode::Backspace => {
                        text.pop();
                        menu.mode = Mode::Editing { text };
                    }
                    _ => {
                        if let Some(c) = key.typed() {
                            text.push(c);
                            menu.mode = Mode::Editing { text };
                        }
                    }
                }
                self.overlay = super::Overlay::Menu(menu);
                return effect;
            }
            Mode::Binding { action } => {
                menu.mode = Mode::Browse;
                if key.key_code() != KeyCode::Esc {
                    menu.note = Some(self.bind(action, key));
                }
                self.overlay = super::Overlay::Menu(menu);
                return None;
            }
            Mode::Browse => {}
        }
        menu.note = None;
        match self.nav(key) {
            Nav::Down => menu.set_cursor(menu.cursor() + 1),
            Nav::Up => menu.set_cursor(menu.cursor().saturating_sub(1)),
            Nav::Top => menu.set_cursor(0),
            Nav::Bottom => menu.set_cursor(usize::MAX),
            Nav::Section => {
                menu.section = match menu.section {
                    Section::Options => Section::Keys,
                    Section::Keys => Section::Options,
                }
            }
            Nav::Close => open = false,
            nav @ (Nav::Less | Nav::More | Nav::Activate) => self.change_row(&mut menu, nav),
            Nav::Restore if menu.section == Section::Keys => {
                let action = ACTIONS[menu.cursor()].action;
                self.config.keys.remove(action.id());
                self.rebind();
                menu.note = Some(Note {
                    text: format!("{} is back on {}", action.id(), self.bindings.label(action)),
                    refused: false,
                });
            }
            Nav::Restore | Nav::Other => {}
        }
        if open {
            self.overlay = super::Overlay::Menu(menu);
        } else {
            self.close_menu();
        }
        effect
    }

    /// Changes the selected option one step back for [`Nav::Less`] and forward otherwise,
    /// starts typing the project directory for [`Nav::Activate`], or waits for the key to
    /// bind to the selected action.
    fn change_row(&mut self, menu: &mut Menu, nav: Nav) {
        match menu.section {
            Section::Options => match SETTINGS[menu.cursor()] {
                Setting::Root if nav == Nav::Activate => {
                    menu.mode = Mode::Editing {
                        text: String::new(),
                    }
                }
                Setting::Root => {}
                setting => self.change(setting, nav != Nav::Less, &menu.themes),
            },
            Section::Keys if nav != Nav::Less => {
                menu.mode = Mode::Binding {
                    action: ACTIONS[menu.cursor()].action,
                };
            }
            Section::Keys => {}
        }
    }

    /// What enter does on the selected row.
    pub(super) fn activate(&mut self, menu: &mut Menu) {
        menu.note = None;
        self.change_row(menu, Nav::Activate);
    }

    /// Binds `key` to `action` unless another action has it.
    fn bind(&mut self, action: Action, key: Key) -> Note {
        match self.bindings.action(key) {
            Some(owner) if owner != action => Note {
                text: format!(
                    "{} is already the key of {}; choose another",
                    key.label(),
                    owner.id()
                ),
                refused: true,
            },
            _ => {
                self.config.keys.insert(action.id().to_owned(), key.name());
                self.rebind();
                Note {
                    text: format!("{} is now on {}", action.id(), key.label()),
                    refused: false,
                }
            }
        }
    }

    pub(super) fn rebind(&mut self) {
        let (bindings, warnings) = Bindings::new(&self.config.keys);
        self.bindings = bindings;
        self.key_warnings = warnings;
    }

    /// Checks a typed project directory: `~` is the home folder and it must exist.
    fn accept_root(&mut self, typed: &str) -> Result<std::path::PathBuf, String> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Err("Type a directory.".to_owned());
        }
        let home = home_dir().map_err(|e| format!("{e:#}"))?;
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let root = resolve_dir(Path::new(typed), &cwd, &home)?;
        self.config.root = Some(root.clone());
        Ok(root)
    }

    fn change(&mut self, setting: Setting, forward: bool, themes: &[String]) {
        let step = |len: usize| if forward { 1 } else { len - 1 };
        let c = &mut self.config;
        match setting {
            Setting::Theme if !themes.is_empty() => {
                let at = themes.iter().position(|t| *t == self.theme_name);
                let next = at.map_or(0, |i| (i + step(themes.len())) % themes.len());
                self.set_theme(themes[next].clone());
            }
            Setting::Theme => {}
            Setting::ThemeBackground => c.theme_background = !c.theme_background,
            Setting::Chart => c.chart = cycle(Chart::ALL, c.chart, step(Chart::ALL.len())),
            Setting::Scale => c.scale = cycle(Scale::ALL, c.scale, step(Scale::ALL.len())),
            Setting::GraphSymbol => {
                let by = step(GraphSymbol::ALL.len());
                c.graph_symbol = cycle(GraphSymbol::ALL, c.graph_symbol, by);
            }
            Setting::BarNames => c.bar_names = !c.bar_names,
            Setting::Baseline => {
                c.baseline = cycle(Baseline::ALL, c.baseline, step(Baseline::ALL.len()));
                self.compare();
                self.animate();
            }
            Setting::Tree => self.toggle_tree(),
            Setting::Animations => {
                c.animations = !c.animations;
                self.animation = super::Animation::Settled;
            }
            Setting::Mouse => c.mouse = !c.mouse,
            Setting::MeasureAgents => c.agents = !c.agents,
            Setting::Split if forward => c.split = (c.split + 5).min(*SPLIT.end()),
            Setting::Split => c.split = c.split.saturating_sub(5).max(*SPLIT.start()),
            Setting::Show(panel) => self.toggle_panel(panel),
            Setting::Root => {}
        }
    }

    fn set_theme(&mut self, name: String) {
        let (theme, warnings) = theme::load(&name, &self.config_dir());
        self.theme = theme;
        self.theme_warnings = warnings;
        self.config.theme = name.clone();
        self.theme_name = name;
    }

    fn setting_value(&self, setting: Setting, menu: &Menu) -> String {
        let c = &self.config;
        match setting {
            Setting::Theme => self.theme_name.clone(),
            Setting::ThemeBackground => {
                let has = self.theme.main_bg.is_some();
                match (c.theme_background, has) {
                    (true, false) => "on (this theme has none)".to_owned(),
                    (on, _) => on_off(on).to_owned(),
                }
            }
            Setting::Chart => c.chart.key().to_owned(),
            Setting::Scale => c.scale.key().to_owned(),
            Setting::GraphSymbol => c.graph_symbol.key().to_owned(),
            Setting::BarNames => on_off(c.bar_names).to_owned(),
            Setting::Baseline => self.baseline_label().to_owned(),
            Setting::Tree => on_off(c.tree).to_owned(),
            Setting::Animations => on_off(c.animations).to_owned(),
            Setting::Mouse => on_off(c.mouse).to_owned(),
            Setting::MeasureAgents => format!("{} from the next scan", on_off(c.agents)),
            Setting::Split => format!("{}%", c.split),
            Setting::Show(panel) => if self.shown(panel) { "shown" } else { "hidden" }.to_owned(),
            Setting::Root => match &menu.mode {
                Mode::Editing { text } => format!("{text}▏"),
                _ => self.root.display().to_string(),
            },
        }
    }

    pub(super) fn help_key(&mut self, mut help: Help, key: Key) {
        match self.nav(key) {
            Nav::Down => help.scroll = help.scroll.saturating_add(1),
            Nav::Up => help.scroll = help.scroll.saturating_sub(1),
            Nav::Top => help.scroll = 0,
            Nav::Bottom => help.scroll = u16::MAX,
            Nav::Close => {
                self.overlay = super::Overlay::None;
                return;
            }
            _ => {}
        }
        self.overlay = super::Overlay::Help(help);
    }

    /// The hints at the bottom of an overlay, from the bindings.
    fn overlay_hints(&self, menu: Option<&Menu>) -> Line<'static> {
        let t = &self.theme;
        let key = Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD);
        let word = Style::new().fg(t.inactive_fg);
        let first = |a| self.bindings.first(a).unwrap_or_default();
        let mut hints = vec![(
            format!("{}{}", first(Action::Down), first(Action::Up)),
            "move",
        )];
        let close = match menu {
            Some(menu) => {
                hints.push((
                    format!("{}{}", first(Action::Out), first(Action::In)),
                    "change",
                ));
                match menu.section {
                    Section::Options => hints.push(("enter".to_owned(), "edit")),
                    Section::Keys => {
                        hints.push(("enter".to_owned(), "bind"));
                        hints.push((first(Action::Restore), "default"));
                    }
                }
                hints.push((first(Action::Source), "section"));
                first(Action::Menu)
            }
            None => first(Action::Help),
        };
        let close = match close.as_str() {
            "esc" | "" => "esc".to_owned(),
            _ => format!("{close} esc"),
        };
        hints.push((close, "close"));
        let mut spans = Vec::new();
        for (k, w) in hints {
            spans.push(Span::styled(k, key));
            spans.push(Span::styled(format!(" {w}  "), word));
        }
        Line::from(spans)
    }

    /// A centred box `width` by `height`, clipped to `area`, cleared, and drawn, that is
    /// `target` under the mouse.
    fn overlay_box(
        &self,
        buf: &mut Buffer,
        area: Rect,
        (width, height): (u16, u16),
        title: &str,
        target: Target,
        hits: &mut Hits,
    ) -> Rect {
        let (w, h) = (width.min(area.width), height.min(area.height));
        let rect = Rect::new(
            area.x + (area.width - w) / 2,
            area.y + (area.height - h) / 2,
            w,
            h,
        );
        Clear.render(rect, buf);
        if let (Some(bg), true) = (self.theme.main_bg, self.config.theme_background) {
            buf.set_style(rect, Style::new().bg(bg));
        }
        hits.push(rect, target);
        let mut panel = PanelBox::new(self.theme.title);
        panel
            .top_left
            .push(group(vec![self.plain(title.to_owned(), true)], None));
        panel.draw(buf, rect, hits)
    }

    pub(super) fn draw_menu(&self, buf: &mut Buffer, area: Rect, menu: &Menu, hits: &mut Hits) {
        let t = &self.theme;
        let header = self.menu_header(area);
        let rows = menu.len() as u16;
        let wanted_height = header.len() as u16 + MENU_ROWS - SETTINGS.len() as u16
            + rows.min(SETTINGS.len() as u16);
        let wanted_width = header.iter().map(Line::width).max().unwrap_or(0).max(64) as u16 + 2;
        let size = (wanted_width, wanted_height);
        let inner = self.overlay_box(buf, area, size, "menu", Target::Menu, hits);
        if inner.is_empty() {
            return;
        }
        let mut y = inner.y;
        for line in &header {
            if y >= inner.bottom() {
                return;
            }
            let x = inner.x + inner.width.saturating_sub(line.width() as u16) / 2;
            buf.set_line(x, y, line, inner.width);
            y += 1;
        }
        y += 1;
        let tab = |name: &str, on: bool| {
            if on {
                Span::styled(
                    format!(" {name} "),
                    Style::new()
                        .fg(t.selected_fg)
                        .bg(t.selected_bg)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                Span::styled(format!(" {name} "), Style::new().fg(t.inactive_fg))
            }
        };
        if y < inner.bottom() {
            let options = tab("options", menu.section == Section::Options);
            let keys = tab("keys", menu.section == Section::Keys);
            let (options_width, keys_width) = (options.width() as u16, keys.width() as u16);
            let tabs = Line::from(vec![options, Span::raw("  "), keys]);
            let x = inner.x + inner.width.saturating_sub(tabs.width() as u16) / 2;
            buf.set_line(x, y, &tabs, inner.width);
            let options_at = Rect::new(x, y, options_width, 1);
            hits.push(options_at, Target::MenuSection(Section::Options));
            let keys_at = Rect::new(x + options_width + 2, y, keys_width, 1);
            hits.push(keys_at, Target::MenuSection(Section::Keys));
        }
        y += 2;
        let footer_rows = 3;
        let room = inner.bottom().saturating_sub(y + footer_rows) as usize;
        let cursor = menu.cursor();
        let first = cursor.saturating_sub(room.saturating_sub(1));
        let label_width = 22u16.min(inner.width / 2);
        for i in first..menu.len().min(first + room) {
            let selected = i == cursor;
            let line_style = if selected {
                Style::new()
                    .fg(t.selected_fg)
                    .bg(t.selected_bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(t.main_fg)
            };
            let row = Rect::new(inner.x, y, inner.width, 1);
            hits.push(row, Target::MenuRow(i));
            if selected {
                buf.set_style(row, line_style);
            }
            let (label, value) = match menu.section {
                Section::Options => {
                    let s = SETTINGS[i];
                    (s.label().to_owned(), self.setting_value(s, menu))
                }
                Section::Keys => {
                    let info = &ACTIONS[i];
                    let keys = match &menu.mode {
                        Mode::Binding { action } if *action == info.action => {
                            "press a key… (esc cancels)".to_owned()
                        }
                        _ => self.bindings.label(info.action),
                    };
                    (keys, info.description.to_owned())
                }
            };
            let label_style = match menu.section {
                Section::Keys if !selected => Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD),
                _ => line_style,
            };
            buf.set_stringn(
                inner.x + 1,
                y,
                &label,
                usize::from(label_width),
                label_style,
            );
            let value_style = if selected {
                line_style
            } else {
                Style::new().fg(t.title)
            };
            let x = inner.x + 2 + label_width;
            buf.set_stringn(
                x,
                y,
                &value,
                usize::from(inner.right().saturating_sub(x + 1)),
                value_style,
            );
            y += 1;
        }
        let note_y = inner.bottom().saturating_sub(2);
        if let Some(note) = &menu.note {
            let color = if note.refused { t.grow } else { t.shrink };
            buf.set_stringn(
                inner.x + 1,
                note_y,
                &note.text,
                usize::from(inner.width.saturating_sub(2)),
                Style::new().fg(color),
            );
        }
        let hints = self.overlay_hints(Some(menu));
        buf.set_line(
            inner.x + 1,
            inner.bottom() - 1,
            &hints,
            inner.width.saturating_sub(2),
        );
    }

    /// The menu's title lines: the wordmark when the window has room for it, otherwise the
    /// name.
    fn menu_header(&self, area: Rect) -> Vec<Line<'static>> {
        let lines = wordmark::lines(&self.theme);
        let tall = lines.len() as u16 + MENU_ROWS;
        if area.width >= wordmark::WIDTH + 2 && area.height >= tall {
            return lines;
        }
        vec![Line::from(Span::styled(
            "spiscraft",
            Style::new()
                .fg(self.theme.title)
                .add_modifier(Modifier::BOLD),
        ))]
    }

    pub(super) fn draw_help(&self, buf: &mut Buffer, area: Rect, help: &mut Help, hits: &mut Hits) {
        let t = &self.theme;
        let mut lines: Vec<Line> = Vec::new();
        let heading = Style::new().fg(t.title).add_modifier(Modifier::BOLD);
        let main = Style::new().fg(t.main_fg);
        let hot = Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD);
        lines.push(Line::styled("Keys", heading));
        for info in ACTIONS {
            let keys = self.bindings.label(info.action);
            let keys = if keys.is_empty() {
                "(none)".to_owned()
            } else {
                keys
            };
            lines.push(Line::from(vec![
                Span::styled(format!("  {keys:<22}"), hot),
                Span::styled(info.description, main),
            ]));
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled("Mouse", heading));
        lines.push(Line::styled(
            "  While the mouse is on, hold Shift to select text.",
            main,
        ));
        lines.push(Line::raw(""));
        lines.push(Line::styled("Charts", heading));
        for &chart in Chart::ALL {
            lines.push(Line::from(vec![
                Span::styled(format!("  {:<22}", chart.key()), hot),
                Span::styled(chart_description(chart), main),
            ]));
        }
        lines.push(Line::raw(""));
        lines.push(Line::styled("Kinds", heading));
        for kind in Kind::ALL {
            let note = if kind.rebuildable() {
                "  rebuildable"
            } else {
                ""
            };
            lines.push(Line::from(vec![
                Span::styled("  ■ ", Style::new().fg(t.kind(kind))),
                Span::styled(kind.label(), main),
                Span::styled(note, Style::new().fg(t.inactive_fg)),
            ]));
        }
        let warnings: Vec<&String> = self
            .warnings
            .iter()
            .chain(&self.theme_warnings)
            .chain(&self.key_warnings)
            .collect();
        if !warnings.is_empty() {
            lines.push(Line::raw(""));
            lines.push(Line::styled("Warnings", heading));
            for w in warnings {
                lines.push(Line::styled(format!("  {w}"), Style::new().fg(t.grow)));
            }
        }
        let size = (96, lines.len() as u16 + 4);
        let inner = self.overlay_box(buf, area, size, "help", Target::Help, hits);
        if inner.height < 2 {
            return;
        }
        let body = Rect::new(
            inner.x + 1,
            inner.y,
            inner.width.saturating_sub(2),
            inner.height - 1,
        );
        let max_scroll = (lines.len() as u16).saturating_sub(body.height);
        help.scroll = help.scroll.min(max_scroll);
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((help.scroll, 0))
            .render(body, buf);
        let hints = self.overlay_hints(None);
        buf.set_line(
            inner.x + 1,
            inner.bottom() - 1,
            &hints,
            inner.width.saturating_sub(2),
        );
    }
}
