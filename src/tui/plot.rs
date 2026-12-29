//! Chart inputs, built by pure functions from snapshots, the list's order and a theme.

use std::collections::BTreeMap;

use crate::charts::{BarRow, DivergingRow, Layer, LegendEntry, Sample, Segment, Then, TreemapNode};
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

/// One tile per entry in `names` that is there now, coloured by its largest kind, beside
/// its name; `selected` is lit.
pub fn entry_tiles<'a>(
    current: &Snapshot,
    source: Source,
    names: &[&'a str],
    selected: Option<&str>,
    theme: &Theme,
) -> (Vec<&'a str>, Vec<TreemapNode>) {
    names
        .iter()
        .filter_map(|&name| {
            let project = find(current, source, name)?;
            let node = TreemapNode {
                label: name.to_owned(),
                value_text: size(project.total()),
                color: theme.kind(project.top_kind().unwrap_or(Kind::Other)),
                value: project.total(),
                selected: selected == Some(name),
            };
            Some((name, node))
        })
        .unzip()
}

/// One tile per item of `entry` in `paths` that is there now, coloured by its kind, beside
/// its path; `selected` is lit.
pub fn item_tiles<'a>(
    current: &Snapshot,
    source: Source,
    entry: &str,
    paths: &[&'a str],
    selected: Option<&str>,
    theme: &Theme,
) -> (Vec<&'a str>, Vec<TreemapNode>) {
    let Some(project) = find(current, source, entry) else {
        return (Vec::new(), Vec::new());
    };
    paths
        .iter()
        .filter_map(|&path| {
            let item = project.items.iter().find(|i| i.path == path)?;
            let label = match path.rsplit('/').next() {
                Some("") | None => item.kind.label().to_owned(),
                Some(last) => last.to_owned(),
            };
            let node = TreemapNode {
                label,
                value_text: size(item.bytes),
                color: theme.kind(item.kind),
                value: item.bytes,
                selected: selected == Some(path),
            };
            Some((path, node))
        })
        .unzip()
}

/// What changed since the baseline.
#[derive(Clone, Debug, PartialEq)]
pub struct Growth {
    /// The entry's name, or the item's path when the scope is one entry, of each bar.
    pub keys: Vec<String>,
    /// Every entry or item that moved by at least 1 MiB, the largest change first.
    pub bars: Vec<DivergingRow>,
    /// The changes of everything in scope that grew, summed.
    pub grown: u64,
    /// The changes of everything in scope that shrank, summed.
    pub shrunk: u64,
}

/// Bytes per kind of each entry of `source`, or of each item of the one entry in `scope`,
/// by name or path.
fn parts<'a>(
    snapshot: &'a Snapshot,
    source: Source,
    scope: Scope,
) -> Vec<(&'a str, [u64; Kind::ALL.len()])> {
    match scope {
        Scope::All => group(snapshot, source)
            .iter()
            .map(|p| (p.name.as_str(), by_kind([p])))
            .collect(),
        Scope::Entry(name) => find(snapshot, source, name)
            .map_or(&[][..], |p| &p.items[..])
            .iter()
            .map(|item| {
                let mut bytes = [0; Kind::ALL.len()];
                bytes[item.kind as usize] = item.bytes;
                (item.path.as_str(), bytes)
            })
            .collect(),
    }
}

/// The entries in `scope`, or the items of the one entry in it, that moved by at least
/// 1 MiB between `base` and `current`, new and removed ones included, ranked by how much they
/// moved. Each row stacks the kinds that grew on one side and the kinds that shrank on the
/// other. `None` when one of the snapshots did not measure the agents `source` asks for.
pub fn growth(
    current: &Snapshot,
    base: &Snapshot,
    source: Source,
    scope: Scope,
    theme: &Theme,
) -> Option<Growth> {
    if source == Source::Agents && (current.agents.is_none() || base.agents.is_none()) {
        return None;
    }
    type Bytes = [u64; Kind::ALL.len()];
    let mut pairs: BTreeMap<&str, (Option<Bytes>, Option<Bytes>)> = BTreeMap::new();
    for (key, bytes) in parts(base, source, scope) {
        pairs.entry(key).or_default().0 = Some(bytes);
    }
    for (key, bytes) in parts(current, source, scope) {
        pairs.entry(key).or_default().1 = Some(bytes);
    }
    let (mut grown, mut shrunk) = (0, 0);
    let mut ranked: Vec<(u64, String, DivergingRow)> = Vec::new();
    for (key, (then, now)) in pairs {
        let (old, new) = (then.unwrap_or_default(), now.unwrap_or_default());
        let change = new.iter().sum::<u64>() as i64 - old.iter().sum::<u64>() as i64;
        if change > 0 {
            grown += change.unsigned_abs();
        } else {
            shrunk += change.unsigned_abs();
        }
        if change.unsigned_abs() < MOVED {
            continue;
        }
        let side = |more: &Bytes, less: &Bytes| {
            let moved: Bytes = std::array::from_fn(|k| more[k].saturating_sub(less[k]));
            segments(&moved, theme)
        };
        let label = match scope {
            Scope::All => key.to_owned(),
            Scope::Entry(_) => item_label(key),
        };
        let bar = DivergingRow {
            label,
            delta_text: delta(change),
            grew: change > 0,
            value_text: value_text(now.map(|b| b.iter().sum())),
            grown: side(&new, &old),
            shrunk: side(&old, &new),
        };
        ranked.push((change.unsigned_abs(), key.to_owned(), bar));
    }
    // Stable, so equal changes stay in name order.
    ranked.sort_by_key(|r| std::cmp::Reverse(r.0));
    let (keys, bars) = ranked.into_iter().map(|(_, key, bar)| (key, bar)).unzip();
    Some(Growth {
        keys,
        bars,
        grown,
        shrunk,
    })
}

