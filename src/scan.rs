use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, DirEntry};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use anyhow::{Context, Result, ensure};

use crate::model::{
    Item, Kind, MIB, Project, ROOT_FILES, SNAPSHOT_VERSION, Snapshot, Worktree, unix_now,
};

/// Unclassified files at or above this size become their own item.
pub const LARGE_FILE: u64 = 20 * MIB;

/// Counts finished projects while a scan runs, for a progress display.
#[derive(Default)]
pub struct Progress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
}

/// Canonicalizes `path` and checks that it is a directory.
pub fn resolve_root(path: &Path) -> Result<PathBuf> {
    let root =
        fs::canonicalize(path).with_context(|| format!("cannot open root {}", path.display()))?;
    ensure!(root.is_dir(), "root {} is not a directory", root.display());
    Ok(root)
}

/// Walks every direct child directory of `root` as a project and sizes it like `du -x`.
pub fn scan(root: &Path, progress: &Progress) -> Result<Snapshot> {
    let root_meta =
        fs::symlink_metadata(root).with_context(|| format!("cannot stat {}", root.display()))?;
    let entries = fs::read_dir(root).with_context(|| format!("cannot read {}", root.display()))?;
    let mut unreadable = 0;
    let mut names = Vec::new();
    let mut tasks = Vec::new();
    let mut loose = Vec::new();
    for entry in entries {
        let Some((entry, meta)) = stat(entry, &mut unreadable) else {
            continue;
        };
        if meta.dev() != root_meta.dev() {
            continue;
        }
        if meta.is_dir() {
            let project = names.len();
            names.push(entry.file_name().to_string_lossy().into_owned());
            tasks.push(Task {
                dir: entry.path(),
                rel: String::new(),
                bytes: meta.blocks() * 512,
                parent_markers: 0,
                owner: Owner::project(project),
            });
        } else {
            loose.push((entry.file_name(), meta));
        }
    }

    let mut root_tally = Tally::default();
    let owner = Owner::project(names.len());
    names.push(ROOT_FILES.to_owned());
    let mut own = root_meta.blocks() * 512;
    for (name, meta) in &loose {
        own += file_bytes(&mut root_tally, &owner, "", name, meta);
    }
    root_tally.add(&owner, own);

    progress.total.store(tasks.len(), Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    let threads = thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(2, 8);
    let walker = Walker {
        root_dev: root_meta.dev(),
        pending: tasks.iter().map(|_| AtomicUsize::new(1)).collect(),
        queued: AtomicUsize::new(tasks.len()),
        queue: Mutex::new(Queue { tasks, busy: 0 }),
        ready: Condvar::new(),
        share_below: threads,
        unreadable: AtomicU64::new(unreadable),
        progress,
    };
    let mut tallies = thread::scope(|s| {
        let handles: Vec<_> = (0..threads).map(|_| s.spawn(|| walker.work())).collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("scan worker panicked"))
            .collect::<Vec<_>>()
    });
    tallies.push(root_tally);

    let mut projects = assemble(names, tallies);
    projects.retain(|p| p.name != ROOT_FILES || !p.items.is_empty());

    let fs = rustix::fs::statvfs(root).with_context(|| format!("statvfs {}", root.display()))?;
    let now = unix_now();
    Ok(Snapshot {
        version: SNAPSHOT_VERSION,
        taken_at: now,
        last_seen_at: now,
        root: root.to_string_lossy().into_owned(),
        fs_free: fs.f_bavail * fs.f_frsize,
        fs_total: fs.f_blocks * fs.f_frsize,
        unreadable: walker.unreadable.into_inner(),
        projects,
        agents: None,
    })
}

// Marker files, as bits, that decide how a directory or its children are classified.
const CARGO_TOML: u16 = 1;
const PACKAGE_JSON: u16 = 1 << 1;
const PYPROJECT_TOML: u16 = 1 << 2;
const SETUP_PY: u16 = 1 << 3;
const BUILD_GRADLE: u16 = 1 << 4;
const CMAKE_LISTS: u16 = 1 << 5;
const PYVENV_CFG: u16 = 1 << 6;
const CACHEDIR_TAG: u16 = 1 << 7;
const BUILD_PROJECT: u16 = PACKAGE_JSON | PYPROJECT_TOML | SETUP_PY | BUILD_GRADLE | CMAKE_LISTS;

