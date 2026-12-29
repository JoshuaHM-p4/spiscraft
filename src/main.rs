use std::io::{self, BufWriter, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};

use spiscraft::agents;
use spiscraft::config::{self, Config, expand_tilde};
use spiscraft::diff::{Diff, ProjectDiff, diff};
use spiscraft::format::{age, delta, parse_duration, size};
use spiscraft::history::{self, Baseline, baseline_at, home_dir};
use spiscraft::model::{Project, Snapshot, unix_now};
use spiscraft::scan::{AgentSpec, Progress, resolve_root, scan};
use spiscraft::setup::{ask_root, resolve_dir};
use spiscraft::theme;
use spiscraft::tui;

const SIZE_NOTE: &str = "Sizes are listed file sizes in MiB and GiB, counted like `du`. \
On btrfs with compression they can be larger than the space the files take on disk.";

/// Shows which project uses disk space and what grew since earlier snapshots.
///
/// Without a command it opens the terminal UI.
#[derive(Parser)]
#[command(version, after_help = SIZE_NOTE)]
struct Cli {
    /// Folder whose subdirectories are the projects, instead of the one in the config file
    #[arg(long, global = true, value_name = "DIR")]
    root: Option<PathBuf>,
    /// Config file to read and save, instead of $XDG_CONFIG_HOME/spiscraft/config.toml.
    /// User themes are read from `themes/` next to it.
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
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
    /// Choose the project directory and save it in the config file
    Setup {
        /// The project directory. Without it, spiscraft asks.
        dir: Option<PathBuf>,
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
    let config_path = match &cli.config {
        Some(path) => path.clone(),
        None => config::default_path()?,
    };
    let config_dir = config_path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let (config, warnings) = Config::load(&config_path);
    let home = home_dir()?;
    let cwd = std::env::current_dir().context("cannot read the current directory")?;
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();

    // `--root`, else the config file, else the setup question. `--root` is never saved.
    let project_root = || -> Result<PathBuf> {
        match (&cli.root, &config.root) {
            (Some(root), _) => resolve_root(root),
            (None, Some(root)) => resolve_root(&expand_tilde(root, &home)),
            (None, None) if interactive => {
                let root = ask(&cwd, &home)?;
                save_root(config.clone(), &config_path, &root)?;
                Ok(root)
            }
            (None, None) => {
                bail!("no project directory set; run `spiscraft setup` or pass --root DIR")
            }
        }
    };
    let agents = || {
        config
            .agents
            .then(|| agents::specs(&home, &config.custom_agents))
    };
    let warn_settings = || {
        warn_all(&warnings);
        let colorterm = std::env::var("COLORTERM").ok();
        let name = theme::effective_name(&config.theme, colorterm.as_deref());
        warn_all(&theme::load(name, &config_dir).1);
    };
    let history_path = history::default_path()?;
    match &cli.command {
        Some(Command::Setup { dir }) => {
            warn_all(&warnings);
            let root = match dir {
                Some(dir) => resolve_dir(dir, &cwd, &home).map_err(anyhow::Error::msg)?,
                None if interactive => ask(&cwd, &home)?,
                None => bail!("setup asks in a terminal; elsewhere run `spiscraft setup DIR`"),
            };
            save_root(config.clone(), &config_path, &root)
        }
        None => tui::run(tui::Start {
            root: project_root()?,
            history_path,
            config: config.clone(),
            config_path: config_path.clone(),
            warnings: warnings.clone(),
            home: home.clone(),
        }),
        Some(Command::Scan { quiet }) => {
            warn_settings();
            let root = project_root()?;
            scan_command(&root, agents().as_deref(), &history_path, *quiet)
        }
        Some(Command::Diff { since }) => {
            warn_settings();
            diff_command(&project_root()?, &history_path, *since)
        }
    }
}

/// Asks for the project directory on the terminal. End of input is an error.
fn ask(cwd: &Path, home: &Path) -> Result<PathBuf> {
    let answer = ask_root(&mut io::stdin().lock(), &mut io::stdout().lock(), cwd, home)?;
    answer.context("no project directory chosen")
}

/// Saves `root` in the config file, keeping its other fields.
fn save_root(mut config: Config, config_path: &Path, root: &Path) -> Result<()> {
    config.root = Some(root.to_path_buf());
    config.save(config_path)?;
    println!(
        "Saved project directory {} in {}.",
        root.display(),
        config_path.display()
    );
    Ok(())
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
            write_largest(&mut out, &snapshot.projects, "projects")?;
            if let Some(agents) = snapshot.agents.as_deref().filter(|a| !a.is_empty()) {
                writeln!(out, "AI agents:")?;
                write_largest(&mut out, agents, "agents")?;
            }
        }
        Some(previous) if !saved.added => {
            let ago = age(snapshot.taken_at - previous.taken_at);
            let what = tracked(&snapshot);
            writeln!(out, "No {what} changed since the snapshot from {ago} ago.")?;
            write_free(&mut out, &snapshot, Some(&previous))?;
        }
        Some(previous) if history::same_sizes(&previous, &snapshot) => {
            let ago = age(snapshot.taken_at - previous.taken_at);
            let moved = delta(snapshot.fs_free as i64 - previous.fs_free as i64);
            let what = tracked(&snapshot);
            writeln!(
                out,
                "No {what} changed since the snapshot from {ago} ago, but free space moved by {moved}."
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

/// "project or agent" when the snapshot measured agents, else "project".
fn tracked(snapshot: &Snapshot) -> &'static str {
    match snapshot.agents {
        Some(_) => "project or agent",
        None => "project",
    }
}

/// The 15 largest of `group`, then how many smaller ones there are.
fn write_largest(out: &mut impl Write, group: &[Project], plural: &str) -> io::Result<()> {
    let mut sorted: Vec<_> = group.iter().collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.total()));
    for p in sorted.iter().take(15) {
        writeln!(out, "{:>11}  {}", size(p.total()), p.name)?;
    }
    if sorted.len() > 15 {
        writeln!(out, "and {} smaller {plural}.", sorted.len() - 15)?;
    }
    Ok(())
}

