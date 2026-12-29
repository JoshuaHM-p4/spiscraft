use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::widgets::{StatefulWidget, Widget};

use spiscraft::charts::{
    BarRow, BarsState, ChartStyle, DivergingBars, DivergingRow, Graph, KindsChart, Layer, Legend,
    LegendEntry, LegendForm, Meter, Sample, Scale, Segment, StackedArea, StackedBars, Symbol, Then,
    Treemap, TreemapNode, bar_frame, squarify,
};

const RED: Color = Color::Rgb(220, 40, 40);
const BLUE: Color = Color::Rgb(40, 80, 220);
const GREEN: Color = Color::Rgb(40, 200, 80);
const INACTIVE: Color = Color::Rgb(90, 90, 90);
const GROW: Color = Color::Rgb(250, 150, 0);
const SHRINK: Color = Color::Rgb(0, 180, 250);

const STYLE: ChartStyle = ChartStyle {
    fg: Color::Rgb(230, 230, 230),
    inactive: INACTIVE,
    title: Color::Rgb(255, 255, 255),
    selected_bg: Color::Rgb(60, 60, 120),
    selected_fg: Color::Rgb(255, 255, 0),
    grow: GROW,
    shrink: SHRINK,
    meter: [
        Color::Rgb(0, 200, 0),
        Color::Rgb(200, 200, 0),
        Color::Rgb(200, 0, 0),
    ],
    symbol: Symbol::Braille,
};

/// Each symbol with the glyph of a full bar cell.
const SYMBOLS: [(Symbol, &str); 3] = [
    (Symbol::Braille, "⣿"),
    (Symbol::Block, "█"),
    (Symbol::Tty, "■"),
];

fn styled(symbol: Symbol) -> ChartStyle {
    ChartStyle { symbol, ..STYLE }
}

fn seg(name: &str, color: Color, value: u64) -> Segment {
    Segment {
        name: name.into(),
        color,
        value,
    }
}

fn row(label: &str, now: Vec<Segment>, then: Option<Then>) -> BarRow {
    BarRow {
        label: label.into(),
        value_text: "4 B".into(),
        now,
        then,
    }
}

fn then(segments: Vec<Segment>) -> Then {
    Then {
        segments,
        value_text: "2 B".into(),
        delta_text: "+2 B".into(),
        grew: true,
        caption_then: "Dec 29 13:32:10".into(),
        caption_now: "Dec 30 09:15:02".into(),
    }
}

/// The colour covering most of a cell.
fn solid(cell: &Cell) -> Option<Color> {
    match cell.symbol() {
        "█" | "▌" | "▋" | "▊" | "▉" | "▄" | "▅" | "▆" | "▇" => Some(cell.fg),
        _ => Some(cell.bg).filter(|&bg| bg != Color::Reset),
    }
}

fn text(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
}

/// Cells of row `y` that show `glyph` in `color`.
fn glyph_count(buf: &Buffer, y: u16, glyph: &str, color: Color) -> usize {
    (0..buf.area.width)
        .filter(|&x| buf[(x, y)].symbol() == glyph && buf[(x, y)].fg == color)
        .count()
}

struct Bars {
    progress: f32,
    width: u16,
    height: u16,
    names: bool,
    symbol: Symbol,
}

impl Bars {
    fn at(progress: f32, width: u16, height: u16) -> Bars {
        Bars {
            progress,
            width,
            height,
            names: false,
            symbol: Symbol::Braille,
        }
    }

    fn render(&self, rows: &[BarRow], scale: Scale) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, self.width, self.height));
        let bars = StackedBars {
            rows,
            scale,
            progress: self.progress,
            names: self.names,
            style: styled(self.symbol),
        };
        bars.render(buf.area, &mut buf, &mut BarsState::default());
        buf
    }
}

fn render_bars(rows: &[BarRow], scale: Scale, progress: f32, width: u16, height: u16) -> Buffer {
    Bars::at(progress, width, height).render(rows, scale)
}

fn src_and_target() -> [BarRow; 1] {
    [row(
        "app",
        vec![seg("src", RED, 3), seg("target", BLUE, 1)],
        None,
    )]
}

#[test]
fn bar_lengths_follow_values_in_every_symbol() {
    for (symbol, full) in SYMBOLS {
        let bars = Bars {
            symbol,
            ..Bars::at(1.0, 40, 2)
        };
        let buf = bars.render(&src_and_target(), Scale::Each);
        assert_eq!(glyph_count(&buf, 1, full, RED), 30, "{symbol:?}");
        assert_eq!(glyph_count(&buf, 1, full, BLUE), 10, "{symbol:?}");
        assert!(text(&buf, 0).starts_with("app"));
        assert!(text(&buf, 0).ends_with("4 B"));
    }
}

