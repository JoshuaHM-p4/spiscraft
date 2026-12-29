use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, UNIX_EPOCH};

use spiscraft::agents;
use spiscraft::model::{Kind, MIB, ROOT_FILES, Snapshot};
use spiscraft::scan::{AgentSpec, Progress, resolve_root, scan};

fn write(path: &Path, bytes: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![7u8; bytes]).unwrap();
}

fn du(path: &Path) -> u64 {
    let out = Command::new("/usr/bin/du")
        .args(["-x", "-s", "-B1"])
        .arg(path)
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    text.split_whitespace().next().unwrap().parse().unwrap()
}

fn run(root: &Path) -> Snapshot {
    scan(&resolve_root(root).unwrap(), None, &Progress::default()).unwrap()
}

fn run_agents(root: &Path, agents: &[AgentSpec]) -> Snapshot {
    scan(
        &resolve_root(root).unwrap(),
        Some(agents),
        &Progress::default(),
    )
    .unwrap()
}

fn set_mtime(path: &Path, secs: u64) {
    let file = fs::File::open(path).unwrap();
    file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
        .unwrap();
}

/// Items of an agent as (path, kind, bytes).
fn agent_items(snap: &Snapshot, agent: &str) -> Vec<(String, Kind, u64)> {
    let a = snap.agent(agent).unwrap();
    a.items
        .iter()
        .map(|i| (i.path.clone(), i.kind, i.bytes))
        .collect()
}

fn items(snap: &Snapshot, project: &str) -> Vec<(String, Kind)> {
    let p = snap.project(project).unwrap();
    p.items.iter().map(|i| (i.path.clone(), i.kind)).collect()
}

fn item_bytes(snap: &Snapshot, project: &str, path: &str) -> u64 {
    let p = snap.project(project).unwrap();
    p.items.iter().find(|i| i.path == path).unwrap().bytes
}

#[test]
fn classifies_directories_by_name_and_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    write(&app.join("package.json"), 100);
    write(&app.join("Cargo.toml"), 100);
    write(&app.join("src/main.rs"), 5000);
    write(&app.join("node_modules/react/index.js"), 40_000);
    write(&app.join("node_modules/react/node_modules/x/a.js"), 9000);
    write(&app.join(".next/cache/blob"), 30_000);
    write(&app.join("target/debug/app"), 70_000);
    write(&app.join(".env/pyvenv.cfg"), 50);
    write(&app.join(".env/lib/site.py"), 12_000);
    write(&app.join("dist/bundle.js"), 8000);
    write(&app.join("pkg/__pycache__/m.pyc"), 3000);
    write(&app.join(".git/objects/pack"), 25_000);
    write(&app.join("clip.MOV"), 21 * MIB as usize);
    write(&app.join("data/dump.bin"), 21 * MIB as usize);

    let lib = tmp.path().join("lib");
    write(&lib.join("target/out.o"), 6000);
    write(&lib.join("dist/x.js"), 6000);
    write(&lib.join("cache/target/CACHEDIR.TAG"), 10);
    write(&lib.join("cache/target/obj"), 6000);

    let snap = run(tmp.path());
    assert_eq!(
        items(&snap, "app"),
        vec![
            ("".into(), Kind::Other),
            (".env".into(), Kind::Venv),
            (".git".into(), Kind::Git),
            (".next".into(), Kind::NextCache),
            ("clip.MOV".into(), Kind::Media),
            ("data/dump.bin".into(), Kind::LargeFile),
            ("dist".into(), Kind::BuildOutput),
            ("node_modules".into(), Kind::NodeModules),
            ("pkg/__pycache__".into(), Kind::OtherCache),
            ("target".into(), Kind::RustTarget),
        ]
    );
    // A `target` or `dist` without a project file next to it stays in Other,
    // but a `target` holding CACHEDIR.TAG is a Rust target wherever it is.
    assert_eq!(
        items(&snap, "lib"),
        vec![
            ("".into(), Kind::Other),
            ("cache/target".into(), Kind::RustTarget)
        ]
    );
    assert_eq!(
        item_bytes(&snap, "lib", ""),
        du(&lib) - du(&lib.join("cache/target"))
    );

    for path in [
        "node_modules",
        ".env",
        "target",
        "clip.MOV",
        "data/dump.bin",
    ] {
        assert_eq!(
            item_bytes(&snap, "app", path),
            du(&app.join(path)),
            "{path}"
        );
    }
    assert_eq!(snap.project("app").unwrap().total(), du(&app));
    assert_eq!(snap.project("lib").unwrap().total(), du(&lib));
    assert_eq!(snap.unreadable, 0);
}

