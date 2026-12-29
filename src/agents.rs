//! Where AI coding agents keep their files on Linux, as one table of data.

use std::path::{Path, PathBuf};

use crate::config::{CustomAgent, expand_tilde};
use crate::model::Kind;
use crate::scan::AgentSpec;

/// The directory a built-in path starts from. Each honours its environment variable.
#[derive(Clone, Copy)]
enum Base {
    Home,
    /// `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
    ClaudeConfig,
    /// `$CODEX_HOME`, else `~/.codex`.
    CodexHome,
    /// `$XDG_DATA_HOME`, else `~/.local/share`.
    Data,
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    Config,
    /// `$XDG_CACHE_HOME`, else `~/.cache`.
    Cache,
}

use Base::{Cache, ClaudeConfig, CodexHome, Config, Data, Home};

/// A path below a [`Base`]. An empty path is the base itself.
type Loc = (Base, &'static str);

struct Builtin {
    name: &'static str,
    roots: &'static [Loc],
    /// Deeper or unusual paths. [`GENERIC`] covers the usual children of every root.
    rules: &'static [(Loc, Kind)],
}

/// Rules for the direct children of every root, by name.
const GENERIC: &[(&str, Kind)] = &[
    ("sessions", Kind::Sessions),
    ("conversations", Kind::Sessions),
    ("projects", Kind::Sessions),
    ("chats", Kind::Sessions),
    ("brain", Kind::Sessions),
    ("history.jsonl", Kind::Sessions),
    ("cache", Kind::OtherCache),
    ("Cache", Kind::OtherCache),
    ("CachedData", Kind::OtherCache),
    ("Code Cache", Kind::OtherCache),
    ("GPUCache", Kind::OtherCache),
    (".tmp", Kind::OtherCache),
    ("tmp", Kind::OtherCache),
    ("log", Kind::Logs),
    ("logs", Kind::Logs),
    ("crashes", Kind::Logs),
    ("debug", Kind::Logs),
    ("plugins", Kind::Plugins),
    ("extensions", Kind::Plugins),
    ("skills", Kind::Plugins),
    ("bin", Kind::Runtime),
    ("versions", Kind::Runtime),
    ("natives", Kind::Runtime),
    ("puppeteer", Kind::Runtime),
];

const BUILTINS: &[Builtin] = &[
    Builtin {
        name: "Claude Code",
        roots: &[
            (ClaudeConfig, ""),
            (Home, ".claude.json"),
            (Data, "claude"),
            (Cache, "claude"),
            (Cache, "claude-cli-nodejs"),
            (Cache, "claude-statusline"),
        ],
        rules: &[
            ((ClaudeConfig, "file-history"), Kind::Sessions),
            ((Data, "claude"), Kind::Runtime),
            ((Cache, "claude"), Kind::OtherCache),
            ((Cache, "claude-cli-nodejs"), Kind::Logs),
            ((Cache, "claude-statusline"), Kind::OtherCache),
        ],
    },
    Builtin {
        name: "OMP",
        roots: &[(Home, ".omp"), (Home, ".local/bin/omp")],
        rules: &[
            ((Home, ".omp/agent/sessions"), Kind::Sessions),
            ((Home, ".local/bin/omp"), Kind::Runtime),
        ],
    },
    Builtin {
        name: "Codex",
        roots: &[(CodexHome, "")],
        rules: &[((CodexHome, "archived_sessions"), Kind::Sessions)],
    },
    // Listed before Gemini CLI, whose `~/.gemini` holds `~/.gemini/antigravity-cli`. The scanner
    // gives a nested root to its own agent whatever the order.
    Builtin {
        name: "Antigravity",
        roots: &[
            (Home, ".gemini/antigravity-cli"),
            (Home, ".antigravitycli"),
            (Home, ".antigravity"),
            (Config, "antigravity"),
            (Config, "Antigravity"),
            (Cache, "antigravity"),
            (Home, ".local/bin/agy"),
        ],
        rules: &[
            ((Config, "Antigravity/User/globalStorage"), Kind::Sessions),
            (
                (Config, "Antigravity/User/workspaceStorage"),
                Kind::Sessions,
            ),
            ((Home, ".local/bin/agy"), Kind::Runtime),
        ],
    },
    Builtin {
        name: "Gemini CLI",
        roots: &[(Home, ".gemini")],
        rules: &[],
    },
    Builtin {
        name: "Cursor",
        roots: &[
            (Home, ".cursor"),
            (Config, "Cursor"),
            (Home, ".cursor-server"),
            (Data, "cursor-agent"),
            (Cache, "cursor-compile-cache"),
        ],
        rules: &[
            ((Config, "Cursor/User/globalStorage"), Kind::Sessions),
            ((Config, "Cursor/User/workspaceStorage"), Kind::Sessions),
            ((Home, ".cursor-server"), Kind::Runtime),
            ((Data, "cursor-agent"), Kind::Runtime),
            ((Cache, "cursor-compile-cache"), Kind::OtherCache),
        ],
    },
    Builtin {
        name: "Kiro",
        roots: &[
            (Home, ".kiro"),
            (Config, "Kiro"),
            (Data, "kiro-cli"),
            (Home, ".local/bin/kiro-cli"),
            (Home, ".local/bin/kiro-cli-chat"),
            (Home, ".local/bin/kiro-cli-term"),
        ],
        rules: &[
            ((Config, "Kiro/User/globalStorage"), Kind::Sessions),
            ((Config, "Kiro/User/workspaceStorage"), Kind::Sessions),
            ((Data, "kiro-cli"), Kind::Runtime),
            ((Home, ".local/bin/kiro-cli"), Kind::Runtime),
            ((Home, ".local/bin/kiro-cli-chat"), Kind::Runtime),
            ((Home, ".local/bin/kiro-cli-term"), Kind::Runtime),
        ],
    },
    Builtin {
        name: "GitHub Copilot",
        roots: &[
            (Home, ".copilot"),
            (Config, "github-copilot"),
            (Data, "nvim/copilot.lua"),
        ],
        rules: &[((Data, "nvim/copilot.lua"), Kind::Runtime)],
    },
    Builtin {
        name: "OpenCode",
        roots: &[
            (Data, "opencode"),
            (Cache, "opencode"),
            (Config, "opencode"),
        ],
        rules: &[((Cache, "opencode"), Kind::OtherCache)],
    },
    // Not `~/.local/share/orca`: that is the GNOME Orca screen reader, not this agent tool.
    Builtin {
        name: "Orca",
        roots: &[(Home, "orca"), (Home, ".orca"), (Config, "Orca")],
        rules: &[],
    },
    Builtin {
        name: "Windsurf",
        roots: &[
            (Home, ".codeium"),
            (Home, ".windsurf"),
            (Config, "Windsurf"),
        ],
        rules: &[
            ((Config, "Windsurf/User/globalStorage"), Kind::Sessions),
            ((Config, "Windsurf/User/workspaceStorage"), Kind::Sessions),
        ],
    },
    Builtin {
        name: "Amp",
        roots: &[(Data, "amp"), (Config, "amp"), (Cache, "amp")],
        rules: &[((Cache, "amp"), Kind::OtherCache)],
    },
    Builtin {
        name: "Pi",
        roots: &[(Home, ".pi")],
        rules: &[],
    },
    Builtin {
        name: "Aider",
        roots: &[(Home, ".aider")],
        rules: &[],
    },
    Builtin {
        name: "Continue",
        roots: &[(Home, ".continue")],
        rules: &[],
    },
    Builtin {
        name: "Goose",
        roots: &[(Config, "goose"), (Data, "goose")],
        rules: &[],
    },
    Builtin {
        name: "Factory Droid",
        roots: &[(Home, ".factory")],
        rules: &[],
    },
    Builtin {
        name: "Grok",
        roots: &[(Home, ".grok")],
        rules: &[],
    },
    Builtin {
        name: "Kimi",
        roots: &[(Home, ".kimi-code")],
        rules: &[],
    },
    Builtin {
        name: "Hermes",
        roots: &[(Home, ".hermes")],
        rules: &[],
    },
    Builtin {
        name: "OpenClaw",
        roots: &[(Home, ".openclaw")],
        rules: &[],
    },
    Builtin {
        name: "Qwen",
        roots: &[(Home, ".qwen")],
        rules: &[],
    },
    Builtin {
        name: "Crush",
        roots: &[(Data, "crush")],
        rules: &[],
    },
    Builtin {
        name: "Junie",
        roots: &[(Home, ".junie")],
        rules: &[],
    },
    Builtin {
        name: "Playwright browsers",
        roots: &[(Cache, "ms-playwright")],
        rules: &[((Cache, "ms-playwright"), Kind::Runtime)],
    },
];

/// An absolute directory from an environment variable, else `home` joined with `fallback`.
fn env_dir(var: &str, home: &Path, fallback: &str) -> PathBuf {
    match std::env::var_os(var).map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        _ => home.join(fallback),
    }
}

