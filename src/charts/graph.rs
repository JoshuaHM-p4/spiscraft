use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::{ChartStyle, clip, gradient};

/// A btop meter: a row of cells filled for `ratio` from 0 to 1, coloured
/// along the meter gradient by position, over a dim track.
#[derive(Clone, Copy, Debug)]
pub struct Meter {
    pub ratio: f64,
    pub style: ChartStyle,
}

impl Widget for Meter {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = clip(area, buf);
        if area.is_empty() {
            return;
        }
        let ratio = if self.ratio.is_nan() {
            0.0
        } else {
            self.ratio.clamp(0.0, 1.0)
        };
        let filled = (ratio * f64::from(area.width)).round() as u16;
        let last = f64::from(area.width.saturating_sub(1).max(1));
        for c in 0..area.width {
            let color = if c < filled {
                gradient(self.style.meter, f64::from(c) / last)
            } else {
                self.style.inactive
            };
            buf[(area.x + c, area.y)].set_symbol("■").set_fg(color);
        }
    }
}

/// An area graph of a series in braille dots, two across and four up per
/// cell, coloured by height along the meter gradient.
#[derive(Clone, Copy, Debug)]
pub struct BrailleGraph<'a> {
    pub series: &'a [f64],
    /// The value at the top edge; the series maximum when `None`.
    pub max: Option<f64>,
    pub style: ChartStyle,
}

/// Dot bits of the left and right braille columns, bottom dot first.
const DOTS: [[u8; 4]; 2] = [[0x40, 0x04, 0x02, 0x01], [0x80, 0x20, 0x10, 0x08]];

impl BrailleGraph<'_> {
    /// `count` points across the series: the largest value of each bucket
    /// when shrinking, a linear blend between neighbours when stretching.
    fn resample(&self, count: usize) -> Vec<f64> {
        let series = self.series;
        let n = series.len();
        let clean = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
        (0..count)
            .map(|j| {
                if n >= count {
                    let bucket = &series[j * n / count..(j + 1) * n / count];
                    return bucket.iter().copied().map(clean).fold(0.0, f64::max);
                }
                let at = j as f64 * (n - 1) as f64 / (count - 1) as f64;
                let (i, t) = (at.floor() as usize, at.fract());
                let next = series[(i + 1).min(n - 1)];
                clean(series[i]) * (1.0 - t) + clean(next) * t
            })
            .collect()
    }
}

impl Widget for BrailleGraph<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = clip(area, buf);
        if area.is_empty() || self.series.is_empty() {
            return;
        }
        let points = self.resample(usize::from(area.width) * 2);
        let max = self
            .max
            .unwrap_or_else(|| points.iter().copied().fold(0.0, f64::max));
        if max.is_nan() || max <= 0.0 {
            return;
        }
        let dots = f64::from(area.height) * 4.0;
        let heights: Vec<u32> = points
            .iter()
            .map(|v| (v / max * dots).round().clamp(0.0, dots) as u32)
            .collect();
        for r in 0..area.height {
            let y = area.bottom() - 1 - r;
            let color = gradient(
                self.style.meter,
                (f64::from(r) + 0.5) / f64::from(area.height),
            );
            for c in 0..area.width {
                let mut bits = 0u8;
                for (side, column) in DOTS.iter().enumerate() {
                    let up = heights[usize::from(c) * 2 + side]
                        .saturating_sub(u32::from(r) * 4)
                        .min(4);
                    bits |= column[..up as usize].iter().fold(0, |acc, bit| acc | bit);
                }
                if bits > 0 {
                    let symbol = char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ');
                    buf[(area.x + c, y)].set_char(symbol).set_fg(color);
                }
            }
        }
    }
}
