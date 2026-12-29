//! Every chart with made-up data.
//!
//! `cargo run --example charts_demo` runs it full screen. Keys: 1-7 chart,
//! t palette, g symbol, space replay, z scale, up/down select, q quit.
//!
//! `cargo run --example charts_demo -- --dump <chart> <width> <height> [progress] [palette] [symbol]`
//! prints one frame as ANSI text. Charts: bars kinds area treemap meter graph
//! growth (or 1-7). Palettes: dark light ansi. Symbols: braille block tty.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, StatefulWidget, Widget};

use spiscraft::charts::{
    BarRow, BarsState, ChartStyle, DivergingBars, DivergingRow, Graph, KindsChart, Layer, Legend,
    LegendEntry, LegendForm, Meter, Sample, Scale, Segment, StackedArea, StackedBars, Symbol, Then,
    Treemap, TreemapNode,
};

const MIB: u64 = 1 << 20;
const DAY: i64 = 86_400;
const NOW: i64 = 1_798_620_902;
const ANIMATION: Duration = Duration::from_millis(1600);
const FRAME: Duration = Duration::from_millis(33);

const CHARTS: [&str; 7] = [
    "bars", "kinds", "area", "treemap", "meter", "graph", "growth",
];
const SUPERSCRIPTS: [&str; 7] = ["¹", "²", "³", "⁴", "⁵", "⁶", "⁷"];
const KINDS: [&str; 7] = ["source", "build", "deps", "git", "models", "cache", "agent"];
const SYMBOLS: [(Symbol, &str); 3] = [
    (Symbol::Braille, "braille"),
    (Symbol::Block, "block"),
    (Symbol::Tty, "tty"),
];

type Sizes = &'static [(usize, u64)];

struct Project {
    name: &'static str,
    now: Sizes,
    then: Option<Sizes>,
}

const PROJECTS: [Project; 10] = [
    Project {
        name: "llama.cpp",
        now: &[
            (0, 310 * MIB),
            (1, 2_400 * MIB),
            (3, 180 * MIB),
            (4, 14_800 * MIB),
        ],
        then: Some(&[
            (0, 300 * MIB),
            (1, 2_100 * MIB),
            (3, 175 * MIB),
            (4, 9_600 * MIB),
        ]),
    },
    Project {
        name: "firefox-src",
        now: &[
            (0, 4_100 * MIB),
            (1, 7_800 * MIB),
            (3, 3_300 * MIB),
            (5, 1_200 * MIB),
        ],
        then: None,
    },
    Project {
        name: "~/.claude",
        now: &[(6, 2_900 * MIB), (5, 640 * MIB)],
        then: Some(&[(6, 1_700 * MIB), (5, 610 * MIB)]),
    },
    Project {
        name: "herdr",
        now: &[
            (0, 18 * MIB),
            (1, 3_400 * MIB),
            (3, 40 * MIB),
            (5, 350 * MIB),
        ],
        then: Some(&[(0, 17 * MIB), (1, 2_200 * MIB), (3, 39 * MIB)]),
    },
    Project {
        name: "spiscraft",
        now: &[(0, 2 * MIB), (1, 1_800 * MIB), (3, 12 * MIB)],
        then: Some(&[(0, 2 * MIB), (1, 1_200 * MIB), (3, 11 * MIB)]),
    },
    Project {
        name: "~/.omp/agent",
        now: &[(6, 1_100 * MIB), (5, 420 * MIB)],
        then: None,
    },
    Project {
        name: "web-app",
        now: &[(0, 45 * MIB), (2, 380 * MIB), (3, 90 * MIB), (1, 120 * MIB)],
        then: Some(&[
            (0, 44 * MIB),
            (2, 1_450 * MIB),
            (3, 88 * MIB),
            (1, 410 * MIB),
        ]),
    },
    Project {
        name: "~/.codex",
        now: &[(6, 610 * MIB), (5, 95 * MIB)],
        then: None,
    },
    Project {
        name: "blog",
        now: &[(0, 40 * MIB), (2, 260 * MIB), (3, 30 * MIB)],
        then: Some(&[(0, 38 * MIB), (2, 260 * MIB), (3, 29 * MIB), (5, 300 * MIB)]),
    },
    Project {
        name: "dotfiles",
        now: &[(0, 3 * MIB), (3, 9 * MIB)],
        then: None,
    },
];

