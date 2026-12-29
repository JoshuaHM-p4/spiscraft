//! Chart inputs, built by pure functions from snapshots, the list's order and a theme.

use crate::charts::{BarRow, Layer, LegendEntry, Sample, Segment, Then, TreemapNode};
use crate::format::{delta, local_time, size};
use crate::model::{Item, Kind, MIB, Project, Snapshot};
use crate::theme::Theme;
use crate::tui::list::Source;

/// A bar gets its baseline picture when its total moved by at least this much.
const MOVED: u64 = MIB;

/// What a chart covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    /// Every entry of the list's source.
    All,
    /// One entry, by name.
    Entry(&'a str),
}

/// The projects or agents of `snapshot`. A snapshot without agent data has none.
pub fn group(snapshot: &Snapshot, source: Source) -> &[Project] {
    match source {
        Source::Projects => &snapshot.projects,
        Source::Agents => snapshot.agents.as_deref().unwrap_or_default(),
    }
}

fn find<'a>(snapshot: &'a Snapshot, source: Source, name: &str) -> Option<&'a Project> {
    group(snapshot, source).iter().find(|p| p.name == name)
}

/// Bytes per kind, indexed by `Kind as usize`.
fn by_kind<'a>(projects: impl IntoIterator<Item = &'a Project>) -> [u64; Kind::ALL.len()] {
    let mut bytes = [0; Kind::ALL.len()];
    for item in projects.into_iter().flat_map(|p| &p.items) {
        bytes[item.kind as usize] += item.bytes;
    }
    bytes
}

fn segments(bytes: &[u64; Kind::ALL.len()], theme: &Theme) -> Vec<Segment> {
    Kind::ALL
        .iter()
        .filter(|&&k| bytes[k as usize] > 0)
        .map(|&k| Segment {
            name: k.label().to_owned(),
            color: theme.kind(k),
            value: bytes[k as usize],
        })
        .collect()
}

/// The bytes per kind of one project or agent, in [`Kind::ALL`] order.
pub fn kinds_of(project: &Project, theme: &Theme) -> Vec<Segment> {
    segments(&by_kind([project]), theme)
}

/// The projects or agents `scope` covers in `snapshot`.
fn scoped<'a>(snapshot: &'a Snapshot, source: Source, scope: Scope) -> Vec<&'a Project> {
    let all = group(snapshot, source).iter();
    match scope {
        Scope::All => all.collect(),
        Scope::Entry(name) => all.filter(|p| p.name == name).collect(),
    }
}

/// Bytes per kind over `scope`, in [`Kind::ALL`] order.
pub fn kinds(snapshot: &Snapshot, source: Source, scope: Scope, theme: &Theme) -> Vec<Segment> {
    segments(&by_kind(scoped(snapshot, source, scope)), theme)
}

/// A compact legend of the kinds in `scope`.
pub fn legend(
    snapshot: &Snapshot,
    source: Source,
    scope: Scope,
    theme: &Theme,
) -> Vec<LegendEntry> {
    let kinds = kinds(snapshot, source, scope, theme);
    let total: u64 = kinds.iter().map(|s| s.value).sum();
    kinds
        .into_iter()
        .map(|s| LegendEntry {
            share: if total == 0 {
                0.0
            } else {
                (s.value as f64 / total as f64) as f32
            },
            value_text: size(s.value),
            name: s.name,
            color: s.color,
            delta: None,
        })
        .collect()
}

/// The baseline picture of a bar whose total moved by at least [`MOVED`], captioned with when
/// the row last changed in `base` and in `current`. A `*_modified` is the row's newest mtime
/// there, `None` when the row is missing. A missing or unknown time falls back to that
/// snapshot's `taken_at`, and so does a time now older than the time then.
fn then(
    now_total: u64,
    then_segments: Vec<Segment>,
    then_modified: Option<i64>,
    now_modified: Option<i64>,
    current: &Snapshot,
    base: &Snapshot,
    utc_offset: i32,
) -> Option<Then> {
    let old: u64 = then_segments.iter().map(|s| s.value).sum();
    let moved = now_total as i64 - old as i64;
    (moved.unsigned_abs() >= MOVED).then(|| {
        let then_at = then_modified.filter(|&t| t > 0).unwrap_or(base.taken_at);
        let now_at = now_modified
            .filter(|&t| t > 0 && t >= then_at)
            .unwrap_or(current.taken_at);
        Then {
            segments: then_segments,
            value_text: size(old),
            delta_text: delta(moved),
            grew: moved > 0,
            caption_then: local_time(then_at, utc_offset),
            caption_now: local_time(now_at, utc_offset),
        }
    })
}

fn value_text(total: Option<u64>) -> String {
    total.map_or_else(|| "removed".to_owned(), size)
}

