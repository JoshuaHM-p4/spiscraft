use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::Widget;

use super::{ChartStyle, clip, contrast, put, rgb};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreemapNode {
    pub label: String,
    pub value_text: String,
    pub color: Color,
    pub value: u64,
    pub selected: bool,
}

/// A cell is about twice as tall as it is wide.
const CELL_ASPECT: f64 = 2.0;

/// Splits `area` into one rectangle per value, in input order, with areas
/// proportional to the values. The rectangles tile the area without gap or
/// overlap when any value is positive. A value too small for a cell may get
/// an empty rectangle.
pub fn squarify(values: &[u64], area: Rect) -> Vec<Rect> {
    let mut out = vec![Rect::new(area.x, area.y, 0, 0); values.len()];
    let mut order: Vec<usize> = (0..values.len()).filter(|&i| values[i] > 0).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(values[i]));
    let mut rest = area;
    let mut remaining: f64 = order.iter().map(|&i| values[i] as f64).sum();
    let mut next = 0;
    while next < order.len() && !rest.is_empty() {
        let (width, height) = (f64::from(rest.width), f64::from(rest.height) * CELL_ASPECT);
        let column = width >= height;
        let side = if column { height } else { width };
        let per_value = width * height / remaining;
        let worst = |row: &[usize]| {
            let sum: f64 = row.iter().map(|&i| values[i] as f64).sum();
            let thickness = sum * per_value / side;
            row.iter()
                .map(|&i| {
                    let length = values[i] as f64 * per_value / thickness;
                    (length / thickness).max(thickness / length)
                })
                .fold(0.0, f64::max)
        };
        let mut end = next + 1;
        while end < order.len() && worst(&order[next..=end]) <= worst(&order[next..end]) {
            end += 1;
        }
        let row = &order[next..end];
        let sum: f64 = row.iter().map(|&i| values[i] as f64).sum();
        let across = if column { rest.width } else { rest.height };
        let along = if column { rest.height } else { rest.width };
        let thickness = if end == order.len() {
            across
        } else {
            ((sum / remaining * f64::from(across)).round() as u16).min(across)
        };
        let mut done = 0.0;
        let mut start = 0;
        for &i in row {
            done += values[i] as f64;
            let stop = ((done / sum * f64::from(along)).round() as u16).min(along);
            out[i] = if column {
                Rect::new(rest.x, rest.y + start, thickness, stop - start)
            } else {
                Rect::new(rest.x + start, rest.y, stop - start, thickness)
            };
            start = stop;
        }
        rest = if column {
            Rect::new(
                rest.x + thickness,
                rest.y,
                rest.width - thickness,
                rest.height,
            )
        } else {
            Rect::new(
                rest.x,
                rest.y + thickness,
                rest.width,
                rest.height - thickness,
            )
        };
        remaining -= sum;
        next = end;
    }
    out
}

/// Tiles sized by value, each filled with its colour and labelled inside.
#[derive(Clone, Copy, Debug)]
pub struct Treemap<'a> {
    pub nodes: &'a [TreemapNode],
    pub style: ChartStyle,
}

/// A darker shade of `color` for the line between tiles.
fn edge(color: Color) -> Color {
    match (color, rgb(color)) {
        (Color::Rgb(..), Some((r, g, b))) => Color::Rgb(r / 3, g / 3, b / 3),
        _ if contrast(color) == Color::Black => Color::DarkGray,
        _ => Color::Black,
    }
}

impl Treemap<'_> {
    /// The tile of each node in `area`, in node order.
    pub fn tiles(&self, area: Rect) -> Vec<Rect> {
        let values: Vec<u64> = self.nodes.iter().map(|n| n.value).collect();
        squarify(&values, area)
    }
}

impl Widget for Treemap<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = clip(area, buf);
        if area.is_empty() {
            return;
        }
        for (node, tile) in self.nodes.iter().zip(self.tiles(area)) {
            if tile.is_empty() {
                continue;
            }
            let text = Style::new().fg(contrast(node.color)).bg(node.color);
            buf.set_style(tile, Style::new().bg(node.color));
            for y in tile.top()..tile.bottom() {
                for x in tile.left()..tile.right() {
                    buf[(x, y)].set_symbol(" ");
                }
            }
            if node.selected && tile.width >= 2 && tile.height >= 2 {
                draw_frame(buf, tile, text.add_modifier(Modifier::BOLD));
                let inner = tile.width - 2;
                put(
                    buf,
                    tile.x + 1,
                    tile.y,
                    &node.label,
                    inner,
                    text.add_modifier(Modifier::BOLD),
                );
                if tile.height >= 3 {
                    put(buf, tile.x + 1, tile.y + 1, &node.value_text, inner, text);
                }
                continue;
            }
            let right_edge = tile.right() < area.right();
            let bottom_edge = tile.bottom() < area.bottom() && tile.height >= 2;
            let line = Style::new().fg(edge(node.color));
            if bottom_edge {
                for x in tile.left()..tile.right() {
                    buf[(x, tile.bottom() - 1)].set_symbol("▁").set_style(line);
                }
            }
            if right_edge {
                for y in tile.top()..tile.bottom() {
                    buf[(tile.right() - 1, y)].set_symbol("▕").set_style(line);
                }
            }
            let inner = tile.width - u16::from(right_edge && tile.width >= 2);
            let label = if node.selected {
                text.add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                text.add_modifier(Modifier::BOLD)
            };
            put(buf, tile.x, tile.y, &node.label, inner, label);
            if tile.height - u16::from(bottom_edge) >= 2 {
                put(buf, tile.x, tile.y + 1, &node.value_text, inner, text);
            }
        }
    }
}

fn draw_frame(buf: &mut Buffer, tile: Rect, style: Style) {
    let (left, right, top, bottom) = (tile.left(), tile.right() - 1, tile.top(), tile.bottom() - 1);
    for x in left..=right {
        buf[(x, top)].set_symbol("━").set_style(style);
        buf[(x, bottom)].set_symbol("━").set_style(style);
    }
    for y in top..=bottom {
        buf[(left, y)].set_symbol("┃").set_style(style);
        buf[(right, y)].set_symbol("┃").set_style(style);
    }
    buf[(left, top)].set_symbol("┏");
    buf[(right, top)].set_symbol("┓");
    buf[(left, bottom)].set_symbol("┗");
    buf[(right, bottom)].set_symbol("┛");
}