struct Palette {
    name: &'static str,
    bg: Color,
    border: Color,
    kinds: [Color; 7],
    style: ChartStyle,
}

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const PALETTES: [Palette; 3] = [
    Palette {
        name: "dark",
        bg: rgb(0x0d1117),
        border: rgb(0x3b4450),
        kinds: [
            rgb(0x61afef),
            rgb(0xe5c07b),
            rgb(0xc678dd),
            rgb(0xe06c75),
            rgb(0x56b6c2),
            rgb(0x98c379),
            rgb(0xd19a66),
        ],
        style: ChartStyle {
            fg: rgb(0xdce1e6),
            inactive: rgb(0x48505a),
            title: rgb(0xf0f0f0),
            selected_bg: rgb(0x285a46),
            selected_fg: rgb(0xffffff),
            grow: rgb(0xff8c3c),
            shrink: rgb(0x50beff),
            meter: [rgb(0x50c878), rgb(0xe6c846), rgb(0xf05050)],
            symbol: Symbol::Braille,
        },
    },
    Palette {
        name: "light",
        bg: rgb(0xfafaf7),
        border: rgb(0xbebeb9),
        kinds: [
            rgb(0x3478c6),
            rgb(0xd69628),
            rgb(0x9650be),
            rgb(0xc84650),
            rgb(0x1e96a0),
            rgb(0x5aa046),
            rgb(0xb4643c),
        ],
        style: ChartStyle {
            fg: rgb(0x28282d),
            inactive: rgb(0xb9b9b9),
            title: rgb(0x141419),
            selected_bg: rgb(0xd7e6fa),
            selected_fg: rgb(0x0a0a0a),
            grow: rgb(0xd25f00),
            shrink: rgb(0x006ec8),
            meter: [rgb(0x28a05a), rgb(0xdca000), rgb(0xd23232)],
            symbol: Symbol::Braille,
        },
    },
    Palette {
        name: "ansi",
        bg: Color::Reset,
        border: Color::DarkGray,
        kinds: [
            Color::Blue,
            Color::Yellow,
            Color::Magenta,
            Color::Red,
            Color::Cyan,
            Color::Green,
            Color::Gray,
        ],
        style: ChartStyle {
            fg: Color::Gray,
            inactive: Color::DarkGray,
            title: Color::White,
            selected_bg: Color::Blue,
            selected_fg: Color::White,
            grow: Color::Yellow,
            shrink: Color::Cyan,
            meter: [Color::Green, Color::Yellow, Color::Red],
            symbol: Symbol::Braille,
        },
    },
];

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if value < 10.0 => format!("{value:.1} {}", UNITS[unit]),
        _ => format!("{value:.0} {}", UNITS[unit]),
    }
}

fn total(sizes: Sizes) -> u64 {
    sizes.iter().map(|s| s.1).sum()
}

/// Projects largest first.
fn projects() -> Vec<&'static Project> {
    let mut projects: Vec<&Project> = PROJECTS.iter().collect();
    projects.sort_by_key(|p| std::cmp::Reverse(total(p.now)));
    projects
}

fn segments(sizes: Sizes, palette: &Palette) -> Vec<Segment> {
    sizes
        .iter()
        .map(|&(kind, value)| Segment {
            name: KINDS[kind].into(),
            color: palette.kinds[kind],
            value,
        })
        .collect()
}

fn bar_rows(palette: &Palette) -> Vec<BarRow> {
    projects()
        .into_iter()
        .map(|project| BarRow {
            label: project.name.into(),
            value_text: human(total(project.now)),
            now: segments(project.now, palette),
            then: project.then.map(|then| {
                let (now, old) = (total(project.now), total(then));
                Then {
                    segments: segments(then, palette),
                    value_text: human(old),
                    delta_text: format!(
                        "{}{}",
                        if now >= old { '+' } else { '-' },
                        human(now.abs_diff(old))
                    ),
                    grew: now >= old,
                    caption_then: "Dec 29 13:32:10".into(),
                    caption_now: "Dec 30 09:15:02".into(),
                }
            }),
        })
        .collect()
}

