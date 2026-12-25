//! Line builders for the package cluster.

use crate::theme::Theme;
use masys_domain::platform::Package;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// One installed package: name, then version.
///
/// The version is dimmed, for the reason every secondary column in masys
/// is: the operator scanning this buffer is looking for a *name*, and a
/// column of versions at full weight competes with the thing being looked
/// for.
/// The column is padded by display width, not by `char` count. `{:<n}`
/// counts `char`s, and `package_lines` measures the column with
/// `.width()` - so on a name carrying a wide or combining character the
/// two disagreed and the version column stepped out of line.
/// `filesystem_line` pads the same way for the same reason.
pub fn package_line(package: &Package, theme: &Theme, name_width: usize) -> Line<'static> {
    let padding = " ".repeat(name_width.saturating_sub(package.name.width()));
    Line::from(vec![
        Span::raw(format!("{}{padding}  ", package.name)),
        Span::styled(package.version.clone(), Style::default().fg(theme.info)),
    ])
}

/// A section's packages, the name column sized to the widest of them.
///
/// Measured rather than a constant, the same rule every other columnar
/// section in masys follows: a fixed width either truncates
/// `linux-firmware` or leaves a gap on a host whose longest name is
/// `git`.
pub fn package_lines(packages: &[Package], theme: &Theme) -> Vec<Line<'static>> {
    let name_width = packages
        .iter()
        .map(|package| package.name.width())
        .max()
        .unwrap_or(0);
    packages
        .iter()
        .map(|package| package_line(package, theme, name_width))
        .collect()
}