const MARKERS: [(&str, u16); 8] = [
    ("Cargo.toml", CARGO_TOML),
    ("package.json", PACKAGE_JSON),
    ("pyproject.toml", PYPROJECT_TOML),
    ("setup.py", SETUP_PY),
    ("build.gradle", BUILD_GRADLE),
    ("CMakeLists.txt", CMAKE_LISTS),
    ("pyvenv.cfg", PYVENV_CFG),
    ("CACHEDIR.TAG", CACHEDIR_TAG),
];

/// A directory matches when its name matches (if given), its parent holds one of the
/// `parent_has` markers (if any), and it holds one of the `holds` markers (if any).
/// The first matching rule wins, and everything below a matched directory belongs to it.
struct Rule {
    name: Option<&'static str>,
    parent_has: u16,
    holds: u16,
    kind: Kind,
}

const fn named(name: &'static str, kind: Kind) -> Rule {
    Rule {
        name: Some(name),
        parent_has: 0,
        holds: 0,
        kind,
    }
}

const fn built(name: &'static str) -> Rule {
    Rule {
        name: Some(name),
        parent_has: BUILD_PROJECT,
        holds: 0,
        kind: Kind::BuildOutput,
    }
}

const RULES: &[Rule] = &[
    Rule {
        name: None,
        parent_has: 0,
        holds: PYVENV_CFG,
        kind: Kind::Venv,
    },
    named("node_modules", Kind::NodeModules),
    named(".next", Kind::NextCache),
    Rule {
        name: Some("target"),
        parent_has: CARGO_TOML,
        holds: 0,
        kind: Kind::RustTarget,
    },
    Rule {
        name: Some("target"),
        parent_has: 0,
        holds: CACHEDIR_TAG,
        kind: Kind::RustTarget,
    },
    built("dist"),
    built("build"),
    built("out"),
    named(".turbo", Kind::OtherCache),
    named(".cache", Kind::OtherCache),
    named("__pycache__", Kind::OtherCache),
    named(".pytest_cache", Kind::OtherCache),
    named(".mypy_cache", Kind::OtherCache),
    named(".ruff_cache", Kind::OtherCache),
    named(".gradle", Kind::OtherCache),
    named(".parcel-cache", Kind::OtherCache),
    named(".vite", Kind::OtherCache),
    named(".git", Kind::Git),
];

fn classify(name: &[u8], parent_markers: u16, markers: u16) -> Option<Kind> {
    RULES
        .iter()
        .find(|r| {
            r.name.is_none_or(|n| n.as_bytes() == name)
                && (r.parent_has == 0 || parent_markers & r.parent_has != 0)
                && (r.holds == 0 || markers & r.holds != 0)
        })
        .map(|r| r.kind)
}

fn marker(name: &OsStr) -> u16 {
    MARKERS
        .iter()
        .find(|(n, _)| n.as_bytes() == name.as_encoded_bytes())
        .map_or(0, |&(_, bit)| bit)
}

const MEDIA_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "avi", "webm", "wmv", "flv", "mpg", "mpeg", "mts", "m2ts", "mp3",
    "wav", "flac", "aac", "ogg", "opus", "m4a", "aiff", "aif", "wma", "png", "jpg", "jpeg", "gif",
    "webp", "bmp", "tif", "tiff", "heic", "heif", "avif", "exr", "hdr", "psd", "psb", "raw", "dng",
    "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "srw",
];

fn large_file_kind(name: &OsStr) -> Kind {
    let ext = Path::new(name).extension().and_then(OsStr::to_str);
    match ext {
        Some(ext) if MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(ext)) => Kind::Media,
        _ => Kind::LargeFile,
    }
}

