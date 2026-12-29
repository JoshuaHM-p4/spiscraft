use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::model::{MIB, Project, SNAPSHOT_VERSION, Snapshot};

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;
/// Every snapshot younger than this is kept.
pub const KEEP_ALL: i64 = 48 * HOUR;
/// Older snapshots are thinned to the last one of each UTC day, and dropped after this.
pub const KEEP_DAILY: i64 = 90 * DAY;
/// A change in free space this large is recorded even when no project changed.
pub const FREE_SPACE_STEP: u64 = 100 * MIB;

pub fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .context("HOME is not set")
}

/// `$XDG_STATE_HOME/spiscraft/history.jsonl`, with `~/.local/state` when it is unset.
pub fn default_path() -> Result<PathBuf> {
    let state = match std::env::var_os("XDG_STATE_HOME").map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        _ => home_dir()?.join(".local/state"),
    };
    Ok(state.join("spiscraft/history.jsonl"))
}

#[derive(Debug, Default)]
pub struct History {
    pub snapshots: Vec<Snapshot>,
    /// Lines that could not be read as a snapshot. They are skipped, and kept in the file.
    pub corrupt: usize,
}

impl History {
    /// Snapshots of one canonical root, oldest first.
    pub fn of_root(&self, root: &str) -> Vec<&Snapshot> {
        let mut snaps: Vec<&Snapshot> = self.snapshots.iter().filter(|s| s.root == root).collect();
        snaps.sort_by_key(|s| s.taken_at);
        snaps
    }
}

/// Reads the history. A missing file is an empty history.
pub fn load(path: &Path) -> Result<History> {
    let mut history = History::default();
    for line in read_lines(path)? {
        match line {
            Line::Snapshot(s) => history.snapshots.push(s),
            Line::Corrupt(_) => history.corrupt += 1,
        }
    }
    Ok(history)
}

pub struct Saved {
    /// The newest snapshot of the same root before this save.
    pub previous: Option<Snapshot>,
    /// False when `previous` already described this scan and only got a new `last_seen_at`.
    pub added: bool,
    pub corrupt: usize,
}

/// True when both snapshots hold the same projects and agents, with the same items, kinds,
/// bytes and worktrees. Modified times and branches are left out: they change without any
/// change in size.
pub fn same_sizes(a: &Snapshot, b: &Snapshot) -> bool {
    same_groups(&a.projects, &b.projects)
        && match (&a.agents, &b.agents) {
            (Some(a), Some(b)) => same_groups(a, b),
            (None, None) => true,
            _ => false,
        }
}

fn same_groups(a: &[Project], b: &[Project]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.name == b.name
                && a.worktree_of == b.worktree_of
                && a.items.len() == b.items.len()
                && a.items
                    .iter()
                    .zip(&b.items)
                    .all(|(x, y)| (&x.path, x.kind, x.bytes) == (&y.path, y.kind, y.bytes))
                && a.worktrees.len() == b.worktrees.len()
                && a.worktrees.iter().zip(&b.worktrees).all(|(x, y)| {
                    (&x.path, &x.main_repo, x.bytes) == (&y.path, &y.main_repo, y.bytes)
                })
        })
}

/// Adds `snapshot` to the history, then applies retention as of `snapshot.taken_at`.
///
/// A snapshot's `fs_free` always belongs to its `taken_at`. So when the snapshot has the
/// [`same_sizes`] as the newest snapshot of the root and free space differs from that
/// snapshot's stored value by less than [`FREE_SPACE_STEP`], nothing is added: the newest
/// snapshot takes the new projects and agents, so modified times and branches stay current,
/// plus a new `last_seen_at` and `unreadable`. Its `taken_at` and `fs_free` stay. Comparing
/// with the stored value, not the last scan, means slow drift still adds a snapshot once it
/// adds up.
///
/// Writers hold an exclusive lock on `history.lock` and replace the file through a rename,
/// so a reader never sees a half-written file.
pub fn save(path: &Path, snapshot: Snapshot) -> Result<Saved> {
    let dir = path
        .parent()
        .context("history path has no parent directory")?;
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let lock_path = path.with_extension("lock");
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .with_context(|| format!("cannot open {}", lock_path.display()))?;
    lock.lock()
        .with_context(|| format!("cannot lock {}", lock_path.display()))?;

    let mut lines = read_lines(path)?;
    let corrupt = lines
        .iter()
        .filter(|l| matches!(l, Line::Corrupt(_)))
        .count();
    let now = snapshot.taken_at;
    let latest = lines
        .iter_mut()
        .filter_map(|l| match l {
            Line::Snapshot(s) if s.root == snapshot.root => Some(s),
            _ => None,
        })
        .max_by_key(|s| s.taken_at);
    let previous = latest.as_deref().cloned();
    let added = match latest {
        Some(latest)
            if same_sizes(latest, &snapshot)
                && latest.fs_free.abs_diff(snapshot.fs_free) < FREE_SPACE_STEP =>
        {
            latest.last_seen_at = latest.last_seen_at.max(snapshot.last_seen_at);
            latest.unreadable = snapshot.unreadable;
            latest.projects = snapshot.projects;
            latest.agents = snapshot.agents;
            false
        }
        _ => {
            lines.push(Line::Snapshot(snapshot));
            true
        }
    };
    prune(&mut lines, now);
    write_replacing(path, &lines)?;
    Ok(Saved {
        previous,
        added,
        corrupt,
    })
}

