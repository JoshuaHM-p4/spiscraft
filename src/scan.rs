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

/// A direct child of an agent root without a rule becomes its own item at or above this size.
pub const AGENT_ITEM: u64 = MIB;

/// Counts finished projects and agents while a scan runs, for a progress display.
#[derive(Default)]
pub struct Progress {
    pub total: AtomicUsize,
    pub done: AtomicUsize,
}

/// Where one AI agent keeps its files, and how paths below them map to kinds.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentSpec {
    pub name: String,
    /// Directories or single files. Missing ones are skipped. A root inside another agent's root
    /// belongs to its own agent only.
    pub roots: Vec<PathBuf>,
    /// A path at or below a root, and the kind of everything below it. The deepest rule wins.
    pub rules: Vec<(PathBuf, Kind)>,
}

/// Canonicalizes `path` and checks that it is a directory.
pub fn resolve_root(path: &Path) -> Result<PathBuf> {
    let root =
        fs::canonicalize(path).with_context(|| format!("cannot open root {}", path.display()))?;
    ensure!(root.is_dir(), "root {} is not a directory", root.display());
    Ok(root)
}

/// Walks every direct child directory of `root` as a project, and the roots of each agent in
/// `agents` as that agent, and sizes them like `du -x`. With `agents` as `None` the snapshot
/// records that agents were not measured.
pub fn scan(root: &Path, agents: Option<&[AgentSpec]>, progress: &Progress) -> Result<Snapshot> {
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
                modified: meta.mtime(),
                dev: meta.dev(),
                scope: Scope::Project { parent_markers: 0 },
                owner: Owner::new(project),
            });
        } else {
            loose.push((entry.file_name(), meta));
        }
    }

    let mut first_tally = Tally::default();
    let owner = Owner::new(names.len());
    names.push(ROOT_FILES.to_owned());
    let mut own = (root_meta.blocks() * 512, root_meta.mtime());
    for (name, meta) in &loose {
        match large_file(&owner, "", name, meta) {
            Some(large) => first_tally.add_file(&large, meta),
            None => first_tally.add_file_or_keep(&owner, meta, &mut own),
        }
    }
    first_tally.add(&owner, own.0, own.1);

    let first_agent = names.len();
    let mut agent_walks = Vec::new();
    let mut started = 0;
    if let Some(specs) = agents {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        for (spec, roots) in specs.iter().zip(claim_roots(specs, &mut unreadable)) {
            if roots.is_empty() {
                continue;
            }
            let group = names.len();
            names.push(spec.name.clone());
            let walk = AgentWalk::new(spec, &roots, specs);
            let mut dirs = 0;
            for (path, meta) in roots {
                let shown = shown(&path, home.as_deref());
                let rule = walk.rules.get(&path).copied();
                let mut owner = Owner::new(group);
                if meta.is_dir() {
                    if let Some(kind) = rule {
                        owner.item = ItemRef::new(&shown, kind);
                    }
                    let special = walk.below(&path);
                    tasks.push(Task {
                        dir: path,
                        rel: shown,
                        bytes: meta.blocks() * 512,
                        modified: meta.mtime(),
                        dev: meta.dev(),
                        scope: Scope::Agent {
                            split: rule.is_none(),
                            special,
                        },
                        owner,
                    });
                    dirs += 1;
                } else {
                    owner.item = ItemRef::new(&shown, rule.unwrap_or(Kind::Other));
                    first_tally.add_file(&owner, &meta);
                }
            }
            started += usize::from(dirs == 0);
            agent_walks.push(walk);
        }
    }

    let mut pending: Vec<AtomicUsize> = names.iter().map(|_| AtomicUsize::new(0)).collect();
    for task in &tasks {
        *pending[task.owner.group].get_mut() += 1;
    }
    let project_dirs = first_agent - 1;
    progress
        .total
        .store(project_dirs + agent_walks.len(), Ordering::Relaxed);
    progress.done.store(started, Ordering::Relaxed);
    let threads = thread::available_parallelism()
        .map_or(4, |n| n.get())
        .clamp(2, 8);
    let walker = Walker {
        first_agent,
        agents: agent_walks,
        pending,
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
    tallies.push(first_tally);

    let mut projects = assemble(names, tallies);
    let measured = projects.split_off(first_agent);
    projects.retain(|p| p.name != ROOT_FILES || !p.items.is_empty());
    projects.sort_by(|a, b| a.name.cmp(&b.name));
    let agents = agents.map(|_| measured.into_iter().filter(|a| a.total() > 0).collect());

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
        agents,
    })
}

