//! Line builders for the unit cluster.

use super::format::local_datetime;
use crate::theme::Theme;
use masys_domain::unit::{ActiveState, Unit, UnitDetail};
use masys_view::format::{human_bytes, human_duration};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

fn unit_glyph(state: ActiveState, theme: &Theme) -> (&'static str, Color) {
    match state {
        ActiveState::Failed => ("x", theme.severity_dead),
        // Mid-transition: not wrong, but not settled either, and a unit
        // stuck activating is a real fault that looks fine in a snapshot.
        ActiveState::Activating | ActiveState::Deactivating | ActiveState::Reloading => {
            ("~", theme.severity_warning)
        }
        ActiveState::Active | ActiveState::Inactive => (".", theme.info),
    }
}

/// The colour a whole unit row carries, or `None` for a healthy one.
///
/// On 366 rows a two-column glyph is a small signal in a wall of text.
/// Colouring the row is what lets a failure be found without reading it.
///
/// Active is deliberately *uncoloured* rather than given a colour of its
/// own: it is the overwhelming majority, and a colour on the common case
/// is a colour that means nothing. Inactive recedes instead, so the eye
/// passes over the units that are merely switched off and lands on the
/// ones that are wrong.
fn unit_row_style(state: ActiveState, theme: &Theme) -> Style {
    match state {
        ActiveState::Failed => Style::default().fg(theme.severity_dead),
        ActiveState::Activating | ActiveState::Deactivating | ActiveState::Reloading => {
            Style::default().fg(theme.severity_warning)
        }
        ActiveState::Inactive => Style::default().fg(theme.info),
        ActiveState::Active => Style::default(),
    }
}

/// One unit row: name, what it is doing, whether it is enabled, and how
/// long it has been that way.
///
/// `age_ms` arrives already computed, for the same reason
/// `masys_domain::triage` converts a finding's timestamp before the view
/// sees it: a renderer that reads the clock cannot be tested against a
/// fixed frame.
pub fn unit_line_at(row: &UnitRow, theme: &Theme, name_width: usize) -> Line<'static> {
    unit_line_indented(
        &row.unit,
        row.age_ms,
        row.expanded,
        row.children,
        row.depth,
        theme,
        name_width,
    )
}

#[allow(clippy::too_many_arguments)]
fn unit_line_indented(
    unit: &Unit,
    age_ms: Option<u64>,
    expanded: bool,
    children: bool,
    depth: u32,
    theme: &Theme,
    name_width: usize,
) -> Line<'static> {
    let (glyph, color) = unit_glyph(unit.active_state, theme);
    let state = match (unit.active_state, unit.exit_code) {
        (ActiveState::Failed, Some(code)) => format!("failed (exit {code})"),
        _ => unit.sub_state.clone(),
    };
    // `enabled` only earns a column when true: on a normal host most
    // units are static or generated, and a column of `disabled` down the
    // screen says nothing about any of them.
    let enabled = if unit.enabled { "enabled" } else { "" };
    // Blank rather than a number when systemd recorded no transition:
    // dating those from the epoch rendered `-.mount` as `20684d 14h`.
    let age = age_ms.map(human_duration).unwrap_or_default();
    // The fold marker gets a column of its own, so an open unit reads as
    // open and a closed one does not shift to say so. `v` and a blank
    // rather than `v`/`>`: every unit can open, so a marker on the closed
    // ones would be noise down all 366 rows. ASCII, like the fold markers
    // in the procs buffer, because a monitoring tool has to survive a serial
    // console with no unicode.
    // `v` when something is showing beneath this row - its detail, or the
    // subtree of a slice. `>` when a slice has a subtree that is shut, and
    // blank for a row with nothing under it: every unit can open its
    // detail, so a marker on all of them would be noise down 366 rows.
    let marker = if expanded || children {
        "v"
    } else if unit.kind == masys_domain::unit::UnitKind::Slice {
        ">"
    } else {
        " "
    };
    let indent = " ".repeat(indent_width(depth));
    let name = format!("{indent}{}", unit.name);
    Line::from(vec![
        Span::styled(format!("{glyph} {marker} "), Style::default().fg(color)),
        // Truncated by the format specifier's precision, which counts
        // chars rather than columns - acceptable here because systemd
        // unit names are ASCII by construction, unlike the hostnames and
        // mount points elsewhere in this module.
        Span::styled(
            format!("{name:<name_width$.name_width$}  {state:<20}{enabled:<9}{age:>8}"),
            unit_row_style(unit.active_state, theme),
        ),
    ])
}

