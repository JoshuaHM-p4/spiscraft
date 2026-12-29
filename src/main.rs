use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use spiscraft::agents;
use spiscraft::config::{self, Config};
use spiscraft::diff::{Diff, diff};
use spiscraft::format::{age, delta, parse_duration, size};
use spiscraft::history::{self, Baseline, baseline_at, home_dir};
use spiscraft::model::{Snapshot, unix_now};
use spiscraft::scan::{AgentSpec, Progress, resolve_root, scan};

mod tui;

const SIZE_NOTE: &str = "Sizes are listed file sizes in MiB and GiB, counted like `du`. \
On btrfs with compression they can be larger than the space the files take on disk.";

/// Shows which project uses disk space and what grew since earlier snapshots.
///
/// Without a command it opens the terminal UI.
#[derive(Parser)]
#[command(version, after_help = SIZE_NOTE)]
struct Cli {
    /// Folder whose subdirectories are the projects [default: ~/CODE/proj]
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Scan, save a snapshot, and print what changed since the previous one
    Scan {
        /// Print nothing except warnings and errors
        #[arg(long)]
        quiet: bool,
    },
    /// Print changes from the saved history without scanning
    Diff {
        /// Compare with the newest snapshot at least this old, such as 30m, 6h, 1d or 7d
        #[arg(long, default_value = "1d", value_parser = parse_duration)]
        since: i64,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        // A reader such as `head` closed the pipe; that is not a failure.
        Err(err) if is_broken_pipe(&err) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("spiscraft: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain().any(|e| {
        e.downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe)
    })
}

fn run(cli: Cli) -> Result<()> {
    let root = match cli.root {
        Some(root) => root,
        None => home_dir()?.join("CODE/proj"),
    };
    let root = resolve_root(&root)?;
    let history_path = history::default_path()?;
    let (config, warnings) = Config::load(&config::default_path()?);
    let home = home_dir()?;
    let agents = config
        .agents
        .then(|| agents::specs(&home, &config.custom_agents));
    match cli.command {
        None => tui::run(root, history_path, agents),
        Some(Command::Scan { quiet }) => {
            warn_all(&warnings);
            scan_command(&root, agents.as_deref(), &history_path, quiet)
        }
        Some(Command::Diff { since }) => {
            warn_all(&warnings);
            diff_command(&root, &history_path, since)
        }
    }
}

fn warn_all(warnings: &[String]) {
    for warning in warnings {
        eprintln!("spiscraft: {warning}");
    }
}

fn warn_corrupt(count: usize, path: &Path) {
    if count > 0 {
        eprintln!(
            "spiscraft: skipped {count} unreadable line(s) in {}",
            path.display()
        );
    }
}

fn scan_command(
    root: &Path,
    agents: Option<&[AgentSpec]>,
    history_path: &Path,
    quiet: bool,
) -> Result<()> {
    let snapshot = scan(root, agents, &Progress::default())?;
    let saved = history::save(history_path, snapshot.clone())?;
    warn_corrupt(saved.corrupt, history_path);
    if quiet {
        return Ok(());
    }
    let mut out = BufWriter::new(io::stdout().lock());
    match saved.previous {
        None => {
            writeln!(out, "First snapshot of {}.", snapshot.root)?;
            write_free(&mut out, &snapshot, None)?;
            let mut projects: Vec<_> = snapshot.projects.iter().collect();
            projects.sort_by_key(|p| std::cmp::Reverse(p.total()));
            for p in projects.iter().take(15) {
                writeln!(out, "{:>11}  {}", size(p.total()), p.name)?;
            }
            if projects.len() > 15 {
                writeln!(out, "and {} smaller projects.", projects.len() - 15)?;
            }
        }
        Some(previous) if !saved.added => {
            let ago = age(snapshot.taken_at - previous.taken_at);
            writeln!(out, "No project changed since the snapshot from {ago} ago.")?;
            write_free(&mut out, &snapshot, Some(&previous))?;
        }
        Some(previous) if history::same_sizes(&previous, &snapshot) => {
            let ago = age(snapshot.taken_at - previous.taken_at);
            let moved = delta(snapshot.fs_free as i64 - previous.fs_free as i64);
            writeln!(
                out,
                "No project changed since the snapshot from {ago} ago, but free space moved by {moved}."
            )?;
            write_free(&mut out, &snapshot, Some(&previous))?;
        }
        Some(previous) => {
            let ago = age(snapshot.taken_at - previous.taken_at);
            writeln!(out, "Changes since the previous snapshot, from {ago} ago:")?;
            write_diff(&mut out, &diff(&previous, &snapshot), &snapshot, &previous)?;
        }
    }
    write_unreadable(&mut out, &snapshot)?;
    out.flush()?;
    Ok(())
}

