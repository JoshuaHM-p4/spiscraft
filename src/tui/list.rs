//! The rows of the list, built by one pure function from a snapshot, the diff against the
//! baseline and the list options.

use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::path::Path;

use crate::diff::{Diff, ProjectDiff};
use crate::model::{Kind, Project, Snapshot};

/// What the list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Projects,
    Agents,
}

impl Source {
    pub fn other(self) -> Source {
        match self {
            Source::Projects => Source::Agents,
            Source::Agents => Source::Projects,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Source::Projects => "projects",
            Source::Agents => "agents",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sort {
    /// Largest first.
    Size,
    /// Largest change either way first.
    Change,
    /// Newest first.
    Modified,
    /// A to Z.
    Name,
}

impl Sort {
    pub fn next(self) -> Sort {
        match self {
            Sort::Size => Sort::Change,
            Sort::Change => Sort::Modified,
            Sort::Modified => Sort::Name,
            Sort::Name => Sort::Size,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Sort::Size => "size",
            Sort::Change => "change",
            Sort::Modified => "modified",
            Sort::Name => "name",
        }
    }
}

/// How entries open.
#[derive(Clone, Copy, Debug)]
pub enum Shape<'a> {
    /// Top-level entries with their worktree branches, or the items of the entry gone into.
    Flat { inside: Option<&'a str> },
    /// Every entry, with the items of the expanded ones below them.
    Tree { expanded: &'a BTreeSet<String> },
}

#[derive(Clone, Copy, Debug)]
pub struct ListOptions<'a> {
    pub source: Source,
    pub shape: Shape<'a>,
    pub sort: Sort,
    pub reverse: bool,
}

/// What a row stands for. It stays the same across sorts, scans and modes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowId {
    /// A project or agent, by name.
    Entry(String),
    /// A linked worktree inside an entry, by path.
    Nested { entry: String, path: String },
    /// An item of an entry, by path.
    Item { entry: String, path: String },
}

impl RowId {
    /// The name of the entry this row is or belongs to.
    pub fn entry(&self) -> &str {
        match self {
            RowId::Entry(entry) | RowId::Nested { entry, .. } | RowId::Item { entry, .. } => entry,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Label {
    /// A project or agent.
    Entry {
        name: String,
    },
    /// A project that is a linked worktree. `of` names its main repository when that is not
    /// a project in the root, so the row stays at the top level.
    Worktree {
        name: String,
        branch: Option<String>,
        of: Option<String>,
    },
    /// A linked worktree inside a project. Its bytes overlap the project's items.
    Nested {
        path: String,
        branch: Option<String>,
    },
    Item {
        path: String,
        kind: Kind,
    },
}

impl Label {
    /// The name sorting goes by.
    pub fn name(&self) -> &str {
        match self {
            Label::Entry { name } | Label::Worktree { name, .. } => name,
            Label::Nested { path, .. } | Label::Item { path, .. } => path,
        }
    }
}

/// Whether a row's items show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    /// No items.
    Leaf,
    Closed,
    Open,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: RowId,
    /// The row going out moves to.
    pub parent: Option<RowId>,
    pub label: Label,
    /// Tree lines drawn before the label, such as ` │ ├─`.
    pub guide: String,
    pub fold: Fold,
    /// `None` when it was removed since the baseline.
    pub size: Option<u64>,
    /// Bytes since the baseline; 0 without one.
    pub change: i64,
    /// Unix seconds, 0 when unknown.
    pub modified: i64,
    /// Bytes per kind, in [`Kind::ALL`] order.
    pub mix: Vec<(Kind, u64)>,
    /// The bytes a full mix bar stands for.
    pub mix_full: u64,
}

/// The rows of `snapshot` for `options`, compared with `diff` when there is one.
pub fn rows(snapshot: &Snapshot, diff: Option<&Diff>, options: &ListOptions) -> Vec<Row> {
    let (group, diffs) = match options.source {
        Source::Projects => (&snapshot.projects[..], diff.map(|d| &d.projects[..])),
        Source::Agents => (
            snapshot.agents.as_deref().unwrap_or_default(),
            diff.and_then(|d| d.agents.as_deref()),
        ),
    };
    let entries = entries(group, diffs.unwrap_or_default(), Path::new(&snapshot.root));
    let sort = |nodes: &mut Vec<Node>| sort_nodes(nodes, options.sort, options.reverse);
    let mut out = Vec::new();
    match options.shape {
        Shape::Flat {
            inside: Some(inside),
        } => {
            let Some(entry) = entries.iter().find(|e| e.name == inside) else {
                return out;
            };
            let mut nodes = item_nodes(entry);
            sort(&mut nodes);
            let mut nested = nested_nodes(entry);
            sort(&mut nested);
            nodes.extend(nested);
            for node in nodes {
                out.push(node.row);
            }
        }
        Shape::Flat { inside: None } => {
            let mut nodes = tree(&entries, None, &|_| false);
            sort_deep(&mut nodes, &sort);
            flatten(nodes, None, &mut out);
        }
        Shape::Tree { expanded } => {
            let mut nodes = tree(&entries, None, &|name| expanded.contains(name));
            sort_deep(&mut nodes, &sort);
            flatten(nodes, None, &mut out);
        }
    }
    out
}

/// A project or agent in the current snapshot, the baseline, or both.
struct Entry<'a> {
    name: &'a str,
    project: Option<&'a Project>,
    diff: Option<&'a ProjectDiff>,
    /// The entry this worktree hangs under.
    main: Option<&'a str>,
}

fn entries<'a>(group: &'a [Project], diffs: &'a [ProjectDiff], root: &Path) -> Vec<Entry<'a>> {
    let mut entries: Vec<Entry> = group
        .iter()
        .map(|p| Entry {
            name: &p.name,
            project: Some(p),
            diff: diffs.iter().find(|d| d.name == p.name),
            main: None,
        })
        .collect();
    entries.extend(
        diffs
            .iter()
            .filter(|d| d.change.new.is_none())
            .map(|d| Entry {
                name: &d.name,
                project: None,
                diff: Some(d),
                main: None,
            }),
    );
    for entry in &mut entries {
        entry.main = entry
            .project
            .and_then(|p| main_in_root(p, group, root))
            .map(|i| group[i].name.as_str());
    }
    entries
}

/// The index in `group` of the project that holds `project`'s main repository.
fn main_in_root(project: &Project, group: &[Project], root: &Path) -> Option<usize> {
    let main = Path::new(project.worktree_of.as_deref()?);
    let first = main.strip_prefix(root).ok()?.components().next()?;
    let name = first.as_os_str().to_str()?;
    group
        .iter()
        .position(|p| p.name == name && p.name != project.name)
}

struct Node {
    row: Row,
    children: Vec<Node>,
}

fn by_kind(project: &Project) -> Vec<(Kind, u64)> {
    Kind::ALL
        .iter()
        .map(|&k| {
            let bytes = project
                .items
                .iter()
                .filter(|i| i.kind == k)
                .map(|i| i.bytes);
            (k, bytes.sum())
        })
        .filter(|&(_, b)| b > 0)
        .collect()
}

fn has_items(entry: &Entry) -> bool {
    entry.project.is_some_and(|p| !p.items.is_empty())
        || entry.diff.is_some_and(|d| !d.items.is_empty())
}

/// The entries under `main`, or the top-level ones for `None`, each with its children.
fn tree(entries: &[Entry], main: Option<&str>, expanded: &dyn Fn(&str) -> bool) -> Vec<Node> {
    entries
        .iter()
        .filter(|e| e.main == main)
        .map(|entry| {
            let open = expanded(entry.name);
            let fold = match (has_items(entry), open) {
                (false, _) => Fold::Leaf,
                (true, false) => Fold::Closed,
                (true, true) => Fold::Open,
            };
            let mut children = if fold == Fold::Open {
                item_nodes(entry)
            } else {
                Vec::new()
            };
            children.extend(tree(entries, Some(entry.name), expanded));
            children.extend(nested_nodes(entry));
            Node {
                row: entry_row(entry, fold),
                children,
            }
        })
        .collect()
}

fn entry_row(entry: &Entry, fold: Fold) -> Row {
    let project = entry.project;
    let label = match project {
        Some(p) if p.worktree_of.is_some() => Label::Worktree {
            name: entry.name.to_owned(),
            branch: p.branch.clone(),
            of: match entry.main {
                Some(_) => None,
                None => p.worktree_of.as_deref().map(|main| {
                    let main = Path::new(main);
                    main.file_name()
                        .unwrap_or(main.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                }),
            },
        },
        _ => Label::Entry {
            name: entry.name.to_owned(),
        },
    };
    let size = project.map(Project::total);
    Row {
        id: RowId::Entry(entry.name.to_owned()),
        parent: entry.main.map(|m| RowId::Entry(m.to_owned())),
        label,
        guide: String::new(),
        fold,
        size,
        change: entry.diff.map_or(0, |d| d.change.delta()),
        modified: project.map_or(0, Project::modified),
        mix: project.map(by_kind).unwrap_or_default(),
        mix_full: size.unwrap_or(0),
    }
}

/// The items of `entry`, with the ones removed since the baseline.
fn item_nodes(entry: &Entry) -> Vec<Node> {
    let parent = RowId::Entry(entry.name.to_owned());
    let total = entry.project.map_or(0, Project::total);
    let changes = entry.diff.map_or(&[][..], |d| &d.items[..]);
    let item = |path: &str, kind: Kind, size: Option<u64>, modified: i64| Node {
        row: Row {
            id: RowId::Item {
                entry: entry.name.to_owned(),
                path: path.to_owned(),
            },
            parent: Some(parent.clone()),
            label: Label::Item {
                path: path.to_owned(),
                kind,
            },
            guide: String::new(),
            fold: Fold::Leaf,
            size,
            change: changes
                .iter()
                .find(|c| c.path == path)
                .map_or(0, |c| c.change.delta()),
            modified,
            mix: vec![(kind, size.unwrap_or(0))],
            mix_full: total,
        },
        children: Vec::new(),
    };
    let items = entry.project.map_or(&[][..], |p| &p.items[..]);
    let now = items
        .iter()
        .map(|i| item(&i.path, i.kind, Some(i.bytes), i.modified));
    let removed = changes
        .iter()
        .filter(|c| c.change.new.is_none())
        .map(|c| item(&c.path, c.kind, None, 0));
    now.chain(removed).collect()
}

/// The linked worktrees inside `entry`.
fn nested_nodes(entry: &Entry) -> Vec<Node> {
    let worktrees = entry.project.map_or(&[][..], |p| &p.worktrees[..]);
    worktrees
        .iter()
        .map(|w| Node {
            row: Row {
                id: RowId::Nested {
                    entry: entry.name.to_owned(),
                    path: w.path.clone(),
                },
                parent: Some(RowId::Entry(entry.name.to_owned())),
                label: Label::Nested {
                    path: w.path.clone(),
                    branch: w.branch.clone(),
                },
                guide: String::new(),
                fold: Fold::Leaf,
                size: Some(w.bytes),
                change: 0,
                modified: 0,
                mix: Vec::new(),
                mix_full: 0,
            },
            children: Vec::new(),
        })
        .collect()
}

fn order(a: &Row, b: &Row, sort: Sort) -> Ordering {
    let name = |r: &Row| r.label.name().to_lowercase();
    let primary = match sort {
        Sort::Size => b.size.unwrap_or(0).cmp(&a.size.unwrap_or(0)),
        Sort::Change => b.change.unsigned_abs().cmp(&a.change.unsigned_abs()),
        Sort::Modified => b.modified.cmp(&a.modified),
        Sort::Name => Ordering::Equal,
    };
    primary.then_with(|| name(a).cmp(&name(b)))
}

fn sort_nodes(nodes: &mut [Node], sort: Sort, reverse: bool) {
    nodes.sort_by(|a, b| {
        let o = order(&a.row, &b.row, sort);
        if reverse { o.reverse() } else { o }
    });
}

/// Sorts every level, keeping items before worktree branches inside each parent.
fn sort_deep(nodes: &mut Vec<Node>, sort: &dyn Fn(&mut Vec<Node>)) {
    sort(nodes);
    for node in nodes.iter_mut() {
        let (mut items, mut branches): (Vec<Node>, Vec<Node>) = std::mem::take(&mut node.children)
            .into_iter()
            .partition(|n| matches!(n.row.id, RowId::Item { .. }));
        sort(&mut items);
        sort_deep(&mut branches, sort);
        items.extend(branches);
        node.children = items;
    }
}

/// Appends the rows of `nodes` and their children with tree lines. `prefix` is `None` at the
/// top level.
fn flatten(nodes: Vec<Node>, prefix: Option<&str>, out: &mut Vec<Row>) {
    let count = nodes.len();
    for (i, mut node) in nodes.into_iter().enumerate() {
        let last = i + 1 == count;
        let next = match prefix {
            None => " ".to_owned(),
            Some(prefix) => {
                node.row.guide = format!("{prefix}{}", if last { "└─" } else { "├─" });
                format!("{prefix}{}", if last { "  " } else { "│ " })
            }
        };
        out.push(node.row);
        flatten(node.children, Some(&next), out);
    }
}
