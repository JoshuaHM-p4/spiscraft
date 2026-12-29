//! The mouse: each draw fills a table of the screen's clickable regions, and a click or a
//! wheel step does what the topmost region under it stands for.

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use super::menu::{Help, Menu, Section};
use super::{App, Effect, Overlay};
use crate::tui::keys::Action;
use crate::tui::list::{RowId, Sort, Source};

/// Rows the wheel moves the list per step.
const WHEEL_ROWS: isize = 3;
/// Lines the wheel scrolls help per step.
const WHEEL_LINES: u16 = 3;

/// What a region of the screen does under the mouse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    /// The list or a panel of the left column: the wheel moves the list cursor.
    Scroll,
    /// A list row: a click selects it, and a click on the selected row goes in.
    Row(RowId),
    /// The `[+]` or `[-]` of a list row.
    Fold(RowId),
    /// A column header: sorts by it, or reverses the order when it is the sort already.
    Column(Sort),
    /// Shows this source in the list.
    Source(Source),
    /// Does what the action's key does.
    Act(Action),
    /// Selects this row in the list of this source.
    Select(Source, RowId),
    /// The menu's box. A click outside it closes the menu.
    Menu,
    /// An option or an action in the menu, by index in its section.
    MenuRow(usize),
    MenuSection(Section),
    /// The help box.
    Help,
}

/// The clickable regions of the last frame, in drawing order.
#[derive(Default)]
pub(super) struct Hits(Vec<(Rect, Target)>);

impl Hits {
    pub(super) fn push(&mut self, area: Rect, target: Target) {
        if !area.is_empty() {
            self.0.push((area, target));
        }
    }

    /// The targets under `x` and `y`, the last drawn first.
    fn at(&self, x: u16, y: u16) -> Vec<Target> {
        let position = Position::new(x, y);
        let under = self.0.iter().rev().filter(|(r, _)| r.contains(position));
        under.map(|(_, t)| t.clone()).collect()
    }
}

impl App {
    /// Whether the run loop should capture the mouse.
    pub fn captures_mouse(&self) -> bool {
        self.config.mouse
    }

    /// A mouse event over the last frame drawn. Left clicks and wheel steps count; other
    /// buttons, drags and moves do nothing.
    pub fn handle_mouse(&mut self, event: MouseEvent) -> Option<Effect> {
        let wheel = match event.kind {
            MouseEventKind::Down(MouseButton::Left) => None,
            MouseEventKind::ScrollDown => Some(1),
            MouseEventKind::ScrollUp => Some(-1),
            _ => return None,
        };
        self.status = None;
        self.g_pending = false;
        let under = self.hits.at(event.column, event.row);
        match std::mem::replace(&mut self.overlay, Overlay::None) {
            Overlay::Menu(menu) => return self.menu_mouse(menu, wheel, &under),
            Overlay::Help(help) => {
                self.help_mouse(help, wheel, &under);
                return None;
            }
            Overlay::None => {}
        }
        if let Some(by) = wheel {
            if under.contains(&Target::Scroll) {
                self.move_by(by * WHEEL_ROWS);
            }
            return None;
        }
        match under.into_iter().next()? {
            Target::Row(id) => {
                let rows = self.rows();
                let at = rows.iter().position(|r| r.id == id)?;
                if at == self.cursor(&rows) {
                    self.go_in();
                } else {
                    self.select(&rows, at);
                }
            }
            Target::Fold(id) => {
                let rows = self.rows();
                let at = rows.iter().position(|r| r.id == id)?;
                self.select(&rows, at);
                let name = id.entry().to_owned();
                let expanded = &mut self.view_mut().expanded;
                if !expanded.remove(&name) {
                    expanded.insert(name);
                }
            }
            Target::Column(sort) if sort == self.sort => self.reverse = !self.reverse,
            Target::Column(sort) => {
                self.sort = sort;
                self.reverse = false;
            }
            Target::Source(source) => self.source = source,
            Target::Act(action) => return self.act(action),
            Target::Select(source, id) => self.select_id(source, &id),
            _ => {}
        }
        None
    }

    /// Shows `source` and puts the cursor on `id`, going out of an entry when the row is not
    /// in it.
    fn select_id(&mut self, source: Source, id: &RowId) {
        self.source = source;
        let mut rows = self.rows();
        if !rows.iter().any(|r| &r.id == id) && matches!(id, RowId::Entry(_)) {
            self.view_mut().inside = None;
            rows = self.rows();
        }
        if let Some(at) = rows.iter().position(|r| &r.id == id) {
            self.select(&rows, at);
        }
    }

    /// While a key or a directory is awaited, only a click outside the box does anything: it
    /// cancels the wait.
    fn menu_mouse(
        &mut self,
        mut menu: Menu,
        wheel: Option<isize>,
        under: &[Target],
    ) -> Option<Effect> {
        let inside = under.contains(&Target::Menu);
        match (wheel, inside, menu.waiting()) {
            (Some(by), true, false) => menu.step(by),
            (Some(_), ..) | (None, true, true) => {}
            (None, false, true) => menu.browse(),
            (None, false, false) => {
                self.close_menu();
                return None;
            }
            (None, true, false) => match under.first() {
                Some(&Target::MenuRow(i)) if i == menu.cursor() => self.activate(&mut menu),
                Some(&Target::MenuRow(i)) => menu.select(i),
                Some(&Target::MenuSection(section)) => menu.show(section),
                _ => {}
            },
        }
        self.overlay = Overlay::Menu(menu);
        None
    }

    /// Any click closes help, and the wheel over it scrolls it.
    fn help_mouse(&mut self, mut help: Help, wheel: Option<isize>, under: &[Target]) {
        match wheel {
            None => return,
            Some(by) if under.contains(&Target::Help) => help.scroll_by(by, WHEEL_LINES),
            Some(_) => {}
        }
        self.overlay = Overlay::Help(help);
    }
}
