use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::StatefulWidget;

use super::symbol::step;
use super::{ChartStyle, Segment, blend, clamp_progress, clip, put, text_width};

/// The picture at the baseline, present only when the size changed since then.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Then {
    pub segments: Vec<Segment>,
    pub value_text: String,
    pub delta_text: String,
    pub grew: bool,
    pub caption_then: String,
    pub caption_now: String,
}

/// One project: its label, its size and what it is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarRow {
    pub label: String,
    pub value_text: String,
    pub now: Vec<Segment>,
    pub then: Option<Then>,
}

/// What a full-width bar stands for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scale {
    /// The larger of the row's own then and now totals.
    #[default]
    Each,
    /// The largest such value over all rows.
    Shared,
}

/// One drawn part of a bar, `eighths` long in eighths of a cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarPiece<'a> {
    pub name: &'a str,
    pub color: Color,
    pub eighths: u32,
}

/// What a bar shows of its change once the now picture is up, in eighths of a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ghost {
    /// A thin marker where the old total ended.
    Grew { at: u32 },
    /// A hatch over the part the bar left.
    Shrank { from: u32, to: u32 },
}

/// One animation frame of one bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarFrame<'a> {
    /// Contiguous from the left edge.
    pub pieces: Vec<BarPiece<'a>>,
    /// False while the bar is blinked off.
    pub visible: bool,
    /// Whether the size, delta and caption show the now values.
    pub now_shown: bool,
    pub ghost: Option<Ghost>,
}

/// Label cells kept before the delta text gives way.
const MIN_LABEL: u16 = 8;
const BLINK_START: f32 = 0.3;
const EASE_START: f32 = 0.5;

/// Computes the frame of a bar `width` cells wide where `full` fills the width.
///
/// `progress` runs from 0 to 1, and 1 is the settled picture. Without `then`
/// every progress gives the settled picture.
pub fn bar_frame<'a>(
    now: &'a [Segment],
    then: Option<&'a [Segment]>,
    full: u64,
    width: u16,
    progress: f32,
    style: &ChartStyle,
) -> BarFrame<'a> {
    let cells = u32::from(width) * 8;
    let Some(then) = then else {
        return BarFrame {
            pieces: layout(
                now.iter()
                    .map(|s| (s.name.as_str(), s.color, s.value as f64)),
                full,
                cells,
            ),
            visible: true,
            now_shown: true,
            ghost: None,
        };
    };
    let progress = clamp_progress(progress);
    if progress < EASE_START {
        return BarFrame {
            pieces: layout(
                then.iter()
                    .map(|s| (s.name.as_str(), style.inactive, s.value as f64)),
                full,
                cells,
            ),
            visible: blinked_on(progress),
            now_shown: false,
            ghost: None,
        };
    }
    let t = ease((progress - EASE_START) / (1.0 - EASE_START));
    let value_in = |segments: &[Segment], name: &str| {
        segments
            .iter()
            .find(|s| s.name == name)
            .map_or(0.0, |s| s.value as f64)
    };
    let mut items: Vec<(&str, Color, f64, f64)> = now
        .iter()
        .map(|s| {
            (
                s.name.as_str(),
                s.color,
                value_in(then, &s.name),
                s.value as f64,
            )
        })
        .collect();
    for (k, gone) in then.iter().enumerate() {
        if now.iter().any(|s| s.name == gone.name) {
            continue;
        }
        let at = then[..k]
            .iter()
            .rev()
            .find_map(|prev| items.iter().position(|item| item.0 == prev.name))
            .map_or(0, |i| i + 1);
        items.insert(at, (gone.name.as_str(), gone.color, gone.value as f64, 0.0));
    }
    let pieces = layout(
        items.iter().map(|&(name, color, from, to)| {
            (
                name,
                blend(style.inactive, color, t),
                from + (to - from) * f64::from(t),
            )
        }),
        full,
        cells,
    );
    let drawn: u32 = pieces.iter().map(|p| p.eighths).sum();
    let old = eighths(then.iter().map(|s| s.value as f64).sum(), full, cells);
    BarFrame {
        pieces,
        visible: true,
        now_shown: true,
        ghost: match drawn.cmp(&old) {
            std::cmp::Ordering::Greater => Some(Ghost::Grew { at: old }),
            std::cmp::Ordering::Less => Some(Ghost::Shrank {
                from: drawn,
                to: old,
            }),
            std::cmp::Ordering::Equal => None,
        },
    }
}

