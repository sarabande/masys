//! Line builders for the io cluster.

use super::format::gauge;
use crate::theme::Theme;
use masys_domain::rate::{DiskRate, NetRate};
use masys_domain::sample::{Disk, Filesystem, Interface};
use masys_view::format::human_bytes;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

pub fn filesystem_line(
    fs: &Filesystem,
    expanded: bool,
    theme: &Theme,
    mount_width: usize,
) -> Line<'static> {
    // A read-only filesystem is the urgent case this buffer exists for -
    // the kernel does it after an I/O error and nothing announces it.
    // An open one takes the marker every foldable row in masys draws,
    // which outranks the quiet glyph: it is the affordance that says the
    // row has something inside it.
    let (glyph, color) = match (fs.read_only, expanded) {
        (true, _) => ("!", theme.severity_urgent),
        (false, true) => ("v", theme.info),
        (false, false) => (">", theme.info),
    };
    let padding = " ".repeat(mount_width.saturating_sub(fs.mount_point.width()));
    let inodes = if fs.inode_used_percent >= 1.0 {
        format!("{:.0}% inodes", fs.inode_used_percent)
    } else {
        String::new()
    };
    let flag = if fs.read_only { "  read-only" } else { "" };
    Line::from(vec![
        Span::styled(format!("{glyph} "), Style::default().fg(color)),
        Span::raw(format!(
            "{}{padding}  {}{:>5.0}%{:>9} free  {inodes:<11}{flag}",
            fs.mount_point,
            gauge(fs.used_percent, 10),
            fs.used_percent,
            human_bytes(fs.free_bytes)
        )),
    ])
}

pub fn filesystem_lines(filesystems: &[(Filesystem, bool)], theme: &Theme) -> Vec<Line<'static>> {
    let mount_width = filesystems
        .iter()
        .map(|(f, _)| f.mount_point.width())
        .max()
        .unwrap_or(0);
    filesystems
        .iter()
        .map(|(fs, expanded)| filesystem_line(fs, *expanded, theme, mount_width))
        .collect()
}

/// One block device's throughput and how busy it is.
///
/// `busy` is the fraction of wall-clock time the device had a request in
/// flight - the number `iostat` calls `%util`. It is the one figure here
/// that says whether storage is the *bottleneck* rather than merely
/// active: a disk moving 2 MB/s at 100% busy is saturated, and the same
/// 2 MB/s at 3% busy is idle.
pub fn disk_line(
    disk: &Disk,
    rate: Option<DiskRate>,
    theme: &Theme,
    name_width: usize,
) -> Line<'static> {
    let (read, write, iops, busy) = match rate {
        Some(rate) => (
            per_second(rate.read_bytes_per_sec),
            per_second(rate.write_bytes_per_sec),
            format!("{:.0} io/s", rate.reads_per_sec + rate.writes_per_sec),
            format!("{:.0}%", rate.busy_percent),
        ),
        // Not yet measured, which is not the same as idle.
        None => (
            "-".to_string(),
            "-".to_string(),
            "-".to_string(),
            "-".to_string(),
        ),
    };
    // Saturation is the finding here, so it gets the warning tier once a
    // device is spending most of its time busy.
    let saturated = rate.map(|r| r.busy_percent >= 80.0).unwrap_or(false);
    let (glyph, color) = if saturated {
        ("^", theme.severity_warning)
    } else {
        (".", theme.info)
    };
    Line::from(vec![
        Span::styled(format!("{glyph} "), Style::default().fg(color)),
        Span::raw(format!(
            "{:<name_width$.name_width$}{read:>11}{write:>11}{iops:>11}{busy:>8} busy",
            disk.name
        )),
    ])
}

/// One directory inside an opened filesystem.
///
/// Indented by depth, with a bar showing its share of its *parent* - so a
/// long bar always reads as "this is where the level above went", whether
/// the level above is the filesystem or another directory.
pub fn dir_entry_line(row: &DirRow, theme: &Theme, name_width: usize) -> Line<'static> {
    let DirRow {
        path,
        bytes,
        depth,
        share,
        expanded,
        has_children,
    } = row;
    // The same marker `ProcGroup` and an open unit already draw, so a row
    // that can be opened looks the same everywhere in masys.
    let marker = match (has_children, expanded) {
        (true, true) => "v ",
        (true, false) => "> ",
        (false, _) => "  ",
    };
    // The leaf, not the whole path: the parent is the row above, and
    // repeating it pushes the only new word off the right edge.
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let indent = "  ".repeat(*depth as usize);
    Line::from(vec![
        Span::raw(format!("{indent}{marker}")),
        Span::raw(format!("{name:<name_width$.name_width$}")),
        Span::styled(
            format!("{:>9}  ", human_bytes(*bytes)),
            Style::default().fg(theme.section_header),
        ),
        Span::styled(gauge(*share * 100.0, 10), Style::default().fg(theme.info)),
    ])
}

