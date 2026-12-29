use std::fs;

use spiscraft::diff::{Change, ItemDiff, diff};
use spiscraft::history::{Baseline, baseline_at, load, save};
use spiscraft::model::{Item, Kind, MIB, Project, SNAPSHOT_VERSION, Snapshot};
use spiscraft::scan::{Progress, resolve_root, scan};

const DAY: i64 = 86_400;
const HOUR: i64 = 3_600;

fn item(path: &str, kind: Kind, bytes: u64) -> Item {
    Item {
        path: path.into(),
        kind,
        bytes,
        modified: 0,
    }
}

fn project(name: &str, items: Vec<Item>) -> Project {
    Project {
        name: name.into(),
        worktree_of: None,
        branch: None,
        items,
        worktrees: Vec::new(),
    }
}

fn snapshot(root: &str, taken_at: i64, projects: Vec<Project>) -> Snapshot {
    Snapshot {
        version: SNAPSHOT_VERSION,
        taken_at,
        last_seen_at: taken_at,
        root: root.into(),
        fs_free: 10 * MIB,
        fs_total: 100 * MIB,
        unreadable: 0,
        projects,
        agents: None,
    }
}

/// A snapshot whose single project size encodes its time, so consecutive ones always differ.
fn at(root: &str, taken_at: i64) -> Snapshot {
    snapshot(
        root,
        taken_at,
        vec![project("p", vec![item("", Kind::Other, taken_at as u64)])],
    )
}

#[test]
fn diff_reports_grown_new_removed_and_hides_small_item_changes() {
    let mut old = snapshot(
        "/r",
        0,
        vec![
            project(
                "app",
                vec![
                    item("", Kind::Other, 10 * MIB),
                    item(".next", Kind::NextCache, 50 * MIB),
                    item("node_modules", Kind::NodeModules, 100 * MIB),
                    item("small", Kind::OtherCache, MIB / 2),
                ],
            ),
            project("gone", vec![item("", Kind::Other, 5 * MIB)]),
            project("same", vec![item("", Kind::Other, 7 * MIB)]),
        ],
    );
    old.fs_free = 900 * MIB;
    let mut new = snapshot(
        "/r",
        HOUR,
        vec![
            project(
                "app",
                vec![
                    item("", Kind::Other, 10 * MIB),
                    item("node_modules", Kind::NodeModules, 150 * MIB),
                    item("small", Kind::OtherCache, MIB / 2 + 400_000),
                    item("target", Kind::RustTarget, 30 * MIB),
                ],
            ),
            project("fresh", vec![item("", Kind::Other, 2 * MIB)]),
            project("same", vec![item("", Kind::Other, 7 * MIB)]),
        ],
    );
    new.fs_free = 700 * MIB;

    let d = diff(&old, &new);
    assert_eq!(d.free, -200 * MIB as i64);

    let app = d.project("app").unwrap();
    assert_eq!(
        app.change,
        Change {
            old: Some(160 * MIB + MIB / 2),
            new: Some(190 * MIB + MIB / 2 + 400_000)
        }
    );
    assert_eq!(app.change.delta(), 30 * MIB as i64 + 400_000);
    assert_eq!(
        app.items,
        vec![
            ItemDiff {
                path: ".next".into(),
                kind: Kind::NextCache,
                change: Change {
                    old: Some(50 * MIB),
                    new: None
                }
            },
            ItemDiff {
                path: "node_modules".into(),
                kind: Kind::NodeModules,
                change: Change {
                    old: Some(100 * MIB),
                    new: Some(150 * MIB)
                },
            },
            ItemDiff {
                path: "target".into(),
                kind: Kind::RustTarget,
                change: Change {
                    old: None,
                    new: Some(30 * MIB)
                }
            },
        ]
    );

    let gone = d.project("gone").unwrap();
    assert_eq!(
        gone.change,
        Change {
            old: Some(5 * MIB),
            new: None
        }
    );
    assert_eq!(gone.items.len(), 1);
    assert_eq!(
        d.project("fresh").unwrap().change,
        Change {
            old: None,
            new: Some(2 * MIB)
        }
    );
    let same = d.project("same").unwrap();
    assert_eq!(same.change.delta(), 0);
    assert!(same.items.is_empty());
}

