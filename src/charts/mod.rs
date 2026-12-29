//! Chart widgets drawn in the style of btop: thin lines, block and braille
//! graphs, dense rows and colour that carries meaning. They take plain data
//! and colours and know nothing about scans, config or themes.

mod area;
mod bars;
mod diverging;
mod graph;
mod kinds;
mod legend;
mod symbol;
mod treemap;

pub use area::{Layer, Sample, StackedArea};
pub use bars::{
    BarFrame, BarPiece, BarRow, BarsState, Ghost, Scale, StackedBars, Then, bar_frame, draw_bar,
    fade,
};
pub use diverging::{DivergingBars, DivergingRow};
pub use graph::{Graph, Meter};
pub use kinds::KindsChart;
pub use legend::{Legend, LegendEntry, LegendForm};
pub use symbol::Symbol;
pub use treemap::{Treemap, TreemapNode, squarify};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Span;

/// The colours and symbol shared by every chart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartStyle {
    pub fg: Color,
    pub inactive: Color,
    pub title: Color,
    pub selected_bg: Color,
    pub selected_fg: Color,
    pub grow: Color,
    pub shrink: Color,
    pub meter: [Color; 3],
    pub symbol: Symbol,
}

/// One coloured part of a stacked bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub name: String,
    pub color: Color,
    pub value: u64,
}

/// Left-aligned blocks filling 1 to 8 eighths of a cell, indexed by eighths.
const LEFT_EIGHTHS: [&str; 9] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉", "█"];
/// Bottom-aligned blocks filling 1 to 8 eighths of a cell, indexed by eighths.
const LOWER_EIGHTHS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

fn clip(area: Rect, buf: &Buffer) -> Rect {
    area.intersection(*buf.area())
}

/// Display width, capped far above any terminal so that sums of a few widths
/// fit in a `u16`.
fn text_width(text: &str) -> u16 {
    const CAP: u16 = u16::MAX / 8;
    u16::try_from(Span::raw(text).width()).map_or(CAP, |w| w.min(CAP))
}

/// Writes `text` from `x`, clipped to `max` cells, and returns the x after it.
fn put(buf: &mut Buffer, x: u16, y: u16, text: &str, max: u16, style: Style) -> u16 {
    if max == 0 {
        return x;
    }
    buf.set_stringn(x, y, text, usize::from(max), style).0
}

/// Writes `text` centred in one row of `area`.
fn put_centred(buf: &mut Buffer, area: Rect, y: u16, text: &str, style: Style) {
    let width = text_width(text).min(area.width);
    put(
        buf,
        area.x + (area.width - width) / 2,
        y,
        text,
        area.width,
        style,
    );
}

fn clamp_progress(progress: f32) -> f32 {
    if progress.is_nan() {
        1.0
    } else {
        progress.clamp(0.0, 1.0)
    }
}

/// Mixes two colours: linearly when both are RGB, otherwise a switch at the
/// halfway point.
fn blend(from: Color, to: Color, t: f32) -> Color {
    match (from, to) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let mix =
                |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
            Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
        }
        _ if t < 0.5 => from,
        _ => to,
    }
}

/// The meter colour at `t` from 0 (start) to 1 (end).
fn gradient(colors: [Color; 3], t: f64) -> Color {
    let t = t.clamp(0.0, 1.0) as f32;
    if t < 0.5 {
        blend(colors[0], colors[1], t * 2.0)
    } else {
        blend(colors[1], colors[2], (t - 0.5) * 2.0)
    }
}

/// Approximate RGB of a colour, using xterm's defaults for the ANSI ones.
fn rgb(color: Color) -> Option<(u8, u8, u8)> {
    const ANSI: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (205, 0, 0),
        (0, 205, 0),
        (205, 205, 0),
        (0, 0, 238),
        (205, 0, 205),
        (0, 205, 205),
        (229, 229, 229),
        (127, 127, 127),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (92, 92, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let index = match color {
        Color::Rgb(r, g, b) => return Some((r, g, b)),
        Color::Reset => return None,
        Color::Black => 0,
        Color::Red => 1,
        Color::Green => 2,
        Color::Yellow => 3,
        Color::Blue => 4,
        Color::Magenta => 5,
        Color::Cyan => 6,
        Color::Gray => 7,
        Color::DarkGray => 8,
        Color::LightRed => 9,
        Color::LightGreen => 10,
        Color::LightYellow => 11,
        Color::LightBlue => 12,
        Color::LightMagenta => 13,
        Color::LightCyan => 14,
        Color::White => 15,
        Color::Indexed(i) => i,
    };
    Some(match index {
        0..=15 => ANSI[usize::from(index)],
        16..=231 => {
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            let i = index - 16;
            (level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (index - 232) * 10;
            (v, v, v)
        }
    })
}

/// Black or white, whichever reads better on `background`.
fn contrast(background: Color) -> Color {
    match rgb(background) {
        Some((r, g, b))
            if 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) > 140.0 =>
        {
            Color::Black
        }
        _ => Color::White,
    }
}