/// The existing roots of each agent, with their metadata. A root listed by an earlier agent
/// belongs to that agent only.
fn claim_roots(specs: &[AgentSpec], unreadable: &mut u64) -> Vec<Vec<(PathBuf, fs::Metadata)>> {
    let mut claimed = HashSet::new();
    specs
        .iter()
        .map(|spec| {
            spec.roots
                .iter()
                .filter(|root| claimed.insert(root.as_path()))
                .filter_map(|root| match fs::symlink_metadata(root) {
                    Ok(meta) => Some((root.clone(), meta)),
                    Err(err) => {
                        count_failure(&err, unreadable);
                        None
                    }
                })
                .collect()
        })
        .collect()
}

/// `~/rest` below `home`, else the path as it is.
fn shown(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| path.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    }
}

/// The rules of one agent and the paths its walk must stop at.
struct AgentWalk {
    rules: HashMap<PathBuf, Kind>,
    /// Roots of other agents, or other roots of this one, that lie inside this agent's roots.
    /// They are walked as their own root.
    skip: HashSet<PathBuf>,
}

impl AgentWalk {
    fn new(spec: &AgentSpec, roots: &[(PathBuf, fs::Metadata)], specs: &[AgentSpec]) -> Self {
        let skip = specs
            .iter()
            .flat_map(|s| &s.roots)
            .filter(|other| {
                roots
                    .iter()
                    .any(|(root, _)| *other != root && other.starts_with(root))
            })
            .cloned()
            .collect();
        AgentWalk {
            rules: spec.rules.iter().cloned().collect(),
            skip,
        }
    }

    /// True when a rule or a skipped root lies strictly below `dir`.
    fn below(&self, dir: &Path) -> bool {
        self.rules
            .keys()
            .chain(&self.skip)
            .any(|p| p != dir && p.starts_with(dir))
    }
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

/// The owner of a file in a project that is large enough to be its own item.
fn large_file(owner: &Owner, rel: &str, name: &OsStr, meta: &fs::Metadata) -> Option<Owner> {
    if !owner.unclassified() || meta.blocks() * 512 < LARGE_FILE {
        return None;
    }
    let ext = Path::new(name).extension().and_then(OsStr::to_str);
    let kind = match ext {
        Some(ext) if MEDIA_EXTENSIONS.iter().any(|m| m.eq_ignore_ascii_case(ext)) => Kind::Media,
        _ => Kind::LargeFile,
    };
    Some(Owner {
        item: ItemRef::new(&join(rel, name), kind),
        ..owner.clone()
    })
}

/// Reads at most 4 KiB of a small git file.
fn read_small(path: &Path) -> Option<String> {
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(4096)
        .read_to_string(&mut text)
        .ok()?;
    Some(text)
}

/// A linked worktree's main repository and checked-out branch.
struct Linked {
    main_repo: String,
    branch: Option<String>,
}

/// Reads the tiny `.git` pointer file of a checkout. A linked worktree's `gitdir:` points at
/// `<repo>/worktrees/<name>`, whose `HEAD` names the branch. A submodule points at
/// `<repo>/modules/<name>` instead and yields `None`.
fn linked_worktree(git_file: &Path) -> Option<Linked> {
    let text = read_small(git_file)?;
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
    let checkout = git_file.parent()?;
    let branch = read_small(&checkout.join(gitdir).join("HEAD")).and_then(|head| branch(&head));
    let main = main.strip_suffix("/.git").unwrap_or(main);
    let main = Path::new(main);
    let main_repo = if main.is_absolute() {
        main.to_string_lossy().into_owned()
    } else {
        let joined = checkout.join(main);
        fs::canonicalize(&joined)
            .unwrap_or(joined)
            .to_string_lossy()
            .into_owned()
    };
    Some(Linked { main_repo, branch })
}

/// The branch short name in a `HEAD` file, or the first 7 characters of a detached commit.
fn branch(head: &str) -> Option<String> {
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(name) => {
            let name = name.trim();
            Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_owned())
        }
        None if head.len() >= 7 && head.bytes().all(|b| b.is_ascii_hexdigit()) => {
            Some(head[..7].to_owned())
        }
        None => None,
    }
}