/// A whole section's units, names padded to a common width.
/// Widest unit-name column. Unit names are unbounded - systemd escapes
/// device and mount paths into them, and this host has several over 130
/// characters - so padding to the longest in a 177-unit section pushes
/// the state column off the screen for all 176 others.
const UNIT_NAME_WIDTH: usize = 36;

/// One unit as the view needs it, including where it sits in a tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitRow {
    pub unit: Unit,
    pub age_ms: Option<u64>,
    pub expanded: bool,
    pub depth: u32,
    pub children: bool,
}

/// A section's units, names padded to a common width.
///
/// The width is measured *including* each row's indentation, so a nested
/// tree keeps one straight column for the state rather than stepping it
/// right along with the names.
pub fn unit_lines(rows: &[UnitRow], theme: &Theme) -> Vec<Line<'static>> {
    let name_width = rows
        .iter()
        .map(|row| row.unit.name.width() + indent_width(row.depth))
        .max()
        .unwrap_or(0)
        .min(UNIT_NAME_WIDTH);
    rows.iter()
        .map(|row| unit_line_at(row, theme, name_width))
        .collect()
}

/// Two columns per level, matching how the procs buffer nests.
fn indent_width(depth: u32) -> usize {
    depth as usize * 2
}

/// `96103000ns -> "96ms"`, `4200000000ns -> "4.2s"` - systemd accounts CPU
/// in nanoseconds and `systemctl status` prints it scaled.
fn human_cpu_nsec(nsec: u64) -> String {
    match nsec {
        n if n >= 60_000_000_000 => {
            format!("{}m {}s", n / 60_000_000_000, (n / 1_000_000_000) % 60)
        }
        n if n >= 1_000_000_000 => format!("{:.1}s", n as f64 / 1e9),
        n if n >= 1_000_000 => format!("{}ms", n / 1_000_000),
        n => format!("{}us", n / 1_000),
    }
}

