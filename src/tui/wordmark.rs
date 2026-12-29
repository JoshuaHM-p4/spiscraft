//! The spiscraft wordmark from `assets/wordmark.ans`, its ANSI colours mapped onto the
//! theme's wordmark slots.

use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::theme::Theme;

const WORDMARK: &str = include_str!("../../assets/wordmark.ans");

/// Columns the wordmark needs, borders not counted.
pub const WIDTH: u16 = 144;

/// The wordmark's lines in `theme`'s colours.
pub fn lines(theme: &Theme) -> Vec<Line<'static>> {
    WORDMARK
        .lines()
        .map(|line| parse_line(line, theme))
        .collect()
}

fn parse_line(text: &str, theme: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    let mut style = Style::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("\x1b[")
            && let Some(end) = after.find('m')
        {
            style = apply(style, &after[..end], theme);
            rest = &after[end + 1..];
            continue;
        }
        let next = rest.find('\x1b').filter(|&i| i > 0).unwrap_or(rest.len());
        spans.push(Span::styled(rest[..next].to_owned(), style));
        rest = &rest[next..];
    }
    Line::from(spans)
}

/// Applies the parameters of one SGR sequence, such as `0;92;42`. The art was drawn in bright
/// green for lit segments, green for their edges and bright black for unlit segments; any
/// other code, such as the white it sets on spaces, draws nothing that shows.
fn apply(mut style: Style, params: &str, theme: &Theme) -> Style {
    for code in params.split(';') {
        style = match code {
            "0" => Style::new(),
            "92" => style.fg(theme.wordmark_lit),
            "32" => style.fg(theme.wordmark_edge),
            "42" => style.bg(theme.wordmark_edge),
            "90" => style.fg(theme.wordmark_unlit),
            _ => style,
        };
    }
    style
}