fn write_diff(out: &mut impl Write, d: &Diff, now: &Snapshot, base: &Snapshot) -> io::Result<()> {
    write_free(out, now, Some(base))?;
    let mut moved = write_group(out, &d.projects, "project")?;
    match &d.agents {
        Some(agents) => {
            writeln!(out, "AI agents:")?;
            moved |= write_group(out, agents, "agent")?;
        }
        None if now.agents.is_some() => writeln!(
            out,
            "AI agents were not measured in the earlier snapshot, so there is nothing to compare."
        )?,
        None => {}
    }
    if !moved && d.free != 0 {
        writeln!(
            out,
            "Free space moved by {} outside the tracked folders.",
            delta(d.free)
        )?;
    }
    Ok(())
}

/// Writes the changed projects or agents of one group. Returns whether any changed.
fn write_group(out: &mut impl Write, group: &[ProjectDiff], noun: &str) -> io::Result<bool> {
    let mut changed: Vec<_> = group
        .iter()
        .filter(|p| p.change.delta() != 0 || !p.items.is_empty())
        .collect();
    changed.sort_by_key(|p| std::cmp::Reverse(p.change.delta()));
    if changed.is_empty() {
        writeln!(out, "No {noun} changed.")?;
        return Ok(false);
    }
    for p in &changed {
        let state = match (p.change.old, p.change.new) {
            (None, _) => format!("new {noun}"),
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
    let unchanged = group.len() - changed.len();
    writeln!(
        out,
        "{} changed, {unchanged} unchanged, {} in total.",
        changed.len(),
        delta(total)
    )?;
    Ok(true)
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
