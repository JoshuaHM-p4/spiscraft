//! The config file, `$XDG_CONFIG_HOME/spiscraft/config.toml`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use toml::{Table, Value};

use crate::history::home_dir;

/// An enum stored in the config file as one of a fixed set of strings.
macro_rules! keyed {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $key:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name {
            $($variant),+
        }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];

            /// The value as the config file spells it.
            pub fn key(self) -> &'static str {
                match self {
                    $($name::$variant => $key),+
                }
            }

            pub fn from_key(key: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.key() == key)
            }
        }
    };
}

keyed! {
    /// Whether each panel scales its bars to its own largest entry or all share one scale.
    Scale { Each = "each", Shared = "shared" }
}

keyed! {
    /// The snapshot that changes are measured from.
    Baseline { Last = "last", Day = "1d", Week = "7d", Oldest = "oldest" }
}

keyed! {
    /// What the chart panel draws.
    Chart {
        Bars = "bars",
        Growth = "growth",
        Kinds = "kinds",
        Age = "age",
        Timeline = "timeline",
        Treemap = "treemap",
    }
}

keyed! {
    /// The characters bars and graphs are drawn with, named as in btop.
    GraphSymbol { Braille = "braille", Block = "block", Tty = "tty" }
}

keyed! {
    /// A panel the user can hide.
    Panel { Disk = "disk", Chart = "chart", Agents = "agents", Projects = "projects" }
}

/// An `[[agent]]` entry. It adds an agent, or replaces the built-in one with the same name.
#[derive(Clone, Debug, PartialEq)]
pub struct CustomAgent {
    pub name: String,
    /// As written in the file; a leading `~` is expanded when the agent is measured.
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// The project directory. Unset until setup or the user chooses one.
    pub root: Option<PathBuf>,
    pub theme: String,
    /// False ignores a theme's background, so the terminal's own shows.
    pub theme_background: bool,
    pub tree: bool,
    pub animations: bool,
    /// Measure AI agent storage in each scan.
    pub agents: bool,
    /// Capture the mouse for clicks and the wheel.
    pub mouse: bool,
    pub scale: Scale,
    pub baseline: Baseline,
    pub chart: Chart,
    pub graph_symbol: GraphSymbol,
    /// Write segment names on the bars.
    pub bar_names: bool,
    /// Width of the left column in percent, within [`SPLIT`].
    pub split: u8,
    pub hidden_panels: Vec<Panel>,
    /// Action id to key name, both as written. The terminal UI interprets them.
    pub keys: BTreeMap<String, String>,
    pub custom_agents: Vec<CustomAgent>,
}

pub const SPLIT: RangeInclusive<u8> = 20..=80;

impl Default for Config {
    fn default() -> Self {
        Config {
            root: None,
            theme: "default".to_owned(),
            theme_background: true,
            tree: false,
            animations: true,
            agents: true,
            mouse: true,
            scale: Scale::Each,
            baseline: Baseline::Day,
            chart: Chart::Bars,
            graph_symbol: GraphSymbol::Braille,
            bar_names: false,
            split: 45,
            hidden_panels: Vec::new(),
            keys: BTreeMap::new(),
            custom_agents: Vec::new(),
        }
    }
}

/// `$XDG_CONFIG_HOME/spiscraft`, with `~/.config` when it is unset.
pub fn dir() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        _ => home_dir()?.join(".config"),
    };
    Ok(base.join("spiscraft"))
}

/// `$XDG_CONFIG_HOME/spiscraft/config.toml`.
pub fn default_path() -> Result<PathBuf> {
    Ok(dir()?.join("config.toml"))
}

/// Replaces a leading `~` component with `home`.
pub fn expand_tilde(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) if rest.as_os_str().is_empty() => home.to_path_buf(),
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    }
}

fn choices<T: Copy>(all: &[T], key: fn(T) -> &'static str) -> String {
    let keys: Vec<&str> = all.iter().map(|&v| key(v)).collect();
    keys.join(", ")
}

/// What a key accepts, for warnings. `None` for an unknown key.
fn expected(key: &str) -> Option<String> {
    Some(match key {
        "root" => "a path".to_owned(),
        "theme" => "a theme name".to_owned(),
        "theme_background" | "tree" | "animations" | "agents" | "mouse" | "bar_names" => {
            "true or false".to_owned()
        }
        "scale" => format!("one of {}", choices(Scale::ALL, Scale::key)),
        "baseline" => format!("one of {}", choices(Baseline::ALL, Baseline::key)),
        "chart" => format!("one of {}", choices(Chart::ALL, Chart::key)),
        "graph_symbol" => format!("one of {}", choices(GraphSymbol::ALL, GraphSymbol::key)),
        "split" => format!("a whole number from {} to {}", SPLIT.start(), SPLIT.end()),
        "hidden_panels" => format!("a list of panels: {}", choices(Panel::ALL, Panel::key)),
        "keys" => "a table of action = \"key\" strings".to_owned(),
        "agent" => "[[agent]] tables with a name and a list of paths".to_owned(),
        _ => return None,
    })
}

fn strings(value: &Value) -> Option<Vec<&str>> {
    value.as_array()?.iter().map(Value::as_str).collect()
}

fn panels(value: &Value) -> Option<Vec<Panel>> {
    strings(value)?.into_iter().map(Panel::from_key).collect()
}

fn keys(value: &Value) -> Option<BTreeMap<String, String>> {
    value
        .as_table()?
        .iter()
        .map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .collect()
}

