use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use super::{ChartStyle, LOWER_EIGHTHS, clip, put, put_centred, text_width};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub name: String,
    pub color: Color,
}

/// The value of each layer at `time`, in the order of the layers. Missing
/// values count as zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sample {
    pub time: i64,
    pub values: Vec<u64>,
}

/// Sizes over time, stacked bottom to top in layer order.
#[derive(Clone, Copy)]
pub struct StackedArea<'a> {
    pub layers: &'a [Layer],
    /// In ascending time order.
    pub samples: &'a [Sample],
    /// The time at the right edge.
    pub now: i64,
    pub y_label: &'a dyn Fn(u64) -> String,
    /// Labels under the left and right edges.
    pub x_labels: (&'a str, &'a str),
    pub empty_text: &'a str,
    pub style: ChartStyle,
}

impl StackedArea<'_> {
    fn total(&self, sample: &Sample) -> u64 {
        sample.values.iter().take(self.layers.len()).sum()
    }

    fn sample_at(&self, time: i64) -> &Sample {
        let after = self.samples.partition_point(|s| s.time <= time);
        &self.samples[after.saturating_sub(1)]
    }

    fn draw_column(&self, sample: &Sample, max: u64, x: u16, plot: Rect, buf: &mut Buffer) {
        let scale = f64::from(plot.height) * 8.0 / max as f64;
        let mut sum = 0;
        let tops: Vec<u32> = (0..self.layers.len())
            .map(|k| {
                sum += sample.values.get(k).copied().unwrap_or(0);
                (sum as f64 * scale).round() as u32
            })
            .collect();
        let layer_at = |pos: u32| tops.iter().position(|&top| top > pos);
        for r in 0..plot.height {
            let bottom = u32::from(r) * 8;
            let Some(lower) = layer_at(bottom) else { break };
            let filled = tops[lower].min(bottom + 8) - bottom;
            let cell = &mut buf[(x, plot.bottom() - 1 - r)];
            if filled == 8 {
                cell.set_symbol(" ").set_bg(self.layers[lower].color);
            } else {
                cell.set_symbol(LOWER_EIGHTHS[filled as usize])
                    .set_fg(self.layers[lower].color);
                if let Some(upper) = layer_at(bottom + 7) {
                    cell.set_bg(self.layers[upper].color);
                }
            }
        }
    }
}

impl Widget for StackedArea<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = clip(area, buf);
        if area.is_empty() {
            return;
        }
        let dim = Style::new().fg(self.style.inactive);
        let (Some(first), false) = (self.samples.first(), self.layers.is_empty()) else {
            put_centred(buf, area, area.y + area.height / 2, self.empty_text, dim);
            return;
        };
        let max = self
            .samples
            .iter()
            .map(|s| self.total(s))
            .max()
            .unwrap_or(0);
        let plot_height = if area.height >= 2 {
            area.height - 1
        } else {
            area.height
        };
        let mut labels = vec![(0, (self.y_label)(max))];
        if plot_height >= 2 {
            labels.push((plot_height - 1, (self.y_label)(0)));
        }
        if plot_height >= 5 {
            let row = plot_height / 2;
            let value =
                (max as f64 * f64::from(plot_height - row) / f64::from(plot_height)).round() as u64;
            labels.push((row, (self.y_label)(value)));
        }
        let mut label_width = labels.iter().map(|(_, l)| text_width(l)).max().unwrap_or(0) + 1;
        if label_width >= area.width {
            label_width = 0;
        }
        for (row, label) in labels.iter().filter(|_| label_width > 0) {
            let pad = label_width - 1 - text_width(label);
            put(
                buf,
                area.x + pad,
                area.y + row,
                label,
                label_width - 1 - pad,
                dim,
            );
        }
        let plot = Rect::new(
            area.x + label_width,
            area.y,
            area.width - label_width,
            plot_height,
        );
        if plot_height < area.height {
            let (start, end) = self.x_labels;
            let y = plot.bottom();
            let end_width = text_width(end).min(plot.width);
            let end_x = plot.right() - end_width;
            put(buf, end_x, y, end, end_width, dim);
            if text_width(start) < end_x - plot.x {
                put(buf, plot.x, y, start, end_x - plot.x, dim);
            }
        }
        if max == 0 {
            return;
        }
        let span = self.now.saturating_sub(first.time).max(0) as f64;
        for c in 0..plot.width {
            let time = if plot.width > 1 {
                first.time.saturating_add((span * f64::from(c) / f64::from(plot.width - 1)).round() as i64)
            } else {
                first.time.max(self.now)
            };
            self.draw_column(self.sample_at(time), max, plot.x + c, plot, buf);
        }
    }
}