/// Whether a changed bar shows at `progress` while it still shows the baseline: it blinks
/// twice before it starts to move.
fn blinked_on(progress: f32) -> bool {
    let quarter = ((progress - BLINK_START) / ((EASE_START - BLINK_START) / 4.0)) as i32;
    progress < BLINK_START || quarter % 2 == 1
}

/// The colour of text that changes along with a bar at `progress`: `then` while the bar shows
/// the baseline, `None` while it is blinked off, then fading to `now` as the bar moves.
pub fn fade(then: Color, now: Color, progress: f32) -> Option<Color> {
    let progress = clamp_progress(progress);
    if progress < EASE_START {
        return blinked_on(progress).then_some(then);
    }
    let t = ease((progress - EASE_START) / (1.0 - EASE_START));
    Some(blend(then, now, t))
}

fn ease(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (2.0 - 2.0 * t).powi(3) / 2.0
    }
}

fn eighths(value: f64, full: u64, cells: u32) -> u32 {
    if full == 0 {
        return 0;
    }
    ((value / full as f64 * f64::from(cells)).round() as u32).min(cells)
}

/// Rounds cumulative ends so the pieces add up to the rounded total.
pub(super) fn layout<'a>(
    items: impl Iterator<Item = (&'a str, Color, f64)>,
    full: u64,
    cells: u32,
) -> Vec<BarPiece<'a>> {
    let mut sum = 0.0;
    let mut end = 0;
    items
        .map(|(name, color, value)| {
            sum += value;
            let next = eighths(sum, full, cells);
            let piece = BarPiece {
                name,
                color,
                eighths: next - end,
            };
            end = next;
            piece
        })
        .collect()
}

/// Draws `frame` on every row of `area` in the style's symbol, over a dim track. Lengths
/// round to the symbol's step. With `names`, a segment with room for its name shows it on
/// the middle row in the segment's colour. A name that the growth marker would cut starts
/// after the marker, or is left out when it no longer fits.
pub fn draw_bar(buf: &mut Buffer, frame: &BarFrame, area: Rect, style: &ChartStyle, names: bool) {
    let glyphs = style.symbol.bar();
    let step = step(glyphs.fill);
    let snap = |eighths: u32| (eighths + step / 2) / step * step;
    let rows = area.top()..area.bottom();
    draw_track(buf, area, style);
    if !frame.visible {
        return;
    }
    let ends = fill_bar(buf, &frame.pieces, area, style, Toward::Right);
    let piece_at = |pos: u32| ends.iter().position(|&end| end > pos);
    let ghost = frame.ghost.map(|ghost| match ghost {
        Ghost::Grew { at } => Ghost::Grew { at: snap(at) },
        Ghost::Shrank { from, to } => Ghost::Shrank {
            from: snap(from),
            to: snap(to),
        },
    });
    let marker = match ghost {
        Some(Ghost::Grew { at }) if area.width > 0 => Some((at / 8).min(u32::from(area.width) - 1)),
        _ => None,
    };
    let middle = area.y + area.height / 2;
    let mut start = 0u32;
    for (piece, &end) in frame.pieces.iter().zip(&ends) {
        let first = start.div_ceil(8);
        let last = (end / 8).max(first);
        start = end;
        // The name with a space on each side, from the second cell of the segment.
        let name_width = u32::from(text_width(piece.name));
        let mut from = first + 1;
        if let Some(c) = marker.filter(|c| (from..from + name_width + 2).contains(c)) {
            from = c + 1;
        }
        if names && from + name_width + 2 < last {
            for x in [from, from + name_width + 1] {
                buf[(area.x + x as u16, middle)].set_symbol(" ");
            }
            let style = Style::new().fg(piece.color).add_modifier(Modifier::BOLD);
            put(
                buf,
                area.x + from as u16 + 1,
                middle,
                piece.name,
                name_width as u16,
                style,
            );
        }
    }
    match (ghost, marker) {
        (Some(Ghost::Grew { at }), Some(c)) => {
            let symbol = glyphs.marker[usize::from(at - c * 8 >= 4)];
            let under = piece_at(at)
                .filter(|_| style.symbol.shares_cells())
                .map(|k| frame.pieces[k].color);
            for y in rows {
                let cell = &mut buf[(area.x + c as u16, y)];
                cell.set_symbol(symbol).set_fg(style.grow);
                if let Some(under) = under {
                    cell.set_bg(under);
                }
            }
        }
        (Some(Ghost::Shrank { from, to }), _) => {
            let hatch = Style::new().fg(style.shrink).add_modifier(Modifier::DIM);
            for c in from.div_ceil(8)..to.div_ceil(8).min(u32::from(area.width)) {
                for y in rows.clone() {
                    buf[(area.x + c as u16, y)]
                        .set_symbol(glyphs.hatch)
                        .set_style(hatch);
                }
            }
        }
        _ => {}
    }
}

