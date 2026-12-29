//! The key table: every action, its default keys and what it does. Every key the screen shows
//! comes from the [`Bindings`] built from this table and the config's `keys`.

use std::collections::{BTreeMap, HashMap};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// One key press as the bindings see it. Shift is part of the character, so `G` is `G`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    code: KeyCode,
    ctrl: bool,
    alt: bool,
}

const NAMED: &[(&str, KeyCode)] = &[
    ("tab", KeyCode::Tab),
    ("backtab", KeyCode::BackTab),
    ("enter", KeyCode::Enter),
    ("space", KeyCode::Char(' ')),
    ("backspace", KeyCode::Backspace),
    ("esc", KeyCode::Esc),
    ("left", KeyCode::Left),
    ("right", KeyCode::Right),
    ("up", KeyCode::Up),
    ("down", KeyCode::Down),
    ("home", KeyCode::Home),
    ("end", KeyCode::End),
    ("pageup", KeyCode::PageUp),
    ("pagedown", KeyCode::PageDown),
    ("delete", KeyCode::Delete),
    ("insert", KeyCode::Insert),
];

impl Key {
    pub const fn char(c: char) -> Key {
        Key {
            code: KeyCode::Char(c),
            ctrl: false,
            alt: false,
        }
    }

    pub const fn code(code: KeyCode) -> Key {
        Key {
            code,
            ctrl: false,
            alt: false,
        }
    }

    pub fn from_event(event: KeyEvent) -> Key {
        let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
        let code = match event.code {
            KeyCode::Char(c) if ctrl => KeyCode::Char(c.to_ascii_lowercase()),
            code => code,
        };
        Key {
            code,
            ctrl,
            alt: event.modifiers.contains(KeyModifiers::ALT),
        }
    }

    /// The character typed, for text fields.
    pub fn typed(self) -> Option<char> {
        match self.code {
            KeyCode::Char(c) if !self.ctrl && !self.alt => Some(c),
            _ => None,
        }
    }

    pub fn key_code(self) -> KeyCode {
        self.code
    }

    /// Reads a key name as the config file writes it: `q`, `G`, `ctrl+d`, `alt+x`, `tab`,
    /// `enter`, `space`, `backspace`, `esc`, `left`, `pageup`, `f5` and so on.
    pub fn parse(name: &str) -> Option<Key> {
        let mut rest = name;
        let (mut ctrl, mut alt) = (false, false);
        loop {
            let lower = rest.to_ascii_lowercase();
            if let Some(r) = lower.strip_prefix("ctrl+").filter(|r| !r.is_empty()) {
                ctrl = true;
                rest = &rest[rest.len() - r.len()..];
            } else if let Some(r) = lower.strip_prefix("alt+").filter(|r| !r.is_empty()) {
                alt = true;
                rest = &rest[rest.len() - r.len()..];
            } else {
                break;
            }
        }
        let mut chars = rest.chars();
        let code = match (chars.next(), chars.next()) {
            (Some(c), None) if ctrl => KeyCode::Char(c.to_ascii_lowercase()),
            (Some(c), None) => KeyCode::Char(c),
            _ => {
                let lower = rest.to_ascii_lowercase();
                match NAMED.iter().find(|(n, _)| *n == lower) {
                    Some(&(_, code)) => code,
                    None if lower == "shift+tab" => KeyCode::BackTab,
                    None => {
                        let n: u8 = lower.strip_prefix('f')?.parse().ok()?;
                        if !(1..=12).contains(&n) {
                            return None;
                        }
                        KeyCode::F(n)
                    }
                }
            }
        };
        Some(Key { code, ctrl, alt })
    }

    /// The name [`Key::parse`] reads back.
    pub fn name(self) -> String {
        let base = match self.code {
            KeyCode::Char(' ') => "space".to_owned(),
            KeyCode::Char(c) => c.to_string(),
            KeyCode::F(n) => format!("f{n}"),
            code => NAMED.iter().find(|(_, c)| *c == code).map_or_else(
                || format!("{code:?}").to_lowercase(),
                |(n, _)| (*n).to_owned(),
            ),
        };
        self.modified(base)
    }

    /// The key as the screen shows it, with arrows for the arrow keys.
    pub fn label(self) -> String {
        let arrow = match self.code {
            KeyCode::Left => "←",
            KeyCode::Right => "→",
            KeyCode::Up => "↑",
            KeyCode::Down => "↓",
            _ => return self.name(),
        };
        self.modified(arrow.to_owned())
    }

    fn modified(self, base: String) -> String {
        match (self.ctrl, self.alt) {
            (true, true) => format!("ctrl+alt+{base}"),
            (true, false) => format!("ctrl+{base}"),
            (false, true) => format!("alt+{base}"),
            (false, false) => base,
        }
    }
}

/// Declares [`Action`] and [`ACTIONS`] in one order, so `ACTIONS[action as usize]` describes it.
macro_rules! actions {
    ($($variant:ident $id:literal [$($key:literal)*] $description:literal,)+) => {
        /// Something a key does.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Action {
            $($variant),+
        }

        /// Every action in the order help lists them.
        pub const ACTIONS: &[ActionInfo] = &[
            $(ActionInfo {
                action: Action::$variant,
                id: $id,
                keys: &[$($key),*],
                description: $description,
            }),+
        ];
    };
}

pub struct ActionInfo {
    pub action: Action,
    /// The name in the config file's `[keys]` table.
    pub id: &'static str,
    /// Default key names, read with [`Key::parse`].
    pub keys: &'static [&'static str],
    pub description: &'static str,
}