/// The projects that changed, largest change first: each kind that grew on one side and
/// each kind that shrank on the other.
fn growth_rows(palette: &Palette) -> Vec<DivergingRow> {
    let mut changed: Vec<(&Project, i64)> = PROJECTS
        .iter()
        .filter_map(|p| {
            let then = p.then?;
            Some((p, total(p.now) as i64 - total(then) as i64))
        })
        .collect();
    changed.sort_by_key(|&(_, change)| std::cmp::Reverse(change.unsigned_abs()));
    changed
        .into_iter()
        .map(|(project, change)| {
            let then = project.then.unwrap_or_default();
            let size = |sizes: Sizes, kind: usize| {
                sizes
                    .iter()
                    .filter(|s| s.0 == kind)
                    .map(|s| s.1)
                    .sum::<u64>()
            };
            let side = |grew: bool| {
                (0..KINDS.len())
                    .filter_map(|kind| {
                        let (now, old) = (size(project.now, kind), size(then, kind));
                        let moved = if grew {
                            now.checked_sub(old)
                        } else {
                            old.checked_sub(now)
                        };
                        moved.filter(|&m| m > 0).map(|value| Segment {
                            name: KINDS[kind].into(),
                            color: palette.kinds[kind],
                            value,
                        })
                    })
                    .collect()
            };
            DivergingRow {
                label: project.name.into(),
                delta_text: format!(
                    "{}{}",
                    if change >= 0 { '+' } else { '-' },
                    human(change.unsigned_abs())
                ),
                grew: change >= 0,
                value_text: human(total(project.now)),
                grown: side(true),
                shrunk: side(false),
            }
        })
        .collect()
}

/// Projects with their own layer in the area chart; the rest share one.
const LAYERED: usize = 6;

/// Daily totals of the largest projects and of the rest over the last 30
/// days, the oldest first.
fn history() -> Vec<Sample> {
    let projects = projects();
    (0..=30)
        .map(|day| {
            let mut values: Vec<u64> = projects
                .iter()
                .enumerate()
                .map(|(i, project)| {
                    let now = total(project.now) as f64;
                    let old = project.then.map_or(now, |then| total(then) as f64);
                    let wobble = 1.0 + 0.04 * ((day as f64 * 0.9 + i as f64).sin());
                    let value = match day {
                        30 => now,
                        _ => old * (0.55 + 0.45 * day as f64 / 29.0) * wobble,
                    };
                    value as u64
                })
                .collect();
            let rest = values.split_off(LAYERED).into_iter().sum();
            values.push(rest);
            Sample {
                time: NOW - 6 * 3600 - (30 - day) * DAY,
                values,
            }
        })
        .collect()
}

struct App {
    chart: usize,
    palette: usize,
    /// Index into [`SYMBOLS`].
    symbol: usize,
    scale: Scale,
    started: Option<Instant>,
    progress: f32,
    bars: BarsState,
}

impl App {
    fn selected(&self) -> usize {
        self.bars.selected.unwrap_or(0)
    }
}

