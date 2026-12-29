use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use super::{ChartStyle, clip, put, put_centred, text_width};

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

    /// The top of each layer of `sample`, stacked, in graph levels.
    fn tops(&self, sample: &Sample, scale: f64) -> Vec<u32> {
        let mut sum = 0;
        (0..self.layers.len())
            .map(|k| {
                sum += sample.values.get(k).copied().unwrap_or(0);
                (sum as f64 * scale).round() as u32
            })
            .collect()
    }

    /// Draws the cell whose levels start at `bottom`, from the layer tops of each of its
    /// point columns. Where the symbol shares cells, the lowest layer in the cell is the
    /// glyph and the layer at its top the background. Otherwise the cell takes the colour
    /// of the layer that covers most of it.
    fn draw_cell(&self, columns: &[Vec<u32>], bottom: u32, cell: &mut Cell) {
        let symbol = self.style.symbol;
        let levels = symbol.grid().1;
        if symbol.shares_cells() {
            let tops = &columns[0];
            let layer_at = |pos: u32| tops.iter().position(|&top| top > pos);
            let Some(lower) = layer_at(bottom) else {
                return;
            };
            let filled = tops[lower].min(bottom + levels) - bottom;
            cell.set_char(symbol.graph_cell([filled, 0]))
                .set_fg(self.layers[lower].color);
            if let Some(upper) = layer_at(bottom + levels - 1).filter(|_| filled < levels) {
                cell.set_bg(self.layers[upper].color);
            }
            return;
        }
        let cover = |k: usize| -> u32 {
            let top = bottom + levels;
            columns
                .iter()
                .map(|tops| {
                    let below = if k == 0 { 0 } else { tops[k - 1] };
                    tops[k].min(top).saturating_sub(below.max(bottom))
                })
                .sum()
        };
        let most = (0..self.layers.len())
            .map(|k| (cover(k), k))
            .filter(|&(covered, _)| covered > 0)
            .max_by_key(|&(covered, k)| (covered, std::cmp::Reverse(k)));
        let Some((_, k)) = most else {
            return;
        };
        let mut up = [0; 2];
        for (side, tops) in columns.iter().enumerate() {
            let top = tops.last().copied().unwrap_or(0);
            up[side] = top.saturating_sub(bottom).min(levels);
        }
        cell.set_char(symbol.graph_cell(up))
            .set_fg(self.layers[k].color);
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
        let (across, levels) = self.style.symbol.grid();
        let points = usize::from(plot.width) * across;
        let scale = f64::from(plot.height) * f64::from(levels) / max as f64;
        let span = self.now.saturating_sub(first.time).max(0) as f64;
        let tops: Vec<Vec<u32>> = (0..points)
            .map(|j| {
                let time = if points > 1 {
                    let at = span * j as f64 / (points - 1) as f64;
                    first.time.saturating_add(at.round() as i64)
                } else {
                    first.time.max(self.now)
                };
                self.tops(self.sample_at(time), scale)
            })
            .collect();
        for (c, columns) in tops.chunks(across).enumerate() {
            for r in 0..plot.height {
                let cell = &mut buf[(plot.x + c as u16, plot.bottom() - 1 - r)];
                self.draw_cell(columns, u32::from(r) * levels, cell);
            }
        }
    }
}