/// How long ago something was last modified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    /// Under 7 days, or in the future.
    Week,
    /// 7 to under 30 days.
    Month,
    /// 30 to under 90 days.
    Quarter,
    /// 90 to under 365 days.
    Year,
    /// 365 days or more.
    Older,
    /// A modified time of 0.
    Unknown,
}

impl Age {
    pub const ALL: [Age; 6] = [
        Age::Week,
        Age::Month,
        Age::Quarter,
        Age::Year,
        Age::Older,
        Age::Unknown,
    ];

    /// The age of something last modified at `modified`, both in Unix seconds.
    pub fn of(modified: i64, now: i64) -> Age {
        const DAY: i64 = 86_400;
        match now.saturating_sub(modified) {
            _ if modified == 0 => Age::Unknown,
            d if d < 7 * DAY => Age::Week,
            d if d < 30 * DAY => Age::Month,
            d if d < 90 * DAY => Age::Quarter,
            d if d < 365 * DAY => Age::Year,
            _ => Age::Older,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Age::Week => "under a week",
            Age::Month => "a week to a month",
            Age::Quarter => "1 to 3 months",
            Age::Year => "3 to 12 months",
            Age::Older => "over a year",
            Age::Unknown => "unknown",
        }
    }

    /// Untouched for 90 days or more.
    fn stale(self) -> bool {
        matches!(self, Age::Year | Age::Older)
    }
}

/// The bytes of one age.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bucket {
    pub age: Age,
    pub total: u64,
    /// The bytes of kinds a build or an install recreates.
    pub rebuildable: u64,
}

/// The bytes in scope by how long since they were modified.
#[derive(Clone, Debug, PartialEq)]
pub struct Ages {
    /// One bucket per age, newest first. The unknown age shows only when it has bytes.
    pub buckets: Vec<Bucket>,
    /// The bar of each bucket: its bytes per kind.
    pub bars: Vec<BarRow>,
    /// The bytes untouched for 90 days or more.
    pub stale: u64,
    /// The part of `stale` that is rebuildable.
    pub stale_rebuildable: u64,
}

/// Every item in `scope` in a bucket by the time from its `modified` to `now`, with its
/// bytes per kind.
pub fn ages(current: &Snapshot, source: Source, scope: Scope, now: i64, theme: &Theme) -> Ages {
    let mut bytes = [[0u64; Kind::ALL.len()]; Age::ALL.len()];
    for item in scoped(current, source, scope)
        .into_iter()
        .flat_map(|p| &p.items)
    {
        bytes[Age::of(item.modified, now) as usize][item.kind as usize] += item.bytes;
    }
    let rebuildable = |b: &[u64; Kind::ALL.len()]| {
        Kind::ALL
            .iter()
            .filter(|k| k.rebuildable())
            .map(|&k| b[k as usize])
            .sum::<u64>()
    };
    let mut ages = Ages {
        buckets: Vec::new(),
        bars: Vec::new(),
        stale: 0,
        stale_rebuildable: 0,
    };
    for age in Age::ALL {
        let b = &bytes[age as usize];
        let total: u64 = b.iter().sum();
        let rebuild = rebuildable(b);
        if age.stale() {
            ages.stale += total;
            ages.stale_rebuildable += rebuild;
        }
        if age == Age::Unknown && total == 0 {
            continue;
        }
        ages.buckets.push(Bucket {
            age,
            total,
            rebuildable: rebuild,
        });
        ages.bars.push(BarRow {
            label: age.name().to_owned(),
            value_text: format!("{} · {} rebuildable", size(total), size(rebuild)),
            now: segments(b, theme),
            then: None,
        });
    }
    ages
}