/// Which way a bar grows from the edge it starts at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Toward {
    /// From the left edge.
    Right,
    /// From the right edge.
    Left,
}

/// Draws the dim track a bar fills, over every row of `area`.
pub(super) fn draw_track(buf: &mut Buffer, area: Rect, style: &ChartStyle) {
    let track = style.symbol.bar().track;
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            buf[(x, y)].set_symbol(track).set_fg(style.inactive);
        }
    }
}

/// Draws `pieces` on every row of `area`, from the edge `toward` starts at, each length
/// rounded to the step of the symbol's fill that way. Returns where each piece ends, in
/// eighths of a cell from that edge.
pub(super) fn fill_bar(
    buf: &mut Buffer,
    pieces: &[BarPiece],
    area: Rect,
    style: &ChartStyle,
    toward: Toward,
) -> Vec<u32> {
    let glyphs = style.symbol.bar();
    let fill = match toward {
        Toward::Right => glyphs.fill,
        Toward::Left => glyphs.fill_right,
    };
    let step = step(fill);
    let ends: Vec<u32> = pieces
        .iter()
        .scan(0, |end, piece| {
            *end += piece.eighths;
            Some((*end + step / 2) / step * step)
        })
        .collect();
    let piece_at = |pos: u32| ends.iter().position(|&end| end > pos);
    for c in 0..area.width {
        let start = u32::from(c) * 8;
        let Some(k) = piece_at(start) else { break };
        let filled = ends[k].min(start + 8) - start;
        let beyond = (filled < 8 && style.symbol.shares_cells())
            .then(|| piece_at(start + 7))
            .flatten();
        let x = match toward {
            Toward::Right => area.x + c,
            Toward::Left => area.right() - 1 - c,
        };
        for y in area.top()..area.bottom() {
            let cell = &mut buf[(x, y)];
            cell.set_symbol(fill[(filled / step) as usize])
                .set_fg(pieces[k].color);
            if let Some(beyond) = beyond {
                cell.set_bg(pieces[beyond].color);
            }
        }
    }
    ends
}

/// One entry per project: the label and size, then a bar of what it is made
/// of, then the baseline and now timestamps when the size changed.
#[derive(Clone, Copy, Debug)]
pub struct StackedBars<'a> {
    pub rows: &'a [BarRow],
    pub scale: Scale,
    /// From 0 to 1, where 1 is the settled picture.
    pub progress: f32,
    /// Whether segment names are written on the bars.
    pub names: bool,
    pub style: ChartStyle,
}

/// Selection and scroll position of a [`StackedBars`] or a
/// [`DivergingBars`](super::DivergingBars).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarsState {
    pub selected: Option<usize>,
    offset: usize,
    page: usize,
}

impl BarsState {
    pub fn new(selected: Option<usize>) -> Self {
        Self {
            selected,
            ..Self::default()
        }
    }

    /// The first entry shown.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// How many entries fit whole in the last rendered area, from the offset.
    pub fn page(&self) -> usize {
        self.page
    }
}

fn entry_height(row: &BarRow) -> u16 {
    if row.then.is_some() { 3 } else { 2 }
}

/// How many entries of `heights` lines fit whole in `height` lines.
fn fitting<'a>(heights: impl IntoIterator<Item = &'a u16>, height: u16) -> usize {
    let mut used = 0u16;
    heights
        .into_iter()
        .take_while(|&&h| {
            used = h.saturating_add(used);
            used <= height
        })
        .count()
}

/// Keeps the selection inside the entries, which are `heights` lines tall, and scrolls only
/// as far as shows it whole in `height` lines. Without a selection the entries show from the
/// first, and no entry is scrolled out above while there is room for it below.
pub(super) fn scroll(state: &mut BarsState, heights: &[u16], height: u16) {
    let len = heights.len();
    state.selected = state
        .selected
        .map(|s| s.min(len.saturating_sub(1)))
        .filter(|_| len > 0);
    let last = len - fitting(heights.iter().rev(), height);
    state.offset = match state.selected {
        None => 0,
        Some(selected) => {
            let mut offset = state.offset.min(selected).min(last);
            while offset < selected
                && fitting(&heights[offset..=selected], height) <= selected - offset
            {
                offset += 1;
            }
            offset
        }
    };
    state.page = fitting(&heights[state.offset..], height);
}