/// Reads the tiny `.git` pointer file of a checkout. Returns the main repository when its
/// `gitdir:` points at `<repo>/worktrees/<name>`, which is a linked worktree. A submodule
/// points at `<repo>/modules/<name>` instead and yields `None`.
fn linked_worktree(git_file: &Path) -> Option<String> {
    let mut text = String::new();
    fs::File::open(git_file)
        .ok()?
        .take(4096)
        .read_to_string(&mut text)
        .ok()?;
    let gitdir = text
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))?
        .trim()
        .trim_end_matches('/');
    let (parent, _name) = gitdir.rsplit_once('/')?;
    let main = parent.strip_suffix("/worktrees")?;
    // `<repo>/modules/worktrees` is a submodule that happens to be named "worktrees".
    if main.ends_with("/modules") {
        return None;
    }
    let main = main.strip_suffix("/.git").unwrap_or(main);
    let main = Path::new(main);
    if main.is_absolute() {
        return Some(main.to_string_lossy().into_owned());
    }
    let joined = git_file.parent()?.join(main);
    Some(
        fs::canonicalize(&joined)
            .unwrap_or(joined)
            .to_string_lossy()
            .into_owned(),
    )
}

#[derive(Clone)]
struct ItemRef {
    path: Arc<str>,
    kind: Kind,
}

/// Where the bytes of a directory go.
#[derive(Clone)]
struct Owner {
    project: usize,
    /// `Kind::Other` means the directory is not classified, so its children still may be.
    item: ItemRef,
    /// Nested linked worktrees that enclose the directory.
    worktrees: Arc<[Arc<str>]>,
}

impl Owner {
    fn project(project: usize) -> Self {
        Owner {
            project,
            item: ItemRef {
                path: Arc::from(""),
                kind: Kind::Other,
            },
            worktrees: Arc::from([]),
        }
    }

    fn unclassified(&self) -> bool {
        self.item.kind == Kind::Other
    }
}

struct Task {
    dir: PathBuf,
    /// Path relative to the project, empty for the project directory itself.
    rel: String,
    /// The directory's own blocks, from the parent's listing.
    bytes: u64,
    parent_markers: u16,
    owner: Owner,
}

/// A file with more than one hard link, resolved after the walk.
struct Link {
    dev: u64,
    ino: u64,
    bytes: u64,
    owner: Owner,
}

/// What one worker found. Tallies are merged after all workers finish.
#[derive(Default)]
struct Tally {
    items: HashMap<(usize, Arc<str>), (Kind, u64)>,
    worktree_bytes: HashMap<(usize, Arc<str>), u64>,
    worktrees: Vec<(usize, Worktree)>,
    worktree_of: Vec<(usize, String)>,
    links: Vec<Link>,
}

impl Tally {
    fn add(&mut self, owner: &Owner, bytes: u64) {
        self.add_item(owner, bytes);
        self.add_worktrees(owner, bytes);
    }

    fn add_item(&mut self, owner: &Owner, bytes: u64) {
        let key = (owner.project, owner.item.path.clone());
        self.items.entry(key).or_insert((owner.item.kind, 0)).1 += bytes;
    }

    fn add_worktrees(&mut self, owner: &Owner, bytes: u64) {
        for wt in owner.worktrees.iter() {
            *self
                .worktree_bytes
                .entry((owner.project, wt.clone()))
                .or_default() += bytes;
        }
    }
}

/// Accounts one non-directory entry. Returns the bytes that stay with `owner`'s current item,
/// so the caller can add them once per directory instead of once per file.
fn file_bytes(
    tally: &mut Tally,
    owner: &Owner,
    rel: &str,
    name: &OsStr,
    meta: &fs::Metadata,
) -> u64 {
    let bytes = meta.blocks() * 512;
    let large = owner.unclassified() && bytes >= LARGE_FILE;
    let owner = if large {
        let item = ItemRef {
            path: Arc::from(join(rel, name)),
            kind: large_file_kind(name),
        };
        Owner {
            item,
            ..owner.clone()
        }
    } else if meta.nlink() > 1 {
        owner.clone()
    } else {
        return bytes;
    };
    if meta.nlink() > 1 {
        tally.links.push(Link {
            dev: meta.dev(),
            ino: meta.ino(),
            bytes,
            owner,
        });
    } else {
        tally.add(&owner, bytes);
    }
    0
}