#[test]
fn agents_diff_only_when_both_snapshots_measured_them() {
    let projects = || vec![project("p", vec![item("", Kind::Other, 5 * MIB)])];
    let old = snapshot("/r", 0, projects());
    let mut new = snapshot("/r", HOUR, projects());
    new.agents = Some(vec![project(
        "Codex",
        vec![item("~/.codex/sessions", Kind::Sessions, 40 * MIB)],
    )]);

    // The baseline did not measure agents, so none of them shows up as new.
    assert_eq!(diff(&old, &new).agents, None);

    let mut measured = old.clone();
    measured.agents = Some(vec![project(
        "Codex",
        vec![item("~/.codex/sessions", Kind::Sessions, 10 * MIB)],
    )]);
    let d = diff(&measured, &new);
    let codex = d.agent("Codex").unwrap();
    assert_eq!(
        codex.change,
        Change {
            old: Some(10 * MIB),
            new: Some(40 * MIB)
        }
    );
    assert_eq!(
        codex.items,
        vec![ItemDiff {
            path: "~/.codex/sessions".into(),
            kind: Kind::Sessions,
            change: Change {
                old: Some(10 * MIB),
                new: Some(40 * MIB)
            }
        }]
    );
}

#[test]
fn baseline_is_newest_at_or_before_else_oldest() {
    let snaps = [at("/r", 1000), at("/r", 5000), at("/r", 9000)];
    let refs: Vec<&Snapshot> = snaps.iter().collect();
    assert_eq!(baseline_at(&refs, 6000), Some(Baseline::At(&snaps[1])));
    assert_eq!(baseline_at(&refs, 9000), Some(Baseline::At(&snaps[2])));
    assert_eq!(baseline_at(&refs, 500), Some(Baseline::Oldest(&snaps[0])));
    assert_eq!(baseline_at(&[], 500), None);
}

#[test]
fn retention_keeps_two_days_then_last_of_each_day_for_ninety_days() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    let now = 200 * DAY + 12 * HOUR;
    let other_root_time = now - 120 * DAY;
    let times = [
        now - 95 * DAY,
        now - 10 * DAY - 4 * HOUR,
        now - 10 * DAY + 4 * HOUR,
        now - 3 * DAY - 2 * HOUR,
        now - 3 * DAY,
        now - 47 * HOUR,
        now - 30 * HOUR,
        now - HOUR,
        now,
    ];
    save(&path, at("/other", other_root_time)).unwrap();
    for t in times {
        save(&path, at("/r", t)).unwrap();
    }

    let history = load(&path).unwrap();
    let kept: Vec<i64> = history.of_root("/r").iter().map(|s| s.taken_at).collect();
    assert_eq!(
        kept,
        vec![
            now - 10 * DAY + 4 * HOUR,
            now - 3 * DAY,
            now - 47 * HOUR,
            now - 30 * HOUR,
            now - HOUR,
            now
        ]
    );
    // The newest snapshot of a root is kept however old it is.
    let other: Vec<i64> = history
        .of_root("/other")
        .iter()
        .map(|s| s.taken_at)
        .collect();
    assert_eq!(other, vec![other_root_time]);
}

#[test]
fn corrupt_lines_are_skipped_and_survive_a_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    let good = serde_json::to_string(&at("/r", 100)).unwrap();
    let truncated = &good[..good.len() / 2];
    fs::write(&path, format!("{good}\nnot json at all\n{truncated}\n")).unwrap();

    let history = load(&path).unwrap();
    assert_eq!(history.snapshots.len(), 1);
    assert_eq!(history.corrupt, 2);

    let saved = save(&path, at("/r", 200)).unwrap();
    assert!(saved.added);
    assert_eq!(saved.corrupt, 2);
    let history = load(&path).unwrap();
    assert_eq!(
        history
            .of_root("/r")
            .iter()
            .map(|s| s.taken_at)
            .collect::<Vec<_>>(),
        vec![100, 200]
    );
    assert_eq!(history.corrupt, 2);
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("not json at all\n")
    );
}

#[test]
fn an_unchanged_scan_updates_last_seen_instead_of_adding() {
    let tree = tempfile::tempdir().unwrap();
    fs::create_dir_all(tree.path().join("app/node_modules")).unwrap();
    fs::write(tree.path().join("app/node_modules/x.js"), vec![1u8; 50_000]).unwrap();
    let root = resolve_root(tree.path()).unwrap();
    let state = tempfile::tempdir().unwrap();
    let path = state.path().join("spiscraft/history.jsonl");

    let first = scan(&root, None, &Progress::default()).unwrap();
    let mut second = scan(&root, None, &Progress::default()).unwrap();
    second.taken_at = first.taken_at + 1800;
    second.last_seen_at = second.taken_at;
    second.fs_free = first.fs_free;

    assert!(save(&path, first.clone()).unwrap().added);
    let saved = save(&path, second.clone()).unwrap();
    assert!(!saved.added);
    assert_eq!(
        saved.previous.as_ref().map(|s| s.taken_at),
        Some(first.taken_at)
    );

    let history = load(&path).unwrap();
    let snaps = history.of_root(root.to_str().unwrap());
    assert_eq!(snaps.len(), 1);
    assert_eq!(snaps[0].taken_at, first.taken_at);
    assert_eq!(snaps[0].last_seen_at, second.taken_at);

    fs::write(tree.path().join("app/node_modules/y.js"), vec![1u8; 50_000]).unwrap();
    let mut third = scan(&root, None, &Progress::default()).unwrap();
    third.taken_at = second.taken_at + 1800;
    assert!(save(&path, third).unwrap().added);
    assert_eq!(load(&path).unwrap().snapshots.len(), 2);
}