fn draw(app: &mut App, area: Rect, buf: &mut Buffer) {
    let palette = &PALETTES[app.palette];
    let (symbol, symbol_name) = SYMBOLS[app.symbol];
    let style = ChartStyle {
        symbol,
        ..palette.style
    };
    buf.set_style(area, Style::new().bg(palette.bg).fg(style.fg));
    let header = u16::from(area.height >= 3);
    let footer = u16::from(area.height >= 10);
    let [top, main, bottom] = Layout::vertical([
        Constraint::Length(header),
        Constraint::Fill(1),
        Constraint::Length(footer),
    ])
    .areas(area);

    let tabs = Line::from_iter(CHARTS.iter().enumerate().map(|(i, name)| {
        let tab = if i == app.chart {
            Style::new()
                .fg(style.selected_fg)
                .bg(style.selected_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(style.inactive)
        };
        Span::styled(format!(" {}{name} ", SUPERSCRIPTS[i]), tab)
    }));
    let brand = Span::styled(
        " spiscraft ",
        Style::new().fg(style.title).add_modifier(Modifier::BOLD),
    );
    let scale = match app.scale {
        Scale::Each => "each",
        Scale::Shared => "shared",
    };
    let status = Line::styled(
        format!(" {} · {symbol_name} · {scale} ", palette.name),
        Style::new().fg(style.inactive),
    );
    let mut room = usize::from(top.width).saturating_sub(tabs.width());
    let brand_width = if room >= brand.width() {
        brand.width()
    } else {
        0
    };
    room -= brand_width;
    let [brand_area, tabs_area] =
        Layout::horizontal([Constraint::Length(brand_width as u16), Constraint::Fill(1)])
            .areas(top);
    brand.render(brand_area, buf);
    tabs.render(tabs_area, buf);
    if room >= status.width() {
        let width = status.width() as u16;
        status.render(Rect::new(top.right() - width, top.y, width, 1), buf);
    }
    let keys = [
        ("1-7", "chart"),
        ("t", "palette"),
        ("g", "symbol"),
        ("space", "replay"),
        ("z", "scale"),
        ("↑↓", "select"),
        ("q", "quit"),
    ];
    let hints = keys.iter().flat_map(|(key, what)| {
        [
            Span::styled(
                format!(" {key} "),
                Style::new().fg(style.title).add_modifier(Modifier::BOLD),
            ),
            Span::styled(*what, Style::new().fg(style.inactive)),
        ]
    });
    Line::from_iter(hints).render(bottom, buf);

    let projects = projects();
    let selected = projects[app.selected().min(projects.len() - 1)];
    let title = match app.chart {
        1 => format!("{}kinds · {}", SUPERSCRIPTS[1], selected.name),
        n => format!("{}{}", SUPERSCRIPTS[n], CHARTS[n]),
    };
    let block = Block::bordered()
        .border_style(Style::new().fg(palette.border))
        .title(Span::styled(
            title,
            Style::new().fg(style.title).add_modifier(Modifier::BOLD),
        ));
    let inner = block.inner(main);
    block.render(main, buf);

    let kind_legend: Vec<LegendEntry> = KINDS
        .iter()
        .zip(palette.kinds)
        .map(|(name, color)| LegendEntry {
            name: (*name).into(),
            color,
            value_text: String::new(),
            share: 0.0,
            delta: None,
        })
        .collect();
    match app.chart {
        0 => {
            let legend = Legend {
                entries: &kind_legend,
                form: LegendForm::Compact,
                style,
            };
            let [chart, keys] = with_legend(&legend, inner);
            let rows = bar_rows(palette);
            let bars = StackedBars {
                rows: &rows,
                scale: app.scale,
                progress: app.progress,
                names: true,
                style,
            };
            bars.render(chart, buf, &mut app.bars);
            legend.render(keys, buf);
        }
        1 => {
            let now = segments(selected.now, palette);
            let then = selected.then.map(|then| segments(then, palette));
            KindsChart {
                segments: &now,
                then: then.as_deref(),
                progress: app.progress,
                names: true,
                format: &human,
                style,
            }
            .render(inner, buf);
        }
        2 => {
            let names = projects[..LAYERED].iter().map(|p| p.name).chain(["other"]);
            let layers: Vec<Layer> = names
                .zip(palette.kinds)
                .map(|(name, color)| Layer {
                    name: name.into(),
                    color,
                })
                .collect();
            let entries: Vec<LegendEntry> = layers
                .iter()
                .map(|layer| LegendEntry {
                    name: layer.name.clone(),
                    color: layer.color,
                    value_text: String::new(),
                    share: 0.0,
                    delta: None,
                })
                .collect();
            let legend = Legend {
                entries: &entries,
                form: LegendForm::Compact,
                style,
            };
            let [chart, keys] = with_legend(&legend, inner);
            let samples = history();
            StackedArea {
                layers: &layers,
                samples: &samples,
                now: NOW,
                y_label: &human,
                x_labels: ("Nov 30", "now"),
                empty_text: "no history yet",
                style,
            }
            .render(chart, buf);
            legend.render(keys, buf);
        }
        3 => {
            let nodes: Vec<TreemapNode> = projects
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let largest = p.now.iter().max_by_key(|s| s.1).map_or(0, |s| s.0);
                    TreemapNode {
                        label: p.name.into(),
                        value_text: human(total(p.now)),
                        color: palette.kinds[largest],
                        value: total(p.now),
                        selected: i == app.selected(),
                    }
                })
                .collect();
            Treemap {
                nodes: &nodes,
                style,
            }
            .render(inner, buf);
        }
        4 => draw_meters(&projects, style, inner, buf),
        5 => draw_graphs(style, inner, buf),
        _ => {
            let legend = Legend {
                entries: &kind_legend,
                form: LegendForm::Compact,
                style,
            };
            let [chart, keys] = with_legend(&legend, inner);
            let rows = growth_rows(palette);
            DivergingBars { rows: &rows, style }.render(chart, buf, &mut app.bars);
            legend.render(keys, buf);
        }
    }
}

/// Splits `area` into the chart and, when there is room to spare, a legend under it.
fn with_legend(legend: &Legend, area: Rect) -> [Rect; 2] {
    let height = legend.height(area.width);
    let shown = if area.height >= height + 7 { height } else { 0 };
    Layout::vertical([Constraint::Fill(1), Constraint::Length(shown)])
        .spacing(u16::from(shown > 0))
        .areas(area)
}