/// The area each entry of `heights` lines takes in `area` from the state's offset, by index,
/// cut at the bottom.
pub(super) fn entry_areas(heights: &[u16], area: Rect, state: &BarsState) -> Vec<(usize, Rect)> {
    let mut y = area.y;
    let mut areas = Vec::new();
    for (index, &h) in heights.iter().enumerate().skip(state.offset) {
        if y >= area.bottom() || area.width == 0 {
            break;
        }
        let lines = Rect::new(area.x, y, area.width, h.min(area.bottom() - y));
        areas.push((index, lines));
        y += lines.height;
    }
    areas
}

fn full_of(row: &BarRow) -> u64 {
    let total = |segments: &[Segment]| segments.iter().map(|s| s.value).sum::<u64>();
    total(&row.now).max(row.then.as_ref().map_or(0, |then| total(&then.segments)))
}

impl StatefulWidget for StackedBars<'_> {
    type State = BarsState;

    fn render(self, area: Rect, buf: &mut Buffer, state: &mut BarsState) {
        let area = clip(area, buf);
        let heights: Vec<u16> = self.rows.iter().map(entry_height).collect();
        scroll(state, &heights, area.height);
        let shared = self.rows.iter().map(full_of).max().unwrap_or(0);
        for (index, lines) in entry_areas(&heights, area, state) {
            let row = &self.rows[index];
            let full = match self.scale {
                Scale::Each => full_of(row),
                Scale::Shared => shared,
            };
            self.render_entry(row, full, state.selected == Some(index), lines, buf);
        }
    }
}

impl StackedBars<'_> {
    /// Where each entry shown in `area` was drawn by the last render with `state`, by index.
    pub fn areas(&self, area: Rect, state: &BarsState) -> Vec<(usize, Rect)> {
        let heights: Vec<u16> = self.rows.iter().map(entry_height).collect();
        entry_areas(&heights, area, state)
    }

    fn render_entry(&self, row: &BarRow, full: u64, selected: bool, lines: Rect, buf: &mut Buffer) {
        let style = &self.style;
        let then = row.then.as_ref();
        let frame = bar_frame(
            &row.now,
            then.map(|t| t.segments.as_slice()),
            full,
            lines.width,
            self.progress,
            style,
        );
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
        let (value, value_style) = match then {
            Some(then) if !frame.now_shown && selected => {
                (then.value_text.as_str(), base.add_modifier(Modifier::DIM))
            }
            Some(then) if !frame.now_shown => (then.value_text.as_str(), base.fg(style.inactive)),
            _ if selected => (row.value_text.as_str(), base),
            _ => (row.value_text.as_str(), base.fg(style.fg)),
        };
        let label_wants = text_width(&row.label).min(MIN_LABEL);
        let delta = then.filter(|t| {
            let right = text_width(value) + 1 + text_width(&t.delta_text);
            frame.now_shown && !t.delta_text.is_empty() && right + 1 + label_wants <= width
        });
        let right =
            (text_width(value) + delta.map_or(0, |t| 1 + text_width(&t.delta_text))).min(width);
        put(buf, x, y, &row.label, width.saturating_sub(right + 1), base);
        let mut at = x + width - right;
        at = put(buf, at, y, value, x + width - at, value_style);
        if let Some(then) = delta {
            let color = if then.grew { style.grow } else { style.shrink };
            at = put(buf, at, y, " ", x + width - at, base);
            put(buf, at, y, &then.delta_text, x + width - at, base.fg(color));
        }

        if lines.height > 1 {
            draw_bar(
                buf,
                &frame,
                Rect::new(x, y + 1, width, 1),
                style,
                self.names,
            );
        }
        if let (Some(then), true) = (then, lines.height > 2) {
            let caption = Style::new().fg(style.inactive);
            let mut at = put(buf, x, y + 2, &then.caption_then, width, caption);
            if frame.now_shown {
                at = put(buf, at, y + 2, " → ", x + width - at, caption);
                put(buf, at, y + 2, &then.caption_now, x + width - at, caption);
            }
        }
    }
}
