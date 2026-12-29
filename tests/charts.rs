use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::{StatefulWidget, Widget};

use spiscraft::charts::{
    BarRow, BarsState, BrailleGraph, ChartStyle, KindsChart, Layer, Legend, LegendEntry,
    LegendForm, Meter, Sample, Scale, Segment, StackedArea, StackedBars, Then, Treemap,
    TreemapNode, bar_frame, squarify,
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
};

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

fn solid_count(buf: &Buffer, y: u16, color: Color) -> usize {
    (0..buf.area.width)
        .filter(|&x| solid(&buf[(x, y)]) == Some(color))
        .count()
}

fn text(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width).map(|x| buf[(x, y)].symbol()).collect()
}

fn render_bars(rows: &[BarRow], scale: Scale, progress: f32, width: u16, height: u16) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, width, height));
    let bars = StackedBars {
        rows,
        scale,
        progress,
        style: STYLE,
    };
    bars.render(buf.area, &mut buf, &mut BarsState::default());
    buf
}

#[test]
fn bar_lengths_follow_values() {
    let rows = [row(
        "app",
        vec![seg("src", RED, 3), seg("target", BLUE, 1)],
        None,
    )];
    let buf = render_bars(&rows, Scale::Each, 1.0, 40, 2);
    assert_eq!(solid_count(&buf, 1, RED), 30);
    assert_eq!(solid_count(&buf, 1, BLUE), 10);
    assert!(text(&buf, 0).starts_with("app"));
    assert!(text(&buf, 0).ends_with("4 B"));
}

#[test]
fn shared_scale_measures_against_the_largest_row() {
    let rows = [
        row("big", vec![seg("a", RED, 4)], None),
        row("small", vec![seg("a", BLUE, 2)], None),
    ];
    let each = render_bars(&rows, Scale::Each, 1.0, 40, 4);
    let shared = render_bars(&rows, Scale::Shared, 1.0, 40, 4);
    assert_eq!(solid_count(&each, 1, RED), 40);
    assert_eq!(solid_count(&each, 3, BLUE), 40);
    assert_eq!(solid_count(&shared, 1, RED), 40);
    assert_eq!(solid_count(&shared, 3, BLUE), 20);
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
    let buf = render_bars(&[changed_row()], Scale::Each, 0.0, 40, 3);
    assert_eq!(solid_count(&buf, 1, INACTIVE), 20);
    for color in [RED, GREEN, BLUE] {
        assert_eq!(solid_count(&buf, 1, color), 0);
    }
    let header = text(&buf, 0);
    assert!(header.trim_end().ends_with("2 B"), "{header}");
    assert!(!header.contains("4 B") && !header.contains("+2 B"));
    let value_x = header.find("2 B").unwrap() as u16;
    assert_eq!(buf[(value_x, 0)].fg, INACTIVE);
    assert_eq!(text(&buf, 2).trim_end(), "Dec 29 13:32:10");
}

#[test]
fn changed_row_settles_on_now_lengths_in_colour() {
    let buf = render_bars(&[changed_row()], Scale::Each, 1.0, 40, 3);
    assert_eq!(solid_count(&buf, 1, RED), 30);
    assert_eq!(solid_count(&buf, 1, GREEN), 10);
    assert_eq!(solid_count(&buf, 1, BLUE), 0, "a kind only in then is gone");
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
    let buf = render_bars(&[changed_row()], Scale::Each, 1.0, 40, 3);
    let marker = &buf[(20, 1)];
    assert_eq!(marker.symbol(), "▏");
    assert_eq!(marker.fg, GROW);
}

#[test]
fn a_name_under_the_growth_marker_moves_past_it_or_gives_way() {
    let grown_from = |old: u64| {
        let rows = [row(
            "scratch",
            vec![seg("large file", GREEN, 18), seg("other", BLUE, 2)],
            Some(then(vec![seg("large file", GREEN, old)])),
        )];
        let buf = render_bars(&rows, Scale::Each, 1.0, 20, 3);
        (text(&buf, 1), buf)
    };

    let (bar, buf) = grown_from(3);
    assert_eq!(bar, "   ▏large file      ");
    assert_eq!(buf[(3, 1)].fg, GROW);

    let (bar, buf) = grown_from(8);
    assert_eq!(bar, "        ▏           ");
    assert_eq!(buf[(8, 1)].fg, GROW);
}

