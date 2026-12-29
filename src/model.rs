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
    Other,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::NodeModules => "node_modules",
            Kind::NextCache => ".next",
            Kind::RustTarget => "rust target",
            Kind::Venv => "venv",
            Kind::BuildOutput => "build output",
            Kind::OtherCache => "cache",
            Kind::Git => "git",
            Kind::Media => "media",
            Kind::LargeFile => "large file",
            Kind::Other => "other",
        }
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
}

impl Snapshot {
    pub fn project(&self, name: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.name == name)
    }
}

/// One direct child directory of the root, or [`ROOT_FILES`].
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Project {
    pub name: String,
    /// Main repository path when the project directory itself is a linked git worktree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_of: Option<String>,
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
    pub path: String,
    pub kind: Kind,
    pub bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Worktree {
    /// Path relative to the project.
    pub path: String,
    pub main_repo: String,
    pub bytes: u64,
}

pub fn unix_now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs() as i64)
}