fn join(rel: &str, name: &OsStr) -> String {
    let name = name.to_string_lossy();
    if rel.is_empty() {
        name.into_owned()
    } else {
        format!("{rel}/{name}")
    }
}

/// Counts an error unless the entry simply vanished, which is normal during a scan.
fn count_failure(err: &io::Error, unreadable: &mut u64) {
    if !matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    ) {
        *unreadable += 1;
    }
}

fn stat(entry: io::Result<DirEntry>, unreadable: &mut u64) -> Option<(DirEntry, fs::Metadata)> {
    let result = entry.and_then(|e| e.metadata().map(|m| (e, m)));
    result.map_err(|e| count_failure(&e, unreadable)).ok()
}

struct Queue {
    tasks: Vec<Task>,
    busy: usize,
}

struct Walker<'a> {
    root_dev: u64,
    queue: Mutex<Queue>,
    ready: Condvar,
    queued: AtomicUsize,
    /// A worker shares a new directory with idle workers while fewer than this many wait in the queue,
    /// so one huge project still spreads over every thread.
    share_below: usize,
    /// Unfinished directories per project, to count finished projects for progress.
    pending: Vec<AtomicUsize>,
    unreadable: AtomicU64,
    progress: &'a Progress,
}

impl Walker<'_> {
    fn work(&self) -> Tally {
        let mut tally = Tally::default();
        let mut local = Vec::new();
        while let Some(task) = self.next_shared() {
            local.push(task);
            while let Some(task) = local.pop() {
                self.walk(task, &mut tally, &mut local);
            }
            let mut queue = self.queue.lock().unwrap();
            queue.busy -= 1;
            if queue.busy == 0 && queue.tasks.is_empty() {
                self.ready.notify_all();
            }
        }
        tally
    }

    fn next_shared(&self) -> Option<Task> {
        let mut queue = self.queue.lock().unwrap();
        loop {
            if let Some(task) = queue.tasks.pop() {
                queue.busy += 1;
                self.queued.store(queue.tasks.len(), Ordering::Relaxed);
                return Some(task);
            }
            if queue.busy == 0 {
                return None;
            }
            queue = self.ready.wait(queue).unwrap();
        }
    }

    fn spawn(&self, task: Task, local: &mut Vec<Task>) {
        self.pending[task.owner.project].fetch_add(1, Ordering::Relaxed);
        if self.queued.load(Ordering::Relaxed) < self.share_below {
            let mut queue = self.queue.lock().unwrap();
            queue.tasks.push(task);
            self.queued.store(queue.tasks.len(), Ordering::Relaxed);
            drop(queue);
            self.ready.notify_one();
        } else {
            local.push(task);
        }
    }

    fn finish(&self, project: usize) {
        if self.pending[project].fetch_sub(1, Ordering::Relaxed) == 1 {
            self.progress.done.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn walk(&self, task: Task, tally: &mut Tally, local: &mut Vec<Task>) {
        let Task {
            dir,
            rel,
            bytes,
            parent_markers,
            mut owner,
        } = task;
        let project = owner.project;
        let mut unreadable = 0;
        let entries: Vec<DirEntry> = match fs::read_dir(&dir) {
            Ok(read) => read
                .filter_map(|e| e.map_err(|e| count_failure(&e, &mut unreadable)).ok())
                .collect(),
            Err(err) => {
                count_failure(&err, &mut unreadable);
                Vec::new()
            }
        };

        let mut markers = 0;
        let mut git_file = false;
        for entry in &entries {
            let name = entry.file_name();
            markers |= marker(&name);
            git_file |= name == ".git" && entry.file_type().is_ok_and(|t| t.is_file());
        }
        if owner.unclassified() && !rel.is_empty() {
            let name = dir.file_name().map_or(&[][..], OsStr::as_encoded_bytes);
            if let Some(kind) = classify(name, parent_markers, markers) {
                owner.item = ItemRef {
                    path: Arc::from(rel.as_str()),
                    kind,
                };
            }
        }
        if git_file && let Some(main_repo) = linked_worktree(&dir.join(".git")) {
            if rel.is_empty() {
                tally.worktree_of.push((project, main_repo));
            } else {
                let worktree = Worktree {
                    path: rel.clone(),
                    main_repo,
                    branch: None,
                    bytes: 0,
                };
                tally.worktrees.push((project, worktree));
                let path: Arc<str> = Arc::from(rel.as_str());
                owner.worktrees = owner.worktrees.iter().cloned().chain([path]).collect();
            }
        }

        let mut own = bytes;
        for entry in entries {
            let Some((entry, meta)) = stat(Ok(entry), &mut unreadable) else {
                continue;
            };
            // Like `du -x`: an entry on another filesystem is left out entirely. On btrfs this
            // includes subvolumes, which have their own st_dev.
            if meta.dev() != self.root_dev {
                continue;
            }
            let name = entry.file_name();
            if meta.is_dir() {
                let child = Task {
                    dir: entry.path(),
                    rel: join(&rel, &name),
                    bytes: meta.blocks() * 512,
                    parent_markers: markers,
                    owner: owner.clone(),
                };
                self.spawn(child, local);
            } else {
                own += file_bytes(tally, &owner, &rel, &name, &meta);
            }
        }
        tally.add(&owner, own);
        if unreadable > 0 {
            self.unreadable.fetch_add(unreadable, Ordering::Relaxed);
        }
        self.finish(project);
    }
}

fn assemble(names: Vec<String>, tallies: Vec<Tally>) -> Vec<Project> {
    let mut all = Tally::default();
    for t in tallies {
        for (key, (kind, bytes)) in t.items {
            all.items.entry(key).or_insert((kind, 0)).1 += bytes;
        }
        for (key, bytes) in t.worktree_bytes {
            *all.worktree_bytes.entry(key).or_default() += bytes;
        }
        all.worktrees.extend(t.worktrees);
        all.worktree_of.extend(t.worktree_of);
        all.links.extend(t.links);
    }

    // A hard-linked inode counts once per project, which is what `du -s <project>` reports.
    // It goes to the item with the smallest path among its names, so the result does not
    // depend on which thread saw it first.
    let mut links = std::mem::take(&mut all.links);
    links.sort_unstable_by(|a, b| {
        (a.owner.project, a.dev, a.ino, &a.owner.item.path).cmp(&(
            b.owner.project,
            b.dev,
            b.ino,
            &b.owner.item.path,
        ))
    });
    let mut in_worktree = HashSet::new();
    let mut last = None;
    for link in &links {
        let inode = (link.owner.project, link.dev, link.ino);
        if last != Some(inode) {
            all.add_item(&link.owner, link.bytes);
            last = Some(inode);
        }
        for wt in link.owner.worktrees.iter() {
            if in_worktree.insert((link.owner.project, wt.clone(), link.dev, link.ino)) {
                *all.worktree_bytes
                    .entry((link.owner.project, wt.clone()))
                    .or_default() += link.bytes;
            }
        }
    }

    let mut projects: Vec<Project> = names
        .into_iter()
        .map(|name| Project {
            name,
            worktree_of: None,
            branch: None,
            items: Vec::new(),
            worktrees: Vec::new(),
        })
        .collect();
    for ((project, path), (kind, bytes)) in all.items {
        if bytes > 0 {
            projects[project].items.push(Item {
                path: path.to_string(),
                kind,
                bytes,
                modified: 0,
            });
        }
    }
    for (project, mut worktree) in all.worktrees {
        let key = (project, Arc::from(worktree.path.as_str()));
        worktree.bytes = all.worktree_bytes.get(&key).copied().unwrap_or(0);
        projects[project].worktrees.push(worktree);
    }
    for (project, main_repo) in all.worktree_of {
        projects[project].worktree_of = Some(main_repo);
    }
    for p in &mut projects {
        p.items.sort_by(|a, b| a.path.cmp(&b.path));
        p.worktrees.sort_by(|a, b| a.path.cmp(&b.path));
    }
    projects.sort_by(|a, b| a.name.cmp(&b.name));
    projects
}