#[test]
fn bar_ends_mid_cell_in_the_symbol_step() {
    let rows = [
        row("a", vec![seg("x", RED, 1)], None),
        row("b", vec![seg("x", RED, 5), seg("y", BLUE, 3)], None),
    ];
    let render = |symbol| {
        Bars {
            symbol,
            ..Bars::at(1.0, 10, 4)
        }
        .render(&rows, Scale::Shared)
    };

    let braille = render(Symbol::Braille);
    assert!(text(&braille, 1).starts_with("⣿⡇"), "{}", text(&braille, 1));
    assert_eq!(braille[(1, 1)].fg, RED);
    assert_eq!(braille[(2, 1)].fg, INACTIVE);

    let block = render(Symbol::Block);
    assert!(text(&block, 1).starts_with("█▎"), "{}", text(&block, 1));
    let meet = &block[(6, 3)];
    assert_eq!((meet.symbol(), meet.fg, meet.bg), ("▎", RED, BLUE));

    let tty = render(Symbol::Tty);
    for y in [1, 3] {
        let bar = text(&tty, y);
        assert!(
            bar.chars().all(|c| c == '■' || tty_track(c)),
            "tty draws whole cells only: {bar}"
        );
    }
    assert_eq!(glyph_count(&tty, 1, "■", RED), 1);
    assert_eq!(glyph_count(&tty, 3, "■", RED), 6);
    assert_eq!(glyph_count(&tty, 3, "■", BLUE), 4);
}

/// The tty track is a glyph a Linux console font has, other than the fill.
fn tty_track(c: char) -> bool {
    c != '■' && (c.is_ascii() || "─·".contains(c))
}

#[test]
fn names_show_on_bars_only_when_asked() {
    for (symbol, _) in SYMBOLS {
        let quiet = Bars {
            symbol,
            ..Bars::at(1.0, 40, 2)
        };
        let bar = text(&quiet.render(&src_and_target(), Scale::Each), 1);
        assert!(!bar.contains("src") && !bar.contains("target"), "{bar}");

        let named = Bars {
            names: true,
            ..quiet
        };
        let buf = named.render(&src_and_target(), Scale::Each);
        let bar = text(&buf, 1);
        for (name, color) in [("src", RED), ("target", BLUE)] {
            let x = bar.find(&format!(" {name} ")).expect(name);
            let x = bar[..x].chars().count() as u16 + 1;
            let cell = &buf[(x, 1)];
            assert_eq!(cell.fg, color, "{symbol:?} {name}");
            assert!(cell.modifier.contains(Modifier::BOLD));
        }
    }
}

#[test]
fn shared_scale_measures_against_the_largest_row() {
    let rows = [
        row("big", vec![seg("a", RED, 4)], None),
        row("small", vec![seg("a", BLUE, 2)], None),
    ];
    let each = render_bars(&rows, Scale::Each, 1.0, 40, 4);
    let shared = render_bars(&rows, Scale::Shared, 1.0, 40, 4);
    assert_eq!(glyph_count(&each, 1, "⣿", RED), 40);
    assert_eq!(glyph_count(&each, 3, "⣿", BLUE), 40);
    assert_eq!(glyph_count(&shared, 1, "⣿", RED), 40);
    assert_eq!(glyph_count(&shared, 3, "⣿", BLUE), 20);
}

fn changed_row() -> BarRow {
    row(
        "app",
        vec![seg("a", RED, 3), seg("c", GREEN, 1)],
        Some(then(vec![seg("a", RED, 1), seg("b", BLUE, 1)])),
    )
}

#[test]
fn changed_row_starts_from_the_baseline_in_grey() {
    for (symbol, full) in SYMBOLS {
        let bars = Bars {
            symbol,
            ..Bars::at(0.0, 40, 3)
        };
        let buf = bars.render(&[changed_row()], Scale::Each);
        assert_eq!(glyph_count(&buf, 1, full, INACTIVE), 20, "{symbol:?}");
        for color in [RED, GREEN, BLUE] {
            let colored = (0..40).filter(|&x| buf[(x, 1)].fg == color).count();
            assert_eq!(colored, 0, "{symbol:?}");
        }
    }
    let buf = render_bars(&[changed_row()], Scale::Each, 0.0, 40, 3);
    let header = text(&buf, 0);
    assert!(header.trim_end().ends_with("2 B"), "{header}");
    assert!(!header.contains("4 B") && !header.contains("+2 B"));
    let value_x = header.find("2 B").unwrap() as u16;
    assert_eq!(buf[(value_x, 0)].fg, INACTIVE);
    assert_eq!(text(&buf, 2).trim_end(), "Dec 29 13:32:10");
}

