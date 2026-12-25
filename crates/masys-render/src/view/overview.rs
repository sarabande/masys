//! Line builders for the overview cluster.

use super::format::gauge;
use super::format::severity_style;
use crate::theme::Theme;
use masys_domain::finding::Severity;
use masys_domain::sample::SystemState;
use masys_view::format::{human_bytes, human_duration};
use masys_view::{Overview, OverviewPart};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

pub fn section_header_line(title: &str, count: Option<u32>, theme: &Theme) -> Line<'static> {
    let text = match count {
        Some(n) => format!("{title} ({n})"),
        None => title.to_string(),
    };
    Line::from(Span::styled(
        text,
        Style::default()
            .fg(theme.section_header)
            .add_modifier(Modifier::BOLD),
    ))
}

fn system_state_word(state: SystemState) -> &'static str {
    match state {
        SystemState::Running => "running",
        SystemState::Degraded => "degraded",
        SystemState::Maintenance => "maintenance",
        SystemState::Starting => "starting",
        SystemState::Stopping => "stopping",
        SystemState::Offline => "offline",
    }
}

/// How many cells the System block's bars get.
///
/// Narrower than the ten the filesystem rows use, and the same primitive:
/// what a bar means is the fraction it fills, not how many cells it
/// spends doing it. The filesystems have a column to themselves, while
/// three bars share one line here with the figures they annotate - and at
/// ten cells a terabyte host with every segment present runs past eighty
/// columns, which is the width the design targets.
const OVERVIEW_GAUGE_WIDTH: usize = 8;

/// A throughput figure for the System block, where a measured zero is an
/// answer and must look like one.
///
/// Distinct from `per_second`, which the device and interface rows use:
/// that one returns the empty string below a byte a second, so a quiet
/// device leaves its cells blank rather than filling a table with
/// `0B/s`. The overview has one figure per direction and a sentence
/// around it, and a blank there reads as a reading that failed.
fn moving_bytes(bytes_per_sec: f64) -> String {
    format!("{}/s", human_bytes(bytes_per_sec.max(0.0) as u64))
}

/// One `.`-separated item in the System block, with whatever masys
/// concluded about it.
///
/// `severity` is `None` for a fact nothing judges - a distro name, an
/// uptime - as opposed to `Severity::Unknown`, a reading that has a rule
/// but no measurement to apply it to. The two draw identically today and
/// the type still keeps them apart, because they are different states of
/// the thing being drawn rather than of the drawing: collapsing them
/// would put the renderer in the position of having decided that a fact
/// and an unmeasured reading are the same, which is not its call.
struct Segment {
    text: String,
    severity: Option<Severity>,
}

/// A fact with no rule behind it.
fn fact(text: impl Into<String>) -> Segment {
    Segment {
        text: text.into(),
        severity: None,
    }
}

/// A reading the session has judged.
fn judged(text: impl Into<String>, severity: Severity) -> Segment {
    Segment {
        text: text.into(),
        severity: Some(severity),
    }
}

/// One System line: `. ` and the segments, `.`-separated, each in its own
/// colour.
///
/// Spans rather than one formatted string, which is what this was until
/// severity arrived: a single span can only carry a single style, so a
/// line built by `join` could never have said that one item on it was the
/// problem.
fn overview_line(segments: Vec<Segment>, theme: &Theme) -> Line<'static> {
    let plain = Style::default().fg(theme.info);
    let mut spans = vec![Span::styled(". ", plain)];
    for (index, segment) in segments.into_iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled("  .  ", plain));
        }
        spans.push(Span::styled(
            segment.text,
            severity_style(segment.severity, theme),
        ));
    }
    Line::from(spans)
}

/// One line of the System section, styled.
///
pub fn overview_part_line(overview: &Overview, part: OverviewPart, theme: &Theme) -> Line<'static> {
    overview_line(overview_segments(overview, part), theme)
}