#[test]
fn hard_links_count_once_per_project() {
    let tmp = tempfile::tempdir().unwrap();
    let one = tmp.path().join("one");
    let two = tmp.path().join("two");
    write(&one.join("a/file"), 300_000);
    fs::create_dir_all(one.join("b")).unwrap();
    fs::create_dir_all(&two).unwrap();
    fs::hard_link(one.join("a/file"), one.join("b/file")).unwrap();
    fs::hard_link(one.join("a/file"), two.join("file")).unwrap();

    let snap = run(tmp.path());
    let file = du(&one.join("a/file"));
    assert!(file >= 300_000);
    assert_eq!(snap.project("one").unwrap().total(), du(&one));
    assert!(snap.project("one").unwrap().total() < 2 * file);
    // Each project counts the inode it holds, like `du -s` run on that project alone.
    assert_eq!(snap.project("two").unwrap().total(), du(&two));
    assert!(snap.project("two").unwrap().total() >= file);
}

#[test]
fn tells_linked_worktrees_from_submodules() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let main = root.join("main");
    write(&main.join(".git/HEAD"), 20);
    fs::create_dir_all(main.join(".git/worktrees/feature")).unwrap();
    fs::write(
        main.join(".git/worktrees/feature/HEAD"),
        "ref: refs/heads/feat/agents\n",
    )
    .unwrap();
    fs::create_dir_all(main.join(".git/worktrees/fix")).unwrap();
    fs::write(
        main.join(".git/worktrees/fix/HEAD"),
        "0123456789abcdef0123456789abcdef01234567\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("feature")).unwrap();
    let gitdir = |p: &Path, target: String| {
        fs::write(p.join(".git"), format!("gitdir: {target}\n")).unwrap()
    };
    gitdir(
        &root.join("feature"),
        format!("{}/.git/worktrees/feature", main.display()),
    );
    write(&root.join("feature/node_modules/x.js"), 20_000);

    let nested = main.join(".claude/worktrees/fix");
    write(&nested.join("node_modules/y.js"), 50_000);
    write(&nested.join("src/lib.rs"), 9000);
    gitdir(&nested, format!("{}/.git/worktrees/fix", main.display()));

    let sub = main.join("vendor/lib");
    write(&sub.join("lib.c"), 4000);
    gitdir(&sub, "../../.git/modules/vendor/lib".into());
    let sub_named_worktrees = main.join("worktrees/x");
    write(&sub_named_worktrees.join("a.c"), 4000);
    gitdir(
        &sub_named_worktrees,
        format!("{}/.git/modules/worktrees/x", main.display()),
    );

    let snap = run(&root);
    let feature = snap.project("feature").unwrap();
    assert_eq!(feature.worktree_of.as_deref(), Some(main.to_str().unwrap()));
    assert_eq!(feature.branch.as_deref(), Some("feat/agents"));
    assert!(feature.worktrees.is_empty());

    let main_project = snap.project("main").unwrap();
    assert_eq!(main_project.worktree_of, None);
    assert_eq!(main_project.branch, None);
    assert_eq!(main_project.worktrees.len(), 1);
    let wt = &main_project.worktrees[0];
    assert_eq!(wt.path, ".claude/worktrees/fix");
    assert_eq!(wt.main_repo, main.to_str().unwrap());
    // A detached worktree shows the first 7 characters of its commit.
    assert_eq!(wt.branch.as_deref(), Some("0123456"));
    assert_eq!(wt.bytes, du(&nested));
    // A worktree is not a kind: its node_modules is still a NodeModules item.
    assert!(items(&snap, "main").contains(&(
        ".claude/worktrees/fix/node_modules".into(),
        Kind::NodeModules
    )));
    assert_eq!(main_project.total(), du(&main));
}

#[test]
fn counts_unreadable_directories_and_loose_root_files() {
    let tmp = tempfile::tempdir().unwrap();
    let locked = tmp.path().join("p/locked");
    write(&locked.join("secret"), 1000);
    write(&tmp.path().join("notes.txt"), 9000);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let snap = run(tmp.path());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(snap.unreadable, 1);
    let names: Vec<&str> = snap.projects.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, vec![ROOT_FILES, "p"]);
    assert_eq!(
        snap.project(ROOT_FILES).unwrap().total(),
        du(tmp.path()) - du(&tmp.path().join("p"))
    );
}

#[test]
fn modified_is_the_newest_mtime_in_each_item() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("app");
    write(&app.join("notes.txt"), 100);
    write(&app.join("src/main.rs"), 100);
    write(&app.join("node_modules/x/index.js"), 100);
    set_mtime(&app.join("notes.txt"), 1_000_000);
    set_mtime(&app.join("src/main.rs"), 1_500_000);
    set_mtime(&app.join("node_modules/x/index.js"), 1_200_000);
    for dir in ["", "src", "node_modules", "node_modules/x"] {
        set_mtime(&app.join(dir), 900_000);
    }
    // A directory's own mtime counts too.
    set_mtime(&app.join("node_modules"), 1_300_000);

    let snap = run(tmp.path());
    let app = snap.project("app").unwrap();
    let modified: Vec<(&str, i64)> = app
        .items
        .iter()
        .map(|i| (i.path.as_str(), i.modified))
        .collect();
    assert_eq!(modified, vec![("", 1_500_000), ("node_modules", 1_300_000)]);
    assert_eq!(app.modified(), 1_500_000);
}