#[test]
fn changed_row_settles_on_now_lengths_in_colour() {
    for (symbol, full) in SYMBOLS {
        let bars = Bars {
            symbol,
            ..Bars::at(1.0, 40, 3)
        };
        let buf = bars.render(&[changed_row()], Scale::Each);
        // The growth marker takes the cell where the old total ended.
        assert_eq!(glyph_count(&buf, 1, full, RED), 29, "{symbol:?}");
        assert_eq!(glyph_count(&buf, 1, full, GREEN), 10, "{symbol:?}");
        let blue = (0..40).filter(|&x| buf[(x, 1)].fg == BLUE).count();
        assert_eq!(blue, 0, "a kind only in then is gone");
    }
    let buf = render_bars(&[changed_row()], Scale::Each, 1.0, 40, 3);
    let header = text(&buf, 0);
    assert!(header.ends_with("4 B +2 B"), "{header}");
    assert_eq!(buf[(39, 0)].fg, GROW);
    assert_eq!(
        text(&buf, 2).trim_end(),
        "Dec 29 13:32:10 → Dec 30 09:15:02"
    );
}

#[test]
fn grown_row_marks_the_old_total() {
    for (symbol, _) in SYMBOLS {
        let bars = Bars {
            symbol,
            ..Bars::at(1.0, 40, 3)
        };
        let buf = bars.render(&[changed_row()], Scale::Each);
        let marked: Vec<u16> = (0..40).filter(|&x| buf[(x, 1)].fg == GROW).collect();
        assert_eq!(marked, [20], "{symbol:?}");
    }
}

#[test]
fn a_name_under_the_growth_marker_moves_past_it_or_gives_way() {
    let grown_from = |old: u64| {
        let rows = [row(
            "scratch",
            vec![seg("large file", GREEN, 18), seg("other", BLUE, 2)],
            Some(then(vec![seg("large file", GREEN, old)])),
        )];
        let bars = Bars {
            names: true,
            symbol: Symbol::Block,
            ..Bars::at(1.0, 20, 3)
        };
        let buf = bars.render(&rows, Scale::Each);
        (text(&buf, 1), buf)
    };

    let (bar, buf) = grown_from(3);
    assert_eq!(bar, "███▏ large file ████");
    assert_eq!(buf[(3, 1)].fg, GROW);

    let (bar, buf) = grown_from(8);
    assert_eq!(bar, "████████▏███████████");
    assert_eq!(buf[(8, 1)].fg, GROW);
}

#[test]
fn shrunk_row_hatches_what_it_left() {
    let mut shrunk = then(vec![seg("a", RED, 4)]);
    shrunk.grew = false;
    let rows = [row("app", vec![seg("a", RED, 1)], Some(shrunk))];
    for (symbol, full) in SYMBOLS {
        let bars = Bars {
            symbol,
            ..Bars::at(1.0, 40, 3)
        };
        let buf = bars.render(&rows, Scale::Each);
        assert_eq!(glyph_count(&buf, 1, full, RED), 10, "{symbol:?}");
        let hatched: Vec<u16> = (0..40).filter(|&x| buf[(x, 1)].fg == SHRINK).collect();
        assert_eq!(hatched, (10..40).collect::<Vec<_>>(), "{symbol:?}");
    }
}

#[test]
fn unchanged_row_does_not_animate() {
    let rows = [row("app", vec![seg("a", RED, 3), seg("b", BLUE, 1)], None)];
    assert_eq!(
        render_bars(&rows, Scale::Each, 0.0, 40, 2),
        render_bars(&rows, Scale::Each, 1.0, 40, 2)
    );
}