/// The segments one part of the overview draws.
///
/// **No emptiness filter here.** This builds what it is asked for, and
/// `Overview::parts` decides what to ask for - the two used to be one
/// function that built all seven groups and dropped the empty ones,
/// which was fine while the whole overview was a single row. Now that
/// each part is a row the cursor can land on, the count belongs to one
/// crate, and a second opinion here could put a blank highlighted line
/// on the screen.
fn overview_segments(overview: &Overview, part: OverviewPart) -> Vec<Segment> {
    match part {
        OverviewPart::Identity => identity_segments(overview),
        OverviewPart::Hardware => hardware_segments(overview),
        OverviewPart::Status => status_segments(overview),
        OverviewPart::Resources => resources_segments(overview),
        OverviewPart::Throughput => throughput_segments(overview),
        OverviewPart::Pressure => pressure_segments(overview),
        OverviewPart::Health => health_segments(overview),
    }
}

/// What the host *is*, ahead of what it is doing. Two parts rather
/// than one because a CPU model is long enough to crowd the distro
/// and kernel off a narrow terminal, and those two identify the
/// machine.
fn identity_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = Vec::new();
    if let Some(machine) = &overview.machine {
        if !machine.distro.is_empty() {
            segments.push(fact(machine.distro.clone()));
        }
        if !machine.kernel.is_empty() {
            segments.push(fact(format!(
                "linux {}{}",
                machine.kernel,
                if machine.arch.is_empty() {
                    String::new()
                } else {
                    format!(" {}", machine.arch)
                }
            )));
        }
    }
    segments
}

fn hardware_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = Vec::new();
    if let Some(machine) = &overview.machine {
        if !machine.cpu_model.is_empty() {
            segments.push(fact(machine.cpu_model.clone()));
        }
        if machine.cpu_cores > 0 {
            segments.push(fact(format!("{} cores", machine.cpu_cores)));
        }
    }
    segments
}

/// Load, uptime and the unit count carry no severity, and the type
/// says so: there is no threshold for how long a host should have
/// been up, and a load average is a queue length whose meaning
/// depends on the core count. PSI is what masys judges instead.
fn status_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = vec![
        fact(system_state_word(overview.system_state)),
        // `-` for a count nobody took, which is the convention
        // every other unmeasured reading here follows. Never `0`,
        // which is a host that answered.
        fact(match overview.unit_count {
            Some(count) => format!("{count} units"),
            None => "- units".to_string(),
        }),
    ];
    if let (Some(l1), Some(l5), Some(l15)) = (overview.load_1, overview.load_5, overview.load_15) {
        segments.push(fact(format!("load {l1:.2} {l5:.2} {l15:.2}")));
    }
    if let Some(uptime) = overview.uptime_secs {
        segments.push(fact(format!("up {}", human_duration(uptime * 1000))));
    }
    segments
}

/// The only three readings on this screen that are genuinely
/// percentages - so the only three that can carry a bar. CPU
/// leads, because "is this host busy right now" is the question
/// the load averages cannot answer: they are a queue length over
/// minutes.
fn resources_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = Vec::new();
    if let Some(cpu) = overview.cpu_percent {
        segments.push(judged(
            format!(
                "cpu {:.0}% {}",
                cpu.value,
                gauge(cpu.value, OVERVIEW_GAUGE_WIDTH)
            ),
            cpu.severity,
        ));
    }
    if let (Some(used), Some(total)) = (overview.mem_used_bytes, overview.mem_total_bytes) {
        // A total of zero is not a machine with no memory, it is
        // a reading that did not work - so it gets the figures
        // and no bar, rather than a bar drawn against nothing.
        let bar = match total > 0 {
            true => format!(
                " {}",
                gauge(
                    used.value as f32 / total as f32 * 100.0,
                    OVERVIEW_GAUGE_WIDTH
                )
            ),
            false => String::new(),
        };
        segments.push(judged(
            format!(
                "mem {}/{}{bar}",
                human_bytes(used.value),
                human_bytes(total)
            ),
            used.severity,
        ));
    }
    // zram is gauged but never coloured, and the two are not in
    // tension: it is a percentage, so it has a bar, and it has no
    // threshold, so the bar is drawn in the colour of the fact it
    // is. A full zram is the *normal* steady state of a zram-swap
    // host - the design says so where it puts `zram 100%` in this
    // section rather than behind a finding, "because alerting on
    // it directly would train the operator to ignore the tool".
    // Whether it is actually hurting is what memory pressure
    // answers, one line along.
    if let Some(zram) = overview.zram_percent {
        segments.push(fact(format!(
            "zram {zram:.0}% {}",
            gauge(zram, OVERVIEW_GAUGE_WIDTH)
        )));
    }
    segments
}

