use serde::{Deserialize, Serialize};

pub const SNAPSHOT_VERSION: u32 = 1;
pub const MIB: u64 = 1 << 20;
pub const GIB: u64 = 1 << 30;

/// Name of the project that holds loose entries of the root: files, symlinks and the root's own blocks.
pub const ROOT_FILES: &str = "(root files)";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    NodeModules,
    NextCache,
    RustTarget,
    Venv,
    BuildOutput,
    OtherCache,
    Git,
    Media,
    LargeFile,
    Sessions,
    Runtime,
    Plugins,
    Logs,
    Other,
}

struct KindInfo {
    kind: Kind,
    label: &'static str,
    key: &'static str,
    rebuildable: bool,
}

const fn row(kind: Kind, label: &'static str, key: &'static str, rebuildable: bool) -> KindInfo {
    KindInfo {
        kind,
        label,
        key,
        rebuildable,
    }
}

/// Every kind in declaration order, so `KINDS[kind as usize]` describes `kind`.
const KINDS: [KindInfo; 14] = [
    row(Kind::NodeModules, "node_modules", "node_modules", true),
    row(Kind::NextCache, ".next", "next_cache", true),
    row(Kind::RustTarget, "rust target", "rust_target", true),
    row(Kind::Venv, "venv", "venv", true),
    row(Kind::BuildOutput, "build output", "build_output", true),
    row(Kind::OtherCache, "cache", "other_cache", true),
    row(Kind::Git, "git", "git", false),
    row(Kind::Media, "media", "media", false),
    row(Kind::LargeFile, "large file", "large_file", false),
    row(Kind::Sessions, "sessions", "sessions", false),
    row(Kind::Runtime, "runtime", "runtime", false),
    row(Kind::Plugins, "plugins", "plugins", false),
    row(Kind::Logs, "logs", "logs", true),
    row(Kind::Other, "other", "other", false),
];

const _: () = {
    let mut i = 0;
    while i < KINDS.len() {
        assert!(
            KINDS[i].kind as usize == i,
            "KINDS must follow the order of Kind"
        );
        i += 1;
    }
};

impl Kind {
    pub const ALL: [Kind; KINDS.len()] = {
        let mut all = [Kind::Other; KINDS.len()];
        let mut i = 0;
        while i < KINDS.len() {
            all[i] = KINDS[i].kind;
            i += 1;
        }
        all
    };

    fn info(self) -> &'static KindInfo {
        &KINDS[self as usize]
    }

    pub fn label(self) -> &'static str {
        self.info().label
    }

    /// Stable snake_case id used by themes and the config file.
    pub fn key(self) -> &'static str {
        self.info().key
    }

    /// The kind whose [`Kind::key`] is `key`.
    pub fn from_key(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.key() == key)
    }

    /// True when a build or an install recreates the contents, so deleting them loses nothing.
    pub fn rebuildable(self) -> bool {
        self.info().rebuildable
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub version: u32,
    /// Unix seconds when this state was first seen.
    pub taken_at: i64,
    /// Unix seconds of the latest scan that found the same projects.
    pub last_seen_at: i64,
    /// Canonical path of the scanned root.
    pub root: String,
    pub fs_free: u64,
    pub fs_total: u64,
    /// Files and directories that could not be read, so their contents are missing from the totals.
    pub unreadable: u64,
    pub projects: Vec<Project>,
    /// AI agent storage, one entry per agent with any bytes. `None` when agents were not measured.
    #[serde(default)]
    pub agents: Option<Vec<Project>>,
}

impl Snapshot {
    pub fn project(&self, name: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.name == name)
    }

    pub fn agent(&self, name: &str) -> Option<&Project> {
        self.agents.as_ref()?.iter().find(|p| p.name == name)
    }
}

/// One direct child directory of the root, [`ROOT_FILES`], or one AI agent.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    /// Main repository path when the project directory itself is a linked git worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_of: Option<String>,
    /// Checked-out branch of a linked worktree, or the first 7 characters of a detached commit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Every file below the project counts in exactly one item, so the items sum to the project total.
    pub items: Vec<Item>,
    /// Linked worktrees nested inside the project. Their bytes overlap `items` and are not part of the total.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub worktrees: Vec<Worktree>,
}

impl Project {
    pub fn total(&self) -> u64 {
        self.items.iter().map(|i| i.bytes).sum()
    }

    /// Unix seconds of the newest item, 0 when unknown.
    pub fn modified(&self) -> i64 {
        self.items.iter().map(|i| i.modified).max().unwrap_or(0)
    }

    /// The kind that takes the most space, summing all items of each kind.
    pub fn top_kind(&self) -> Option<Kind> {
        let mut by_kind: Vec<(Kind, u64)> = Vec::new();
        for item in &self.items {
            match by_kind.iter_mut().find(|(k, _)| *k == item.kind) {
                Some((_, b)) => *b += item.bytes,
                None => by_kind.push((item.kind, item.bytes)),
            }
        }
        by_kind.into_iter().max_by_key(|&(_, b)| b).map(|(k, _)| k)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Item {
    /// Path relative to the project, with `/` separators. Empty for the `Other` remainder.
    /// An agent's items start with `~/` below the home directory and are absolute elsewhere.
    pub path: String,
    pub kind: Kind,
    pub bytes: u64,
    /// Unix seconds of the newest mtime among the files and directories counted here.
    /// 0 means unknown, as in snapshots from before this field existed.
    #[serde(default)]
    pub modified: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Worktree {
    /// Path relative to the project, or shown like an agent item's path.
    pub path: String,
    pub main_repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub bytes: u64,
}

pub fn unix_now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs() as i64)
}