/// One directory row's content, lifted out of its `Node`.
///
/// The same shape as `ProcRow`, and for the same reason: `Node` is not
/// `Clone`, and a batch has to own what it pads to a common width.
#[derive(Debug, Clone)]
pub struct DirRow {
    pub path: std::path::PathBuf,
    pub bytes: u64,
    pub depth: u32,
    pub share: f32,
    pub expanded: bool,
    pub has_children: bool,
}

/// Every directory row, with the name column sized to the widest of them.
pub fn dir_entry_lines(section: &[DirRow], theme: &Theme) -> Vec<Line<'static>> {
    let name_width = section
        .iter()
        .map(|row| {
            row.path
                .file_name()
                .map(|n| n.to_string_lossy().width())
                .unwrap_or(1)
                + 2 * row.depth as usize
        })
        .max()
        .unwrap_or(0)
        .clamp(8, 40);
    section
        .iter()
        .map(|row| dir_entry_line(row, theme, name_width))
        .collect()
}

/// One interface's throughput, and what it has been dropping.
///
/// Errors and drops are cumulative since boot, so they earn a column only
/// when they are non-zero: printing `0 drop` on every row teaches the eye
/// to skip the one column here that means something is wrong. The
/// development host's NIC carries transmit drops - 37 when this was
/// written, 76 on 2026-08-30 - which is exactly the fact worth surfacing.
///
/// A range rather than a figure, because this one *counts up*: a comment
/// citing the exact value of a live counter is stale the week after it is
/// written, and the claim that matters here is "non-zero and rising", not
/// the number.
///
/// This doc sat above `package_line` between 2026-08-30 and the review
/// that found it - the same reattachment that happened to `only_reads` in
/// masys-app, from the same cause: a new function inserted between a doc
/// block and the function it describes.
pub fn interface_line(
    interface: &Interface,
    rate: Option<NetRate>,
    theme: &Theme,
    name_width: usize,
) -> Line<'static> {
    let (down, up) = match rate {
        Some(rate) => (
            per_second(rate.rx_bytes_per_sec),
            per_second(rate.tx_bytes_per_sec),
        ),
        // Not yet measured, which is not the same as idle.
        None => ("-".to_string(), "-".to_string()),
    };
    let errs = interface.rx_errs + interface.tx_errs;
    let drops = interface.rx_drop + interface.tx_drop;
    let mut trouble = String::new();
    if drops > 0 {
        trouble.push_str(&format!("   {drops} drop"));
    }
    if errs > 0 {
        trouble.push_str(&format!("   {errs} err"));
    }
    // Anything dropping or erroring is the reason this section exists, so
    // it takes the warning tier rather than the quiet one.
    let (glyph, color) = if drops > 0 || errs > 0 {
        ("^", theme.severity_warning)
    } else {
        (".", theme.info)
    };
    Line::from(vec![
        Span::styled(format!("{glyph} "), Style::default().fg(color)),
        Span::raw(format!(
            "{:<name_width$.name_width$}{down:>11} down{up:>11} up{trouble}",
            interface.name
        )),
    ])
}

/// Every interface's row, with the name column padded to the widest of
/// them - the same batching `disk_lines` does, and for the same reason:
/// the padding is a property of the section, not of a row.
pub fn interface_lines(
    section: &[(Interface, Option<NetRate>)],
    theme: &Theme,
) -> Vec<Line<'static>> {
    let name_width = section
        .iter()
        .map(|(i, _)| i.name.width())
        .max()
        .unwrap_or(0)
        .min(24);
    section
        .iter()
        .map(|(interface, rate)| interface_line(interface, *rate, theme, name_width))
        .collect()
}

/// Blank at a measured zero, so an idle device does not fill the column
/// with `0B` - the rule every other rate column here follows.
///
/// Carries its own `/s`, because this section has no column header to
/// name the units and a bare `1.9K` beside a bare `14` says nothing about
/// which is bytes and which is operations.
fn per_second(bytes: f64) -> String {
    if bytes >= 1.0 {
        format!("{}/s", human_bytes(bytes as u64))
    } else {
        String::new()
    }
}

pub fn disk_lines(rows: &[(Disk, Option<DiskRate>)], theme: &Theme) -> Vec<Line<'static>> {
    let name_width = rows
        .iter()
        .map(|(d, _)| d.name.width())
        .max()
        .unwrap_or(0)
        .max(10);
    rows.iter()
        .map(|(disk, rate)| disk_line(disk, *rate, theme, name_width))
        .collect()
}
