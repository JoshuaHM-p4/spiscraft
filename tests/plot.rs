use spiscraft::charts::Segment;
use spiscraft::model::{Item, Kind, MIB, Project, SNAPSHOT_VERSION, Snapshot};
use spiscraft::theme::{self, Theme};
use spiscraft::tui::list::Source;
use spiscraft::tui::plot::{Age, Bucket, Scope, ages, growth};

const NOW: i64 = 1_798_560_000;
const DAY: i64 = 86_400;

fn theme() -> Theme {
    theme::load("default", &std::env::temp_dir().join("spiscraft-no-config")).0
}

/// A project whose items are `(path, kind, bytes, modified)`.
fn project(name: &str, items: &[(&str, Kind, u64, i64)]) -> Project {
    Project {
        name: name.to_owned(),
        worktree_of: None,
        branch: None,
        items: items
            .iter()
            .map(|&(path, kind, bytes, modified)| Item {
                path: path.to_owned(),
                kind,
                bytes,
                modified,
            })
            .collect(),
        worktrees: Vec::new(),
    }
}

fn snapshot(taken_at: i64, projects: Vec<Project>) -> Snapshot {
    Snapshot {
        version: SNAPSHOT_VERSION,
        taken_at,
        last_seen_at: taken_at,
        root: "/work".to_owned(),
        fs_free: 0,
        fs_total: 0,
        unreadable: 0,
        projects,
        agents: None,
    }
}

fn seg(kind: Kind, mib: u64) -> Segment {
    Segment {
        name: kind.label().to_owned(),
        color: theme().kind(kind),
        value: mib * MIB,
    }
}

fn base() -> Snapshot {
    snapshot(
        NOW - 2 * DAY,
        vec![
            project(
                "alpha",
                &[
                    ("node_modules", Kind::NodeModules, 100 * MIB, NOW),
                    (".git", Kind::Git, 50 * MIB, NOW),
                    ("", Kind::Other, 5 * MIB, NOW),
                    ("old", Kind::Other, 7 * MIB, NOW),
                ],
            ),
            project("beta", &[("target", Kind::RustTarget, 300 * MIB, NOW)]),
            project("gone", &[("", Kind::Other, 40 * MIB, NOW)]),
            project("tiny", &[("", Kind::Other, 10 * MIB, NOW)]),
        ],
    )
}

fn current() -> Snapshot {
    snapshot(
        NOW,
        vec![
            project(
                "alpha",
                &[
                    ("node_modules", Kind::NodeModules, 400 * MIB, NOW),
                    (".git", Kind::Git, 20 * MIB, NOW),
                    ("", Kind::Other, 5 * MIB, NOW),
                    ("dist", Kind::BuildOutput, 3 * MIB, NOW),
                ],
            ),
            project("beta", &[("target", Kind::RustTarget, 100 * MIB, NOW)]),
            project("fresh", &[("", Kind::Other, 60 * MIB, NOW)]),
            project("tiny", &[("", Kind::Other, 10 * MIB + MIB / 2, NOW)]),
        ],
    )
}

#[test]
fn growth_ranks_every_entry_that_moved_a_mebibyte_by_its_change_with_kinds_on_their_sides() {
    let theme = theme();
    let g = growth(&current(), &base(), Source::Projects, Scope::All, &theme).unwrap();
    assert_eq!(g.keys, ["alpha", "beta", "fresh", "gone"]);
    /// Label, change, grew, size, grown and shrunk.
    type Row<'a> = (
        &'a str,
        &'a str,
        bool,
        &'a str,
        &'a [Segment],
        &'a [Segment],
    );
    let sides: Vec<Row> = g
        .bars
        .iter()
        .map(|b| {
            (
                b.label.as_str(),
                b.delta_text.as_str(),
                b.grew,
                b.value_text.as_str(),
                &b.grown[..],
                &b.shrunk[..],
            )
        })
        .collect();
    let alpha_grown = [seg(Kind::NodeModules, 300), seg(Kind::BuildOutput, 3)];
    let alpha_shrunk = [seg(Kind::Git, 30), seg(Kind::Other, 7)];
    assert_eq!(
        sides,
        [
            (
                "alpha",
                "+266.0 MiB",
                true,
                "428.0 MiB",
                &alpha_grown[..],
                &alpha_shrunk[..]
            ),
            (
                "beta",
                "-200.0 MiB",
                false,
                "100.0 MiB",
                &[][..],
                &[seg(Kind::RustTarget, 200)][..]
            ),
            (
                "fresh",
                "+60.0 MiB",
                true,
                "60.0 MiB",
                &[seg(Kind::Other, 60)][..],
                &[][..]
            ),
            (
                "gone",
                "-40.0 MiB",
                false,
                "removed",
                &[][..],
                &[seg(Kind::Other, 40)][..]
            ),
        ]
    );
    assert_eq!(g.grown, 266 * MIB + 60 * MIB + MIB / 2);
    assert_eq!(g.shrunk, 240 * MIB);
}