/// A unit's detail, drawn under its row when it is open.
///
/// The content `systemctl status` leads with, which is the set
/// `systemctl-tui` surfaces too - description, where it was loaded from,
/// and what it is running. Drawn in this tool's own idiom: a label column
/// on the left, so the eye finds `cgroup` without reading the line.
///
/// No log. `l` opens that in full, scrollable and searchable, and a
/// handful of lines duplicated here meant two places to read the same
/// thing and neither of them the good one.
///
/// A field the unit does not have is omitted rather than printed empty: a
/// `.target` has no main pid and a `.device` no memory accounting, and a
/// column of `-` down the block says nothing about any of them.
pub fn unit_detail_lines(
    unit: &Unit,
    detail: Option<&UnitDetail>,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut facts: Vec<(&str, String)> = Vec::new();
    let detail = detail.cloned().unwrap_or_default();
    if let Some(description) = &detail.description {
        facts.push(("", description.clone()));
    }

    // Where it came from and whether it is on at boot - `systemctl
    // status`'s "Loaded:" line, which is one fact about the unit file.
    let boot = if unit.enabled {
        "enabled"
    } else {
        "not enabled"
    };
    let loaded = match &detail.fragment_path {
        Some(path) => format!("{path}  .  {boot}"),
        None => format!("no unit file  .  {boot}"),
    };
    facts.push(("loaded", loaded));

    // What it is currently running. Each part is skipped when the unit
    // type has no such thing.
    let mut running: Vec<String> = Vec::new();
    if let Some(pid) = detail.main_pid {
        running.push(format!("pid {pid}"));
    }
    if let Some(tasks) = detail.tasks {
        let limit = detail
            .tasks_max
            .map(|max| format!(" of {max}"))
            .unwrap_or_default();
        running.push(format!(
            "{tasks} {}{limit}",
            if tasks == 1 { "task" } else { "tasks" }
        ));
    }
    if let Some(bytes) = detail.memory_bytes {
        // The peak beside the current figure: a unit sitting at 4M having
        // peaked at 900M is a different unit from one that never moved.
        let peak = detail
            .memory_peak_bytes
            .filter(|peak| *peak > bytes)
            .map(|peak| format!(" (peak {})", human_bytes(peak)));
        running.push(format!(
            "{}{}",
            human_bytes(bytes),
            peak.unwrap_or_default()
        ));
    }
    if let Some(nsec) = detail.cpu_nsec {
        running.push(format!("cpu {}", human_cpu_nsec(nsec)));
    }
    if !running.is_empty() {
        facts.push(("running", running.join("  .  ")));
    }

    // Why it last stopped. `success` is the overwhelming default and says
    // nothing, so it earns no line; anything else is the headline fact
    // about a unit that is not running.
    if let Some(result) = detail.result.as_deref().filter(|r| *r != "success") {
        facts.push(("result", result.to_string()));
    }
    if let Some(code) = unit.exit_code {
        facts.push(("exit", format!("{code}")));
    }
    // Storage and network, when systemd is accounting them. Absent rather
    // than zero when it is not - "not measured" and "did nothing" are
    // different answers, the rule this whole tree follows.
    if let (Some(read), Some(written)) = (detail.io_read_bytes, detail.io_write_bytes)
        && read + written > 0
    {
        facts.push((
            "io",
            format!(
                "{} read  .  {} written",
                human_bytes(read),
                human_bytes(written)
            ),
        ));
    }
    if let (Some(rx), Some(tx)) = (detail.ip_ingress_bytes, detail.ip_egress_bytes)
        && rx + tx > 0
    {
        facts.push((
            "ip",
            format!("{} in  .  {} out", human_bytes(rx), human_bytes(tx)),
        ));
    }
    if !detail.documentation.is_empty() {
        facts.push(("docs", detail.documentation.join("  ")));
    }
    if let Some(cgroup) = detail.cgroup.as_ref().or(unit.cgroup.as_ref()) {
        facts.push(("cgroup", cgroup.clone()));
    }
    // The raw material for flapping, as the count triage works from rather
    // than a list of timestamps nobody reads.
    if !unit.restart_timestamps_ms.is_empty() {
        facts.push((
            "restarts",
            format!("{} in the last hour", unit.restart_timestamps_ms.len()),
        ));
    }
    if unit.since_ms > 0 {
        facts.push(("since", local_datetime(unit.since_ms)));
    }
    if let Some(timer) = &unit.timer {
        facts.push(("activates", timer.activates.clone()));
    }

    // Bounded for the same reason the process block is, though this one
    // is short enough that it never reaches the limit in practice.
    fit_block(facts)
        .into_iter()
        .map(|(label, value)| {
            // Only the labels that carry bad news are coloured. Colouring
            // every value would make the block a wall of colour, which is
            // the same as colouring none of it.
            let style = match label {
                "result" | "exit" => Style::default().fg(theme.severity_dead),
                _ => Style::default(),
            };
            Line::from(vec![
                Span::styled(format!("    {label:<10}"), Style::default().fg(theme.info)),
                Span::styled(value, style),
            ])
        })
        .collect()
}

/// The longest a detail block gets.
///
/// A readability limit, not a rendering one - the block is drawn one item
/// per line, so any length would *draw*. The limit is about what can be
/// reached: the cursor cannot rest inside a block, and moving it past one
/// jumps to the next real row, so lines below the fold of the frame can
/// be seen but never scrolled to. A block that claims to list four
/// hundred environment variables while thirty of them are reachable is
/// less honest than one that lists thirty and says so.
const DETAIL_MAX_LINES: usize = 24;

/// Trims a detail block to `DETAIL_MAX_LINES`, replacing what is cut with
/// a line saying how much.
///
/// The tail goes first, which is why the blocks below are ordered with
/// the identifying facts at the top and the long lists at the bottom: the
/// cut lands on the environment before the descriptors, and on the
/// descriptors before the command line.
///
/// The count is never silent - the same rule the footer's action row and
/// the key help were both taught after losing content the same way.
pub(super) fn fit_block(mut facts: Vec<(&'static str, String)>) -> Vec<(&'static str, String)> {
    if facts.len() <= DETAIL_MAX_LINES {
        return facts;
    }
    // One line of the budget is spent saying what the rest of it cost.
    let kept = DETAIL_MAX_LINES - 1;
    let dropped = facts.len() - kept;
    facts.truncate(kept);
    facts.push(("", format!("... {dropped} more lines not shown")));
    facts
}
