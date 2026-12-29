//! Colour themes: named colour slots, like btop and Neovim colour schemes.
//!
//! Built-in themes are the TOML files in `themes/`, in the format users write. A user theme is
//! `<config dir>/themes/<name>.toml`, and btop's `.theme` files are offered as `btop:<name>`.
//! Every theme starts from `default`, so a slot it leaves out keeps the default colour.

use std::fs;
use std::path::{Path, PathBuf};

use ratatui::style::Color;
use toml::{Table, Value};

use crate::model::Kind;

const BUILTIN: &[(&str, &str)] = &[
    ("default", include_str!("../themes/default.toml")),
    ("terminal", include_str!("../themes/terminal.toml")),
    ("tokyo-night", include_str!("../themes/tokyo-night.toml")),
    ("gruvbox-dark", include_str!("../themes/gruvbox-dark.toml")),
    (
        "catppuccin-mocha",
        include_str!("../themes/catppuccin-mocha.toml"),
    ),
    ("nord", include_str!("../themes/nord.toml")),
    ("dracula", include_str!("../themes/dracula.toml")),
];

const BTOP_PREFIX: &str = "btop:";
const BTOP_SYSTEM_THEMES: &str = "/usr/share/btop/themes";

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// `None` leaves the terminal's background.
    pub main_bg: Option<Color>,
    pub main_fg: Color,
    pub title: Color,
    /// The highlighted hotkey letter in panel titles.
    pub hi_fg: Color,
    pub selected_bg: Color,
    pub selected_fg: Color,
    pub inactive_fg: Color,
    pub div_line: Color,
    pub disk_box: Color,
    pub chart_box: Color,
    pub agents_box: Color,
    pub projects_box: Color,
    pub grow: Color,
    pub shrink: Color,
    pub meter_start: Color,
    pub meter_mid: Color,
    pub meter_end: Color,
    /// The wordmark's lit segments.
    pub wordmark_lit: Color,
    /// The shading along the edges of lit segments.
    pub wordmark_edge: Color,
    /// The wordmark's unlit segments.
    pub wordmark_unlit: Color,
    kinds: [Color; Kind::ALL.len()],
}

impl Theme {
    pub fn kind(&self, kind: Kind) -> Color {
        self.kinds[kind as usize]
    }

    /// The slot named `name`, other than `main_bg` and the kinds.
    fn slot(&mut self, name: &str) -> Option<&mut Color> {
        Some(match name {
            "main_fg" => &mut self.main_fg,
            "title" => &mut self.title,
            "hi_fg" => &mut self.hi_fg,
            "selected_bg" => &mut self.selected_bg,
            "selected_fg" => &mut self.selected_fg,
            "inactive_fg" => &mut self.inactive_fg,
            "div_line" => &mut self.div_line,
            "disk_box" => &mut self.disk_box,
            "chart_box" => &mut self.chart_box,
            "agents_box" => &mut self.agents_box,
            "projects_box" => &mut self.projects_box,
            "grow" => &mut self.grow,
            "shrink" => &mut self.shrink,
            "meter_start" => &mut self.meter_start,
            "meter_mid" => &mut self.meter_mid,
            "meter_end" => &mut self.meter_end,
            "wordmark_lit" => &mut self.wordmark_lit,
            "wordmark_edge" => &mut self.wordmark_edge,
            "wordmark_unlit" => &mut self.wordmark_unlit,
            _ => return None,
        })
    }

    /// Sets one slot by name. `Err` names what was wrong.
    fn set(&mut self, name: &str, color: Color) -> Result<(), String> {
        if name == "main_bg" {
            self.main_bg = Some(color);
            return Ok(());
        }
        let slot = self
            .slot(name)
            .ok_or_else(|| format!("unknown slot `{name}`"))?;
        *slot = color;
        Ok(())
    }

    /// Applies a theme in the TOML format on top of this one.
    fn apply_toml(&mut self, text: &str, source: &str, warnings: &mut Vec<String>) {
        let table: Table = match text.parse() {
            Ok(table) => table,
            Err(e) => {
                let e = e.to_string();
                warnings.push(format!("cannot parse {source}: {}", e.trim()));
                return;
            }
        };
        for (key, value) in &table {
            if key == "kinds" {
                let Some(kinds) = value.as_table() else {
                    warnings.push(format!("{source}: `kinds` must be a table"));
                    continue;
                };
                for (name, value) in kinds {
                    let Some(kind) = Kind::from_key(name) else {
                        warnings.push(format!("{source}: unknown kind `{name}`"));
                        continue;
                    };
                    match color_value(value) {
                        Some(color) => self.kinds[kind as usize] = color,
                        None => warnings.push(bad_color(source, &format!("kinds.{name}"), value)),
                    }
                }
                continue;
            }
            let Some(color) = color_value(value) else {
                warnings.push(bad_color(source, key, value));
                continue;
            };
            if let Err(e) = self.set(key, color) {
                warnings.push(format!("{source}: {e}"));
            }
        }
    }

