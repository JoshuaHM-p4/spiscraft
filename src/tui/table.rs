//! Draws the list as a table whose columns are only as wide as their contents.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use super::list::{Fold, Label, Row, Sort};
use crate::charts::{ChartStyle, Segment, bar_frame, draw_bar, fade};
use crate::format;
use crate::model::{Kind, MIB};
use crate::theme::Theme;

/// The widest the Name column gets.
pub const NAME_CAP: u16 = 34;
const GAP: u16 = 2;
/// Name cells kept before the Modified and Change columns give way.
const MIN_NAME: u16 = 12;
const MIX_MIN: u16 = 12;
const MIX_MAX: u16 = 24;
const BRANCH: &str = "⎇ ";
const OTHER_FILES: &str = "(other files)";

pub struct Look<'a> {
    pub theme: &'a Theme,
    pub chart: ChartStyle,
    pub tree: bool,
    pub now: i64,
    pub utc_offset: i32,
    /// The change animation, from 0 to 1 where 1 is settled.
    pub progress: f32,
}

struct Cells {
    name: Vec<Span<'static>>,
    /// Kept whole when the name is cut.
    tail: Option<Span<'static>>,
    size: Span<'static>,
    change: Span<'static>,
    modified: Span<'static>,
}

fn width(spans: &[Span]) -> u16 {
    let w: usize = spans.iter().map(Span::width).sum();
    u16::try_from(w).unwrap_or(u16::MAX)
}

/// Cuts `spans` to `max` cells, ending in `…` when anything was cut.
fn cut(spans: Vec<Span<'static>>, max: u16) -> Vec<Span<'static>> {
    if width(&spans) <= max {
        return spans;
    }
    let mut out = Vec::new();
    let mut used = 0u16;
    let room = max.saturating_sub(1);
    let mut last_style = Style::new();
    for span in spans {
        last_style = span.style;
        let mut text = String::new();
        for c in span.content.chars() {
            let w = width(&[Span::raw(c.to_string())]);
            if used + w > room {
                break;
            }
            used += w;
            text.push(c);
        }
        let full = text.len() == span.content.len();
        out.push(Span::styled(text, span.style));
        if !full {
            break;
        }
    }
    if max > 0 {
        out.push(Span::styled("…", last_style));
    }
    out
}

/// The name cell: tree lines, the fold marker and the label. `tail` is kept whole when the
/// cell is cut, so an item keeps its kind.
fn name_spans(row: &Row, look: &Look) -> (Vec<Span<'static>>, Option<Span<'static>>) {
    let t = look.theme;
    let dim = Style::new().fg(t.inactive_fg);
    let main = Style::new().fg(if row.size.is_some() {
        t.main_fg
    } else {
        t.inactive_fg
    });
    let branch_style = Style::new().fg(t.kind(Kind::Git));
    let mut spans = Vec::new();
    if !row.guide.is_empty() {
        spans.push(Span::styled(row.guide.clone(), dim));
    }
    if look.tree {
        match row.fold {
            Fold::Closed => spans.push(Span::styled("[+]", dim)),
            Fold::Open => spans.push(Span::styled("[-]", dim)),
            Fold::Leaf if row.guide.is_empty() => spans.push(Span::raw("   ")),
            Fold::Leaf => {}
        }
    }
    let mut tail = None;
    match &row.label {
        Label::Entry { name } => spans.push(Span::styled(name.clone(), main)),
        Label::Worktree {
            name,
            branch,
            of: None,
        } => {
            spans.push(Span::styled(BRANCH, branch_style));
            spans.push(Span::styled(branch.clone().unwrap_or(name.clone()), main));
            if branch.as_ref().is_some_and(|b| b != name) {
                spans.push(Span::styled(format!(" {name}"), dim));
            }
        }
        Label::Worktree {
            name,
            branch,
            of: Some(of),
        } => {
            spans.push(Span::styled(name.clone(), main));
            spans.push(Span::styled(format!(" {BRANCH}"), branch_style));
            if let Some(branch) = branch {
                spans.push(Span::styled(branch.clone(), main));
            }
            tail = Some(Span::styled(format!(" of {of}"), dim));
        }
        Label::Nested { path, branch } => {
            spans.push(Span::styled(BRANCH, branch_style));
            match branch {
                Some(branch) => {
                    spans.push(Span::styled(branch.clone(), main));
                    spans.push(Span::styled(format!(" {path}"), dim));
                }
                None => spans.push(Span::styled(path.clone(), main)),
            }
        }
        Label::Item { path, kind } => {
            let kind_style = Style::new().fg(t.kind(*kind));
            let (dir, last) = path.rsplit_once('/').unwrap_or(("", path));
            if path.is_empty() {
                spans.push(Span::styled(OTHER_FILES, main));
            } else if last == kind.label() {
                if !dir.is_empty() {
                    spans.push(Span::styled(format!("{dir}/"), main));
                }
                spans.push(Span::styled(last.to_owned(), kind_style));
            } else {
                spans.push(Span::styled(path.clone(), main));
                tail = Some(Span::styled(format!("  {}", kind.label()), kind_style));
            }
        }
    }
    (spans, tail)
}

/// `body` and `tail` in at most `max` cells, cutting `body` first.
fn fit(mut body: Vec<Span<'static>>, tail: Option<Span<'static>>, max: u16) -> Vec<Span<'static>> {
    let tail_width = tail.as_ref().map_or(0, |t| width(std::slice::from_ref(t)));
    match tail {
        None => cut(body, max),
        Some(tail) if width(&body) + tail_width <= max => {
            body.push(tail);
            body
        }
        Some(tail) if tail_width + 4 <= max => {
            let mut spans = cut(body, max - tail_width);
            spans.push(tail);
            spans
        }
        Some(tail) => {
            body.push(tail);
            cut(body, max)
        }
    }
}