fn draw_meters(projects: &[&Project], style: ChartStyle, area: Rect, buf: &mut Buffer) {
    let all: u64 = projects.iter().map(|p| total(p.now)).sum();
    let disk = 137 * 1024 * MIB;
    let used = 121 * 1024 * MIB;
    let mut rows = vec![(
        "disk used".to_string(),
        used as f64 / disk as f64,
        format!("{} / {}", human(used), human(disk)),
    )];
    rows.push(("projects".into(), all as f64 / used as f64, human(all)));
    rows.extend(projects.iter().map(|p| {
        (
            p.name.to_string(),
            total(p.now) as f64 / all as f64,
            human(total(p.now)),
        )
    }));
    for ((label, ratio, size), y) in rows.into_iter().zip(area.top()..area.bottom()) {
        let [name, meter, percent, value] = Layout::horizontal([
            Constraint::Length(14),
            Constraint::Fill(1),
            Constraint::Length(5),
            Constraint::Length(19),
        ])
        .spacing(1)
        .areas(Rect::new(area.x, y, area.width, 1));
        Span::styled(label, Style::new().fg(style.title)).render(name, buf);
        Meter { ratio, style }.render(meter, buf);
        Line::styled(
            format!("{:.0}%", ratio * 100.0),
            Style::new().fg(style.inactive),
        )
        .right_aligned()
        .render(percent, buf);
        Line::styled(size, Style::new().fg(style.fg))
            .right_aligned()
            .render(value, buf);
    }
}

fn draw_graphs(style: ChartStyle, area: Rect, buf: &mut Buffer) {
    let series: Vec<f64> = history()
        .iter()
        .map(|s| s.values.iter().sum::<u64>() as f64)
        .collect();
    let growth: Vec<f64> = series.windows(2).map(|w| (w[1] - w[0]).max(0.0)).collect();
    let [top, bottom] = Layout::vertical([Constraint::Fill(2), Constraint::Fill(1)]).areas(area);
    for (part, values, title) in [(top, &series, "total"), (bottom, &growth, "growth per day")] {
        let [label, graph] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(part);
        let last = values.last().copied().unwrap_or(0.0) as u64;
        Line::from(vec![
            Span::styled(format!("{title} "), Style::new().fg(style.title)),
            Span::styled(human(last), Style::new().fg(style.inactive)),
        ])
        .render(label, buf);
        Graph {
            series: values,
            max: None,
            style,
        }
        .render(graph, buf);
    }
}

fn sgr(color: Color, foreground: bool) -> String {
    let base = if foreground { 30 } else { 40 };
    match color {
        Color::Reset => format!("{}", base + 9),
        Color::Black => format!("{base}"),
        Color::Red => format!("{}", base + 1),
        Color::Green => format!("{}", base + 2),
        Color::Yellow => format!("{}", base + 3),
        Color::Blue => format!("{}", base + 4),
        Color::Magenta => format!("{}", base + 5),
        Color::Cyan => format!("{}", base + 6),
        Color::Gray => format!("{}", base + 7),
        Color::DarkGray => format!("{}", base + 60),
        Color::LightRed => format!("{}", base + 61),
        Color::LightGreen => format!("{}", base + 62),
        Color::LightYellow => format!("{}", base + 63),
        Color::LightBlue => format!("{}", base + 64),
        Color::LightMagenta => format!("{}", base + 65),
        Color::LightCyan => format!("{}", base + 66),
        Color::White => format!("{}", base + 67),
        Color::Indexed(i) => format!("{};5;{i}", base + 8),
        Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
    }
}

fn ansi(buf: &Buffer) -> String {
    let mut out = String::new();
    let area = buf.area;
    for y in area.top()..area.bottom() {
        let mut current = None;
        let mut skip = 0;
        for x in area.left()..area.right() {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let cell = &buf[(x, y)];
            let look = (cell.fg, cell.bg, cell.modifier);
            if current != Some(look) {
                out.push_str("\x1b[0");
                for (flag, code) in [
                    (Modifier::BOLD, 1),
                    (Modifier::DIM, 2),
                    (Modifier::ITALIC, 3),
                    (Modifier::UNDERLINED, 4),
                    (Modifier::REVERSED, 7),
                ] {
                    if cell.modifier.contains(flag) {
                        let _ = write!(out, ";{code}");
                    }
                }
                let _ = write!(out, ";{};{}m", sgr(cell.fg, true), sgr(cell.bg, false));
                current = Some(look);
            }
            out.push_str(cell.symbol());
            skip = Span::raw(cell.symbol()).width().saturating_sub(1);
        }
        out.push_str("\x1b[0m\n");
    }
    out
}