    /// Applies a btop `.theme` file on top of this one. Keys with no counterpart are ignored.
    fn apply_btop(&mut self, text: &str, source: &str, warnings: &mut Vec<String>) {
        for line in text.lines() {
            let Some((key, value)) = btop_line(line) else {
                continue;
            };
            let Some(&(_, slot)) = BTOP_SLOTS.iter().find(|(k, _)| *k == key) else {
                continue;
            };
            if value.is_empty() {
                continue;
            }
            match btop_color(value) {
                Some(color) => self.set(slot, color).expect("BTOP_SLOTS names real slots"),
                None => warnings.push(format!("{source}: `{key}` has a bad colour {value:?}")),
            }
        }
    }

    /// btop has no wordmark, so its highlight colour lights it, a darker shade of that edges
    /// it, and the inactive colour draws the unlit segments.
    fn wordmark_from_btop(&mut self) {
        self.wordmark_lit = self.hi_fg;
        self.wordmark_edge = darker(self.hi_fg);
        self.wordmark_unlit = self.inactive_fg;
    }
}

/// The share of each channel that [`darker`] keeps.
const EDGE_SHADE: f64 = 0.7;

/// A darker shade of an RGB colour. Other colours have no channels to scale and stay as
/// they are.
fn darker(color: Color) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    let shade = |c: u8| (f64::from(c) * EDGE_SHADE).round() as u8;
    Color::Rgb(shade(r), shade(g), shade(b))
}

/// The contrast ratio spiscraft wants between inactive text and the background.
const INACTIVE_CONTRAST: f64 = 3.0;

/// WCAG relative luminance of an RGB colour.
fn luminance(r: u8, g: u8, b: u8) -> f64 {
    let channel = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.039_28 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
}

fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
    let (la, lb) = (luminance(a.0, a.1, a.2), luminance(b.0, b.1, b.2));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

impl Theme {
    /// btop draws `inactive_fg` only on empty meters and switched-off labels, so many btop
    /// themes set it close to the background. spiscraft also writes secondary text in it, so
    /// it moves toward `main_fg` until it reaches [`INACTIVE_CONTRAST`] on `main_bg`.
    fn lift_inactive(&mut self) {
        let (Some(Color::Rgb(br, bg, bb)), Color::Rgb(fr, fg, fb), Color::Rgb(ir, ig, ib)) =
            (self.main_bg, self.main_fg, self.inactive_fg)
        else {
            return;
        };
        let mix = |from: u8, to: u8, t: f64| {
            (f64::from(from) + (f64::from(to) - f64::from(from)) * t).round() as u8
        };
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let lifted = (mix(ir, fr, t), mix(ig, fg, t), mix(ib, fb, t));
            if contrast(lifted, (br, bg, bb)) >= INACTIVE_CONTRAST || step == 10 {
                self.inactive_fg = Color::Rgb(lifted.0, lifted.1, lifted.2);
                return;
            }
        }
    }
}

/// btop keys and the slot each one sets.
const BTOP_SLOTS: &[(&str, &str)] = &[
    ("main_bg", "main_bg"),
    ("main_fg", "main_fg"),
    ("title", "title"),
    ("hi_fg", "hi_fg"),
    ("selected_bg", "selected_bg"),
    ("selected_fg", "selected_fg"),
    ("inactive_fg", "inactive_fg"),
    ("div_line", "div_line"),
    ("cpu_box", "disk_box"),
    ("mem_box", "chart_box"),
    ("net_box", "agents_box"),
    ("proc_box", "projects_box"),
    ("used_start", "meter_start"),
    ("used_mid", "meter_mid"),
    ("used_end", "meter_end"),
];

fn bad_color(source: &str, key: &str, value: &Value) -> String {
    format!(
        "{source}: `{key}` = {value} is not a colour; use #rrggbb, an ANSI name such as bright-blue, or 0 to 255"
    )
}

const ANSI: [(&str, Color); 16] = [
    ("black", Color::Black),
    ("red", Color::Red),
    ("green", Color::Green),
    ("yellow", Color::Yellow),
    ("blue", Color::Blue),
    ("magenta", Color::Magenta),
    ("cyan", Color::Cyan),
    ("white", Color::Gray),
    ("bright-black", Color::DarkGray),
    ("bright-red", Color::LightRed),
    ("bright-green", Color::LightGreen),
    ("bright-yellow", Color::LightYellow),
    ("bright-blue", Color::LightBlue),
    ("bright-magenta", Color::LightMagenta),
    ("bright-cyan", Color::LightCyan),
    ("bright-white", Color::White),
];

/// `#rrggbb`, an ANSI colour name, or an integer from 0 to 255 for an indexed colour.
fn color_value(value: &Value) -> Option<Color> {
    match value {
        Value::Integer(n) => u8::try_from(*n).ok().map(Color::Indexed),
        Value::String(s) => {
            let named = ANSI.iter().find(|(name, _)| name == s).map(|&(_, c)| c);
            named.or_else(|| hex(s.strip_prefix('#')?))
        }
        _ => None,
    }
}

/// Six hex digits, or two for a grey as btop allows.
fn hex(digits: &str) -> Option<Color> {
    let byte = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
    match digits.len() {
        6 => Some(Color::Rgb(byte(0)?, byte(2)?, byte(4)?)),
        2 => byte(0).map(|g| Color::Rgb(g, g, g)),
        _ => None,
    }
}