#[test]
fn shrunk_row_hatches_what_it_left() {
    let mut shrunk = then(vec![seg("a", RED, 4)]);
    shrunk.grew = false;
    let rows = [row("app", vec![seg("a", RED, 1)], Some(shrunk))];
    let buf = render_bars(&rows, Scale::Each, 1.0, 40, 3);
    assert_eq!(solid_count(&buf, 1, RED), 10);
    let hatched: Vec<u16> = (0..40).filter(|&x| buf[(x, 1)].fg == SHRINK).collect();
    assert_eq!(hatched, (10..40).collect::<Vec<_>>());
    assert!(hatched.iter().all(|&x| buf[(x, 1)].symbol() == "╱"));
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
        style: STYLE,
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
fn braille_graph_fills_up_to_each_value() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 2, 2));
    BrailleGraph {
        series: &[0.0, 0.0, 1.0, 1.0],
        max: None,
        style: STYLE,
    }
    .render(buf.area, &mut buf);
    assert_eq!(text(&buf, 0), " ⣿");
    assert_eq!(text(&buf, 1), " ⣿");
    assert_eq!(buf[(1, 1)].fg, Color::Rgb(100, 200, 0));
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
        format: &format,
        style: STYLE,
    };
    chart.render(buf.area, &mut buf);
    for y in 0..3 {
        assert_eq!(
            (solid_count(&buf, y, BLUE), solid_count(&buf, y, RED)),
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
    for (width, height) in [(0, 0), (1, 1), (0, 5), (5, 0), (2, 1)] {
        for progress in [0.0, 0.4, 0.75, 1.0] {
            let blank = Buffer::filled(Rect::new(0, 0, 7, 7), Cell::new("x"));
            let mut buf = blank.clone();
            let area = Rect::new(3, 3, width, height);
            let mut state = BarsState::new(Some(1));
            StackedBars {
                rows: &rows,
                scale: Scale::Shared,
                progress,
                style: STYLE,
            }
            .render(area, &mut buf, &mut state);
            KindsChart {
                segments: &segments,
                then: Some(&segments[..1]),
                progress,
                format: &label,
                style: STYLE,
            }
            .render(area, &mut buf);
            Legend {
                entries: &entries,
                form: LegendForm::Full,
                style: STYLE,
            }
            .render(area, &mut buf);
            Legend {
                entries: &entries,
                form: LegendForm::Compact,
                style: STYLE,
            }
            .render(area, &mut buf);
            StackedArea {
                layers: &layers,
                samples: &samples,
                now: 9,
                y_label: &label,
                x_labels: ("a", "b"),
                empty_text: "none",
                style: STYLE,
            }
            .render(area, &mut buf);
            StackedArea {
                layers: &layers,
                samples: &[],
                now: 9,
                y_label: &label,
                x_labels: ("a", "b"),
                empty_text: "none",
                style: STYLE,
            }
            .render(area, &mut buf);
            Treemap {
                nodes: &nodes,
                style: STYLE,
            }
            .render(area, &mut buf);
            Meter {
                ratio: 0.7,
                style: STYLE,
            }
            .render(area, &mut buf);
            BrailleGraph {
                series: &[1.0, 3.0, 2.0],
                max: None,
                style: STYLE,
            }
            .render(area, &mut buf);
            BrailleGraph {
                series: &[],
                max: None,
                style: STYLE,
            }
            .render(area, &mut buf);
            for (x, y) in (0..7).flat_map(|y| (0..7).map(move |x| (x, y))) {
                if !area.contains((x, y).into()) {
                    assert_eq!(
                        buf[(x, y)],
                        blank[(x, y)],
                        "wrote outside {area:?} at {x},{y}"
                    );
                }
            }
        }
    }
}