fn resolve((base, rel): Loc, home: &Path) -> PathBuf {
    let base = match base {
        Home => home.to_path_buf(),
        ClaudeConfig => env_dir("CLAUDE_CONFIG_DIR", home, ".claude"),
        CodexHome => env_dir("CODEX_HOME", home, ".codex"),
        Data => env_dir("XDG_DATA_HOME", home, ".local/share"),
        Config => env_dir("XDG_CONFIG_HOME", home, ".config"),
        Cache => env_dir("XDG_CACHE_HOME", home, ".cache"),
    };
    if rel.is_empty() { base } else { base.join(rel) }
}

/// An agent with `roots`, the generic rules for every root, and `rules`.
fn spec(name: &str, roots: Vec<PathBuf>, mut rules: Vec<(PathBuf, Kind)>) -> AgentSpec {
    for root in &roots {
        rules.extend(
            GENERIC
                .iter()
                .map(|&(child, kind)| (root.join(child), kind)),
        );
    }
    AgentSpec {
        name: name.to_owned(),
        roots,
        rules,
    }
}

/// Every built-in agent, with paths below `home` and the environment, then the agents from the
/// config file. A custom agent with a built-in name replaces that agent, rules included.
pub fn specs(home: &Path, custom: &[CustomAgent]) -> Vec<AgentSpec> {
    let custom_spec = |c: &CustomAgent| {
        let roots = c.paths.iter().map(|p| expand_tilde(p, home)).collect();
        spec(&c.name, roots, Vec::new())
    };
    let builtins = BUILTINS
        .iter()
        .map(|b| match custom.iter().find(|c| c.name == b.name) {
            Some(c) => custom_spec(c),
            None => {
                let roots = b.roots.iter().map(|&loc| resolve(loc, home)).collect();
                let rules = b
                    .rules
                    .iter()
                    .map(|&(loc, kind)| (resolve(loc, home), kind))
                    .collect();
                spec(b.name, roots, rules)
            }
        });
    let added = custom
        .iter()
        .filter(|c| BUILTINS.iter().all(|b| b.name != c.name))
        .map(custom_spec);
    builtins.chain(added).collect()
}
