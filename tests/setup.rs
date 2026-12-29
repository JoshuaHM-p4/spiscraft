use std::fs;
use std::path::{Path, PathBuf};

use spiscraft::setup::ask_root;

/// Answers the question with `input` from `cwd`, with `home` as `~`.
fn answer(input: &str, cwd: &Path, home: &Path) -> (Option<PathBuf>, String) {
    let mut output = Vec::new();
    let root = ask_root(&mut input.as_bytes(), &mut output, cwd, home).unwrap();
    (root, String::from_utf8(output).unwrap())
}

struct Dirs {
    _tmp: tempfile::TempDir,
    cwd: PathBuf,
    home: PathBuf,
    other: PathBuf,
}

fn dirs() -> Dirs {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let (cwd, home, other) = (base.join("cwd"), base.join("home"), base.join("other"));
    for dir in [&cwd, &home.join("code"), &other] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(base.join("file"), b"x").unwrap();
    Dirs {
        _tmp: tmp,
        cwd,
        home,
        other,
    }
}

#[test]
fn enter_or_y_takes_the_current_directory() {
    let d = dirs();
    let (root, output) = answer("\n", &d.cwd, &d.home);
    assert_eq!(root, Some(d.cwd.clone()));
    assert!(output.starts_with("spiscraft tracks the folders inside one project directory.\n"));
    assert!(output.contains(&format!(
        "Use {}? [Y/n, or type another directory]",
        d.cwd.display()
    )));
    assert_eq!(answer("y\n", &d.cwd, &d.home).0, Some(d.cwd.clone()));
}

#[test]
fn n_asks_for_a_directory() {
    let d = dirs();
    let input = format!("n\n{}\n", d.other.display());
    let (root, output) = answer(&input, &d.cwd, &d.home);
    assert_eq!(root, Some(d.other.clone()));
    assert!(output.contains("Project directory:"));
}

#[test]
fn a_typed_path_expands_tilde_and_resolves_against_the_current_directory() {
    let d = dirs();
    assert_eq!(
        answer("~/code\n", &d.cwd, &d.home).0,
        Some(d.home.join("code"))
    );
    assert_eq!(
        answer("../other\n", &d.cwd, &d.home).0,
        Some(d.other.clone())
    );
}

#[test]
fn a_bad_answer_says_why_and_asks_again() {
    let d = dirs();
    let (root, output) = answer("../missing\n../file\n../other\n", &d.cwd, &d.home);
    assert_eq!(root, Some(d.other.clone()));
    assert!(output.contains("missing"), "{output}");
    assert!(output.contains("is not a directory"), "{output}");
    assert_eq!(output.matches("Project directory:").count(), 2, "{output}");
}

#[test]
fn end_of_input_chooses_nothing() {
    let d = dirs();
    assert_eq!(answer("", &d.cwd, &d.home).0, None);
    assert_eq!(answer("n\n", &d.cwd, &d.home).0, None);
    assert_eq!(answer("../missing\n", &d.cwd, &d.home).0, None);
}
