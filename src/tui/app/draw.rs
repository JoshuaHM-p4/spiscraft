//! Draws the app: btop-style panels, the footer and the overlays.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Widget, Wrap};

use super::mouse::{Hits, Target};
use super::{App, ChartRows, Overlay, ScanState};
use crate::charts::{
    BarsState, ChartStyle, DivergingBars, Graph, KindsChart, Legend, LegendForm, Meter, Scale,
    StackedArea, StackedBars, Symbol, Treemap, bar_frame, draw_bar,
};
use crate::config::{self, Baseline, Chart, GraphSymbol, Panel};
use crate::format::{age, delta, local_day, local_time, size};
use crate::model::{GIB, MIB, Project, Snapshot};
use crate::theme::Theme;
use crate::tui::keys::Action;
use crate::tui::list::{Row, RowId, Source};
use crate::tui::plot::{self, Scope};
use crate::tui::table;

/// Two columns from this width.
const WIDE: u16 = 100;
/// One column from this width and [`TALL`] rows; below, the list alone.
const NARROW: u16 = 70;
const TALL: u16 = 16;

/// Where each panel goes. A panel that is hidden or does not fit is `None`.
#[derive(Default)]
struct Areas {
    disk: Option<Rect>,
    chart: Option<Rect>,
    agents: Option<Rect>,
    projects: Option<Rect>,
    /// Every panel this size can show is hidden.
    hint: Option<Rect>,
    footer: Option<Rect>,
}

/// The chart colours of `theme`, drawn in `symbol`.
pub(super) fn chart_style(theme: &Theme, symbol: GraphSymbol) -> ChartStyle {
    ChartStyle {
        fg: theme.main_fg,
        inactive: theme.inactive_fg,
        title: theme.title,
        selected_bg: theme.selected_bg,
        selected_fg: theme.selected_fg,
        grow: theme.grow,
        shrink: theme.shrink,
        meter: [theme.meter_start, theme.meter_mid, theme.meter_end],
        symbol: match symbol {
            GraphSymbol::Braille => Symbol::Braille,
            GraphSymbol::Block => Symbol::Block,
            GraphSymbol::Tty => Symbol::Tty,
        },
    }
}

fn width(spans: &[Span]) -> u16 {
    let w: usize = spans.iter().map(Span::width).sum();
    u16::try_from(w).unwrap_or(u16::MAX)
}

