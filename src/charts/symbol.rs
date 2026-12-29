use super::{LEFT_EIGHTHS, LOWER_EIGHTHS};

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
    /// A cell filled from the right, for a bar that grows leftward, indexed like `fill` with
    /// its own step.
    pub fill_right: &'static [&'static str],
    /// The unused part of a bar.
    pub track: &'static str,
    /// What a shrunk bar left.
    pub hatch: &'static str,
    /// The old total of a grown bar, in the left or the right half of its cell.
    pub marker: [&'static str; 2],
}

/// Eighths of a cell per step of `fill`.
pub(super) fn step(fill: &[&str]) -> u32 {
    8 / (fill.len() as u32 - 1)
}

const BRAILLE_BAR: BarGlyphs = BarGlyphs {
    fill: &[" ", "⡇", "⣿"],
    fill_right: &[" ", "⢸", "⣿"],
    track: "⠤",
    hatch: "⡜",
    marker: ["▏", "▕"],
};

const BLOCK_BAR: BarGlyphs = BarGlyphs {
    fill: &LEFT_EIGHTHS,
    // Unicode has right-aligned blocks only for an eighth and a half.
    fill_right: &[" ", "▐", "█"],
    track: "─",
    hatch: "╱",
    marker: ["▏", "▕"],
};

const TTY_BAR: BarGlyphs = BarGlyphs {
    fill: &[" ", "■"],
    fill_right: &[" ", "■"],
    track: "·",
    hatch: "/",
    marker: ["│", "│"],
};

/// Dot bits of the left and right braille columns, bottom dot first.
const DOTS: [[u8; 4]; 2] = [[0x40, 0x04, 0x02, 0x01], [0x80, 0x20, 0x10, 0x08]];

/// Bottom-aligned halves of a cell, indexed by halves.
const LOWER_HALVES: [char; 3] = [' ', '▄', '█'];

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

    /// Points across and levels up in each cell of a graph.
    pub(super) fn grid(self) -> (usize, u32) {
        match self {
            Symbol::Braille => (2, 4),
            Symbol::Block => (1, 8),
            Symbol::Tty => (1, 2),
        }
    }

    /// The glyph of a graph cell whose point columns are filled `up` levels from its
    /// bottom. Only the first [`grid`](Self::grid) columns count.
    pub(super) fn graph_cell(self, up: [u32; 2]) -> char {
        let level = |side: usize| up[side].min(self.grid().1) as usize;
        match self {
            Symbol::Braille => {
                let bits = (0..2).fold(0, |acc, side| {
                    DOTS[side][..level(side)]
                        .iter()
                        .fold(acc, |acc, bit| acc | bit)
                });
                char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ')
            }
            Symbol::Block => LOWER_EIGHTHS[level(0)],
            Symbol::Tty => LOWER_HALVES[level(0)],
        }
    }
}
