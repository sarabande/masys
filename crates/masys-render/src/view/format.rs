//! Line builders for the format cluster.

use crate::theme::Theme;
use masys_domain::finding::Severity;
use ratatui::style::Style;

/// `12_000_000_000 -> "11G"`. Binary units (1024-based, matching `df -h`
/// under the hood), zero decimals once the value reaches double digits in
/// its unit - matching the mockup's `12G`/`61M`, not `11.18G`.
/// Breaks a Unix millisecond timestamp into local calendar fields.
///
/// Via `localtime_r` rather than pulling in `chrono` or `time` for two
/// labels, and deliberately not UTC: an operator reading a journal line
/// stamped six hours off will distrust every other number on the screen.
/// `localtime_r` goes through the C library, so it follows the same zone
/// systemd and the journal itself use.
fn local_fields(ms: u64) -> Option<libc::tm> {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: `tm` is zeroed and correctly sized, and `localtime_r`
    // writes into it rather than returning a shared static the way
    // `localtime` does. A null return means the timestamp is
    // unrepresentable, which is the one case not handled by reading it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        None
    } else {
        Some(tm)
    }
}

/// `HH:MM:SS` in local time - the journal's own column.
pub fn local_time(ms: u64) -> String {
    match local_fields(ms) {
        Some(tm) => format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec),
        None => "--:--:--".to_string(),
    }
}

/// `YYYY-MM-DD HH:MM` in local time - the status header's clock.
pub fn local_datetime(ms: u64) -> String {
    match local_fields(ms) {
        Some(tm) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min
        ),
        None => String::new(),
    }
}

/// `YYYY-MM-DD` in local time, for a row where the hour says nothing - an
/// input's upstream commit is a day, not a minute.
///
/// `-` rather than an empty column for a timestamp that cannot be
/// represented, the same shrug the rest of this module prints for a
/// reading it does not have.
pub(super) fn local_date(ms: u64) -> String {
    match local_fields(ms) {
        Some(tm) => format!(
            "{:04}-{:02}-{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday
        ),
        None => "-".to_string(),
    }
}

/// A `[####------]` bar. The design's gauge widget, in the one place a
/// percentage is the whole point.
///
/// Filled cells round *down*, so a filesystem at 99.6% shows one empty
/// cell rather than a full bar: "nearly full" and "full" are different
/// operational states, and a bar that saturates early stops
/// distinguishing them exactly when it matters.
pub fn gauge(percent: f32, width: usize) -> String {
    let clamped = percent.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * width as f32).floor() as usize;
    let filled = filled.min(width);
    format!("[{}{}]", "#".repeat(filled), "-".repeat(width - filled))
}

/// The colour a severity draws in - the whole of what this crate decides
/// about one, and now the only place it decides it.
///
/// It never sees a figure, which is the point: the thresholds, the PSI
/// lines and the rule that compares them all live in masys-domain, and
/// the session applies them. If this function grew a number it would
/// become a second opinion, and the colour and the finding beneath it
/// could disagree.
///
/// They did, for months, by a route this doc did not cover: the overview
/// came through here and the findings did not. `finding_tail` picked a
/// `theme.severity_*` field per variant, so one PSI reading was
/// light-red on the System line and yellow on the row detailing it. Both
/// paths land here now, which is what makes the sentence above true of
/// the whole crate rather than of one caller.
///
/// `Normal` is the terminal's own foreground rather than a colour of its
/// own - `unit_row_style` draws a healthy unit the same way, and for the
/// same reason: a colour on the common case is a colour that means
/// nothing. That leaves it visibly apart from the dim grey the facts
/// around it use, which is what keeps "measured, and fine" from looking
/// like "never measured".
pub(super) fn severity_style(severity: Option<Severity>, theme: &Theme) -> Style {
    match severity {
        // Nothing to say, in the two ways there are of having nothing to
        // say: no rule exists, or the rule's input was never read.
        None | Some(Severity::Unknown) => Style::default().fg(theme.info),
        Some(Severity::Normal) => Style::default(),
        Some(Severity::Warning) => Style::default().fg(theme.severity_warning),
        Some(Severity::Urgent) => Style::default().fg(theme.severity_urgent),
        // Reached only by findings. No `Reading` is ever `Dead` - a
        // reading is a figure against a threshold, and "stopped" is not a
        // point on that scale - which is why this crate drew failed units
        // from `theme.severity_dead` directly for as long as the domain
        // had no variant for the judgement it was making.
        Some(Severity::Dead) => Style::default().fg(theme.severity_dead),
    }
}
