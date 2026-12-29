//! The first-run question that picks the project directory.

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use crate::config::expand_tilde;

/// Turns a typed directory into a canonical path: a leading `~` is `home`, a relative path is
/// relative to `cwd`, and the result must be a directory. `Err` says why not.
pub fn resolve_dir(typed: &Path, cwd: &Path, home: &Path) -> Result<PathBuf, String> {
    let path = cwd.join(expand_tilde(typed, home));
    let dir =
        fs::canonicalize(&path).map_err(|e| format!("Cannot open {}: {e}.", path.display()))?;
    if !dir.is_dir() {
        return Err(format!("{} is not a directory.", dir.display()));
    }
    Ok(dir)
}

/// Asks which directory holds the projects, offering `cwd`. Enter or `y` takes `cwd`, `n` asks
/// for a path, and anything else is taken as a path. A bad answer says why and asks for a path
/// again. Returns the canonical directory, or `None` when the input ends first.
pub fn ask_root(
    input: &mut impl BufRead,
    output: &mut impl Write,
    cwd: &Path,
    home: &Path,
) -> io::Result<Option<PathBuf>> {
    writeln!(
        output,
        "spiscraft tracks the folders inside one project directory."
    )?;
    write!(
        output,
        "Use {}? [Y/n, or type another directory] ",
        cwd.display()
    )?;
    let mut offering_cwd = true;
    loop {
        output.flush()?;
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            writeln!(output)?;
            return Ok(None);
        }
        let answer = line.trim();
        let typed = match answer {
            "" | "y" | "Y" | "yes" if offering_cwd => cwd,
            "n" | "N" | "no" if offering_cwd => {
                offering_cwd = false;
                write!(output, "Project directory: ")?;
                continue;
            }
            "" => {
                write!(output, "Type a directory, or press Ctrl-D to stop: ")?;
                continue;
            }
            path => Path::new(path),
        };
        match resolve_dir(typed, cwd, home) {
            Ok(dir) => return Ok(Some(dir)),
            Err(why) => {
                offering_cwd = false;
                writeln!(output, "{why}")?;
                write!(output, "Project directory: ")?;
            }
        }
    }
}