#[test]
fn frame_blinks_twice_then_eases_between_lengths() {
    let row = changed_row();
    let then = row.then.as_ref().map(|t| t.segments.as_slice());
    let frame = |p: f32| bar_frame(&row.now, then, 4, 40, p, &STYLE);
    let blinks: Vec<bool> = [0.1, 0.32, 0.37, 0.42, 0.47]
        .iter()
        .map(|&p| frame(p).visible)
        .collect();
    assert_eq!(blinks, [true, false, true, false, true]);
    assert!(!frame(0.47).now_shown && frame(0.5).now_shown);

    let length = |p: f32, name: &str| {
        frame(p)
            .pieces
            .iter()
            .find(|piece| piece.name == name)
            .map_or(0, |piece| piece.eighths)
    };
    assert_eq!(
        (length(0.5, "a"), length(0.5, "b"), length(0.5, "c")),
        (80, 80, 0)
    );
    assert_eq!(
        (length(0.75, "a"), length(0.75, "b"), length(0.75, "c")),
        (160, 40, 40)
    );
    assert_eq!(
        (length(1.0, "a"), length(1.0, "b"), length(1.0, "c")),
        (240, 0, 80)
    );
}

#[test]
fn selection_beyond_the_first_page_is_scrolled_into_view() {
    let rows: Vec<BarRow> = (0..10)
        .map(|i| row(&format!("project{i}"), vec![seg("a", RED, 1)], None))
        .collect();
    let mut buf = Buffer::empty(Rect::new(0, 0, 30, 6));
    let mut state = BarsState::new(Some(7));
    let bars = StackedBars {
        rows: &rows,
        scale: Scale::Each,
        progress: 1.0,
        names: false,
        style: STYLE,
    };
    bars.render(buf.area, &mut buf, &mut state);
    assert_eq!(state.page(), 3);
    let labels: Vec<String> = [0, 2, 4].iter().map(|&y| text(&buf, y)).collect();
    assert!(
        labels.iter().any(|l| l.starts_with("project7")),
        "{labels:?}"
    );
    assert!(!labels.iter().any(|l| l.starts_with("project0")));
    let selected_y = [0, 2, 4]
        .into_iter()
        .find(|&y| text(&buf, y).starts_with("project7"))
        .unwrap();
    assert_eq!(buf[(0, selected_y)].bg, STYLE.selected_bg);

    state.selected = Some(1);
    bars.render(buf.area, &mut buf, &mut state);
    assert_eq!(state.offset(), 1);
    assert!(text(&buf, 0).starts_with("project1"));
}

#[test]
fn bars_without_a_selection_or_with_room_below_show_from_the_first_entry() {
    let rows: Vec<BarRow> = (0..10)
        .map(|i| row(&format!("project{i}"), vec![seg("a", RED, 1)], None))
        .collect();
    let bars = |rows| StackedBars {
        rows,
        scale: Scale::Each,
        progress: 1.0,
        names: false,
        style: STYLE,
    };
    let mut buf = Buffer::empty(Rect::new(0, 0, 30, 6));
    let mut state = BarsState::new(Some(7));
    bars(&rows).render(buf.area, &mut buf, &mut state);
    assert_eq!(state.offset(), 5);

    state.selected = None;
    bars(&rows).render(buf.area, &mut buf, &mut state);
    assert_eq!(state.offset(), 0);
    assert!(text(&buf, 0).starts_with("project0"));

    // The last two rows fit together, so the selection keeps neither out of view.
    state.selected = Some(7);
    bars(&rows).render(buf.area, &mut buf, &mut state);
    state.selected = Some(1);
    buf.reset();
    bars(&rows[..2]).render(buf.area, &mut buf, &mut state);
    assert_eq!(state.offset(), 0);
    assert!(text(&buf, 0).starts_with("project0"));
    assert!(text(&buf, 2).starts_with("project1"));
}

fn cover_count(rects: &[Rect], area: Rect) -> Vec<u32> {
    let mut hits = vec![0; usize::from(area.width) * usize::from(area.height)];
    for rect in rects.iter().filter(|r| !r.is_empty()) {
        assert_eq!(rect.intersection(area), *rect, "{rect:?} leaves {area:?}");
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                hits[usize::from(y - area.y) * usize::from(area.width)
                    + usize::from(x - area.x)] += 1;
            }
        }
    }
    hits
}

