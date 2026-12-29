use std::collections::BTreeMap;

use crate::model::{Item, Kind, MIB, Project, Snapshot};

/// Item changes smaller than this are hidden. Project totals stay exact.
pub const MIN_ITEM_CHANGE: u64 = MIB;

/// Sizes in the baseline (`old`) and now (`new`). `None` means absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub old: Option<u64>,
    pub new: Option<u64>,
}

impl Change {
    pub fn delta(self) -> i64 {
        self.new.unwrap_or(0) as i64 - self.old.unwrap_or(0) as i64
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ItemDiff {
    pub path: String,
    /// The current kind, or the old one for a removed item.
    pub kind: Kind,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectDiff {
    pub name: String,
    pub change: Change,
    /// Items that changed by at least [`MIN_ITEM_CHANGE`], by path.
    pub items: Vec<ItemDiff>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Diff {
    /// Change in free space on the filesystem.
    pub free: i64,
    /// Every project in either snapshot, by name, changed or not.
    pub projects: Vec<ProjectDiff>,
    /// Every agent in either snapshot, like `projects`. `None` when either snapshot did not
    /// measure agents, so an old baseline never shows every agent as new.
    pub agents: Option<Vec<ProjectDiff>>,
}

impl Diff {
    pub fn project(&self, name: &str) -> Option<&ProjectDiff> {
        self.projects.iter().find(|p| p.name == name)
    }

    pub fn agent(&self, name: &str) -> Option<&ProjectDiff> {
        self.agents.as_ref()?.iter().find(|p| p.name == name)
    }
}

/// Matches projects and agents by name, and items by project or agent and path.
pub fn diff(old: &Snapshot, new: &Snapshot) -> Diff {
    let agents = match (&old.agents, &new.agents) {
        (Some(old), Some(new)) => Some(group_diffs(old, new)),
        _ => None,
    };
    Diff {
        free: new.fs_free as i64 - old.fs_free as i64,
        projects: group_diffs(&old.projects, &new.projects),
        agents,
    }
}

fn group_diffs(old: &[Project], new: &[Project]) -> Vec<ProjectDiff> {
    let mut pairs: BTreeMap<&str, (Option<&Project>, Option<&Project>)> = BTreeMap::new();
    for p in old {
        pairs.entry(&p.name).or_default().0 = Some(p);
    }
    for p in new {
        pairs.entry(&p.name).or_default().1 = Some(p);
    }
    pairs
        .into_iter()
        .map(|(name, (old, new))| ProjectDiff {
            name: name.to_owned(),
            change: Change {
                old: old.map(Project::total),
                new: new.map(Project::total),
            },
            items: item_diffs(old.map_or(&[], |p| &p.items), new.map_or(&[], |p| &p.items)),
        })
        .collect()
}

fn item_diffs(old: &[Item], new: &[Item]) -> Vec<ItemDiff> {
    let mut pairs: BTreeMap<&str, (Option<&Item>, Option<&Item>)> = BTreeMap::new();
    for i in old {
        pairs.entry(&i.path).or_default().0 = Some(i);
    }
    for i in new {
        pairs.entry(&i.path).or_default().1 = Some(i);
    }
    pairs
        .into_iter()
        .filter_map(|(path, (old, new))| {
            let change = Change {
                old: old.map(|i| i.bytes),
                new: new.map(|i| i.bytes),
            };
            let kind = new.or(old)?.kind;
            (change.delta().unsigned_abs() >= MIN_ITEM_CHANGE).then(|| ItemDiff {
                path: path.to_owned(),
                kind,
                change,
            })
        })
        .collect()
}