/// One bar per name in `names`, in that order: an entry's bytes per kind, with its baseline
/// picture when it moved.
pub fn entry_bars(
    current: &Snapshot,
    base: Option<&Snapshot>,
    source: Source,
    names: &[&str],
    theme: &Theme,
    utc_offset: i32,
) -> Vec<BarRow> {
    names
        .iter()
        .map(|&name| {
            let now = find(current, source, name);
            let now_bytes = by_kind(now);
            let now_total = now.map(Project::total);
            BarRow {
                label: name.to_owned(),
                value_text: value_text(now_total),
                now: segments(&now_bytes, theme),
                then: base.and_then(|base| {
                    let old = find(base, source, name);
                    then(
                        now_total.unwrap_or(0),
                        segments(&by_kind(old), theme),
                        old.map(Project::modified),
                        now.map(Project::modified),
                        current,
                        base,
                        utc_offset,
                    )
                }),
            }
        })
        .collect()
}

/// One bar per item path of `entry` in `paths`, in that order, in the item's kind colour.
pub fn item_bars<'a>(
    current: &'a Snapshot,
    base: Option<&'a Snapshot>,
    source: Source,
    entry: &str,
    paths: &[&str],
    theme: &Theme,
    utc_offset: i32,
) -> Vec<BarRow> {
    let item_of = |snapshot: &'a Snapshot, path: &str| {
        let project = find(snapshot, source, entry)?;
        project.items.iter().find(|i| i.path == path)
    };
    let segment = |item: &Item| Segment {
        name: item.kind.label().to_owned(),
        color: theme.kind(item.kind),
        value: item.bytes,
    };
    paths
        .iter()
        .map(|&path| {
            let now = item_of(current, path);
            BarRow {
                label: item_label(path),
                value_text: value_text(now.map(|i| i.bytes)),
                now: now.map(segment).into_iter().collect(),
                then: base.and_then(|base| {
                    let old = item_of(base, path);
                    then(
                        now.map_or(0, |i| i.bytes),
                        old.map(segment).into_iter().collect(),
                        old.map(|i| i.modified),
                        now.map(|i| i.modified),
                        current,
                        base,
                        utc_offset,
                    )
                }),
            }
        })
        .collect()
}

fn item_label(path: &str) -> String {
    match path {
        "" => "(other files)".to_owned(),
        path => path.to_owned(),
    }
}

/// One layer per kind present in `scope` over `snapshots`, and one sample per snapshot.
pub fn timeline(
    snapshots: &[Snapshot],
    source: Source,
    scope: Scope,
    theme: &Theme,
) -> (Vec<Layer>, Vec<Sample>) {
    let bytes: Vec<(i64, [u64; Kind::ALL.len()])> = snapshots
        .iter()
        .map(|s| (s.taken_at, by_kind(scoped(s, source, scope))))
        .collect();
    let present: Vec<Kind> = Kind::ALL
        .into_iter()
        .filter(|&k| bytes.iter().any(|(_, b)| b[k as usize] > 0))
        .collect();
    let layers = present
        .iter()
        .map(|&k| Layer {
            name: k.label().to_owned(),
            color: theme.kind(k),
        })
        .collect();
    let samples = bytes
        .iter()
        .map(|(time, b)| Sample {
            time: *time,
            values: present.iter().map(|&k| b[k as usize]).collect(),
        })
        .collect();
    (layers, samples)
}

/// One tile per entry in `names`, coloured by its largest kind; `selected` is lit.
pub fn entry_tiles(
    current: &Snapshot,
    source: Source,
    names: &[&str],
    selected: Option<&str>,
    theme: &Theme,
) -> Vec<TreemapNode> {
    names
        .iter()
        .filter_map(|&name| {
            let project = find(current, source, name)?;
            Some(TreemapNode {
                label: name.to_owned(),
                value_text: size(project.total()),
                color: theme.kind(project.top_kind().unwrap_or(Kind::Other)),
                value: project.total(),
                selected: selected == Some(name),
            })
        })
        .collect()
}

/// One tile per item of `entry` in `paths`, coloured by its kind; `selected` is lit.
pub fn item_tiles(
    current: &Snapshot,
    source: Source,
    entry: &str,
    paths: &[&str],
    selected: Option<&str>,
    theme: &Theme,
) -> Vec<TreemapNode> {
    let Some(project) = find(current, source, entry) else {
        return Vec::new();
    };
    paths
        .iter()
        .filter_map(|&path| {
            let item = project.items.iter().find(|i| i.path == path)?;
            let label = match path.rsplit('/').next() {
                Some("") | None => item.kind.label().to_owned(),
                Some(last) => last.to_owned(),
            };
            Some(TreemapNode {
                label,
                value_text: size(item.bytes),
                color: theme.kind(item.kind),
                value: item.bytes,
                selected: selected == Some(path),
            })
        })
        .collect()
}