#[test]
fn squarify_tiles_exactly_and_proportionally_in_input_order() {
    let cases: [(&[u64], Rect); 5] = [
        (&[6, 6, 4, 3, 2, 2, 1], Rect::new(0, 0, 60, 20)),
        (&[1, 50, 3, 20, 7], Rect::new(5, 3, 31, 17)),
        (&[100], Rect::new(2, 2, 9, 4)),
        (&[3, 1], Rect::new(0, 0, 40, 1)),
        (&[10, 0, 8, 6, 5, 4, 3, 2, 2, 1], Rect::new(0, 0, 120, 40)),
    ];
    for (values, area) in cases {
        let rects = squarify(values, area);
        assert_eq!(rects.len(), values.len());
        assert!(
            cover_count(&rects, area).iter().all(|&n| n == 1),
            "{values:?} in {area:?}: {rects:?}"
        );
        let total: u64 = values.iter().sum();
        for (value, rect) in values.iter().zip(&rects) {
            let want = *value as f64 / total as f64 * f64::from(area.area());
            let got = f64::from(rect.area());
            let slack = f64::from(area.width.max(area.height));
            assert!(
                (got - want).abs() <= slack,
                "{value} of {values:?} got {rect:?}, want area {want:.1}"
            );
        }
    }
}

#[test]
fn squarify_treats_cells_as_twice_as_tall_as_wide() {
    let rects = squarify(&[1, 1, 1], Rect::new(0, 0, 30, 30));
    assert_eq!(
        rects,
        [
            Rect::new(0, 0, 30, 10),
            Rect::new(0, 10, 30, 10),
            Rect::new(0, 20, 30, 10)
        ]
    );
    let rects = squarify(&[1, 1], Rect::new(0, 0, 40, 10));
    assert_eq!(rects, [Rect::new(0, 0, 20, 10), Rect::new(20, 0, 20, 10)]);
}

#[test]
fn treemap_labels_tiles_and_frames_the_selection() {
    let node = |label: &str, color, value, selected| TreemapNode {
        label: label.into(),
        value_text: format!("{value} B"),
        color,
        value,
        selected,
    };
    let nodes = [node("left", RED, 1, false), node("right", BLUE, 1, true)];
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 10));
    Treemap {
        nodes: &nodes,
        style: STYLE,
    }
    .render(buf.area, &mut buf);
    assert!(text(&buf, 0).starts_with("left"));
    assert!(text(&buf, 1).starts_with("1 B"));
    assert_eq!(buf[(0, 0)].bg, RED);
    assert_eq!(
        &text(&buf, 0)[text(&buf, 0).find('┏').unwrap()..],
        "┏right━━━━━━━━━━━━━┓"
    );
    assert_eq!(buf[(25, 5)].bg, BLUE);
}

fn area_chart(samples: &[Sample], width: u16, height: u16) -> Buffer {
    area_chart_in(Symbol::Block, samples, width, height)
}

fn area_chart_in(symbol: Symbol, samples: &[Sample], width: u16, height: u16) -> Buffer {
    let layers = [
        Layer {
            name: "a".into(),
            color: RED,
        },
        Layer {
            name: "b".into(),
            color: BLUE,
        },
    ];
    let label = |v: u64| v.to_string();
    let chart = StackedArea {
        layers: &layers,
        samples,
        now: 100,
        y_label: &label,
        x_labels: ("Dec 1", "now"),
        empty_text: "no history",
        style: styled(symbol),
    };
    let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
    chart.render(buf.area, &mut buf);
    buf
}

#[test]
fn area_chart_without_samples_shows_the_empty_text() {
    let buf = area_chart(&[], 20, 5);
    assert_eq!(text(&buf, 2), "     no history     ");
    assert!(
        (0..5)
            .filter(|&y| y != 2)
            .all(|y| text(&buf, y).trim().is_empty())
    );
}

#[test]
fn area_chart_with_one_sample_is_a_flat_band() {
    let buf = area_chart(
        &[Sample {
            time: 40,
            values: vec![2, 2],
        }],
        23,
        5,
    );
    for x in 2..23 {
        let column: Vec<Option<Color>> = (0..4).map(|y| solid(&buf[(x, y)])).collect();
        assert_eq!(
            column,
            [Some(BLUE), Some(BLUE), Some(RED), Some(RED)],
            "column {x}"
        );
    }
    assert!(text(&buf, 0).starts_with("4"));
    assert!(text(&buf, 3).starts_with("0"));
    assert_eq!(text(&buf, 4), "  Dec 1             now");
}

#[test]
fn area_chart_columns_show_the_last_sample_before_them() {
    let samples = [
        Sample {
            time: 0,
            values: vec![4],
        },
        Sample {
            time: 50,
            values: vec![3, 5],
        },
    ];
    let buf = area_chart(&samples, 22, 5);
    let column = |x: u16| (0..4).map(|y| solid(&buf[(x, y)])).collect::<Vec<_>>();
    for x in 2..12 {
        assert_eq!(column(x), [None, None, Some(RED), Some(RED)], "column {x}");
    }
    for x in 12..22 {
        assert_eq!(column(x)[..2], [Some(BLUE), Some(BLUE)], "column {x}");
        assert_eq!(column(x)[3], Some(RED));
        let meet = &buf[(x, 2)];
        assert_eq!(
            (meet.symbol(), meet.fg, meet.bg),
            ("▄", RED, BLUE),
            "column {x}"
        );
    }
}