fn parse_chart(arg: &str) -> Option<usize> {
    CHARTS.iter().position(|c| *c == arg).or_else(|| {
        arg.parse::<usize>()
            .ok()
            .filter(|n| (1..=CHARTS.len()).contains(n))
            .map(|n| n - 1)
    })
}

fn parse_palette(arg: &str) -> Option<usize> {
    PALETTES.iter().position(|p| p.name == arg).or_else(|| {
        arg.parse::<usize>()
            .ok()
            .filter(|n| (1..=3).contains(n))
            .map(|n| n - 1)
    })
}

fn parse_symbol(arg: &str) -> Option<usize> {
    SYMBOLS.iter().position(|(_, name)| *name == arg)
}

fn dump(args: &[String]) -> Result<(), String> {
    let usage = || {
        "usage: charts_demo --dump <chart> <width> <height> [progress] [palette] [symbol]"
            .to_string()
    };
    let [chart, width, height, rest @ ..] = args else {
        return Err(usage());
    };
    let chart = parse_chart(chart)
        .ok_or_else(|| format!("unknown chart {chart}; one of {}", CHARTS.join(" ")))?;
    let width: u16 = width.parse().map_err(|_| usage())?;
    let height: u16 = height.parse().map_err(|_| usage())?;
    let progress: f32 = rest
        .first()
        .map_or(Ok(1.0), |p| p.parse())
        .map_err(|_| usage())?;
    let palette = rest
        .get(1)
        .map_or(Some(0), |p| parse_palette(p))
        .ok_or_else(usage)?;
    let symbol = rest
        .get(2)
        .map_or(Some(0), |s| parse_symbol(s))
        .ok_or_else(usage)?;
    let mut app = App {
        chart,
        palette,
        symbol,
        scale: Scale::Each,
        started: None,
        progress,
        bars: BarsState::new(Some(0)),
    };
    let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
    draw(&mut app, buf.area, &mut buf);
    io::stdout()
        .write_all(ansi(&buf).as_bytes())
        .map_err(|e| e.to_string())
}

fn run(terminal: &mut ratatui::DefaultTerminal) -> io::Result<()> {
    let mut app = App {
        chart: 0,
        palette: 0,
        symbol: 0,
        scale: Scale::Each,
        started: Some(Instant::now()),
        progress: 0.0,
        bars: BarsState::new(Some(0)),
    };
    loop {
        if let Some(started) = app.started {
            app.progress = (started.elapsed().as_secs_f32() / ANIMATION.as_secs_f32()).min(1.0);
            if app.progress >= 1.0 {
                app.started = None;
            }
        }
        terminal.draw(|frame| {
            let area = frame.area();
            draw(&mut app, area, frame.buffer_mut());
        })?;
        let wait = if app.started.is_some() {
            FRAME
        } else {
            Duration::from_secs(60)
        };
        if !event::poll(wait)? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let last = PROJECTS.len() - 1;
        let selected = app.selected();
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
            KeyCode::Char(c @ '1'..='7') => app.chart = usize::from(c as u8 - b'1'),
            KeyCode::Char('t') => app.palette = (app.palette + 1) % PALETTES.len(),
            KeyCode::Char('g') => app.symbol = (app.symbol + 1) % SYMBOLS.len(),
            KeyCode::Char('z') => {
                app.scale = match app.scale {
                    Scale::Each => Scale::Shared,
                    Scale::Shared => Scale::Each,
                }
            }
            KeyCode::Char(' ') => {
                app.started = Some(Instant::now());
                app.progress = 0.0;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.bars.selected = Some((selected + 1).min(last))
            }
            KeyCode::Up | KeyCode::Char('k') => {
                app.bars.selected = Some(selected.saturating_sub(1))
            }
            KeyCode::PageDown => {
                app.bars.selected = Some((selected + app.bars.page().max(1)).min(last))
            }
            KeyCode::PageUp => {
                app.bars.selected = Some(selected.saturating_sub(app.bars.page().max(1)))
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--dump") {
        if let Err(message) = dump(&args[1..]) {
            eprintln!("{message}");
            std::process::exit(2);
        }
        return;
    }
    let mut terminal = ratatui::init();
    let result = run(&mut terminal);
    ratatui::restore();
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