#[derive(Clone)]
struct ItemRef {
    path: Arc<str>,
    kind: Kind,
    /// An agent root's unruled child, which folds into the remainder when under [`AGENT_ITEM`].
    fold: bool,
}

impl ItemRef {
    fn new(path: &str, kind: Kind) -> Self {
        ItemRef {
            path: Arc::from(path),
            kind,
            fold: false,
        }
    }
}

/// Where the bytes of a directory go.
#[derive(Clone)]
struct Owner {
    /// Index of the project or agent in the scan's list of names.
    group: usize,
    /// `Kind::Other` means the directory is not classified, so its children still may be.
    item: ItemRef,
    /// Nested linked worktrees that enclose the directory.
    worktrees: Arc<[Arc<str>]>,
}

impl Owner {
    /// The remainder item of a project or agent.
    fn new(group: usize) -> Self {
        Owner {
            group,
            item: ItemRef::new("", Kind::Other),
            worktrees: Arc::from([]),
        }
    }

    fn unclassified(&self) -> bool {
        self.item.kind == Kind::Other
    }
}

/// How the entries of a directory are assigned to items.
#[derive(Clone, Copy)]
enum Scope {
    /// Classified by name and marker files. `parent_markers` are the markers of the parent.
    Project { parent_markers: u16 },
    /// Below an agent root. `split` is true for an unruled root, whose children become items.
    /// `special` is true when a rule or a skipped root lies below the directory.
    Agent { split: bool, special: bool },
}

struct Task {
    dir: PathBuf,
    /// Path relative to the project, empty for the project directory itself. In an agent,
    /// the path as items show it.
    rel: String,
    /// The directory's own blocks and mtime, from the parent's listing.
    bytes: u64,
    modified: i64,
    /// Device of the root the directory was reached from. Other devices are left out.
    dev: u64,
    scope: Scope,
    owner: Owner,
}

/// A file with more than one hard link, resolved after the walk.
struct Link {
    dev: u64,
    ino: u64,
    bytes: u64,
    modified: i64,
    owner: Owner,
}

#[derive(Clone, Copy)]
struct Acc {
    kind: Kind,
    fold: bool,
    bytes: u64,
    modified: i64,
}

/// What one worker found. Tallies are merged after all workers finish.
#[derive(Default)]
struct Tally {
    items: HashMap<(usize, Arc<str>), Acc>,
    worktree_bytes: HashMap<(usize, Arc<str>), u64>,
    worktrees: Vec<(usize, Worktree)>,
    worktree_of: Vec<(usize, Linked)>,
    links: Vec<Link>,
}

impl Tally {
    fn add(&mut self, owner: &Owner, bytes: u64, modified: i64) {
        self.add_item(owner, bytes, modified);
        self.add_worktrees(owner, bytes);
    }

    fn add_item(&mut self, owner: &Owner, bytes: u64, modified: i64) {
        let key = (owner.group, owner.item.path.clone());
        let acc = self.items.entry(key).or_insert(Acc {
            kind: owner.item.kind,
            fold: owner.item.fold,
            bytes: 0,
            modified: 0,
        });
        acc.bytes += bytes;
        acc.modified = acc.modified.max(modified);
    }

    fn add_worktrees(&mut self, owner: &Owner, bytes: u64) {
        for wt in owner.worktrees.iter() {
            *self
                .worktree_bytes
                .entry((owner.group, wt.clone()))
                .or_default() += bytes;
        }
    }

    /// Accounts one non-directory entry for `owner`, holding hard-linked inodes back until
    /// every name of them is seen.
    fn add_file(&mut self, owner: &Owner, meta: &fs::Metadata) {
        let bytes = meta.blocks() * 512;
        if meta.nlink() > 1 {
            self.links.push(Link {
                dev: meta.dev(),
                ino: meta.ino(),
                bytes,
                modified: meta.mtime(),
                owner: owner.clone(),
            });
        } else {
            self.add(owner, bytes, meta.mtime());
        }
    }