/// What the machine is moving. Its own line: the gauged line above
/// is at its width budget, and these are neither percentages nor
/// judged, so they have nothing to sit beside there.
///
/// No severity on either, deliberately. There is no threshold for
/// "too much traffic" - a host saturating its NIC during a backup
/// is working - so these are `fact`s, and the type has nowhere to
/// put a verdict even if somebody later decided there should be one.
///
/// `moving_bytes` rather than `per_second`, which the device rows
/// use: that one renders anything under a byte a second as the
/// empty string, which is right in a column of many devices and
/// wrong in a sentence. Here the segment exists precisely because
/// the machine *was* measured, so an idle one has to say `0B/s` -
/// blanks either side of `in` would read as a figure that failed
/// to arrive.
fn throughput_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = Vec::new();
    if let Some(net) = overview.net_throughput {
        segments.push(fact(format!(
            "net {} in  {} out",
            moving_bytes(net.in_bytes_per_sec),
            moving_bytes(net.out_bytes_per_sec)
        )));
    }
    if let Some(disk) = overview.disk_throughput {
        segments.push(fact(format!(
            "disk {} in  {} out",
            moving_bytes(disk.in_bytes_per_sec),
            moving_bytes(disk.out_bytes_per_sec)
        )));
    }
    segments
}

/// The figures the colours above come from, on the line beneath
/// them, so a coloured segment can be checked rather than trusted.
/// Named for the line rather than for PSI, because a swap quantity
/// shares it.
///
/// Each segment names its own resource and carries `psi` itself,
/// rather than the line being headed `psi` once. The headed form
/// read `. psi cpu 61%  .  io 4%  .  mem 41%  .  swap 0B free`,
/// where the swap quantity that shares the line looked like a
/// fourth PSI resource - and swap has no PSI.
///
/// The three are absent together, since they come from one kernel
/// feature, so a host with no PSI shows no pressure figures at all
/// rather than three zeroes.
fn pressure_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = Vec::new();
    if let Some(cpu) = overview.cpu_pressure {
        segments.push(judged(format!("cpu psi {:.0}%", cpu.value), cpu.severity));
    }
    if let Some(io) = overview.io_pressure {
        segments.push(judged(format!("io psi {:.0}%", io.value), io.severity));
    }
    if let Some(memory) = overview.memory_pressure {
        segments.push(judged(
            format!("mem psi {:.0}%", memory.value),
            memory.severity,
        ));
    }
    // Swap free sits here rather than beside the memory figure it
    // belongs to, because the line above is the gauged one and
    // three bars plus a quantity do not fit eighty columns. It is
    // a quantity and not a percentage, which is the same reason it
    // has no bar - so this is where the readings that cannot be
    // gauged collect.
    if let Some(swap) = overview.swap_free_bytes {
        segments.push(fact(format!("swap {} free", human_bytes(swap))));
    }
    segments
}

/// The standing warnings. Each is a boolean somebody already ruled
/// on, and each now says so - a failing disk used to sit in a row
/// of unremarkable facts wearing the colour of the uptime beside
/// it.
///
/// An unread SMART status draws no segment at all, which is how it
/// stays distinguishable from both a healthy disk and a failing
/// one. That is the `None` arm below doing nothing, and it is
/// deliberate.
fn health_segments(overview: &Overview) -> Vec<Segment> {
    let mut segments = vec![judged(
        match overview.clock_synced.value {
            true => "clock synced",
            false => "clock not synced",
        },
        overview.clock_synced.severity,
    )];
    if let Some(smart) = overview.smart_ok {
        segments.push(judged(
            match smart.value {
                true => "smart ok",
                false => "smart failing",
            },
            smart.severity,
        ));
    }
    if let Some(reboot) = &overview.pending_reboot {
        segments.push(judged(
            format!("reboot pending: {}", reboot.value.reason),
            reboot.severity,
        ));
    }
    segments
}