/// A title in a panel's border: spans, each with what a click on it does.
pub(super) type Group = Vec<(Span<'static>, Option<Target>)>;

/// `spans` that all do `target` under a click.
pub(super) fn group(spans: Vec<Span<'static>>, target: Option<Target>) -> Group {
    spans.into_iter().map(|s| (s, target.clone())).collect()
}

fn group_width(group: &Group) -> u16 {
    let w: usize = group.iter().map(|(s, _)| s.width()).sum();
    u16::try_from(w).unwrap_or(u16::MAX)
}

/// The rounded box of a panel with its titles in the borders, btop style. Each title group
/// sits between `┐` and `┌` on the top border and between `┘` and `└` on the bottom one.
/// Groups that do not fit are left out, the right ones first. Returns the inside.
pub(super) struct PanelBox {
    color: Color,
    pub(super) top_left: Vec<Group>,
    pub(super) top_right: Vec<Group>,
    pub(super) bottom_left: Vec<Group>,
    pub(super) bottom_right: Vec<Group>,
}

impl PanelBox {
    pub(super) fn new(color: Color) -> PanelBox {
        PanelBox {
            color,
            top_left: Vec::new(),
            top_right: Vec::new(),
            bottom_left: Vec::new(),
            bottom_right: Vec::new(),
        }
    }

    /// Draws the box and puts the titles' targets in `hits`.
    pub(super) fn draw(self, buf: &mut Buffer, area: Rect, hits: &mut Hits) -> Rect {
        let area = area.intersection(buf.area);
        if area.width < 2 || area.height < 2 {
            return Rect::new(area.x, area.y, 0, 0);
        }
        let line = Style::new().fg(self.color);
        let (left, right, top, bottom) =
            (area.left(), area.right() - 1, area.top(), area.bottom() - 1);
        for x in left..=right {
            buf[(x, top)].set_symbol("─").set_style(line);
            buf[(x, bottom)].set_symbol("─").set_style(line);
        }
        for y in top..=bottom {
            buf[(left, y)].set_symbol("│").set_style(line);
            buf[(right, y)].set_symbol("│").set_style(line);
        }
        buf[(left, top)].set_symbol("╭");
        buf[(right, top)].set_symbol("╮");
        buf[(left, bottom)].set_symbol("╰");
        buf[(right, bottom)].set_symbol("╯");
        let brackets = |down: bool| if down { ("┘", "└") } else { ("┐", "┌") };
        for (y, groups_left, groups_right, down) in [
            (top, self.top_left, self.top_right, false),
            (bottom, self.bottom_left, self.bottom_right, true),
        ] {
            let (open, close) = brackets(down);
            let mut x = left + 2;
            let mut end = right - 1;
            for group in groups_left {
                let w = group_width(&group) + 2;
                if x + w > end {
                    break;
                }
                x = put_group(buf, x, y, group, (open, close), line, hits) + 1;
            }
            for group in groups_right {
                let w = group_width(&group) + 2;
                if end < x + w + 1 {
                    break;
                }
                end -= w;
                put_group(buf, end, y, group, (open, close), line, hits);
                end -= 1;
            }
        }
        Rect::new(area.x + 1, area.y + 1, area.width - 2, area.height - 2)
    }
}

/// Writes `group` from `x` between its brackets and returns the x after them.
fn put_group(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    group: Group,
    (open, close): (&'static str, &'static str),
    line: Style,
    hits: &mut Hits,
) -> u16 {
    let mut at = put(buf, x, y, vec![Span::styled(open, line)], 1);
    for (span, target) in group {
        let w = width(std::slice::from_ref(&span));
        let end = put(buf, at, y, vec![span], w);
        if let Some(target) = target {
            hits.push(Rect::new(at, y, end - at, 1), target);
        }
        at = end;
    }
    put(buf, at, y, vec![Span::styled(close, line)], 1)
}

/// Writes `spans` from `x` and returns the x after them.
fn put(buf: &mut Buffer, x: u16, y: u16, spans: Vec<Span<'static>>, max: u16) -> u16 {
    let line = Line::from(spans);
    buf.set_line(x, y, &line, max).0
}

impl App {
    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        if let (Some(bg), true) = (self.theme.main_bg, self.config.theme_background) {
            frame.buffer_mut().set_style(area, Style::new().bg(bg));
        }
        let areas = self.layout(area);
        let buf = frame.buffer_mut();
        let mut hits = Hits::default();
        if areas.footer.is_none() {
            let text = "spiscraft needs a bigger window";
            Paragraph::new(text)
                .style(Style::new().fg(self.theme.main_fg))
                .wrap(Wrap { trim: true })
                .render(area, buf);
            self.hits = hits;
            return;
        }
        let panels = [areas.disk, areas.chart, areas.agents, areas.projects];
        for rect in panels.into_iter().flatten() {
            hits.push(rect, Target::Scroll);
        }
        if let Some(rect) = areas.disk {
            self.draw_disk(buf, rect, &mut hits);
        }
        if let Some(rect) = areas.chart {
            self.draw_chart(buf, rect, &mut hits);
        }
        if let Some(rect) = areas.agents {
            self.draw_agents(buf, rect, &mut hits);
        }
        if let Some(rect) = areas.projects {
            self.draw_projects(buf, rect, &mut hits);
        }
        if let Some(rect) = areas.hint {
            self.draw_hint(buf, rect);
        }
        if let Some(rect) = areas.footer {
            self.draw_footer(buf, rect, &mut hits);
        }
        match &mut self.overlay {
            Overlay::None => {}
            Overlay::Menu(menu) => {
                let menu = menu.clone();
                self.draw_menu(buf, area, &menu, &mut hits);
            }
            Overlay::Help(help) => {
                let mut help = *help;
                self.draw_help(buf, area, &mut help, &mut hits);
                self.overlay = Overlay::Help(help);
            }
        }
        self.hits = hits;
    }

    /// Splits the screen. Too small for anything gives no footer and no panels.
    fn layout(&self, area: Rect) -> Areas {
        if area.width < 24 || area.height < 4 {
            return Areas::default();
        }
        let [body, footer] =
            Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
        let mut areas = Areas {
            footer: Some(footer),
            ..Areas::default()
        };
        let shown = |p| self.shown(p);
        if area.width >= WIDE && area.height >= TALL {
            let left_panels = [Panel::Disk, Panel::Chart, Panel::Agents];
            let any_left = left_panels.iter().any(|&p| shown(p));
            let (left, right) = match (any_left, shown(Panel::Projects)) {
                (false, false) => {
                    areas.hint = Some(body);
                    return areas;
                }
                (true, false) => (body, None),
                (false, true) => (Rect::default(), Some(body)),
                (true, true) => {
                    let split = u32::from(self.config.split);
                    let w = (u32::from(body.width) * split / 100) as u16;
                    let [l, r] = Layout::horizontal([Constraint::Length(w), Constraint::Fill(1)])
                        .areas(body);
                    (l, Some(r))
                }
            };
            areas.projects = right;
            if any_left {
                self.stack_left(left, &mut areas);
            }
        } else if area.width >= NARROW && area.height >= TALL {
            let order = [Panel::Projects, Panel::Chart, Panel::Disk];
            let panels: Vec<Panel> = order.into_iter().filter(|&p| shown(p)).collect();
            if panels.is_empty() {
                areas.hint = Some(body);
                return areas;
            }
            let constraints: Vec<Constraint> = panels
                .iter()
                .map(|p| match p {
                    Panel::Projects => Constraint::Fill(3),
                    Panel::Disk => Constraint::Length(4),
                    _ => Constraint::Fill(2),
                })
                .collect();
            let rects = Layout::vertical(constraints).split(body);
            for (panel, rect) in panels.iter().zip(rects.iter()) {
                *self.slot(&mut areas, *panel) = Some(*rect);
            }
        } else if shown(Panel::Projects) {
            areas.projects = Some(body);
        } else {
            areas.hint = Some(body);
        }
        areas
    }

    fn slot<'a>(&self, areas: &'a mut Areas, panel: Panel) -> &'a mut Option<Rect> {
        match panel {
            Panel::Disk => &mut areas.disk,
            Panel::Chart => &mut areas.chart,
            Panel::Agents => &mut areas.agents,
            Panel::Projects => &mut areas.projects,
        }
    }

    /// Stacks the disk, chart and agents panels in the left column. The chart takes what the
    /// others leave; without it the agents do, and without both the disk does.
    fn stack_left(&self, left: Rect, areas: &mut Areas) {
        let shown = |p| self.shown(p);
        let disk_height = if left.height >= 36 { 8 } else { 6 };
        let agents_height = (self.agent_rows_wanted() + 2).min(left.height / 3).max(3);
        let mut panels = Vec::new();
        if shown(Panel::Disk) {
            let fill = !shown(Panel::Chart) && !shown(Panel::Agents);
            panels.push((
                Panel::Disk,
                if fill {
                    Constraint::Fill(1)
                } else {
                    Constraint::Length(disk_height)
                },
            ));
        }
        if shown(Panel::Chart) {
            panels.push((Panel::Chart, Constraint::Fill(1)));
        }
        if shown(Panel::Agents) {
            let fill = !shown(Panel::Chart);
            panels.push((
                Panel::Agents,
                if fill {
                    Constraint::Fill(1)
                } else {
                    Constraint::Length(agents_height)
                },
            ));
        }
        let rects = Layout::vertical(panels.iter().map(|(_, c)| *c)).split(left);
        for ((panel, _), rect) in panels.iter().zip(rects.iter()) {
            *self.slot(areas, *panel) = Some(*rect);
        }
    }

    /// Rows the agents panel would like inside its box: one per agent.
    fn agent_rows_wanted(&self) -> u16 {
        let agents = self.current().and_then(|s| s.agents.as_ref());
        agents.map_or(1, |a| u16::try_from(a.len()).unwrap_or(u16::MAX).max(1))
    }

    /// A panel title whose letter of the panel's key is lit in the theme's hotkey colour.
    /// When the key is not a letter of the title, it goes before the title.
    fn hot(&self, word: &str, action: Action, lit: bool) -> Vec<Span<'static>> {
        let t = &self.theme;
        let text = if lit {
            Style::new().fg(t.title).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(t.inactive_fg)
        };
        let hot = Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD);
        let Some(&key) = self.bindings.keys(action).first() else {
            return vec![Span::styled(word.to_owned(), text)];
        };
        match key.typed().and_then(|c| word.find(c).map(|at| (at, c))) {
            Some((at, c)) => {
                let after = at + c.len_utf8();
                vec![
                    Span::styled(word[..at].to_owned(), text),
                    Span::styled(c.to_string(), hot),
                    Span::styled(word[after..].to_owned(), text),
                ]
            }
            None => vec![
                Span::styled(key.label(), hot),
                Span::styled(format!(" {word}"), text),
            ],
        }
    }

    pub(super) fn plain(&self, text: impl Into<String>, lit: bool) -> Span<'static> {
        let t = &self.theme;
        let style = if lit {
            Style::new().fg(t.title).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(t.inactive_fg)
        };
        Span::styled(text.into(), style)
    }

    fn draw_disk(&self, buf: &mut Buffer, area: Rect, hits: &mut Hits) {
        let t = &self.theme;
        let mut panel = PanelBox::new(t.disk_box);
        panel
            .top_left
            .push(group(self.hot("disk", Action::Disk, true), None));
        let root = self.plain(self.root.display().to_string(), false);
        panel.top_right.push(group(vec![root], None));
        let inner = panel.draw(buf, area, hits);
        let Some(current) = self.current() else {
            return;
        };
        if inner.is_empty() {
            return;
        }
        let dim = Style::new().fg(t.inactive_fg);
        let main = Style::new().fg(t.main_fg);
        let total = current.fs_total.max(1);
        let used = current.fs_total.saturating_sub(current.fs_free);
        let ratio = used as f64 / total as f64;
        let percent = format!(" {:>3.0}%", ratio * 100.0);
        let (x, y, w) = (inner.x, inner.y, inner.width);
        let mut at = put(buf, x, y, vec![Span::styled("used ", dim)], w);
        let meter_width = (x + w).saturating_sub(at + 5);
        Meter {
            ratio,
            style: chart_style(t, self.config.graph_symbol),
        }
        .render(Rect::new(at, y, meter_width, 1), buf);
        at += meter_width;
        put(buf, at, y, vec![Span::styled(percent, main)], x + w - at);

        let mut free = vec![
            Span::styled("free ", dim),
            Span::styled(size(current.fs_free), main),
            Span::styled(" of ", dim),
            Span::styled(size(current.fs_total), main),
        ];
        if let Some(base) = self.baseline() {
            let moved = current.fs_free as i64 - base.fs_free as i64;
            if moved.unsigned_abs() >= MIB / 10 {
                let color = if moved > 0 { t.shrink } else { t.grow };
                free.push(Span::styled(
                    format!("  {}", delta(moved)),
                    Style::new().fg(color),
                ));
                let since = Span::styled(format!(" since {}", self.baseline_label()), dim);
                if width(&free) + width(std::slice::from_ref(&since)) <= w {
                    free.push(since);
                }
            }
        }
        let rows = inner.height;
        if rows >= 3 {
            put(buf, x, y + 1, free, w);
            self.draw_totals(buf, current, Rect::new(x, y + 2, w, 1));
        } else if rows == 2 {
            self.draw_totals(buf, current, Rect::new(x, y + 1, w, 1));
        }
        if rows > 3 {
            let graph = Rect::new(x, y + 3, w, rows - 3);
            self.draw_free_graph(buf, graph);
        }
    }

    /// Free space over this root's snapshots, scaled so its swings show.
    fn draw_free_graph(&self, buf: &mut Buffer, area: Rect) {
        let t = &self.theme;
        if self.snapshots.len() < 2 {
            let text = "free space over time shows after the next change";
            buf.set_stringn(
                area.x,
                area.y,
                text,
                usize::from(area.width),
                Style::new().fg(t.inactive_fg),
            );
            return;
        }
        let series: Vec<f64> = self.snapshots.iter().map(|s| s.fs_free as f64).collect();
        let low = series.iter().copied().fold(f64::INFINITY, f64::min);
        let high = series.iter().copied().fold(0.0, f64::max);
        let floor = (low - (high - low).max(GIB as f64)).max(0.0);
        let shifted: Vec<f64> = series.iter().map(|v| v - floor).collect();
        Graph {
            series: &shifted,
            max: Some((high - floor) * 2.0),
            style: chart_style(t, self.config.graph_symbol),
        }
        .render(area, buf);
    }

    /// `projects 19.1 GiB  agents 9.4 GiB  rebuildable 15.2 GiB`, as many as fit.
    fn draw_totals(&self, buf: &mut Buffer, current: &Snapshot, area: Rect) {
        let t = &self.theme;
        let total = |group: &[Project]| group.iter().map(Project::total).sum::<u64>();
        let rebuildable = |group: &[Project]| {
            let items = group.iter().flat_map(|p| &p.items);
            items
                .filter(|i| i.kind.rebuildable())
                .map(|i| i.bytes)
                .sum::<u64>()
        };
        let agents = current.agents.as_deref();
        let mut parts = vec![("projects", size(total(&current.projects)))];
        if let Some(agents) = agents {
            parts.push(("agents", size(total(agents))));
        }
        let rebuild = rebuildable(&current.projects) + agents.map_or(0, rebuildable);
        parts.push(("rebuildable", size(rebuild)));
        let mut x = area.x;
        for (name, value) in parts {
            let spans = vec![
                Span::styled(format!("{name} "), Style::new().fg(t.inactive_fg)),
                Span::styled(value, Style::new().fg(t.main_fg)),
            ];
            let w = width(&spans);
            if x + w > area.right() {
                break;
            }
            x = put(buf, x, area.y, spans, w) + 2;
        }
    }

    /// The entry the chart covers: the one gone into, or the one whose child row the cursor
    /// is on in the tree. `None` covers everything.
    fn scope_entry(&self, rows: &[Row], cursor: usize) -> Option<String> {
        match (&self.view().inside, self.config.tree) {
            (Some(inside), false) => Some(inside.clone()),
            (_, true) => match rows.get(cursor).map(|r| &r.id) {
                Some(RowId::Item { entry, .. } | RowId::Nested { entry, .. }) => {
                    Some(entry.clone())
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn draw_chart(&mut self, buf: &mut Buffer, area: Rect, hits: &mut Hits) {
        let rows = self.rows();
        let cursor = self.cursor(&rows);
        let entry = self.scope_entry(&rows, cursor);
        let scope = entry.as_deref().map_or(Scope::All, Scope::Entry);
        let what = match scope {
            Scope::All => format!("all {}", self.source.name()),
            Scope::Entry(name) => name.to_owned(),
        };
        let chart = self.config.chart;
        let shown = Some(ChartRows {
            chart,
            source: self.source,
            entry: entry.clone(),
            baseline: self.baseline().map(|b| b.taken_at),
        });
        // A scroll position kept for other rows could hide rows that fit.
        if self.bars.0 != shown {
            self.bars = (shown, BarsState::default());
        }
        let base = self.baseline();
        let growth = match (chart, self.current(), base) {
            (Chart::Growth, Some(current), Some(base)) => {
                plot::growth(current, base, self.source, scope, &self.theme)
            }
            _ => None,
        };
        let mut panel = PanelBox::new(self.theme.chart_box);
        let mut title = group(self.hot("chart", Action::Chart, true), None);
        title.push((self.plain(" · ", true), None));
        let next = Some(Target::Act(Action::NextChart));
        title.push((self.plain(chart.key(), true), next));
        title.push((self.plain(format!(" · {what}"), true), None));
        panel.top_left.push(title);
        if chart == Chart::Bars && scope == Scope::All {
            let scale = format!("scale {}", self.config.scale.key());
            let target = Some(Target::Act(Action::Scale));
            panel
                .top_right
                .push(group(self.hot(&scale, Action::Scale, true), target));
        }
        if let Some(growth) = growth.as_ref().filter(|g| !g.bars.is_empty()) {
            panel
                .top_right
                .push(group(self.growth_totals(growth), None));
        }
        let inner = panel.draw(buf, area, hits);
        let Some(current) = self.current() else {
            return;
        };
        if inner.is_empty() {
            return;
        }
        let theme = &self.theme;
        let style = chart_style(theme, self.config.graph_symbol);
        let source = self.source;
        if plot::group(current, source).is_empty() {
            let text = format!("no {} to chart", source.name());
            buf.set_stringn(
                inner.x,
                inner.y,
                text,
                usize::from(inner.width),
                Style::new().fg(theme.inactive_fg),
            );
            return;
        }
        let entries = plot::legend(current, source, scope, theme);
        let legend = Legend {
            entries: &entries,
            form: LegendForm::Compact,
            style,
        };
        let legend_height = legend.height(inner.width);
        let mut body = inner;
        if chart != Chart::Kinds && legend_height > 0 && inner.height >= legend_height + 8 {
            body.height -= legend_height + 1;
            let at = Rect::new(
                inner.x,
                inner.bottom() - legend_height,
                inner.width,
                legend_height,
            );
            legend.render(at, buf);
        }
        let names: Vec<&str> = rows
            .iter()
            .filter(|r| r.parent.is_none())
            .filter_map(|r| match &r.id {
                RowId::Entry(name) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        let paths: Vec<&str> = rows
            .iter()
            .filter_map(|r| match &r.id {
                RowId::Item { entry: e, path } if Some(e) == entry.as_ref() => Some(path.as_str()),
                _ => None,
            })
            .collect();
        let under_cursor = rows.get(cursor).map(|r| &r.id);
        let selected_path = match under_cursor {
            Some(RowId::Item { path, .. }) => Some(path.as_str()),
            _ => None,
        };
        let selected_name = top_entry(&rows, cursor);
        let offset = self.utc_offset;
        let progress = self.progress();
        // A click on a bar or a tile selects its list row: an entry, or an item in an entry.
        let mut select = |area: Rect, key: &str| {
            let id = match scope {
                Scope::All => RowId::Entry(key.to_owned()),
                Scope::Entry(name) => RowId::Item {
                    entry: name.to_owned(),
                    path: key.to_owned(),
                },
            };
            hits.push(area, Target::Select(source, id));
        };
        match (chart, scope) {
            (Chart::Bars, _) => {
                let (bars, keys, selected) = match scope {
                    Scope::All => (
                        plot::entry_bars(current, base, source, &names, theme, offset),
                        &names,
                        selected_name.and_then(|n| names.iter().position(|&m| m == n)),
                    ),
                    Scope::Entry(name) => (
                        plot::item_bars(current, base, source, name, &paths, theme, offset),
                        &paths,
                        selected_path.and_then(|p| paths.iter().position(|&q| q == p)),
                    ),
                };
                // An item is one kind, so only a shared scale tells its bars apart.
                let scale = match (self.config.scale, scope) {
                    (_, Scope::Entry(_)) | (config::Scale::Shared, _) => Scale::Shared,
                    (config::Scale::Each, Scope::All) => Scale::Each,
                };
                let widget = StackedBars {
                    rows: &bars,
                    scale,
                    progress,
                    names: self.config.bar_names,
                    style,
                };
                let mut state = self.bars.1;
                state.selected = selected;
                ratatui::widgets::StatefulWidget::render(widget, body, buf, &mut state);
                for (i, area) in widget.areas(body, &state) {
                    select(area, keys[i]);
                }
                self.bars.1 = state;
            }
            (Chart::Growth, _) => {
                let growth = match (base, growth) {
                    (_, Some(growth)) if !growth.bars.is_empty() => growth,
                    (None, _) => {
                        let text = "growth needs a second snapshot to compare with";
                        return self.chart_note(buf, body, text.to_owned());
                    }
                    (Some(_), None) => {
                        let text = "the baseline did not measure agents";
                        return self.chart_note(buf, body, text.to_owned());
                    }
                    (Some(base), Some(_)) => {
                        let text = format!(
                            "nothing moved by 1 MiB or more since {} ({})",
                            self.baseline_label(),
                            local_time(base.taken_at, offset)
                        );
                        return self.chart_note(buf, body, text);
                    }
                };
                let key = match scope {
                    Scope::All => under_cursor.map(RowId::entry),
                    Scope::Entry(_) => selected_path,
                };
                let mut state = self.bars.1;
                state.selected = key.and_then(|k| growth.keys.iter().position(|g| g == k));
                let widget = DivergingBars {
                    rows: &growth.bars,
                    style,
                };
                ratatui::widgets::StatefulWidget::render(widget, body, buf, &mut state);
                for (i, area) in widget.areas(body, &state) {
                    select(area, &growth.keys[i]);
                }
                self.bars.1 = state;
            }
            (Chart::Age, _) => {
                let now = self.now;
                let ages = plot::ages(current, source, scope, now, theme);
                let at = rows.get(cursor).map(|r| plot::Age::of(r.modified, now));
                let bars_height = 2 * ages.bars.len() as u16;
                let (bars_area, stale_area) = if body.height >= bars_height + 2 {
                    let [bars, _, stale] = Layout::vertical([
                        Constraint::Length(bars_height),
                        Constraint::Length(1),
                        Constraint::Fill(1),
                    ])
                    .areas(body);
                    (bars, Some(stale))
                } else {
                    (body, None)
                };
                if let Some(area) = stale_area {
                    let dim = Style::new().fg(theme.inactive_fg);
                    let main = Style::new().fg(theme.main_fg);
                    let line = Line::from(vec![
                        Span::styled(size(ages.stale), main),
                        Span::styled(" untouched for 90 days or more, ", dim),
                        Span::styled(size(ages.stale_rebuildable), main),
                        Span::styled(" of it rebuildable", dim),
                    ]);
                    Paragraph::new(line)
                        .wrap(Wrap { trim: true })
                        .render(area, buf);
                }
                let widget = StackedBars {
                    rows: &ages.bars,
                    scale: Scale::Shared,
                    progress: 1.0,
                    names: self.config.bar_names,
                    style,
                };
                let mut state = self.bars.1;
                state.selected = at.and_then(|a| ages.buckets.iter().position(|b| b.age == a));
                ratatui::widgets::StatefulWidget::render(widget, bars_area, buf, &mut state);
                self.bars.1 = state;
            }
            (Chart::Kinds, _) => {
                let now = plot::kinds(current, source, scope, theme);
                let then = base.map(|b| plot::kinds(b, source, scope, theme));
                KindsChart {
                    segments: &now,
                    then: then.as_deref(),
                    progress,
                    names: self.config.bar_names,
                    format: &size,
                    style,
                }
                .render(body, buf);
            }
            (Chart::Timeline, _) => {
                let (layers, samples) = plot::timeline(&self.snapshots, source, scope, theme);
                let first = samples
                    .first()
                    .map_or(String::new(), |s| local_day(s.time, offset));
                StackedArea {
                    layers: &layers,
                    samples: &samples,
                    now: self.now,
                    y_label: &size,
                    x_labels: (&first, "now"),
                    empty_text: "nothing to show yet",
                    style,
                }
                .render(body, buf);
            }
            (Chart::Treemap, _) => {
                let (keys, nodes) = match scope {
                    Scope::All => plot::entry_tiles(current, source, &names, selected_name, theme),
                    Scope::Entry(name) => {
                        plot::item_tiles(current, source, name, &paths, selected_path, theme)
                    }
                };
                let treemap = Treemap {
                    nodes: &nodes,
                    style,
                };
                treemap.render(body, buf);
                for (key, tile) in keys.into_iter().zip(treemap.tiles(body)) {
                    select(tile, key);
                }
            }
        }
    }

    /// `+3.20 GiB -1.10 GiB` in the grow and shrink colours, leaving out a side that has
    /// nothing.
    fn growth_totals(&self, growth: &plot::Growth) -> Vec<Span<'static>> {
        let t = &self.theme;
        let mut spans = Vec::new();
        for (bytes, color) in [
            (growth.grown as i64, t.grow),
            (-(growth.shrunk as i64), t.shrink),
        ] {
            if bytes == 0 {
                continue;
            }
            if !spans.is_empty() {
                spans.push(self.plain(" ", false));
            }
            spans.push(Span::styled(delta(bytes), Style::new().fg(color)));
        }
        spans
    }

    /// A line of dim text in place of a chart.
    fn chart_note(&self, buf: &mut Buffer, area: Rect, text: String) {
        Paragraph::new(text)
            .style(Style::new().fg(self.theme.inactive_fg))
            .wrap(Wrap { trim: true })
            .render(area, buf);
    }

    fn draw_agents(&self, buf: &mut Buffer, area: Rect, hits: &mut Hits) {
        let t = &self.theme;
        let mut panel = PanelBox::new(t.agents_box);
        panel
            .top_left
            .push(group(self.hot("agents", Action::Agents, true), None));
        let agents = self.current().and_then(|s| s.agents.as_deref());
        if let Some(agents) = agents {
            let total = agents.iter().map(Project::total).sum();
            let total = self.plain(size(total), false);
            panel.top_right.push(group(vec![total], None));
        }
        let inner = panel.draw(buf, area, hits);
        if inner.is_empty() {
            return;
        }
        let dim = Style::new().fg(t.inactive_fg);
        let Some(agents) = agents else {
            let text = "not measured in this snapshot";
            buf.set_stringn(inner.x, inner.y, text, usize::from(inner.width), dim);
            return;
        };
        let mut sorted: Vec<&Project> = agents.iter().collect();
        sorted.sort_by_key(|p| std::cmp::Reverse(p.total()));
        let height = usize::from(inner.height);
        let shown = if sorted.len() > height {
            height.saturating_sub(1)
        } else {
            sorted.len()
        };
        let names = sorted[..shown].iter().map(|p| p.name.as_str());
        let name_width = names
            .map(|n| width(&[Span::raw(n)]))
            .max()
            .unwrap_or(0)
            .min(22);
        let sizes: Vec<String> = sorted[..shown].iter().map(|p| size(p.total())).collect();
        let size_width = sizes
            .iter()
            .map(|s| width(&[Span::raw(s.as_str())]))
            .max()
            .unwrap_or(0);
        let bar_width = inner.width.saturating_sub(name_width + size_width + 4);
        let full = sorted.first().map_or(0, |p| p.total());
        let base = self.baseline().and_then(|b| b.agents.as_deref());
        let style = chart_style(t, self.config.graph_symbol);
        let progress = self.progress();
        let under_cursor = match self.source {
            Source::Agents => {
                let rows = self.rows();
                top_entry(&rows, self.cursor(&rows)).map(str::to_owned)
            }
            Source::Projects => None,
        };
        for (i, (agent, value)) in sorted[..shown].iter().zip(&sizes).enumerate() {
            let y = inner.y + i as u16;
            let id = RowId::Entry(agent.name.clone());
            hits.push(
                Rect::new(inner.x, y, inner.width, 1),
                Target::Select(Source::Agents, id),
            );
            let lit = under_cursor.as_deref() == Some(agent.name.as_str());
            let name_style = if lit {
                Style::new()
                    .fg(t.selected_fg)
                    .bg(t.selected_bg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::new().fg(t.main_fg)
            };
            let name = Span::styled(agent.name.clone(), name_style);
            buf.set_span(inner.x, y, &name, name_width);
            let now = plot::kinds_of(agent, t);
            let old = base.and_then(|b| b.iter().find(|a| a.name == agent.name));
            let then = old
                .filter(|o| o.total().abs_diff(agent.total()) >= MIB)
                .map(|o| plot::kinds_of(o, t));
            if bar_width > 0 {
                let frame = bar_frame(&now, then.as_deref(), full, bar_width, progress, &style);
                let at = Rect::new(inner.x + name_width + 2, y, bar_width, 1);
                draw_bar(buf, &frame, at, &style, false);
            }
            let value = Span::styled(value.clone(), Style::new().fg(t.main_fg));
            let x = inner.right() - width(std::slice::from_ref(&value));
            buf.set_span(x, y, &value, size_width);
        }
        if shown < sorted.len() {
            let more = format!("{} more", sorted.len() - shown);
            buf.set_stringn(
                inner.x,
                inner.y + shown as u16,
                more,
                usize::from(inner.width),
                dim,
            );
        }
    }

    fn draw_projects(&mut self, buf: &mut Buffer, area: Rect, hits: &mut Hits) {
        let rows = self.rows();
        let selected = self.cursor(&rows);
        let t = &self.theme;
        let mut panel = PanelBox::new(t.projects_box);
        let source = self.source;
        let projects = self.hot("projects", Action::Projects, source == Source::Projects);
        let mut title = group(projects, Some(Target::Source(Source::Projects)));
        title.push((self.plain(" ", false), None));
        title.push((
            self.plain("agents", source == Source::Agents),
            Some(Target::Source(Source::Agents)),
        ));
        panel.top_left.push(title);
        if let (Some(inside), false) = (&self.view().inside, self.config.tree) {
            let inside = self.plain(inside.clone(), true);
            panel.top_left.push(group(vec![inside], None));
        }
        let arrow = if self.reverse { " ↑" } else { "" };
        let labels = [
            ("tree".to_owned(), Action::Tree, self.config.tree),
            (
                format!("sort {}{arrow}", self.sort.name()),
                Action::Sort,
                true,
            ),
            (
                format!("since {}", self.baseline_label()),
                Action::Baseline,
                true,
            ),
        ];
        for (word, action, lit) in labels.into_iter().rev() {
            let label = self.hot(&word, action, lit);
            panel
                .top_right
                .push(group(label, Some(Target::Act(action))));
        }
        let position = match rows.len() {
            0 => "0/0".to_owned(),
            n => format!("{}/{n}", selected + 1),
        };
        panel
            .bottom_left
            .push(group(vec![self.plain(position, true)], None));
        panel.bottom_right.push(group(vec![self.scan_text()], None));
        let inner = panel.draw(buf, area, hits);
        if let Some(empty) = self.empty_text() {
            Paragraph::new(empty)
                .style(Style::new().fg(self.theme.inactive_fg))
                .wrap(Wrap { trim: true })
                .render(inner, buf);
            return;
        }
        let look = table::Look {
            theme: &self.theme,
            chart: chart_style(&self.theme, self.config.graph_symbol),
            tree: self.config.tree,
            now: self.now,
            utc_offset: self.utc_offset,
            progress: self.progress(),
        };
        let mut offset = self.view().offset;
        let drawn = table::draw(buf, inner, &rows, selected, &mut offset, &look);
        self.page = drawn.page;
        self.view_mut().offset = offset;
        for (area, region) in drawn.regions {
            let target = match region {
                table::Region::Header(sort) => Target::Column(sort),
                table::Region::Row(i) => Target::Row(rows[i].id.clone()),
                table::Region::Fold(i) => Target::Fold(rows[i].id.clone()),
            };
            hits.push(area, target);
        }
    }

    /// What the list says when it has no rows to show.
    fn empty_text(&self) -> Option<String> {
        let Some(current) = self.current() else {
            return Some(match &self.scan {
                ScanState::Running { .. } => {
                    format!("Scanning {} for the first time…", self.root.display())
                }
                _ => format!("No snapshot of {} yet.", self.root.display()),
            });
        };
        match (self.source, &current.agents) {
            (Source::Agents, None) => Some(
                "This snapshot did not measure AI agents. Turn on measure agents in the menu, then rescan."
                    .to_owned(),
            ),
            (Source::Agents, Some(agents)) if agents.is_empty() => {
                Some("No AI agent storage was found.".to_owned())
            }
            (Source::Projects, _) if current.projects.is_empty() => {
                Some(format!("{} has no folders.", self.root.display()))
            }
            _ => None,
        }
    }

    fn scan_text(&self) -> Span<'static> {
        let t = &self.theme;
        match &self.scan {
            ScanState::Running { total: 0, .. } => self.plain("scanning", true),
            ScanState::Running { done, total } => {
                self.plain(format!("scanning {done} of {total}"), true)
            }
            ScanState::Failed(err) => {
                Span::styled(format!("scan failed: {err}"), Style::new().fg(t.grow))
            }
            ScanState::Idle => match self.current() {
                Some(s) => self.plain(
                    format!("scanned {} ago", age(self.now - s.last_seen_at)),
                    false,
                ),
                None => self.plain("not scanned", false),
            },
        }
    }

    pub(super) fn baseline_label(&self) -> &'static str {
        match self.config.baseline {
            Baseline::Last => "last scan",
            Baseline::Day => "1 day",
            Baseline::Week => "7 days",
            Baseline::Oldest => "oldest",
        }
    }

    fn draw_hint(&self, buf: &mut Buffer, area: Rect) {
        let t = &self.theme;
        let mut spans = vec![Span::styled(
            "Every panel is hidden. Press ",
            Style::new().fg(t.main_fg),
        )];
        let wide = area.width >= WIDE;
        let panels: &[(Action, &str)] = if wide {
            &[
                (Action::Disk, "disk"),
                (Action::Chart, "chart"),
                (Action::Agents, "agents"),
                (Action::Projects, "projects"),
            ]
        } else if area.width >= NARROW {
            &[
                (Action::Projects, "projects"),
                (Action::Chart, "chart"),
                (Action::Disk, "disk"),
            ]
        } else {
            &[(Action::Projects, "projects")]
        };
        for (i, (action, name)) in panels.iter().enumerate() {
            let Some(key) = self.bindings.first(*action) else {
                continue;
            };
            if i > 0 {
                spans.push(Span::styled(", ", Style::new().fg(t.main_fg)));
            }
            spans.push(Span::styled(
                key,
                Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(format!(" {name}"), Style::new().fg(t.main_fg)));
        }
        spans.push(Span::styled(
            " to show them again.",
            Style::new().fg(t.main_fg),
        ));
        let y = area.y + area.height / 2;
        Paragraph::new(Line::from(spans).centered())
            .wrap(Wrap { trim: true })
            .render(Rect::new(area.x, y, area.width, area.bottom() - y), buf);
    }

    /// Key hints, each running its action under a click, then the status and warnings on the
    /// right. A hidden panel gets a hint to show it again.
    fn draw_footer(&self, buf: &mut Buffer, area: Rect, hits: &mut Hits) {
        let t = &self.theme;
        let key = Style::new().fg(t.hi_fg).add_modifier(Modifier::BOLD);
        let word = Style::new().fg(t.inactive_fg);
        let mut right = Vec::new();
        if let Some(status) = &self.status {
            right.push(Span::styled(format!("{status}  "), Style::new().fg(t.grow)));
        }
        let warnings = self.warning_count();
        if warnings > 0 {
            let s = if warnings == 1 { "" } else { "s" };
            right.push(Span::styled(
                format!("{warnings} warning{s}"),
                Style::new().fg(t.grow),
            ));
        }
        let right_width = width(&right).min(area.width);
        buf.set_line(
            area.right() - right_width,
            area.y,
            &Line::from(right),
            right_width,
        );
        let room = area.width.saturating_sub(right_width + 2);
        let end = area.x + room;
        let mut x = area.x;
        let act = |action| Some(Target::Act(action));
        let mut hints: Vec<Group> = Vec::new();
        let move_keys = [
            self.bindings.first(Action::Down),
            self.bindings.first(Action::Up),
        ];
        if let [Some(down), Some(up)] = move_keys {
            hints.push(vec![
                (Span::styled(down, key), act(Action::Down)),
                (Span::styled(up, key), act(Action::Up)),
                (Span::styled(" move", word), None),
            ]);
        }
        let panels = [
            (Panel::Disk, Action::Disk),
            (Panel::Chart, Action::Chart),
            (Panel::Agents, Action::Agents),
            (Panel::Projects, Action::Projects),
        ];
        let hidden = panels
            .into_iter()
            .filter(|&(p, _)| !self.shown(p))
            .map(|(p, action)| (action, format!("show {}", p.key())));
        let other = self.source.other().name();
        let named = hidden.chain(
            [
                (Action::In, "in"),
                (Action::Out, "out"),
                (Action::Source, other),
                (Action::Tree, "tree"),
                (Action::Sort, "sort"),
                (Action::NextChart, "chart"),
                (Action::Baseline, "baseline"),
                (Action::Rescan, "rescan"),
                (Action::Menu, "menu"),
                (Action::Help, "help"),
                (Action::Quit, "quit"),
            ]
            .map(|(action, name)| (action, name.to_owned())),
        );
        for (action, name) in named {
            if let Some(k) = self.bindings.first(action) {
                let spans = vec![Span::styled(k, key), Span::styled(format!(" {name}"), word)];
                hints.push(group(spans, act(action)));
            }
        }
        for hint in hints {
            if x + group_width(&hint) > end {
                break;
            }
            for (span, target) in hint {
                let w = width(std::slice::from_ref(&span));
                let after = put(buf, x, area.y, vec![span], w);
                if let Some(target) = target {
                    hits.push(Rect::new(x, area.y, after - x, 1), target);
                }
                x = after;
            }
            x += 2;
        }
    }

    fn warning_count(&self) -> usize {
        self.warnings.len() + self.theme_warnings.len() + self.key_warnings.len()
    }

    fn baseline(&self) -> Option<&Snapshot> {
        self.comparison.as_ref().map(|(i, _)| &self.snapshots[*i])
    }
}

/// The name of the top-level entry the cursor's row is or belongs to.
fn top_entry(rows: &[Row], cursor: usize) -> Option<&str> {
    let mut row = rows.get(cursor)?;
    while let Some(parent) = &row.parent {
        match rows.iter().find(|r| &r.id == parent) {
            Some(up) => row = up,
            None => break,
        }
    }
    Some(row.id.entry())
}
