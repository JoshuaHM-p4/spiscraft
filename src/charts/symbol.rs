use super::LEFT_EIGHTHS;

/// The characters bars and graphs are drawn with, as btop's `graph_symbol`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Symbol {
    /// Braille dots, two across and four up per cell.
    #[default]
    Braille,
    /// Solid blocks in eighths of a cell.
    Block,
    /// Whole squares and half blocks that a Linux console font has.
    Tty,
}

/// How a horizontal bar is drawn in one symbol.
pub(super) struct BarGlyphs {
    /// A cell filled from the left, indexed by steps. A step is `8 / (len - 1)` eighths of a
    /// cell, and a bar is drawn in whole steps.
    pub fill: &'static [&'static str],
    /// The unused part of a bar.
    pub track: &'static str,
    /// What a shrunk bar left.
    pub hatch: &'static str,
    /// The old total of a grown bar, in the left or the right half of its cell.
    pub marker: [&'static str; 2],
}

impl BarGlyphs {
    /// Eighths of a cell per step.
    pub fn step(&self) -> u32 {
        8 / (self.fill.len() as u32 - 1)
    }
}

const BRAILLE_BAR: BarGlyphs = BarGlyphs {
    fill: &[" ", "⡇", "⣿"],
    track: "⠤",
    hatch: "⡜",
    marker: ["⡇", "⢸"],
};

const BLOCK_BAR: BarGlyphs = BarGlyphs {
    fill: &LEFT_EIGHTHS,
    track: "─",
    hatch: "╱",
    marker: ["▏", "▕"],
};

const TTY_BAR: BarGlyphs = BarGlyphs {
    fill: &[" ", "■"],
    track: "·",
    hatch: "/",
    marker: ["│", "│"],
};

impl Symbol {
    pub(super) fn bar(self) -> &'static BarGlyphs {
        match self {
            Symbol::Braille => &BRAILLE_BAR,
            Symbol::Block => &BLOCK_BAR,
            Symbol::Tty => &TTY_BAR,
        }
    }

    /// Whether a cell where two colours meet shows the second as its background, so that
    /// both keep their exact share of the cell.
    pub(super) fn shares_cells(self) -> bool {
        self == Symbol::Block
    }
}