#[test]
fn builtin_agents_get_items_from_their_rules() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let projects = home.join("proj");
    write(&projects.join("app/a.txt"), 100);
    let omp = home.join(".omp");
    write(&omp.join("agent/sessions/one.jsonl"), 300_000);
    write(&omp.join("agent/models.db"), 2 * MIB as usize);
    write(&omp.join("logs/today.log"), 10_000);
    write(&omp.join("notes.txt"), 10_000);
    write(&omp.join("tiny/a"), 8_000);
    write(&home.join(".local/bin/omp"), 50_000);
    let gemini = home.join(".gemini");
    write(&gemini.join("settings.json"), 1_000);
    write(&gemini.join("antigravity-cli/conversations/c.pb"), 200_000);
    write(&gemini.join("antigravity-cli/state.db"), 20_000);

    let specs = agents::specs(&home, &[]);
    let snap = scan(
        &resolve_root(&projects).unwrap(),
        Some(&specs),
        &Progress::default(),
    )
    .unwrap();

    let h = home.display();
    let at = |rel: &str| home.join(rel);
    let p = |rel: &str| format!("{h}/{rel}");
    let rest = du(&omp) - du(&at(".omp/agent")) - du(&at(".omp/logs"));
    assert_eq!(
        agent_items(&snap, "OMP"),
        vec![
            // notes.txt and tiny/ are under 1 MiB, so they fold into the remainder.
            ("".into(), Kind::Other, rest),
            (
                p(".local/bin/omp"),
                Kind::Runtime,
                du(&at(".local/bin/omp"))
            ),
            (
                p(".omp/agent"),
                Kind::Other,
                du(&at(".omp/agent")) - du(&at(".omp/agent/sessions"))
            ),
            (
                p(".omp/agent/sessions"),
                Kind::Sessions,
                du(&at(".omp/agent/sessions"))
            ),
            (p(".omp/logs"), Kind::Logs, du(&at(".omp/logs"))),
        ]
    );

    // `~/.gemini/antigravity-cli` belongs to Antigravity alone; Gemini CLI owns the rest.
    let inner = gemini.join("antigravity-cli");
    assert_eq!(
        snap.agent("Gemini CLI").unwrap().total(),
        du(&gemini) - du(&inner)
    );
    assert_eq!(snap.agent("Antigravity").unwrap().total(), du(&inner));
    assert!(agent_items(&snap, "Antigravity").contains(&(
        p(".gemini/antigravity-cli/conversations"),
        Kind::Sessions,
        du(&inner.join("conversations"))
    )));
    assert_eq!(
        snap.project("app").unwrap().total(),
        du(&projects.join("app"))
    );
}

#[test]
fn agents_without_bytes_are_left_out_and_a_file_root_is_one_item() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    write(&root.join("proj/app/a.txt"), 100);
    write(&root.join("tool.bin"), 100_000);
    fs::write(root.join("empty"), b"").unwrap();
    let spec = |name: &str, roots: Vec<PathBuf>| AgentSpec {
        name: name.into(),
        roots,
        rules: Vec::new(),
    };
    let specs = [
        spec("Ghost", vec![root.join("missing")]),
        spec("Empty", vec![root.join("empty"), root.join("missing")]),
        spec("Tool", vec![root.join("tool.bin")]),
    ];
    let snap = run_agents(&root.join("proj"), &specs);
    let names: Vec<&str> = snap
        .agents
        .as_ref()
        .unwrap()
        .iter()
        .map(|a| a.name.as_str())
        .collect();
    assert_eq!(names, vec!["Tool"]);
    let file = root.join("tool.bin");
    assert_eq!(
        agent_items(&snap, "Tool"),
        vec![(file.display().to_string(), Kind::Other, du(&file))]
    );

    assert_eq!(run_agents(&root.join("proj"), &[]).agents, Some(Vec::new()));
    assert_eq!(run(&root.join("proj")).agents, None);
}

#[test]
fn rejects_a_missing_or_file_root() {
    let tmp = tempfile::tempdir().unwrap();
    write(&tmp.path().join("file"), 10);
    assert!(resolve_root(&tmp.path().join("missing")).is_err());
    assert!(resolve_root(&tmp.path().join("file")).is_err());
}
