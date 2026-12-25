//! Line builders for the timer cluster.

use crate::theme::Theme;
use masys_view::format::human_duration;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// One timer's row: what the app resolved, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimerRow {
    pub name: String,
    pub activates: String,
    pub next_in_ms: Option<u64>,
    pub last_ago_ms: Option<u64>,
    pub children: bool,
    pub activated_failed: bool,
}

/// One timer: when it next fires, when it last did, and whether that run
/// worked.
///
/// The failure marker is about the unit the timer *activates*, not the
/// timer itself. A timer stays `active` while the job it runs is broken,
/// which is exactly how a nightly job fails for a month unnoticed.
pub fn timer_line(row: &TimerRow, theme: &Theme, name_width: usize) -> Line<'static> {
    let (glyph, color) = if row.activated_failed {
        ("x", theme.severity_dead)
    } else {
        (".", theme.info)
    };
    // Every timer runs something, so every timer can open - `>` when shut
    // rather than a blank, unlike a unit row where most cannot.
    let marker = if row.children { "v" } else { ">" };
    let next = match row.next_in_ms {
        Some(left) => format!("in {}", human_duration(left)),
        // Not a fault - a monotonic timer whose reference point has
        // passed has no next elapse either - so it says what it is.
        None => "not scheduled".to_string(),
    };
    let last = match row.last_ago_ms {
        Some(ago) => format!("{} ago", human_duration(ago)),
        None => "never run".to_string(),
    };
    // The activated unit usually differs from the timer only in suffix,
    // so it is named only when it is not the obvious one.
    let tail = match row.name.strip_suffix(".timer") {
        Some(stem) if row.activates == format!("{stem}.service") => String::new(),
        _ => format!("  {}", row.activates),
    };
    Line::from(vec![
        Span::styled(format!("{glyph} {marker} "), Style::default().fg(color)),
        Span::styled(
            format!(
                "{:<name_width$.name_width$}  {next:<18}{last:<16}{tail}",
                row.name
            ),
            // A timer whose job is broken is the case the section exists
            // for, so the row carries it rather than only the glyph.
            if row.activated_failed {
                Style::default().fg(theme.severity_dead)
            } else {
                Style::default()
            },
        ),
    ])
}

pub fn timer_lines(rows: &[TimerRow], theme: &Theme) -> Vec<Line<'static>> {
    let name_width = rows
        .iter()
        .map(|r| r.name.width())
        .max()
        .unwrap_or(0)
        .min(32);
    rows.iter()
        .map(|row| timer_line(row, theme, name_width))
        .collect()
}