actions! {
    Down "down" ["j" "down"] "move down",
    Up "up" ["k" "up"] "move up",
    In "in" ["l" "right" "enter"] "go into an entry, or expand it in the tree",
    Out "out" ["h" "left" "backspace" "esc"] "go out of an entry, or collapse it in the tree",
    Top "top" ["home"] "go to the first row",
    Bottom "bottom" ["G" "end"] "go to the last row",
    HalfDown "half_down" ["ctrl+d"] "move down half a page",
    HalfUp "half_up" ["ctrl+u"] "move up half a page",
    PageDown "page_down" ["pagedown"] "move down a page",
    PageUp "page_up" ["pageup"] "move up a page",
    Source "source" ["tab"] "show projects or AI agents",
    Tree "tree" ["e"] "turn the tree view on or off",
    Sort "sort" ["s"] "sort by size, change, modified or name",
    Reverse "reverse" ["S"] "reverse the sort",
    Baseline "baseline" ["b"] "compare with the last scan, 1 day, 7 days or the oldest snapshot",
    NextChart "next_chart" ["v"] "show the next chart",
    PrevChart "prev_chart" ["V"] "show the previous chart",
    Scale "scale" ["z"] "scale bars to each entry or to the largest",
    Replay "replay" ["."] "play the change animation again",
    Disk "disk" ["d"] "show or hide the disk panel",
    Chart "chart" ["c"] "show or hide the chart panel",
    Agents "agents" ["a"] "show or hide the agents panel",
    Projects "projects" ["p"] "show or hide the projects panel",
    Narrow "narrow" ["["] "narrow the left column",
    Widen "widen" ["]"] "widen the left column",
    Rescan "rescan" ["r"] "scan again",
    Menu "menu" ["m"] "open or close the menu",
    Restore "restore_key" ["x"] "in the menu's keys, give an action back its default keys",
    Help "help" ["?"] "open or close help",
    Quit "quit" ["q" "ctrl+c"] "quit",
}

const _: () = {
    let mut i = 0;
    while i < ACTIONS.len() {
        assert!(
            ACTIONS[i].action as usize == i,
            "ACTIONS must follow Action"
        );
        i += 1;
    }
};

impl Action {
    pub fn info(self) -> &'static ActionInfo {
        &ACTIONS[self as usize]
    }

    pub fn id(self) -> &'static str {
        self.info().id
    }

    pub fn from_id(id: &str) -> Option<Action> {
        ACTIONS.iter().find(|a| a.id == id).map(|a| a.action)
    }
}

/// `g` twice goes to the top while `g` itself is not bound.
pub const GG: Key = Key::char('g');

/// The keys of every action: the defaults with the config's overrides.
#[derive(Clone, Debug)]
pub struct Bindings {
    keys: Vec<Vec<Key>>,
    owners: HashMap<Key, Action>,
}

impl Bindings {
    /// Applies `overrides`, action id to key name, over the defaults. An override replaces
    /// all default keys of its action. Keys from the config claim theirs first, then the
    /// defaults, each in table order; when a key is claimed twice the later claim loses it.
    /// Each problem is a warning.
    pub fn new(overrides: &BTreeMap<String, String>) -> (Bindings, Vec<String>) {
        let mut warnings = Vec::new();
        let mut wanted: Vec<(Vec<Key>, bool)> = ACTIONS
            .iter()
            .map(|a| {
                let keys = a.keys.iter().filter_map(|k| Key::parse(k)).collect();
                (keys, false)
            })
            .collect();
        for (id, name) in overrides {
            let Some(action) = Action::from_id(id) else {
                warnings.push(format!("keys: unknown action `{id}` is ignored"));
                continue;
            };
            let Some(key) = Key::parse(name) else {
                warnings.push(format!(
                    "keys: `{id}` = {name:?} is not a key name; keeping the default"
                ));
                continue;
            };
            wanted[action as usize] = (vec![key], true);
        }
        let mut bindings = Bindings {
            keys: vec![Vec::new(); ACTIONS.len()],
            owners: HashMap::new(),
        };
        for configured in [true, false] {
            for (info, (keys, from_config)) in ACTIONS.iter().zip(&wanted) {
                if *from_config != configured {
                    continue;
                }
                for &key in keys {
                    match bindings.owners.get(&key) {
                        Some(owner) => warnings.push(format!(
                            "keys: {} belongs to {}, so {} loses it",
                            key.name(),
                            owner.id(),
                            info.id
                        )),
                        None => {
                            bindings.owners.insert(key, info.action);
                            bindings.keys[info.action as usize].push(key);
                        }
                    }
                }
            }
        }
        (bindings, warnings)
    }

    pub fn action(&self, key: Key) -> Option<Action> {
        self.owners.get(&key).copied()
    }

    pub fn keys(&self, action: Action) -> &[Key] {
        &self.keys[action as usize]
    }

    /// Whether `gg` goes to the top.
    pub fn gg(&self) -> bool {
        !self.owners.contains_key(&GG)
    }

    /// Every key of `action` as the screen shows them, such as `j ↓`.
    pub fn label(&self, action: Action) -> String {
        let mut labels: Vec<String> = self.keys(action).iter().map(|k| k.label()).collect();
        if action == Action::Top && self.gg() {
            labels.insert(0, "gg".to_owned());
        }
        labels.join(" ")
    }

    /// The first key of `action` as the screen shows it, or `None` when it has none.
    pub fn first(&self, action: Action) -> Option<String> {
        match action {
            Action::Top if self.gg() => Some("gg".to_owned()),
            _ => self.keys(action).first().map(|k| k.label()),
        }
    }
}
