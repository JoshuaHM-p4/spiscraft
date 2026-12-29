use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use projwatch::model::{Kind, MIB, ROOT_FILES, Snapshot};
use projwatch::scan::{Progress, resolve_root, scan};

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
    scan(&resolve_root(root).unwrap(), &Progress::default()).unwrap()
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
    assert!(feature.worktrees.is_empty());

    let main_project = snap.project("main").unwrap();
    assert_eq!(main_project.worktree_of, None);
    assert_eq!(main_project.worktrees.len(), 1);
    let wt = &main_project.worktrees[0];
    assert_eq!(wt.path, ".claude/worktrees/fix");
    assert_eq!(wt.main_repo, main.to_str().unwrap());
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
fn rejects_a_missing_or_file_root() {
    let tmp = tempfile::tempdir().unwrap();
    write(&tmp.path().join("file"), 10);
    assert!(resolve_root(&tmp.path().join("missing")).is_err());
    assert!(resolve_root(&tmp.path().join("file")).is_err());
}