#[test]
fn meter_fills_by_ratio_along_the_gradient() {
    let render = |ratio| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 1));
        Meter {
            ratio,
            style: STYLE,
        }
        .render(buf.area, &mut buf);
        (0..10).map(|x| buf[(x, 0)].fg).collect::<Vec<_>>()
    };
    assert!(render(0.0).iter().all(|&c| c == INACTIVE));
    let half = render(0.5);
    assert_eq!(half.iter().filter(|&&c| c != INACTIVE).count(), 5);
    assert_eq!(half[0], STYLE.meter[0]);
    let full = render(1.0);
    assert!(full.iter().all(|&c| c != INACTIVE));
    assert_eq!((full[0], full[9]), (STYLE.meter[0], STYLE.meter[2]));
}

#[test]
fn area_chart_in_braille_colours_each_cell_by_its_largest_layer() {
    let samples = [Sample {
        time: 40,
        values: vec![3, 5],
    }];
    let buf = area_chart_in(Symbol::Braille, &samples, 12, 3);
    for x in 2..12 {
        let cells: Vec<(&str, Color)> = (0..2)
            .map(|y| (buf[(x, y)].symbol(), buf[(x, y)].fg))
            .collect();
        assert_eq!(cells, [("⣿", BLUE), ("⣿", RED)], "column {x}");
    }

    let rising = [
        Sample {
            time: 0,
            values: vec![1, 0],
        },
        Sample {
            time: 50,
            values: vec![2, 0],
        },
    ];
    let buf = area_chart_in(Symbol::Braille, &rising, 12, 2);
    assert_eq!(text(&buf, 0), "2 ⣤⣤⣤⣤⣤⣿⣿⣿⣿⣿");
}

#[test]
fn area_chart_in_tty_stays_in_console_glyphs() {
    let samples = [
        Sample {
            time: 0,
            values: vec![1, 1],
        },
        Sample {
            time: 50,
            values: vec![3, 2],
        },
    ];
    let buf = area_chart_in(Symbol::Tty, &samples, 22, 5);
    let plot: String = (0..4)
        .flat_map(|y| (2..22).map(move |x| (x, y)))
        .map(|(x, y)| buf[(x, y)].symbol())
        .collect();
    assert!(plot.chars().all(|c| " ▄█".contains(c)), "{plot}");
    assert!(plot.contains('▄') && plot.contains('█'));
    let column = |x: u16| (0..4).map(|y| buf[(x, y)].fg).collect::<Vec<_>>();
    assert_eq!(column(21), [BLUE, RED, RED, RED]);
}

#[test]
fn graph_fills_up_to_each_value_in_every_symbol() {
    let graph = |symbol, width, height, series: &[f64]| {
        let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
        Graph {
            series,
            max: None,
            style: styled(symbol),
        }
        .render(buf.area, &mut buf);
        buf
    };
    let buf = graph(Symbol::Braille, 2, 2, &[0.0, 0.0, 1.0, 1.0]);
    assert_eq!(text(&buf, 0), " ⣿");
    assert_eq!(text(&buf, 1), " ⣿");
    assert_eq!(buf[(1, 1)].fg, Color::Rgb(100, 200, 0));

    let steps = [1.0, 1.0, 0.5, 0.5];
    assert_eq!(text(&graph(Symbol::Braille, 2, 1, &steps), 0), "⣿⣤");
    assert_eq!(text(&graph(Symbol::Block, 2, 1, &steps), 0), "█▄");
    assert_eq!(text(&graph(Symbol::Tty, 2, 1, &steps), 0), "█▄");
    let low = [1.0, 0.2];
    assert_eq!(text(&graph(Symbol::Block, 2, 1, &low), 0), "█▂");
    assert_eq!(text(&graph(Symbol::Tty, 2, 1, &low), 0), "█ ");
}