#[test]
fn a_same_size_scan_refreshes_modified_times_and_branches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    let mut first = at("/r", 1000);
    first.agents = Some(vec![project(
        "Codex",
        vec![item("~/.codex/sessions", Kind::Sessions, 3 * MIB)],
    )]);
    first.projects[0].items[0].modified = 500;
    let mut second = first.clone();
    second.taken_at = 2000;
    second.last_seen_at = 2000;
    second.projects[0].items[0].modified = 1900;
    second.projects[0].branch = Some("main".into());
    second.agents.as_mut().unwrap()[0].items[0].modified = 1950;

    assert!(save(&path, first).unwrap().added);
    assert!(!save(&path, second).unwrap().added);

    let history = load(&path).unwrap();
    let snaps = history.of_root("/r");
    assert_eq!(snaps.len(), 1);
    let s = snaps[0];
    assert_eq!((s.taken_at, s.last_seen_at), (1000, 2000));
    assert_eq!(s.projects[0].modified(), 1900);
    assert_eq!(s.projects[0].branch.as_deref(), Some("main"));
    assert_eq!(s.agent("Codex").unwrap().modified(), 1950);

    // Agents measured on one side only is a change.
    let mut third = at("/r", 1000);
    third.taken_at = 3000;
    assert!(save(&path, third).unwrap().added);
}

#[test]
fn a_line_from_before_agents_and_modified_times_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    let old = r#"{"version":1,"taken_at":100,"last_seen_at":200,"root":"/r","fs_free":10,"fs_total":20,"unreadable":0,"projects":[{"name":"app","items":[{"path":"","kind":"Other","bytes":4096}],"worktrees":[{"path":"wt","main_repo":"/m","bytes":5}]}]}"#;
    fs::write(&path, format!("{old}\n")).unwrap();

    let history = load(&path).unwrap();
    assert_eq!(history.corrupt, 0);
    let s = &history.snapshots[0];
    assert_eq!(s.agents, None);
    let app = s.project("app").unwrap();
    assert_eq!(
        (app.total(), app.modified(), app.branch.clone()),
        (4096, 0, None)
    );
    assert_eq!(app.worktrees[0].branch, None);
}

/// A snapshot whose projects never change, with the given free space.
fn idle(taken_at: i64, fs_free: u64) -> Snapshot {
    let mut s = snapshot(
        "/r",
        taken_at,
        vec![project("p", vec![item("", Kind::Other, 5 * MIB)])],
    );
    s.fs_free = fs_free;
    s
}

#[test]
fn free_space_moving_less_than_the_step_only_refreshes_last_seen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    let free = 10_000 * MIB;
    assert!(save(&path, idle(1000, free)).unwrap().added);
    assert!(!save(&path, idle(2000, free - 60 * MIB)).unwrap().added);
    assert!(!save(&path, idle(3000, free - 99 * MIB)).unwrap().added);

    let history = load(&path).unwrap();
    let snaps = history.of_root("/r");
    assert_eq!(snaps.len(), 1);
    assert_eq!(
        (snaps[0].taken_at, snaps[0].last_seen_at, snaps[0].fs_free),
        (1000, 3000, free)
    );
}

#[test]
fn free_space_moving_by_the_step_adds_a_snapshot_without_project_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.jsonl");
    let free = 10_000 * MIB;
    save(&path, idle(1000, free)).unwrap();
    // Each scan moved less than the step, but together they moved 100 MiB from the stored value.
    assert!(!save(&path, idle(2000, free - 60 * MIB)).unwrap().added);
    let saved = save(&path, idle(3000, free - 100 * MIB)).unwrap();
    assert!(saved.added);
    assert_eq!(saved.previous.map(|s| s.fs_free), Some(free));

    let history = load(&path).unwrap();
    let snaps: Vec<(i64, u64)> = history
        .of_root("/r")
        .iter()
        .map(|s| (s.taken_at, s.fs_free))
        .collect();
    assert_eq!(snaps, vec![(1000, free), (3000, free - 100 * MIB)]);
}