fn custom_agents(value: &Value) -> Option<Vec<CustomAgent>> {
    value
        .as_array()?
        .iter()
        .map(|entry| {
            let entry = entry.as_table()?;
            if entry.keys().any(|k| k != "name" && k != "paths") {
                return None;
            }
            let paths = strings(entry.get("paths")?)?;
            Some(CustomAgent {
                name: entry.get("name")?.as_str()?.to_owned(),
                paths: paths.into_iter().map(PathBuf::from).collect(),
            })
        })
        .collect()
}

/// Sets `field` when `value` parsed. Returns whether it did.
fn set<T>(value: Option<T>, field: &mut T) -> bool {
    value.map(|v| *field = v).is_some()
}

impl Config {
    /// Reads the config. A missing file gives the defaults. A key that is unknown, of the wrong
    /// type or out of range gives a warning and its default; the other keys still apply.
    /// A file that cannot be read or parsed gives a warning and the defaults. Never writes.
    pub fn load(path: &Path) -> (Config, Vec<String>) {
        let shown = path.display();
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return (Config::default(), Vec::new());
            }
            Err(e) => {
                let warning = format!("cannot read {shown}: {e}; using the defaults");
                return (Config::default(), vec![warning]);
            }
        };
        let table: Table = match text.parse() {
            Ok(table) => table,
            Err(e) => {
                let e = e.to_string();
                let warning = format!("cannot parse {shown}: {}; using the defaults", e.trim());
                return (Config::default(), vec![warning]);
            }
        };
        let mut config = Config::default();
        let defaults = Config::default().to_table();
        let mut warnings = Vec::new();
        for (key, value) in &table {
            let c = &mut config;
            let parsed = match key.as_str() {
                "root" => set(value.as_str().map(|s| Some(PathBuf::from(s))), &mut c.root),
                "theme" => set(value.as_str().map(str::to_owned), &mut c.theme),
                "theme_background" => set(value.as_bool(), &mut c.theme_background),
                "tree" => set(value.as_bool(), &mut c.tree),
                "animations" => set(value.as_bool(), &mut c.animations),
                "agents" => set(value.as_bool(), &mut c.agents),
                "mouse" => set(value.as_bool(), &mut c.mouse),
                "scale" => set(value.as_str().and_then(Scale::from_key), &mut c.scale),
                "baseline" => set(value.as_str().and_then(Baseline::from_key), &mut c.baseline),
                "chart" => set(value.as_str().and_then(Chart::from_key), &mut c.chart),
                "graph_symbol" => set(
                    value.as_str().and_then(GraphSymbol::from_key),
                    &mut c.graph_symbol,
                ),
                "bar_names" => set(value.as_bool(), &mut c.bar_names),
                "split" => {
                    let split = value.as_integer().and_then(|n| u8::try_from(n).ok());
                    set(split.filter(|n| SPLIT.contains(n)), &mut c.split)
                }
                "hidden_panels" => set(panels(value), &mut c.hidden_panels),
                "keys" => set(keys(value), &mut c.keys),
                "agent" => set(custom_agents(value), &mut c.custom_agents),
                _ => {
                    warnings.push(format!("{shown}: unknown key `{key}` is ignored"));
                    continue;
                }
            };
            if !parsed {
                let expected = expected(key).unwrap_or_default();
                let default = defaults
                    .get(key)
                    .map_or("none".to_owned(), Value::to_string);
                warnings.push(format!(
                    "{shown}: `{key}` must be {expected}; using the default, {default}"
                ));
            }
        }
        (config, warnings)
    }

    /// Writes every field to `path` through a temporary file and a rename, creating the
    /// directory first.
    pub fn save(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .context("config path has no parent directory")?;
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let tmp = path.with_extension("toml.tmp");
        let written =
            fs::write(&tmp, self.to_table().to_string()).and_then(|()| fs::rename(&tmp, path));
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written.with_context(|| format!("cannot write {}", path.display()))
    }

    fn to_table(&self) -> Table {
        let mut t = Table::new();
        if let Some(root) = &self.root {
            t.insert("root".into(), root.to_string_lossy().into_owned().into());
        }
        t.insert("theme".into(), self.theme.clone().into());
        t.insert("theme_background".into(), self.theme_background.into());
        t.insert("tree".into(), self.tree.into());
        t.insert("animations".into(), self.animations.into());
        t.insert("agents".into(), self.agents.into());
        t.insert("mouse".into(), self.mouse.into());
        t.insert("scale".into(), self.scale.key().into());
        t.insert("baseline".into(), self.baseline.key().into());
        t.insert("chart".into(), self.chart.key().into());
        t.insert("graph_symbol".into(), self.graph_symbol.key().into());
        t.insert("bar_names".into(), self.bar_names.into());
        t.insert("split".into(), i64::from(self.split).into());
        let panels: Vec<Value> = self.hidden_panels.iter().map(|p| p.key().into()).collect();
        t.insert("hidden_panels".into(), panels.into());
        let keys: Table = self
            .keys
            .iter()
            .map(|(k, v)| (k.clone(), v.clone().into()))
            .collect();
        t.insert("keys".into(), keys.into());
        if self.custom_agents.is_empty() {
            return t;
        }
        let agents: Vec<Value> = self
            .custom_agents
            .iter()
            .map(|a| {
                let mut entry = Table::new();
                entry.insert("name".into(), a.name.clone().into());
                let paths: Vec<Value> = a
                    .paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned().into())
                    .collect();
                entry.insert("paths".into(), paths.into());
                entry.into()
            })
            .collect();
        t.insert("agent".into(), agents.into());
        t
    }
}