    /// Like [`Tally::add_file`] for a file that stays with its directory's item, except that a
    /// file without extra hard links goes to `own`, the directory's running bytes and newest
    /// mtime, so the caller adds it once per directory rather than once per file.
    fn add_file_or_keep(&mut self, owner: &Owner, meta: &fs::Metadata, own: &mut (u64, i64)) {
        if meta.nlink() > 1 {
            self.add_file(owner, meta);
        } else {
            own.0 += meta.blocks() * 512;
            own.1 = own.1.max(meta.mtime());
        }
    }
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
    /// Index of the first agent among the names; projects come before it.
    first_agent: usize,
    agents: Vec<AgentWalk>,
    queue: Mutex<Queue>,
    ready: Condvar,
    queued: AtomicUsize,
    /// A worker shares a new directory with idle workers while fewer than this many wait in the queue,
    /// so one huge project still spreads over every thread.
    share_below: usize,
    /// Unfinished directories per project or agent, to count finished ones for progress.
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
        self.pending[task.owner.group].fetch_add(1, Ordering::Relaxed);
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

    fn finish(&self, group: usize) {
        if self.pending[group].fetch_sub(1, Ordering::Relaxed) == 1 {
            self.progress.done.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The owner of an entry below an agent directory when it differs from the directory's,
    /// and whether a rule or a skipped root lies below the entry. `None` skips the entry.
    fn agent_child(
        &self,
        owner: &Owner,
        rel: &str,
        entry: &DirEntry,
        split: bool,
        special: bool,
    ) -> Option<(Option<Owner>, bool)> {
        if !split && !special {
            return Some((None, false));
        }
        let agent = &self.agents[owner.group - self.first_agent];
        let path = entry.path();
        if special && agent.skip.contains(&path) {
            return None;
        }
        let item = match agent.rules.get(&path) {
            Some(&kind) => Some(ItemRef::new(&join(rel, &entry.file_name()), kind)),
            None if split => Some(ItemRef {
                fold: true,
                ..ItemRef::new(&join(rel, &entry.file_name()), Kind::Other)
            }),
            None => None,
        };
        let owner = item.map(|item| Owner {
            item,
            ..owner.clone()
        });
        Some((owner, special && agent.below(&path)))
    }

    fn walk(&self, task: Task, tally: &mut Tally, local: &mut Vec<Task>) {
        let Task {
            dir,
            rel,
            bytes,
            modified,
            dev,
            scope,
            mut owner,
        } = task;
        let group = owner.group;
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
        if let Scope::Project { parent_markers } = scope
            && owner.unclassified()
            && !rel.is_empty()
        {
            let name = dir.file_name().map_or(&[][..], OsStr::as_encoded_bytes);
            if let Some(kind) = classify(name, parent_markers, markers) {
                owner.item = ItemRef::new(&rel, kind);
            }
        }
        if git_file && let Some(linked) = linked_worktree(&dir.join(".git")) {
            if rel.is_empty() {
                tally.worktree_of.push((group, linked));
            } else {
                let worktree = Worktree {
                    path: rel.clone(),
                    main_repo: linked.main_repo,
                    branch: linked.branch,
                    bytes: 0,
                };
                tally.worktrees.push((group, worktree));
                let path: Arc<str> = Arc::from(rel.as_str());
                owner.worktrees = owner.worktrees.iter().cloned().chain([path]).collect();
            }
        }

        let mut own = (bytes, modified);
        for entry in entries {
            let Some((entry, meta)) = stat(Ok(entry), &mut unreadable) else {
                continue;
            };
            // Like `du -x`: an entry on another filesystem is left out entirely. On btrfs this
            // includes subvolumes, which have their own st_dev.
            if meta.dev() != dev {
                continue;
            }
            let name = entry.file_name();
            let (child_owner, child_scope) = match scope {
                Scope::Project { .. } => (
                    None,
                    Scope::Project {
                        parent_markers: markers,
                    },
                ),
                Scope::Agent { split, special } => {
                    let Some((child_owner, special)) =
                        self.agent_child(&owner, &rel, &entry, split, special)
                    else {
                        continue;
                    };
                    let scope = Scope::Agent {
                        split: false,
                        special,
                    };
                    (child_owner, scope)
                }
            };
            if meta.is_dir() {
                let child = Task {
                    dir: entry.path(),
                    rel: join(&rel, &name),
                    bytes: meta.blocks() * 512,
                    modified: meta.mtime(),
                    dev,
                    scope: child_scope,
                    owner: child_owner.unwrap_or_else(|| owner.clone()),
                };
                self.spawn(child, local);
                continue;
            }
            let child_owner = match scope {
                Scope::Project { .. } => large_file(&owner, &rel, &name, &meta),
                Scope::Agent { .. } => child_owner,
            };
            match child_owner {
                Some(child) => tally.add_file(&child, &meta),
                None => tally.add_file_or_keep(&owner, &meta, &mut own),
            }
        }
        tally.add(&owner, own.0, own.1);
        if unreadable > 0 {
            self.unreadable.fetch_add(unreadable, Ordering::Relaxed);
        }
        self.finish(group);
    }
}

fn assemble(names: Vec<String>, tallies: Vec<Tally>) -> Vec<Project> {
    let mut all = Tally::default();
    for t in tallies {
        for (key, acc) in t.items {
            merge(&mut all.items, key, acc);
        }
        for (key, bytes) in t.worktree_bytes {
            *all.worktree_bytes.entry(key).or_default() += bytes;
        }
        all.worktrees.extend(t.worktrees);
        all.worktree_of.extend(t.worktree_of);
        all.links.extend(t.links);
    }

    // A hard-linked inode counts once per project or agent, which is what `du -s` reports for
    // it. It goes to the item with the smallest path among its names, so the result does not
    // depend on which thread saw it first.
    let mut links = std::mem::take(&mut all.links);
    links.sort_unstable_by(|a, b| {
        (a.owner.group, a.dev, a.ino, &a.owner.item.path).cmp(&(
            b.owner.group,
            b.dev,
            b.ino,
            &b.owner.item.path,
        ))
    });
    let mut in_worktree = HashSet::new();
    let mut last = None;
    for link in &links {
        let inode = (link.owner.group, link.dev, link.ino);
        if last != Some(inode) {
            all.add_item(&link.owner, link.bytes, link.modified);
            last = Some(inode);
        }
        for wt in link.owner.worktrees.iter() {
            if in_worktree.insert((link.owner.group, wt.clone(), link.dev, link.ino)) {
                *all.worktree_bytes
                    .entry((link.owner.group, wt.clone()))
                    .or_default() += link.bytes;
            }
        }
    }

    // An agent root's small unruled children join the agent's remainder.
    let mut items = HashMap::with_capacity(all.items.len());
    for ((group, path), acc) in all.items {
        let path = if acc.fold && acc.bytes < AGENT_ITEM {
            Arc::from("")
        } else {
            path
        };
        merge(&mut items, (group, path), acc);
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
    for ((group, path), acc) in items {
        if acc.bytes > 0 {
            projects[group].items.push(Item {
                path: path.to_string(),
                kind: acc.kind,
                bytes: acc.bytes,
                modified: acc.modified,
            });
        }
    }
    for (group, mut worktree) in all.worktrees {
        let key = (group, Arc::from(worktree.path.as_str()));
        worktree.bytes = all.worktree_bytes.get(&key).copied().unwrap_or(0);
        projects[group].worktrees.push(worktree);
    }
    for (group, linked) in all.worktree_of {
        projects[group].worktree_of = Some(linked.main_repo);
        projects[group].branch = linked.branch;
    }
    for p in &mut projects {
        p.items.sort_by(|a, b| a.path.cmp(&b.path));
        p.worktrees.sort_by(|a, b| a.path.cmp(&b.path));
    }
    projects
}

fn merge(items: &mut HashMap<(usize, Arc<str>), Acc>, key: (usize, Arc<str>), acc: Acc) {
    let into = items.entry(key).or_insert(Acc {
        bytes: 0,
        modified: 0,
        ..acc
    });
    into.bytes += acc.bytes;
    into.modified = into.modified.max(acc.modified);
}