#[test]
fn kinds_chart_lists_kinds_by_size_with_their_change() {
    let segments = [seg("cache", BLUE, 1), seg("target", RED, 3)];
    let then = [seg("cache", BLUE, 2), seg("target", RED, 3)];
    let format = |v: u64| format!("{v} B");
    let mut buf = Buffer::empty(Rect::new(0, 0, 40, 7));
    let chart = KindsChart {
        segments: &segments,
        then: Some(&then),
        progress: 1.0,
        names: false,
        format: &format,
        style: STYLE,
    };
    chart.render(buf.area, &mut buf);
    for y in 0..3 {
        assert_eq!(
            (
                glyph_count(&buf, y, "⣿", BLUE),
                glyph_count(&buf, y, "⣿", RED)
            ),
            (8, 24)
        );
    }
    assert_eq!(
        text(&buf, 4).trim_end(),
        format!("■ target{}3 B   75.0%", " ".repeat(15))
    );
    assert_eq!(
        text(&buf, 5),
        format!("■ cache{}1 B   25.0%  -1 B", " ".repeat(16))
    );
    assert_eq!(buf[(36, 5)].fg, SHRINK);
}

#[test]
fn compact_legend_flows_onto_more_lines() {
    let entry = |name: &str| LegendEntry {
        name: name.into(),
        color: RED,
        value_text: String::new(),
        share: 0.0,
        delta: None,
    };
    let entries = [entry("source"), entry("target"), entry("models")];
    let legend = Legend {
        entries: &entries,
        form: LegendForm::Compact,
        style: STYLE,
    };
    assert_eq!(legend.height(18), 2);
    let mut buf = Buffer::empty(Rect::new(0, 0, 18, 2));
    legend.render(buf.area, &mut buf);
    assert_eq!(text(&buf, 0), "■ source  ■ target");
    assert_eq!(text(&buf, 1).trim_end(), "■ models");
}

#[test]
fn widgets_stay_inside_tiny_areas() {
    let segments = [seg("a", RED, 3), seg("b", BLUE, 1)];
    let rows = [changed_row(), row("x", segments.to_vec(), None)];
    let entries = [LegendEntry {
        name: "source".into(),
        color: RED,
        value_text: "3 B".into(),
        share: 0.5,
        delta: Some(("+1 B".into(), true)),
    }];
    let nodes = [TreemapNode {
        label: "a".into(),
        value_text: "1 B".into(),
        color: RED,
        value: 1,
        selected: true,
    }];
    let layers = [Layer {
        name: "a".into(),
        color: RED,
    }];
    let samples = [
        Sample {
            time: 0,
            values: vec![1],
        },
        Sample {
            time: 5,
            values: vec![3],
        },
    ];
    let label = |v: u64| v.to_string();
    let sizes = [(0, 0), (1, 1), (0, 5), (5, 0), (2, 1)];
    let progresses = [0.0, 0.4, 0.75, 1.0];
    for (symbol, _) in SYMBOLS {
        let style = styled(symbol);
        for ((width, height), progress) in sizes
            .into_iter()
            .flat_map(|size| progresses.map(|p| (size, p)))
        {
            let blank = Buffer::filled(Rect::new(0, 0, 7, 7), Cell::new("x"));
            let mut buf = blank.clone();
            let area = Rect::new(3, 3, width, height);
            let mut state = BarsState::new(Some(1));
            StackedBars {
                rows: &rows,
                scale: Scale::Shared,
                progress,
                names: true,
                style,
            }
            .render(area, &mut buf, &mut state);
            KindsChart {
                segments: &segments,
                then: Some(&segments[..1]),
                progress,
                names: true,
                format: &label,
                style,
            }
            .render(area, &mut buf);
            Legend {
                entries: &entries,
                form: LegendForm::Full,
                style,
            }
            .render(area, &mut buf);
            Legend {
                entries: &entries,
                form: LegendForm::Compact,
                style,
            }
            .render(area, &mut buf);
            StackedArea {
                layers: &layers,
                samples: &samples,
                now: 9,
                y_label: &label,
                x_labels: ("a", "b"),
                empty_text: "none",
                style,
            }
            .render(area, &mut buf);
            StackedArea {
                layers: &layers,
                samples: &[],
                now: 9,
                y_label: &label,
                x_labels: ("a", "b"),
                empty_text: "none",
                style,
            }
            .render(area, &mut buf);
            Treemap {
                nodes: &nodes,
                style,
            }
            .render(area, &mut buf);
            Meter { ratio: 0.7, style }.render(area, &mut buf);
            Graph {
                series: &[1.0, 3.0, 2.0],
                max: None,
                style,
            }
            .render(area, &mut buf);
            Graph {
                series: &[],
                max: None,
                style,
            }
            .render(area, &mut buf);
            for (x, y) in (0..7).flat_map(|y| (0..7).map(move |x| (x, y))) {
                if !area.contains((x, y).into()) {
                    assert_eq!(
                        buf[(x, y)],
                        blank[(x, y)],
                        "wrote outside {area:?} at {x},{y} in {symbol:?}"
                    );
                }
            }
        }
    }
}