fn cells(row: &Row, look: &Look) -> Cells {
    let t = look.theme;
    let dim = Style::new().fg(t.inactive_fg);
    let (name, tail) = name_spans(row, look);
    let size = match row.size {
        Some(bytes) if matches!(row.label, Label::Nested { .. }) => {
            Span::styled(format::size(bytes), dim)
        }
        Some(bytes) => Span::styled(format::size(bytes), Style::new().fg(t.main_fg)),
        None => Span::styled("removed", dim),
    };
    let change = match row.change {
        c if c.unsigned_abs() < MIB / 10 => Span::raw(""),
        c => {
            let color = if c > 0 { t.grow } else { t.shrink };
            match fade(t.inactive_fg, color, look.progress) {
                Some(color) => Span::styled(format::delta(c), Style::new().fg(color)),
                None => Span::raw(" ".repeat(format::delta(c).len())),
            }
        }
    };
    let modified = Span::styled(
        format::modified(row.modified, look.now, look.utc_offset),
        dim,
    );
    Cells {
        name,
        tail,
        size,
        change,
        modified,
    }
}

/// Column widths for a list `width` cells wide.
struct Columns {
    name: u16,
    size: u16,
    change: Option<u16>,
    modified: Option<u16>,
    mix: Option<u16>,
}

fn columns(rows: &[Cells], available: u16) -> Columns {
    let widest = |w: &dyn Fn(&Cells) -> u16, header: &str| {
        let header = u16::try_from(header.len()).unwrap_or(0);
        rows.iter().map(w).max().unwrap_or(0).max(header)
    };
    let mut name = widest(
        &|c| {
            width(&c.name)
                + c.tail
                    .as_ref()
                    .map_or(0, |t| width(std::slice::from_ref(t)))
        },
        "Name",
    )
    .min(NAME_CAP);
    let size = widest(&|c| width(std::slice::from_ref(&c.size)), "Size");
    let mut change = Some(widest(
        &|c| width(std::slice::from_ref(&c.change)),
        "Change",
    ));
    let mut modified = Some(widest(
        &|c| width(std::slice::from_ref(&c.modified)),
        "Modified",
    ));
    loop {
        let rest = GAP + size + change.map_or(0, |w| w + GAP) + modified.map_or(0, |w| w + GAP);
        if name + rest <= available {
            break;
        }
        if available >= rest + MIN_NAME {
            name = available - rest;
            break;
        }
        if modified.take().is_some() || change.take().is_some() {
            continue;
        }
        name = available.saturating_sub(rest).max(1);
        break;
    }
    let used = name + GAP + size + change.map_or(0, |w| w + GAP) + modified.map_or(0, |w| w + GAP);
    let spare = available.saturating_sub(used);
    let mix = (spare >= GAP + MIX_MIN).then(|| (spare - GAP).min(MIX_MAX));
    Columns {
        name,
        size,
        change,
        modified,
        mix,
    }
}

/// A part of the table a click can land on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    /// The header of the column that sorts this way.
    Header(Sort),
    /// The row at this index.
    Row(usize),
    /// The `[+]` or `[-]` of the row at this index.
    Fold(usize),
}

/// What [`draw`] drew.
pub struct Drawn {
    /// How many rows fit.
    pub page: usize,
    /// Where each region was drawn, a row before its fold marker.
    pub regions: Vec<(Rect, Region)>,
}