/// The snapshot to compare against, from one root's snapshots in [`History::of_root`] order.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Baseline<'a> {
    /// The newest snapshot taken at or before the requested time.
    At(&'a Snapshot),
    /// No snapshot is that old, so this is the oldest one there is.
    Oldest(&'a Snapshot),
}

impl<'a> Baseline<'a> {
    pub fn snapshot(self) -> &'a Snapshot {
        match self {
            Baseline::At(s) | Baseline::Oldest(s) => s,
        }
    }
}

pub fn baseline_at<'a>(snapshots: &[&'a Snapshot], at: i64) -> Option<Baseline<'a>> {
    match snapshots.iter().rev().find(|s| s.taken_at <= at) {
        Some(s) => Some(Baseline::At(s)),
        None => snapshots.first().map(|s| Baseline::Oldest(s)),
    }
}

enum Line {
    Snapshot(Snapshot),
    /// Kept byte for byte, so a damaged or newer-format line is never lost by a rewrite.
    Corrupt(Vec<u8>),
}

fn read_lines(path: &Path) -> Result<Vec<Line>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    let lines = bytes
        .split(|&b| b == b'\n')
        .filter(|l| !l.trim_ascii().is_empty());
    Ok(lines
        .map(|raw| match serde_json::from_slice::<Snapshot>(raw) {
            Ok(s) if s.version == SNAPSHOT_VERSION => Line::Snapshot(s),
            _ => Line::Corrupt(raw.to_vec()),
        })
        .collect())
}

/// Keeps every snapshot from the last [`KEEP_ALL`], then the last snapshot of each UTC day up
/// to [`KEEP_DAILY`]. The newest snapshot of each root is always kept.
fn prune(lines: &mut Vec<Line>, now: i64) {
    let mut newest: HashMap<&str, i64> = HashMap::new();
    let mut last_of_day: HashMap<(&str, i64), i64> = HashMap::new();
    for line in lines.iter() {
        if let Line::Snapshot(s) = line {
            let n = newest.entry(&s.root).or_insert(s.taken_at);
            *n = (*n).max(s.taken_at);
            let d = last_of_day
                .entry((&s.root, s.taken_at.div_euclid(DAY)))
                .or_insert(s.taken_at);
            *d = (*d).max(s.taken_at);
        }
    }
    let keep: Vec<bool> = lines
        .iter()
        .map(|line| match line {
            Line::Corrupt(_) => true,
            Line::Snapshot(s) => {
                let age = now - s.taken_at;
                newest[s.root.as_str()] == s.taken_at
                    || age <= KEEP_ALL
                    || age <= KEEP_DAILY
                        && last_of_day[&(s.root.as_str(), s.taken_at.div_euclid(DAY))] == s.taken_at
            }
        })
        .collect();
    let mut keep = keep.into_iter();
    lines.retain(|_| keep.next().unwrap_or(true));
}

fn write_replacing(path: &Path, lines: &[Line]) -> Result<()> {
    let tmp = path.with_extension("jsonl.tmp");
    let written = (|| -> Result<()> {
        let mut out = BufWriter::new(File::create(&tmp)?);
        for line in lines {
            match line {
                Line::Snapshot(s) => serde_json::to_writer(&mut out, s)?,
                Line::Corrupt(raw) => out.write_all(raw)?,
            }
            out.write_all(b"\n")?;
        }
        out.into_inner()
            .map_err(io::IntoInnerError::into_error)?
            .sync_all()?;
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written.with_context(|| format!("cannot write {}", path.display()))
}