/// `theme[key]="value"` with optional spaces. `None` for comments and other lines.
fn btop_line(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim().strip_prefix("theme[")?;
    let (key, rest) = rest.split_once(']')?;
    let value = rest.trim_start().strip_prefix('=')?.trim();
    let value = value.strip_prefix('"')?.split('"').next()?;
    Some((key.trim(), value.trim()))
}

/// `#rrggbb`, `#gg` for a grey, or three decimal numbers `r g b`.
fn btop_color(value: &str) -> Option<Color> {
    if let Some(digits) = value.strip_prefix('#') {
        return hex(digits);
    }
    let rgb: Vec<u8> = value
        .split_whitespace()
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    match rgb[..] {
        [r, g, b] => Some(Color::Rgb(r, g, b)),
        _ => None,
    }
}

fn default_theme() -> Theme {
    let mut theme = Theme {
        main_bg: None,
        main_fg: Color::Reset,
        title: Color::Reset,
        hi_fg: Color::Reset,
        selected_bg: Color::Reset,
        selected_fg: Color::Reset,
        inactive_fg: Color::Reset,
        div_line: Color::Reset,
        disk_box: Color::Reset,
        chart_box: Color::Reset,
        agents_box: Color::Reset,
        projects_box: Color::Reset,
        grow: Color::Reset,
        shrink: Color::Reset,
        meter_start: Color::Reset,
        meter_mid: Color::Reset,
        meter_end: Color::Reset,
        wordmark_lit: Color::Reset,
        wordmark_edge: Color::Reset,
        wordmark_unlit: Color::Reset,
        kinds: [Color::Reset; Kind::ALL.len()],
    };
    theme.apply_toml(BUILTIN[0].1, "default", &mut Vec::new());
    theme
}

fn user_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("themes")
}

/// btop's theme folders, the user's first: `<config dir>/../btop/themes`, then the system's.
fn btop_dirs(config_dir: &Path) -> Vec<PathBuf> {
    let user = config_dir.parent().map(|p| p.join("btop/themes"));
    user.into_iter()
        .chain([PathBuf::from(BTOP_SYSTEM_THEMES)])
        .collect()
}

/// File stems with `extension` in `dir`, sorted. A missing folder has none.
fn stems(dir: &Path, extension: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| {
            let path = e.ok()?.path();
            if path.extension()? != extension {
                return None;
            }
            Some(path.file_stem()?.to_str()?.to_owned())
        })
        .collect();
    names.sort();
    names
}

/// Every theme name: the built-ins, then the user's themes, then `btop:<name>` for each btop
/// theme. `config_dir` is spiscraft's config folder, such as `~/.config/spiscraft`.
pub fn available(config_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = BUILTIN.iter().map(|(n, _)| (*n).to_owned()).collect();
    for name in stems(&user_dir(config_dir), "toml") {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let mut btop: Vec<String> = btop_dirs(config_dir)
        .iter()
        .flat_map(|dir| stems(dir, "theme"))
        .map(|n| format!("{BTOP_PREFIX}{n}"))
        .collect();
    btop.sort();
    btop.dedup();
    names.extend(btop);
    names
}

/// Loads a theme by name, with warnings for anything that could not be used. A user theme
/// with a built-in name replaces the built-in. An unknown name gives `default`.
pub fn load(name: &str, config_dir: &Path) -> (Theme, Vec<String>) {
    let mut theme = default_theme();
    let mut warnings = Vec::new();
    if let Some(btop) = name.strip_prefix(BTOP_PREFIX) {
        let file = format!("{btop}.theme");
        let found = btop_dirs(config_dir)
            .into_iter()
            .map(|dir| dir.join(&file))
            .find_map(|path| Some((fs::read_to_string(&path).ok()?, path)));
        match found {
            Some((text, path)) => {
                theme.apply_btop(&text, &path.display().to_string(), &mut warnings);
                theme.lift_inactive();
                theme.wordmark_from_btop();
            }
            None => warnings.push(format!("no btop theme named {btop:?}; using default")),
        }
        return (theme, warnings);
    }
    let user = user_dir(config_dir).join(format!("{name}.toml"));
    if let Ok(text) = fs::read_to_string(&user) {
        theme.apply_toml(&text, &user.display().to_string(), &mut warnings);
    } else if let Some((_, text)) = BUILTIN.iter().find(|(n, _)| *n == name) {
        theme.apply_toml(text, name, &mut warnings);
    } else {
        warnings.push(format!("no theme named {name:?}; using default"));
    }
    (theme, warnings)
}

/// The theme to load for the configured name: `default` needs truecolor, so without
/// `COLORTERM=truecolor` or `24bit` it becomes `terminal`.
pub fn effective_name<'a>(configured: &'a str, colorterm: Option<&str>) -> &'a str {
    match (configured, colorterm) {
        ("default", Some("truecolor" | "24bit")) => "default",
        ("default", _) => "terminal",
        (name, _) => name,
    }
}