fn diff_command(root: &Path, history_path: &Path, since: i64) -> Result<()> {
    let history = history::load(history_path)?;
    warn_corrupt(history.corrupt, history_path);
    let root_name = root.to_string_lossy();
    let snapshots = history.of_root(&root_name);
    let Some(&current) = snapshots.last() else {
        bail!("no snapshots of {root_name} yet; run `spiscraft scan` first");
    };
    let now = unix_now();
    let baseline = baseline_at(&snapshots, now - since).context("history has no snapshots")?;
    let mut out = BufWriter::new(io::stdout().lock());
    writeln!(out, "Last scan {} ago.", age(now - current.last_seen_at))?;
    let base = baseline.snapshot();
    if std::ptr::eq(base, current) {
        if snapshots.len() == 1 {
            writeln!(
                out,
                "Only one snapshot exists, from {} ago, so there is nothing to compare.",
                age(now - base.taken_at)
            )?;
        } else {
            writeln!(
                out,
                "No changes in the last {}; the newest snapshot is from {} ago.",
                age(since),
                age(now - base.taken_at)
            )?;
        }
        write_free(&mut out, current, None)?;
        return Ok(out.flush()?);
    }
    match baseline {
        Baseline::At(_) => writeln!(
            out,
            "Changes since the snapshot from {} ago:",
            age(now - base.taken_at)
        )?,
        Baseline::Oldest(_) => writeln!(
            out,
            "No snapshot is {} old. Comparing with the oldest one, from {} ago:",
            age(since),
            age(now - base.taken_at)
        )?,
    }
    write_diff(&mut out, &diff(base, current), current, base)?;
    write_unreadable(&mut out, current)?;
    out.flush()?;
    Ok(())
}

fn write_free(out: &mut impl Write, now: &Snapshot, base: Option<&Snapshot>) -> io::Result<()> {
    write!(
        out,
        "Free space: {} of {}",
        size(now.fs_free),
        size(now.fs_total)
    )?;
    if let Some(base) = base {
        write!(
            out,
            " ({} since then)",
            delta(now.fs_free as i64 - base.fs_free as i64)
        )?;
    }
    writeln!(out)
}

fn write_diff(out: &mut impl Write, d: &Diff, now: &Snapshot, base: &Snapshot) -> io::Result<()> {
    write_free(out, now, Some(base))?;
    let mut changed: Vec<_> = d
        .projects
        .iter()
        .filter(|p| p.change.delta() != 0 || !p.items.is_empty())
        .collect();
    changed.sort_by_key(|p| std::cmp::Reverse(p.change.delta()));
    if changed.is_empty() && d.free != 0 {
        return writeln!(
            out,
            "No project changed; free space moved by {} outside them.",
            delta(d.free)
        );
    }
    if changed.is_empty() {
        return writeln!(out, "No project changed.");
    }
    for p in &changed {
        let state = match (p.change.old, p.change.new) {
            (None, _) => "new project".to_owned(),
            (_, None) => "removed".to_owned(),
            (_, Some(new)) => format!("now {}", size(new)),
        };
        writeln!(
            out,
            "{:>11}  {}  ({state})",
            delta(p.change.delta()),
            p.name
        )?;
        let mut items: Vec<_> = p.items.iter().collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.change.delta()));
        for i in items {
            let path = if i.path.is_empty() {
                "(other files)"
            } else {
                &i.path
            };
            let state = match (i.change.old, i.change.new) {
                (None, _) => ", new",
                (_, None) => ", removed",
                _ => "",
            };
            writeln!(
                out,
                "    {:>11}  {path}  [{}{state}]",
                delta(i.change.delta()),
                i.kind.label()
            )?;
        }
    }
    let total: i64 = changed.iter().map(|p| p.change.delta()).sum();
    let unchanged = d.projects.len() - changed.len();
    writeln!(
        out,
        "{} changed, {unchanged} unchanged, {} in total.",
        changed.len(),
        delta(total)
    )
}

fn write_unreadable(out: &mut impl Write, snapshot: &Snapshot) -> io::Result<()> {
    if snapshot.unreadable > 0 {
        writeln!(
            out,
            "{} entries could not be read, so their sizes are missing.",
            snapshot.unreadable
        )?;
    }
    Ok(())
}
