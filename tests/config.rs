use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use spiscraft::agents;
use spiscraft::config::{Baseline, Chart, Config, CustomAgent, GraphSymbol, Panel, Scale};

fn load_text(text: &str) -> (Config, Vec<String>) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    fs::write(&path, text).unwrap();
    Config::load(&path)
}

#[test]
fn a_missing_file_gives_the_defaults_and_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spiscraft/config.toml");
    let (config, warnings) = Config::load(&path);
    assert!(warnings.is_empty());
    assert!(!path.exists());
    assert_eq!(config.root, None);
    assert_eq!(config.theme, "default");
    assert!(config.theme_background);
    assert!(!config.tree);
    assert!(config.animations);
    assert!(config.agents);
    assert!(config.mouse);
    assert_eq!(config.scale, Scale::Each);
    assert_eq!(config.baseline, Baseline::Day);
    assert_eq!(config.chart, Chart::Bars);
    assert_eq!(config.graph_symbol, GraphSymbol::Braille);
    assert!(!config.bar_names);
    assert_eq!(config.split, 45);
    assert!(config.hidden_panels.is_empty());
    assert!(config.keys.is_empty());
    assert!(config.custom_agents.is_empty());
}

#[test]
fn a_bad_key_warns_and_falls_back_alone() {
    let (config, warnings) = load_text(
        "theme = \"nord\"\ncolour = \"red\"\ntree = \"yes\"\nsplit = 95\nchart = \"treemap\"\nbaseline = \"2d\"\n",
    );
    assert_eq!(config.theme, "nord");
    assert_eq!(config.chart, Chart::Treemap);
    assert!(!config.tree);
    assert_eq!(config.split, 45);
    assert_eq!(config.baseline, Baseline::Day);
    assert_eq!(warnings.len(), 4, "{warnings:?}");
    let warning = |key: &str| {
        warnings
            .iter()
            .find(|w| w.contains(&format!("`{key}`")))
            .unwrap_or_else(|| panic!("no warning for {key}: {warnings:?}"))
    };
    assert!(warning("colour").contains("unknown"));
    assert!(warning("tree").contains("false"));
    assert!(warning("split").contains("45"));
    assert!(warning("baseline").contains("\"1d\""));
}

#[test]
fn graph_symbol_and_bar_names_load_and_an_unknown_symbol_warns() {
    let (config, warnings) = load_text("graph_symbol = \"tty\"\nbar_names = true\n");
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(config.graph_symbol, GraphSymbol::Tty);
    assert!(config.bar_names);

    let (config, warnings) = load_text("graph_symbol = \"dots\"\n");
    assert_eq!(config.graph_symbol, GraphSymbol::Braille);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].ends_with(
            "config.toml: `graph_symbol` must be one of braille, block, tty; \
             using the default, \"braille\""
        ),
        "{warnings:?}"
    );
}

#[test]
fn a_file_that_does_not_parse_gives_the_defaults() {
    let (config, warnings) = load_text("theme = \"nord\"\nsplit = \n");
    assert_eq!(config, Config::default());
    assert_eq!(warnings.len(), 1);
}

#[test]
fn save_then_load_round_trips_and_creates_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("spiscraft/config.toml");
    let config = Config {
        root: Some(PathBuf::from("/home/me/code")),
        theme: "btop:dracula".into(),
        theme_background: false,
        tree: true,
        animations: false,
        agents: false,
        mouse: false,
        scale: Scale::Shared,
        baseline: Baseline::Oldest,
        chart: Chart::Timeline,
        graph_symbol: GraphSymbol::Block,
        bar_names: true,
        split: 60,
        hidden_panels: vec![Panel::Agents, Panel::Disk],
        keys: BTreeMap::from([("quit".to_owned(), "Q".to_owned())]),
        custom_agents: vec![CustomAgent {
            name: "Mine".into(),
            paths: vec![PathBuf::from("~/.mine"), PathBuf::from("/opt/mine")],
        }],
    };
    config.save(&path).unwrap();
    let (loaded, warnings) = Config::load(&path);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(loaded, config);
}

#[test]
fn config_agents_add_to_or_replace_the_built_ins() {
    let home = PathBuf::from("/home/me");
    let custom = [
        CustomAgent {
            name: "Codex".into(),
            paths: vec![PathBuf::from("~/codex-data")],
        },
        CustomAgent {
            name: "Mine".into(),
            paths: vec![PathBuf::from("~"), PathBuf::from("/opt/mine")],
        },
    ];
    let specs = agents::specs(&home, &custom);
    let roots = |name: &str| {
        let spec = specs.iter().filter(|s| s.name == name).collect::<Vec<_>>();
        assert_eq!(spec.len(), 1, "{name}");
        spec[0].roots.clone()
    };
    assert_eq!(roots("Codex"), vec![PathBuf::from("/home/me/codex-data")]);
    assert_eq!(
        roots("Mine"),
        vec![PathBuf::from("/home/me"), PathBuf::from("/opt/mine")]
    );
    assert_eq!(specs.last().unwrap().name, "Mine");
}
