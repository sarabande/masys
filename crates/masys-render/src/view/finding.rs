//! Line builders for the finding cluster.

use super::format::severity_style;
use crate::theme::Theme;
use masys_domain::finding::Severity;
use masys_view::presentation::Presentation;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// One finding row, its label padded to a width the caller measured
/// across the section.
///
/// Takes the row rather than the finding: everything drawn here except
/// the colour comes from `Presentation`, and the colour comes from
/// `Severity`. This crate makes no decision about a finding any more -
/// it turns six answers into spans.
fn finding_line_padded(row: &FindingRow, theme: &Theme, label_width: usize) -> Line<'static> {
    let p = &row.presentation;
    // A label-less finding is never padded - its text is the tail whole,
    // and padding an empty label would just indent it out of line.
    let text = match p.label() {
        // Padded by hand rather than with `{label:<label_width$}`: the
        // format width specifier counts chars, which is the very thing
        // `label_width` is measured in display columns to avoid.
        Some(label) => {
            let padding = " ".repeat(label_width.saturating_sub(label.width()));
            format!("{label}{padding}{}", p.tail())
        }
        None => p.tail().to_string(),
    };
    Line::from(vec![
        Span::styled(
            format!("{} ", p.glyph()),
            severity_style(Some(row.severity), theme),
        ),
        Span::raw(text),
    ])
}

/// One finding, as the two things drawing it needs.
///
/// A pair rather than a `&Node`, because `finding_lines` is handed a
/// *section* and a slice of nodes cannot be narrowed to one variant. The
/// severity lives on the `Finding` and everything else on its
/// `Presentation`; both are already on the node, and `build_items` takes
/// them off it.
#[derive(Debug, Clone)]
pub struct FindingRow {
    pub severity: Severity,
    pub presentation: Presentation,
}

/// One section's findings, with their labels padded to a common width so
/// the columns after them line up.
///
/// The mockup aligns *within* a section, which a single-finding function
/// cannot do because it cannot see its siblings - so pass one section's
/// worth: a wider slice over-pads the narrow section, a narrower one
/// gives up alignment altogether.
///
/// **The only way in, and it was not.** A `finding_line` sat here taking
/// one row and passing a width of `0`, and nothing but tests ever called
/// it - nineteen of them, aimed at a path `build_items` never takes,
/// with the padding argument that is the most likely thing to be wrong
/// hidden behind a constant. A single-row slice through here gives the
/// same line, because the width is the maximum over the slice and the
/// maximum of one label is its own width.
///
/// The glyph maps onto severity tiers rather than onto the fourteen
/// `FindingKind` variants - `x` (dead), `~`/`^` (unstable or under
/// pressure, not yet dead), `!` (urgent) - matching how the mockup
/// actually reads. Both it and the colour arrive decided: `Presentation`
/// chose the first and `Severity` the second, and this crate chooses
/// neither.
pub fn finding_lines(rows: &[FindingRow], theme: &Theme) -> Vec<Line<'static>> {
    let label_width = rows
        .iter()
        .filter_map(|row| row.presentation.label())
        // Terminal columns, not bytes and not chars: a CJK mount point is
        // one char but two columns wide, and a combining mark is one char
        // but zero columns, so any other measure skews the tail column.
        .map(UnicodeWidthStr::width)
        .max()
        .unwrap_or(0);
    rows.iter()
        .map(|row| finding_line_padded(row, theme, label_width))
        .collect()
}
