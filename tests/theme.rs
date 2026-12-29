use std::fs;

use ratatui::style::Color;
use spiscraft::model::Kind;
use spiscraft::theme::{self, effective_name};

const BUILTINS: [&str; 7] = [
    "default",
    "terminal",
    "tokyo-night",
    "gruvbox-dark",
    "catppuccin-mocha",
    "nord",
    "dracula",
];

#[test]
fn built_in_themes_load_cleanly_with_a_colour_per_kind() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("spiscraft");
    assert_eq!(theme::available(&config_dir)[..7], BUILTINS);
    for name in BUILTINS {
        let (theme, warnings) = theme::load(name, &config_dir);
        assert!(warnings.is_empty(), "{name}: {warnings:?}");
        let mut colors: Vec<Color> = Kind::ALL.iter().map(|&k| theme.kind(k)).collect();
        colors.sort_by_key(|c| format!("{c:?}"));
        colors.dedup();
        assert_eq!(
            colors.len(),
            Kind::ALL.len(),
            "{name} repeats a kind colour"
        );
    }
    let (default, _) = theme::load("default", &config_dir);
    let (terminal, _) = theme::load("terminal", &config_dir);
    assert_eq!((default.main_bg, terminal.main_bg), (None, None));
    let (nord, _) = theme::load("nord", &config_dir);
    assert!(nord.main_bg.is_some());
}

#[test]
fn a_partial_user_theme_inherits_from_default_and_warns_about_bad_slots() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("spiscraft");
    fs::create_dir_all(config_dir.join("themes")).unwrap();
    fs::write(
        config_dir.join("themes/mine.toml"),
        r##"
main_bg = "#102030"
main_fg = "bright-blue"
title = 196
hi_fg = "white"
selected_bg = "#12345"
inactive_fg = 300
bogus = "red"

[kinds]
git = "#ABCDEF"
nope = "red"
"##,
    )
    .unwrap();
    assert!(theme::available(&config_dir).contains(&"mine".to_owned()));

    let (mine, warnings) = theme::load("mine", &config_dir);
    let (default, _) = theme::load("default", &config_dir);
    assert_eq!(mine.main_bg, Some(Color::Rgb(0x10, 0x20, 0x30)));
    assert_eq!(mine.main_fg, Color::LightBlue);
    assert_eq!(mine.title, Color::Indexed(196));
    assert_eq!(mine.hi_fg, Color::Gray);
    assert_eq!(mine.kind(Kind::Git), Color::Rgb(0xab, 0xcd, 0xef));
    // Bad and missing slots keep the default's colour.
    assert_eq!(mine.selected_bg, default.selected_bg);
    assert_eq!(mine.inactive_fg, default.inactive_fg);
    assert_eq!(mine.grow, default.grow);
    assert_eq!(mine.kind(Kind::Media), default.kind(Kind::Media));
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    for key in ["selected_bg", "inactive_fg", "bogus", "nope"] {
        assert!(
            warnings.iter().any(|w| w.contains(key)),
            "{key}: {warnings:?}"
        );
    }
}

#[test]
fn btop_themes_map_their_boxes_and_meter() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("spiscraft");
    let btop = dir.path().join("btop/themes");
    fs::create_dir_all(&btop).unwrap();
    fs::write(
        btop.join("night.theme"),
        r##"# A btop theme
theme[main_bg]="#00"
theme[main_fg] = "#cc"
theme[cpu_box]="#3d7b46"
theme[proc_box]="#923535"
theme[used_mid]="200 100 50"
theme[graph_text]="#ffffff"
theme[hi_fg]=""
"##,
    )
    .unwrap();
    assert!(theme::available(&config_dir).contains(&"btop:night".to_owned()));

    let (night, warnings) = theme::load("btop:night", &config_dir);
    let (default, _) = theme::load("default", &config_dir);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(night.main_bg, Some(Color::Rgb(0, 0, 0)));
    assert_eq!(night.main_fg, Color::Rgb(0xcc, 0xcc, 0xcc));
    assert_eq!(night.disk_box, Color::Rgb(0x3d, 0x7b, 0x46));
    assert_eq!(night.projects_box, Color::Rgb(0x92, 0x35, 0x35));
    assert_eq!(night.meter_mid, Color::Rgb(200, 100, 50));
    assert_eq!(night.hi_fg, default.hi_fg);
    assert_eq!(night.kind(Kind::Git), default.kind(Kind::Git));
}

#[test]
fn an_unknown_theme_gives_default_and_a_warning() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("spiscraft");
    let (theme, warnings) = theme::load("no-such-theme", &config_dir);
    assert_eq!(theme, theme::load("default", &config_dir).0);
    assert_eq!(warnings.len(), 1);
}

#[test]
fn default_falls_back_to_terminal_without_truecolor() {
    assert_eq!(effective_name("default", None), "terminal");
    assert_eq!(effective_name("default", Some("256")), "terminal");
    assert_eq!(effective_name("default", Some("truecolor")), "default");
    assert_eq!(effective_name("default", Some("24bit")), "default");
    assert_eq!(effective_name("nord", None), "nord");
}

#[test]
fn a_btop_theme_with_inactive_text_near_its_background_is_lifted_until_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let config_dir = dir.path().join("spiscraft");
    let btop = dir.path().join("btop/themes");
    fs::create_dir_all(&btop).unwrap();
    let theme = |inactive: &str| {
        format!(
            "theme[main_bg]=\"#1d2021\"\ntheme[main_fg]=\"#a89984\"\ntheme[inactive_fg]=\"{inactive}\"\n"
        )
    };
    fs::write(btop.join("dim.theme"), theme("#282828")).unwrap();
    fs::write(btop.join("clear.theme"), theme("#77767b")).unwrap();
    let (dim, _) = theme::load("btop:dim", &config_dir);
    let (clear, _) = theme::load("btop:clear", &config_dir);
    // 60% of the way from #282828 to #a89984 is the first tenth that reaches 3:1 on #1d2021.
    assert_eq!(dim.inactive_fg, Color::Rgb(0x75, 0x6c, 0x5f));
    assert_eq!(clear.inactive_fg, Color::Rgb(0x77, 0x76, 0x7b));
}
