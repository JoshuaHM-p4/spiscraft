use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::bars::draw_bar;
use super::{ChartStyle, Legend, LegendEntry, LegendForm, Segment, bar_frame, clip};

const BAR_HEIGHT: u16 = 3;

/// What kinds of data take the space: a tall stacked bar over the full
/// legend, largest kind first.
#[derive(Clone, Copy)]
pub struct KindsChart<'a> {
    pub segments: &'a [Segment],
    /// The kinds at the baseline, when the total changed since then.
    pub then: Option<&'a [Segment]>,
    /// From 0 to 1, where 1 is the settled picture.
    pub progress: f32,
    /// Whether kind names are written on the bar.
    pub names: bool,
    /// Formats a size in bytes for the legend.
    pub format: &'a dyn Fn(u64) -> String,
    pub style: ChartStyle,
}

impl KindsChart<'_> {
    fn legend(&self) -> Vec<LegendEntry> {
        let total: u64 = self.segments.iter().map(|s| s.value).sum();
        let then = self.then.unwrap_or_default();
        let gone = then
            .iter()
            .filter(|old| !self.segments.iter().any(|s| s.name == old.name));
        let mut kinds: Vec<(&Segment, u64)> = self
            .segments
            .iter()
            .map(|s| (s, s.value))
            .chain(gone.map(|old| (old, 0)))
            .collect();
        kinds.sort_by_key(|kind| std::cmp::Reverse(kind.1));
        kinds
            .into_iter()
            .map(|(segment, value)| {
                let delta = self.then.and_then(|then| {
                    let old = then
                        .iter()
                        .find(|s| s.name == segment.name)
                        .map_or(0, |s| s.value);
                    let sign = if value > old { '+' } else { '-' };
                    let moved = (self.format)(value.abs_diff(old));
                    // A change too small for the format to show is no change.
                    (moved != (self.format)(0)).then(|| (format!("{sign}{moved}"), value > old))
                });
                LegendEntry {
                    name: segment.name.clone(),
                    color: segment.color,
                    value_text: (self.format)(value),
                    share: if total == 0 {
                        0.0
                    } else {
                        (value as f64 / total as f64) as f32
                    },
                    delta,
                }
            })
            .collect()
    }
}

impl Widget for KindsChart<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = clip(area, buf);
        if area.is_empty() {
            return;
        }
        let total = |segments: &[Segment]| segments.iter().map(|s| s.value).sum::<u64>();
        let full = total(self.segments).max(self.then.map_or(0, total));
        let frame = bar_frame(
            self.segments,
            self.then,
            full,
            area.width,
            self.progress,
            &self.style,
        );
        let bar = Rect::new(area.x, area.y, area.width, BAR_HEIGHT.min(area.height));
        draw_bar(buf, &frame, bar, &self.style, self.names);
        let below = area.height.saturating_sub(BAR_HEIGHT + 1);
        if below > 0 {
            let entries = self.legend();
            let legend = Legend {
                entries: &entries,
                form: LegendForm::Full,
                style: self.style,
            };
            legend.render(
                Rect::new(area.x, area.bottom() - below, area.width, below),
                buf,
            );
        }
    }
}