#[test]
fn growth_of_one_entry_ranks_its_items_new_and_removed_ones_included() {
    let theme = theme();
    let g = growth(
        &current(),
        &base(),
        Source::Projects,
        Scope::Entry("alpha"),
        &theme,
    )
    .unwrap();
    assert_eq!(g.keys, ["node_modules", ".git", "old", "dist"]);
    let rows: Vec<(&str, &str, &str)> = g
        .bars
        .iter()
        .map(|b| {
            (
                b.label.as_str(),
                b.delta_text.as_str(),
                b.value_text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("node_modules", "+300.0 MiB", "400.0 MiB"),
            (".git", "-30.0 MiB", "20.0 MiB"),
            ("old", "-7.0 MiB", "removed"),
            ("dist", "+3.0 MiB", "3.0 MiB"),
        ]
    );
    assert_eq!(g.bars[1].shrunk, [seg(Kind::Git, 30)]);
    assert_eq!(g.bars[3].grown, [seg(Kind::BuildOutput, 3)]);
    assert_eq!((g.grown, g.shrunk), (303 * MIB, 37 * MIB));
}

#[test]
fn growth_is_empty_when_nothing_moved_a_mebibyte_and_none_without_agents_in_the_baseline() {
    let theme = theme();
    let base = snapshot(
        NOW - DAY,
        vec![project("a", &[("", Kind::Other, MIB, NOW)])],
    );
    let mut now = snapshot(
        NOW,
        vec![project("a", &[("", Kind::Other, MIB + MIB / 2, NOW)])],
    );
    let g = growth(&now, &base, Source::Projects, Scope::All, &theme).unwrap();
    assert!(g.keys.is_empty() && g.bars.is_empty());
    assert_eq!((g.grown, g.shrunk), (MIB / 2, 0));

    now.agents = Some(vec![project(
        "Claude Code",
        &[("~/.claude", Kind::Sessions, MIB, NOW)],
    )]);
    assert_eq!(
        growth(&now, &base, Source::Agents, Scope::All, &theme),
        None
    );
}

#[test]
fn ages_bucket_items_by_days_since_modified_at_the_edges() {
    let theme = theme();
    let snapshot = snapshot(
        NOW,
        vec![
            project(
                "a",
                &[
                    ("new", Kind::NodeModules, MIB, NOW - 7 * DAY + 1),
                    ("week", Kind::Other, 2 * MIB, NOW - 7 * DAY),
                    ("month", Kind::RustTarget, 4 * MIB, NOW - 30 * DAY),
                    ("quarter", Kind::Git, 8 * MIB, NOW - 90 * DAY),
                    ("year", Kind::Venv, 16 * MIB, NOW - 365 * DAY),
                    ("unknown", Kind::Media, 32 * MIB, 0),
                ],
            ),
            project(
                "b",
                &[
                    ("future", Kind::Logs, 64 * MIB, NOW + DAY),
                    ("almost", Kind::Media, 128 * MIB, NOW - 90 * DAY + 1),
                    ("ancient", Kind::Git, 256 * MIB, NOW - 2000 * DAY),
                ],
            ),
        ],
    );
    let a = ages(&snapshot, Source::Projects, Scope::All, NOW, &theme);
    let bucket = |age, total: u64, rebuildable: u64| Bucket {
        age,
        total: total * MIB,
        rebuildable: rebuildable * MIB,
    };
    assert_eq!(
        a.buckets,
        [
            bucket(Age::Week, 65, 65),
            bucket(Age::Month, 2, 0),
            bucket(Age::Quarter, 132, 4),
            bucket(Age::Year, 8, 0),
            bucket(Age::Older, 272, 16),
            bucket(Age::Unknown, 32, 0),
        ]
    );
    let labels: Vec<&str> = a.bars.iter().map(|b| b.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "under a week",
            "a week to a month",
            "1 to 3 months",
            "3 to 12 months",
            "over a year",
            "unknown"
        ]
    );
    assert_eq!(
        a.bars[2].now,
        [seg(Kind::RustTarget, 4), seg(Kind::Media, 128)]
    );
    assert_eq!(a.bars[4].now, [seg(Kind::Venv, 16), seg(Kind::Git, 256)]);
    assert_eq!(a.bars[0].value_text, "65.0 MiB · 65.0 MiB rebuildable");
    assert_eq!((a.stale, a.stale_rebuildable), (280 * MIB, 16 * MIB));

    let one = ages(&snapshot, Source::Projects, Scope::Entry("b"), NOW, &theme);
    assert_eq!(
        one.buckets,
        [
            bucket(Age::Week, 64, 64),
            bucket(Age::Month, 0, 0),
            bucket(Age::Quarter, 128, 0),
            bucket(Age::Year, 0, 0),
            bucket(Age::Older, 256, 0),
        ]
    );
    assert_eq!((one.stale, one.stale_rebuildable), (256 * MIB, 0));
}
