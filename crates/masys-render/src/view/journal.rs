//! Line builders for the journal cluster.

use super::format::local_time;
use crate::theme::Theme;
use masys_domain::journal::{Entry, Priority};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

fn priority_style(priority: Priority, theme: &Theme) -> (&'static str, Color) {
    match priority {
        Priority::Emergency | Priority::Alert | Priority::Critical | Priority::Error => {
            ("!", theme.severity_urgent)
        }
        Priority::Warning => ("~", theme.severity_warning),
        Priority::Notice | Priority::Info | Priority::Debug => (".", theme.info),
    }
}

/// Exactly `n` ASCII digits, and what follows them.
fn digits(text: &str, n: usize) -> Option<&str> {
    let bytes = text.as_bytes();
    (bytes.len() >= n && bytes[..n].iter().all(|b| b.is_ascii_digit())).then(|| &text[n..])
}

/// `.123456`, if it is there. Not consumed unless a digit follows the
/// dot, so a message opening `21:17:57.` keeps its full stop.
fn fraction(text: &str) -> &str {
    match text
        .strip_prefix('.')
        .and_then(|rest| digits(rest, 1).map(|_| rest))
    {
        Some(rest) => rest.trim_start_matches(|c: char| c.is_ascii_digit()),
        None => text,
    }
}

/// `Z`, `-0400` or `+02:00`, if it is there. Anything half-formed is left
/// where it is rather than half-eaten.
fn zone(text: &str) -> &str {
    if let Some(rest) = text.strip_prefix('Z') {
        return rest;
    }
    let Some(rest) = text
        .strip_prefix(['+', '-'])
        .and_then(|rest| digits(rest, 2))
    else {
        return text;
    };
    digits(rest.strip_prefix(':').unwrap_or(rest), 2).unwrap_or(text)
}

/// What follows the sender's own timestamp, when the message opens with
/// one: `YYYY-MM-DD`, a `T` or a space, `HH:MM:SS`, and optionally
/// fractional seconds and a zone.
fn after_sender_timestamp(message: &str) -> Option<&str> {
    let rest = digits(message, 4)?.strip_prefix('-')?;
    let rest = digits(rest, 2)?.strip_prefix('-')?;
    let rest = digits(rest, 2)?.strip_prefix(['T', ' '])?;
    let rest = digits(rest, 2)?.strip_prefix(':')?;
    let rest = digits(rest, 2)?.strip_prefix(':')?;
    Some(zone(fraction(digits(rest, 2)?)))
}

/// Drops the timestamp a daemon stamped onto its own line.
///
/// journald records when it received an entry, and masys draws that in a
/// column of its own - but a sender that also timestamps its text puts a
/// second copy in the message, with a date the column deliberately omits.
/// On this host that is 12% of all journal lines: syncthing, docker and
/// anything else logging in RFC 3339.
///
/// Only a *leading* stamp is dropped. A date inside a sentence is the
/// message, and cutting it would be editing what a unit said. A line that
/// is nothing but a stamp is left whole too - a blank row says less than
/// a redundant one.
fn strip_sender_timestamp(message: &str) -> &str {
    match after_sender_timestamp(message) {
        // Whitespace rather than a space: the otel collector separates
        // its fields with tabs, and it is the single largest source of
        // RFC 3339 lines on this host.
        Some(rest) if rest.starts_with(char::is_whitespace) && !rest.trim_start().is_empty() => {
            rest.trim_start()
        }
        _ => message,
    }
}

/// One journal line: local time, the owning unit, the message.
///
/// An entry with no `_SYSTEMD_UNIT` came from the kernel, and says so
/// rather than leaving the column blank - "no unit" and "the kernel" are
/// the same fact here, and naming it is more useful than a gap.
pub fn journal_line(
    entry: &Entry,
    theme: &Theme,
    unit_width: usize,
    scope: Option<&str>,
) -> Line<'static> {
    let (glyph, color) = priority_style(entry.priority, theme);
    // A row in a buffer already scoped to one unit says nothing by naming
    // it again - but `journalctl -u foo` also returns pid 1's messages
    // *about* foo, stamped `init.scope`, and those do have something to
    // say. So the column is printed only where it differs.
    let unit = match entry_unit(entry, scope) {
        Some(unit) => unit,
        None => {
            let message = strip_sender_timestamp(&entry.message).replace(['\n', '\t'], " ");
            return Line::from(vec![
                Span::styled(format!("{glyph} "), Style::default().fg(color)),
                Span::styled(
                    format!("{}  ", local_time(entry.timestamp_ms)),
                    Style::default().fg(theme.info),
                ),
                Span::raw(message),
            ]);
        }
    };
    let padding = " ".repeat(unit_width.saturating_sub(unit.width()));
    // Messages are arbitrary and carry newlines and tabs; a row is a row.
    // A tab draws as nothing at all, which glued tab-separated fields
    // together into `...-0600infoadapter/receiver.go:41`.
    let message = strip_sender_timestamp(&entry.message).replace(['\n', '\t'], " ");
    Line::from(vec![
        Span::styled(format!("{glyph} "), Style::default().fg(color)),
        Span::styled(
            format!("{}  ", local_time(entry.timestamp_ms)),
            Style::default().fg(theme.info),
        ),
        Span::raw(format!("{unit}{padding}  {message}")),
    ])
}

/// The unit a row has to name, or `None` when the buffer already names it.
fn entry_unit(entry: &Entry, scope: Option<&str>) -> Option<String> {
    // No `_SYSTEMD_UNIT` at all means the kernel, which is worth saying:
    // "no unit" and "the kernel" are the same fact here, and naming it is
    // more useful than a gap.
    let unit = entry.unit.clone().unwrap_or_else(|| "kernel".to_string());
    (Some(unit.as_str()) != scope).then_some(unit)
}

pub fn journal_lines(entries: &[Entry], theme: &Theme, scope: Option<&str>) -> Vec<Line<'static>> {
    let unit_width = entries
        .iter()
        .filter_map(|e| entry_unit(e, scope))
        .map(|unit| unit.width())
        // A single pathological unit name should not push every message
        // off the right edge.
        .max()
        .unwrap_or(0)
        .min(28);
    entries
        .iter()
        .map(|entry| journal_line(entry, theme, unit_width, scope))
        .collect()
}
