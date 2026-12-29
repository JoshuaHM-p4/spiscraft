use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::StatefulWidget;

use super::bars::{Toward, draw_track, entry_areas, fill_bar, layout, scroll};
use super::{BarPiece, BarsState, ChartStyle, Segment, clip, put, text_width};

/// One entry of a [`DivergingBars`]: what grew and what shrank since a baseline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DivergingRow {
    pub label: String,
    /// The signed change, such as `+1.20 GiB`.
    pub delta_text: String,
    /// Whether the entry grew overall.
    pub grew: bool,
    /// The size now.
    pub value_text: String,
    /// What grew, stacked rightward from the axis in this order.
    pub grown: Vec<Segment>,
    /// What shrank, stacked leftward from the axis in this order.
    pub shrunk: Vec<Segment>,
}

/// One entry per row: its label, its change and its size now, then a bar that diverges from
/// an axis all rows share: what grew stacks to the right of it and what shrank to the left,
/// on one scale. The axis sits where the largest shrinkage and the largest growth both fit,
/// so without shrinkage it is at the left edge.
#[derive(Clone, Copy, Debug)]
pub struct DivergingBars<'a> {
    pub rows: &'a [DivergingRow],
    pub style: ChartStyle,
}

const ROW_HEIGHT: u16 = 2;
const AXIS: &str = "│";

fn total(segments: &[Segment]) -> u64 {
    segments.iter().map(|s| s.value).sum()
}

/// `segments` laid out over `cells` cells where `full` fills them.
fn pieces(segments: &[Segment], full: u64, cells: u16) -> Vec<BarPiece<'_>> {
    let items = segments
        .iter()
        .map(|s| (s.name.as_str(), s.color, s.value as f64));
    layout(items, full, u32::from(cells) * 8)
}

impl DivergingBars<'_> {
    /// The largest total shrinkage and growth of any row.
    fn extremes(&self) -> (u64, u64) {
        let largest = |side: fn(&DivergingRow) -> &[Segment]| {
            self.rows.iter().map(|r| total(side(r))).max().unwrap_or(0)
        };
        (largest(|r| &r.shrunk), largest(|r| &r.grown))
    }

    /// The cells left of the axis in a bar `width` cells wide. Each side that has bytes keeps
    /// at least one cell.
    fn axis(&self, width: u16) -> u16 {
        let cells = width.saturating_sub(1);
        match self.extremes() {
            (0, _) => 0,
            (_, 0) => cells,
            (shrunk, grown) => {
                let sum = u128::from(shrunk) + u128::from(grown);
                let left = ((u128::from(cells) * u128::from(shrunk) + sum / 2) / sum) as u16;
                if cells >= 2 {
                    left.clamp(1, cells - 1)
                } else {
                    left
                }
            }
        }
    }

    /// Where each entry shown in `area` was drawn by the last render with `state`, by index.
    pub fn areas(&self, area: Rect, state: &BarsState) -> Vec<(usize, Rect)> {
        entry_areas(&vec![ROW_HEIGHT; self.rows.len()], area, state)
    }

    fn render_entry(&self, row: &DivergingRow, selected: bool, lines: Rect, buf: &mut Buffer) {
        let style = &self.style;
        let (x, y, width) = (lines.x, lines.y, lines.width);
        let base = if selected {
            Style::new()
                .fg(style.selected_fg)
                .bg(style.selected_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(style.title)
        };
        if selected {
            buf.set_style(Rect::new(x, y, width, 1), base);
        }
        let change = if row.grew { style.grow } else { style.shrink };
        let value = if selected {
            base
        } else {
            base.fg(style.inactive)
        };
        let right = (text_width(&row.delta_text) + 1 + text_width(&row.value_text)).min(width);
        put(buf, x, y, &row.label, width.saturating_sub(right + 1), base);
        let mut at = x + width - right;
        at = put(buf, at, y, &row.delta_text, x + width - at, base.fg(change));
        at = put(buf, at, y, " ", x + width - at, base);
        put(buf, at, y, &row.value_text, x + width - at, value);
        if lines.height < 2 {
            return;
        }
        let bar_y = y + 1;
        let left = self.axis(width);
        let (most_shrunk, most_grown) = self.extremes();
        if left > 0 {
            let area = Rect::new(x, bar_y, left, 1);
            draw_track(buf, area, style);
            let shrunk = pieces(&row.shrunk, most_shrunk, left);
            fill_bar(buf, &shrunk, area, style, Toward::Left);
        }
        if left < width {
            buf[(x + left, bar_y)].set_symbol(AXIS).set_fg(style.fg);
        }
        let right = width.saturating_sub(left + 1);
        if right > 0 {
            let area = Rect::new(x + left + 1, bar_y, right, 1);
            draw_track(buf, area, style);
            let grown = pieces(&row.grown, most_grown, right);
            fill_bar(buf, &grown, area, style, Toward::Right);
        }
    }
}

impl StatefulWidget for DivergingBars<'_> {
    type State = BarsState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut BarsState) {
        let area = clip(area, buf);
        let heights = vec![ROW_HEIGHT; self.rows.len()];
        scroll(state, &heights, area.height);
        for (index, lines) in entry_areas(&heights, area, state) {
            self.render_entry(&self.rows[index], state.selected == Some(index), lines, buf);
        }
    }
}
