use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::widgets::Widget;

use super::{ChartStyle, clip, put, text_width};

/// One key of a legend. `share` runs from 0 to 1; `delta` is the change text
/// and whether it grew.
#[derive(Clone, Debug, PartialEq)]
pub struct LegendEntry {
    pub name: String,
    pub color: Color,
    pub value_text: String,
    pub share: f32,
    pub delta: Option<(String, bool)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LegendForm {
    /// One entry per line with swatch, name, size, percent and change.
    #[default]
    Full,
    /// `■ name` entries flowing along as many lines as they need.
    Compact,
}

#[derive(Clone, Copy, Debug)]
pub struct Legend<'a> {
    pub entries: &'a [LegendEntry],
    pub form: LegendForm,
    pub style: ChartStyle,
}

const SWATCH: &str = "■ ";
const GAP: u16 = 2;
const PERCENT_WIDTH: u16 = 6;
const MIN_NAME: u16 = 4;

impl Legend<'_> {
    /// Lines the legend needs at `width`.
    pub fn height(&self, width: u16) -> u16 {
        match self.form {
            LegendForm::Full => u16::try_from(self.entries.len()).unwrap_or(u16::MAX),
            LegendForm::Compact => self
                .flow(width)
                .last()
                .map_or(0, |(line, _)| line.saturating_add(1)),
        }
    }

    /// The line and column of each compact entry.
    fn flow(&self, width: u16) -> impl Iterator<Item = (u16, u16)> + '_ {
        let (mut line, mut column) = (0u16, 0u16);
        self.entries.iter().map(move |entry| {
            let w = 2 + text_width(&entry.name);
            if column > 0 && column.saturating_add(GAP).saturating_add(w) > width {
                line = line.saturating_add(1);
                column = 0;
            } else if column > 0 {
                column += GAP;
            }
            let at = (line, column);
            column = column.saturating_add(w);
            at
        })
    }

    fn render_full(&self, area: Rect, buf: &mut Buffer) {
        let style = &self.style;
        let widest =
            |text: &dyn Fn(&LegendEntry) -> u16| self.entries.iter().map(text).max().unwrap_or(0);
        let value_width = widest(&|e| text_width(&e.value_text));
        let delta_width = widest(&|e| e.delta.as_ref().map_or(0, |(d, _)| text_width(d)));
        let mut columns = [
            (1 + value_width, true),
            (GAP + PERCENT_WIDTH, true),
            (GAP + delta_width, delta_width > 0),
        ];
        let fixed =
            |columns: &[(u16, bool)]| 2 + columns.iter().filter(|c| c.1).map(|c| c.0).sum::<u16>();
        for dropped in (0..columns.len()).rev() {
            if fixed(&columns) + MIN_NAME <= area.width {
                break;
            }
            columns[dropped].1 = false;
        }
        let name_width = area.width.saturating_sub(fixed(&columns));
        let right = area.right();
        for (entry, y) in self.entries.iter().zip(area.top()..area.bottom()) {
            let mut x = put(
                buf,
                area.x,
                y,
                SWATCH,
                area.width,
                Style::new().fg(entry.color),
            );
            put(
                buf,
                x,
                y,
                &entry.name,
                name_width.min(right - x),
                Style::new().fg(style.fg),
            );
            x = x.saturating_add(name_width).min(right);
            if columns[0].1 {
                let pad = columns[0].0 - text_width(&entry.value_text);
                put(
                    buf,
                    x + pad,
                    y,
                    &entry.value_text,
                    right - x - pad,
                    Style::new().fg(style.fg),
                );
                x += columns[0].0;
            }
            if columns[1].1 {
                let percent = format!("{:>5.1}%", entry.share * 100.0);
                put(
                    buf,
                    x + GAP,
                    y,
                    &percent,
                    right - x - GAP,
                    Style::new().fg(style.inactive),
                );
                x += columns[1].0;
            }
            if let (Some((delta, grew)), true) = (&entry.delta, columns[2].1) {
                let color = if *grew { style.grow } else { style.shrink };
                put(
                    buf,
                    x + GAP,
                    y,
                    delta,
                    right - x - GAP,
                    Style::new().fg(color),
                );
            }
        }
    }

    fn render_compact(&self, area: Rect, buf: &mut Buffer) {
        for (entry, (line, column)) in self.entries.iter().zip(self.flow(area.width)) {
            if line >= area.height {
                break;
            }
            let (y, right) = (area.y + line, area.right());
            let x = put(
                buf,
                area.x + column,
                y,
                SWATCH,
                right - area.x - column,
                Style::new().fg(entry.color),
            );
            put(
                buf,
                x,
                y,
                &entry.name,
                right - x,
                Style::new().fg(self.style.fg),
            );
        }
    }
}

impl Widget for Legend<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let area = clip(area, buf);
        if area.is_empty() {
            return;
        }
        match self.form {
            LegendForm::Full => self.render_full(area, buf),
            LegendForm::Compact => self.render_compact(area, buf),
        }
    }
}