/// Draws the header and the rows from `offset`, which moves to keep `selected` in view.
pub fn draw(
    buf: &mut Buffer,
    area: Rect,
    rows: &[Row],
    selected: usize,
    offset: &mut usize,
    look: &Look,
) -> Drawn {
    let area = area.intersection(buf.area);
    let mut regions = Vec::new();
    if area.is_empty() {
        return Drawn { page: 0, regions };
    }
    let t = look.theme;
    let built: Vec<Cells> = rows.iter().map(|r| cells(r, look)).collect();
    let cols = columns(&built, area.width);
    let height = usize::from(area.height - 1);
    *offset = (*offset)
        .min(selected)
        .max((selected + 1).saturating_sub(height));
    *offset = (*offset).min(rows.len().saturating_sub(height));

    let header = Style::new().fg(t.title).add_modifier(Modifier::BOLD);
    let mut x = area.x;
    let right = area.right();
    let put_right = |buf: &mut Buffer, x: u16, w: u16, y: u16, span: &Span| {
        let sw = width(std::slice::from_ref(span)).min(w);
        buf.set_span(x + w - sw, y, span, sw);
    };
    buf.set_span(x, area.y, &Span::styled("Name", header), cols.name);
    let column = |x: u16, w: u16| Rect::new(x, area.y, w, 1);
    regions.push((column(x, cols.name), Region::Header(Sort::Name)));
    x += cols.name + GAP;
    let size_x = x;
    regions.push((column(size_x, cols.size), Region::Header(Sort::Size)));
    put_right(
        buf,
        size_x,
        cols.size,
        area.y,
        &Span::styled("Size", header),
    );
    x += cols.size;
    let change_x = cols.change.map(|w| {
        let at = x + GAP;
        put_right(buf, at, w, area.y, &Span::styled("Change", header));
        regions.push((column(at, w), Region::Header(Sort::Change)));
        x = at + w;
        at
    });
    let modified_x = cols.modified.map(|w| {
        let at = x + GAP;
        buf.set_span(at, area.y, &Span::styled("Modified", header), w);
        regions.push((column(at, w), Region::Header(Sort::Modified)));
        x = at + w;
        at
    });
    let mix_x = cols.mix.map(|w| {
        let at = x + GAP;
        buf.set_span(at, area.y, &Span::styled("Mix", header), w);
        at
    });

    for (i, (row, cells)) in rows
        .iter()
        .zip(built)
        .enumerate()
        .skip(*offset)
        .take(height)
    {
        let y = area.y + 1 + (i - *offset) as u16;
        regions.push((Rect::new(area.x, y, area.width, 1), Region::Row(i)));
        if look.tree && row.fold != Fold::Leaf {
            let guide = width(&[Span::raw(row.guide.as_str())]);
            regions.push((Rect::new(area.x + guide, y, 3, 1), Region::Fold(i)));
        }
        let chosen = i == selected;
        let patch = |span: Span<'static>| {
            if chosen {
                let fg = t.selected_fg;
                span.patch_style(Style::new().fg(fg).add_modifier(Modifier::BOLD))
            } else {
                span
            }
        };
        if chosen {
            buf.set_style(
                Rect::new(area.x, y, area.width, 1),
                Style::new().bg(t.selected_bg),
            );
        }
        let name: Vec<Span> = fit(cells.name, cells.tail, cols.name)
            .into_iter()
            .map(|s| if chosen { patch(s) } else { s })
            .collect();
        buf.set_line(area.x, y, &Line::from(name), cols.name);
        put_right(buf, size_x, cols.size, y, &patch(cells.size));
        if let (Some(at), Some(w)) = (change_x, cols.change) {
            let change = if chosen {
                cells
                    .change
                    .patch_style(Style::new().add_modifier(Modifier::BOLD))
            } else {
                cells.change
            };
            put_right(buf, at, w, y, &change);
        }
        if let (Some(at), Some(w)) = (modified_x, cols.modified) {
            buf.set_span(at, y, &patch(cells.modified), w);
        }
        if let (Some(at), Some(w)) = (mix_x, cols.mix)
            && !row.mix.is_empty()
            && at + w <= right
        {
            let segments: Vec<Segment> = row
                .mix
                .iter()
                .map(|&(kind, value)| Segment {
                    name: kind.label().to_owned(),
                    color: t.kind(kind),
                    value,
                })
                .collect();
            let frame = bar_frame(&segments, None, row.mix_full, w, 1.0, &look.chart);
            draw_bar(buf, &frame, Rect::new(at, y, w, 1), &look.chart, false);
        }
    }
    Drawn {
        page: height,
        regions,
    }
}
