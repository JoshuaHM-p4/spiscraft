//! The spiscraft wordmark from `assets/wordmark.ans`, with its ANSI colours as authored.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

const WORDMARK: &str = include_str!("../../assets/wordmark.ans");

/// Columns the wordmark needs, borders not counted.
pub const WIDTH: u16 = 144;

/// The wordmark's lines, its SGR codes turned into styles.
pub fn lines() -> Vec<Line<'static>> {
    WORDMARK.lines().map(parse_line).collect()
}

fn parse_line(text: &str) -> Line<'static> {
    let mut spans = Vec::new();
    let mut style = Style::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("\x1b[")
            && let Some(end) = after.find('m')
        {
            style = apply(style, &after[..end]);
            rest = &after[end + 1..];
            continue;
        }
        let next = rest.find('\x1b').filter(|&i| i > 0).unwrap_or(rest.len());
        spans.push(Span::styled(rest[..next].to_owned(), style));
        rest = &rest[next..];
    }
    Line::from(spans)
}

const ANSI: [Color; 8] = [
    Color::Black,
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::Gray,
];

const BRIGHT: [Color; 8] = [
    Color::DarkGray,
    Color::LightRed,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightBlue,
    Color::LightMagenta,
    Color::LightCyan,
    Color::White,
];

/// Applies the parameters of one SGR sequence, such as `0;92;42`.
fn apply(mut style: Style, params: &str) -> Style {
    for code in params.split(';').map(|p| p.parse::<u8>().unwrap_or(0)) {
        style = match code {
            0 => Style::new(),
            1 => style.add_modifier(Modifier::BOLD),
            2 => style.add_modifier(Modifier::DIM),
            30..=37 => style.fg(ANSI[usize::from(code - 30)]),
            39 => style.fg(Color::Reset),
            40..=47 => style.bg(ANSI[usize::from(code - 40)]),
            49 => style.bg(Color::Reset),
            90..=97 => style.fg(BRIGHT[usize::from(code - 90)]),
            100..=107 => style.bg(BRIGHT[usize::from(code - 100)]),
            _ => style,
        };
    }
    style
}