fn diverging(label: &str, grew: bool, grown: Vec<Segment>, shrunk: Vec<Segment>) -> DivergingRow {
    DivergingRow {
        label: label.into(),
        delta_text: if grew { "+2 B" } else { "-2 B" }.into(),
        grew,
        value_text: "4 B".into(),
        grown,
        shrunk,
    }
}

fn render_diverging(rows: &[DivergingRow], symbol: Symbol, width: u16) -> Buffer {
    let height = 2 * rows.len() as u16;
    let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
    DivergingBars {
        rows,
        style: styled(symbol),
    }
    .render(buf.area, &mut buf, &mut BarsState::new(Some(0)));
    buf
}

/// The colour of each solid cell of row `y`, `None` for the rest.
fn colours(buf: &Buffer, y: u16) -> Vec<Option<Color>> {
    (0..buf.area.width).map(|x| solid(&buf[(x, y)])).collect()
}

fn run(color: Option<Color>, cells: usize) -> Vec<Option<Color>> {
    vec![color; cells]
}

#[test]
fn diverging_bars_start_at_the_left_edge_without_shrinkage() {
    let rows = [
        diverging(
            "a",
            true,
            vec![seg("src", RED, 20), seg("dist", BLUE, 10)],
            vec![],
        ),
        diverging("b", true, vec![seg("src", RED, 15)], vec![]),
    ];
    let buf = render_diverging(&rows, Symbol::Block, 31);
    assert_eq!(buf[(0, 1)].symbol(), "│");
    assert_eq!(
        colours(&buf, 1),
        [run(None, 1), run(Some(RED), 20), run(Some(BLUE), 10)].concat()
    );
    assert_eq!(
        colours(&buf, 3),
        [run(None, 1), run(Some(RED), 15), run(None, 15)].concat()
    );
}

#[test]
fn diverging_bars_put_growth_right_and_shrinkage_left_of_one_shared_axis() {
    let rows = [
        diverging("grower", true, vec![seg("src", RED, 30)], vec![]),
        diverging("shrinker", false, vec![], vec![seg("dist", BLUE, 10)]),
        diverging(
            "both",
            true,
            vec![seg("deps", GREEN, 15)],
            vec![seg("dist", BLUE, 5)],
        ),
    ];
    let buf = render_diverging(&rows, Symbol::Block, 41);
    for y in [1, 3, 5] {
        assert_eq!(buf[(10, y)].symbol(), "│", "row {y}");
    }
    assert_eq!(
        colours(&buf, 1),
        [run(None, 11), run(Some(RED), 30)].concat()
    );
    assert_eq!(
        colours(&buf, 3),
        [run(Some(BLUE), 10), run(None, 31)].concat()
    );
    assert_eq!(
        colours(&buf, 5),
        [
            run(None, 5),
            run(Some(BLUE), 5),
            run(None, 1),
            run(Some(GREEN), 15),
            run(None, 15)
        ]
        .concat()
    );
    let name = text(&buf, 2);
    assert!(name.starts_with("shrinker"), "{name}");
    assert!(name.ends_with("-2 B 4 B"), "{name}");
    let delta_at = name.chars().count() as u16 - "-2 B 4 B".len() as u16;
    assert_eq!(buf[(delta_at, 2)].fg, SHRINK);
    assert_eq!(buf[(delta_at + 5, 2)].fg, INACTIVE);
    assert_eq!(buf[(delta_at, 0)].fg, GROW);
    assert_eq!(buf[(0, 0)].bg, STYLE.selected_bg);
    assert_ne!(buf[(0, 2)].bg, STYLE.selected_bg);
}

#[test]
fn diverging_bars_grow_leftward_in_every_symbol() {
    for (symbol, full) in SYMBOLS {
        let rows = [diverging("a", false, vec![], vec![seg("dist", BLUE, 4)])];
        let buf = render_diverging(&rows, symbol, 11);
        assert_eq!(buf[(10, 1)].symbol(), "│", "{symbol:?}");
        assert_eq!(glyph_count(&buf, 1, full, BLUE), 10, "{symbol:?}");
    }
}
