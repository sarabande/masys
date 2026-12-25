//! Line builders for the proc cluster.

use crate::theme::Theme;
use masys_domain::rate::ProcRate;
use masys_domain::sample::{Proc, ProcState};
use masys_view::format::{human_bytes, human_duration};
use masys_view::{Node, ProcSort};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

/// One row of the process table: the process, the rate pass's answer for
/// it, the cumulative CPU seconds the app derived, and how long it has
/// been up.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcRow {
    pub proc: Proc,
    pub rate: Option<ProcRate>,
    pub cpu_seconds: u64,
    /// Wall-clock age, or `None` when the start time is unknown. Derived
    /// in the app layer against the tick's `now_ms`, because nothing in
    /// this module is allowed a clock.
    pub age_ms: Option<u64>,
}

/// The kernel caps `/proc/[pid]/comm` at 16 bytes including its NUL, so
/// no process name can exceed this and the column never needs truncating.
/// It is a *floor* rather than the width: `ProcColumns` grows it to
/// whatever the terminal has spare.
const NAME_WIDTH: usize = 15;

const PID_WIDTH: usize = 7;

const CPU_WIDTH: usize = 7;

const MEM_WIDTH: usize = 8;

const IO_WIDTH: usize = 8;

const UP_WIDTH: usize = 8;

const NICE_WIDTH: usize = 4;

const OOM_WIDTH: usize = 5;

const THR_WIDTH: usize = 5;

const STATE_WIDTH: usize = 3;

const TIME_WIDTH: usize = 10;

/// The table at its narrowest: pid and name at their floors, plus the six
/// columns that are never dropped.
const BASE_WIDTH: usize = PID_WIDTH
    + 2
    + NAME_WIDTH
    + CPU_WIDTH
    + MEM_WIDTH
    + IO_WIDTH
    + THR_WIDTH
    + STATE_WIDTH
    + TIME_WIDTH;

/// The optional columns, in the order they switch on. Left to right, so a
/// column only ever appears to the right of the ones already there and
/// the table never rearranges itself as the terminal grows - it only
/// extends.
///
/// The first entry buys the *second* IO column: below it, read and write
/// are summed into one `IO/s`.
const EXTRA_WIDTHS: [usize; 4] = [IO_WIDTH, UP_WIDTH, NICE_WIDTH, OOM_WIDTH];

/// Which columns the terminal is wide enough for, and how much of the
/// slack the name column absorbs.
///
/// The Procs table used to be a fixed 65 columns wide however large the
/// terminal was, which left a third of a modern window blank and
/// truncated cgroup names that had room to spare. This is the one place
/// the width is turned into a layout, so the header and the rows read it
/// from the same answer and cannot drift.
///
/// Extras are added rather than the table being scaled: the numeric
/// columns have fixed maximum widths, so widening them buys nothing but
/// whitespace. Everything left over goes to the name, which is the only
/// column with more to say than it has room for - and that also pins the
/// numbers to the right edge, where they line up with the footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcColumns {
    pub name_width: usize,
    /// Read and write as their own columns rather than one summed `IO/s`.
    pub split_io: bool,
    pub uptime: bool,
    pub nice: bool,
    pub oom: bool,
}

impl Default for ProcColumns {
    /// The narrow layout - what the table was before it could see a
    /// width. Callers that have no terminal to measure (tests, and the
    /// `proc_line`/`proc_group_line` single-row helpers) get this.
    fn default() -> Self {
        Self::fit(BASE_WIDTH)
    }
}

impl ProcColumns {
    /// The widest layout that fits in `width` columns.
    ///
    /// Each extra switches on only when the table can still pay for it,
    /// so a narrow terminal drops the rightmost extras instead of
    /// truncating - which silently eats `TIME` and `S`, the failure the
    /// footer's action row already had to be taught to avoid.
    pub fn fit(width: usize) -> Self {
        // `take_while`, not `filter`: a column that does not fit stops
        // the ones after it too, so the extras are always a *prefix* of
        // `EXTRA_WIDTHS`. Skipping one and taking the next would let a
        // terminal one column wider insert a column in the middle and
        // shove everything right of it sideways - the same shuffling
        // under the cursor that the Procs buffer sorts stably to avoid.
        let shown = EXTRA_WIDTHS
            .iter()
            .scan(BASE_WIDTH, |used, &cost| {
                *used += cost;
                Some(*used)
            })
            .take_while(|&total| total <= width)
            .count();
        let used = BASE_WIDTH + EXTRA_WIDTHS[..shown].iter().sum::<usize>();
        Self {
            name_width: NAME_WIDTH + width.saturating_sub(used),
            split_io: shown > 0,
            uptime: shown > 1,
            nice: shown > 2,
            oom: shown > 3,
        }
    }

    /// The columns between IO and THR, as blank space - what a group row
    /// puts there, since nice, oom_score and a start time are facts about
    /// one process and do not sum over a cgroup.
    fn per_process_gap(&self) -> String {
        let width = usize::from(self.uptime) * UP_WIDTH
            + usize::from(self.nice) * NICE_WIDTH
            + usize::from(self.oom) * OOM_WIDTH;
        " ".repeat(width)
    }
}

/// The column headings, laid out from the same `ProcColumns` the rows
/// are, so the headings cannot drift out of alignment with what is under
/// them - which they will, silently, if each writes its own spacing.
///
/// The active sort column is marked `v` or `^` for descending or
/// ascending - which is also the only feedback that pressing the same
/// sort key again did anything, on a machine where reversing the order
/// barely moves the rows. ASCII rather than an arrow glyph, for the same reason the
/// fold markers are: a monitoring tool has to be readable over a serial
/// console with no unicode. The marker also fits inside each column's
/// existing width, so turning it on shifts nothing.
pub fn proc_columns_header(sort: ProcSort, descending: bool, columns: &ProcColumns) -> String {
    let mark = |column: ProcSort, heading: &str| -> String {
        if column == sort {
            format!("{heading}{}", if descending { "v" } else { "^" })
        } else {
            heading.to_string()
        }
    };
    let name_width = columns.name_width;
    // Split into read and write, both halves carry the marker: the sort
    // is over their total, so marking one would name a column that is not
    // the key. `WRITE/sv` fills its eight exactly and so meets `READ/sv`
    // with no gap - widening the pair to buy that space back would shift
    // every column after it, on every host, to pay for a state one of
    // four sorts is in.
    let io = if columns.split_io {
        format!(
            "{:>IO_WIDTH$}{:>IO_WIDTH$}",
            mark(ProcSort::Io, "READ/s"),
            mark(ProcSort::Io, "WRITE/s")
        )
    } else {
        format!("{:>IO_WIDTH$}", mark(ProcSort::Io, "IO/s"))
    };
    let heading = |on: bool, width: usize, text: &str| {
        if on {
            format!("{text:>width$}")
        } else {
            String::new()
        }
    };
    let up = heading(columns.uptime, UP_WIDTH, "UP");
    let ni = heading(columns.nice, NICE_WIDTH, "NI");
    let oom = heading(columns.oom, OOM_WIDTH, "OOM");
    format!(
        "{:>PID_WIDTH$}  {:<name_width$}{:>CPU_WIDTH$}{:>MEM_WIDTH$}{io}{up}{ni}{oom}{:>THR_WIDTH$}{:>STATE_WIDTH$}{:>TIME_WIDTH$}",
        "PID",
        mark(ProcSort::Name, "NAME"),
        mark(ProcSort::Cpu, "%CPU"),
        mark(ProcSort::Memory, "MEM"),
        "THR",
        "S",
        "TIME"
    )
}

/// `1324 -> "22:04"`, `4462 -> "1:14:22"` - `top`'s `TIME+` column.
///
/// Hours appear only when there are hours, but they are never dropped: a
/// process up for two days showing `04:11` would be actively misleading,
/// which is the failure mode a fixed `MM:SS` has.
pub fn human_cpu_time(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, (seconds / 60) % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

fn state_letter(state: ProcState) -> &'static str {
    match state {
        ProcState::Running => "R",
        ProcState::Sleeping => "S",
        ProcState::UninterruptibleWait => "D",
        ProcState::Zombie => "Z",
        ProcState::Stopped => "T",
    }
}

/// A per-second byte figure: blank at zero, so a column of `0B` does not
/// bury the rows that are actually moving data.
fn flow(bytes_per_sec: f64) -> String {
    if bytes_per_sec >= 1.0 {
        human_bytes(bytes_per_sec as u64)
    } else {
        String::new()
    }
}

/// A signed per-process number that is blank at its default, so only the
/// rows someone has deliberately changed - or the kernel has flagged -
/// stand out. `0` is the value almost every process has, and a column of
/// zeroes is a column no one reads.
fn notable(value: i32) -> String {
    if value != 0 {
        value.to_string()
    } else {
        String::new()
    }
}

/// One process row.
///
/// `rate` is `None` until two samples exist for this pid, and its CPU and
/// IO columns render as `-`. The design states the rule for the Procs
/// buffer and it holds here too: `-` means not yet measured, blank means
/// measured and genuinely zero. Collapsing the two would make a process
/// masys has never managed to time look like one doing nothing.
fn proc_line_padded(row: &ProcRow, theme: &Theme, columns: &ProcColumns) -> Line<'static> {
    let ProcRow {
        proc,
        rate,
        cpu_seconds,
        age_ms,
    } = row;
    // Padded by hand rather than with `{name:<name_width$}`: the format
    // width specifier counts chars, which is the very thing `name_width`
    // is measured in display columns to avoid.
    let padding = " ".repeat(columns.name_width.saturating_sub(proc.comm.width()));
    let cpu = match rate {
        Some(rate) => format!("{:>width$.1}%", rate.cpu_percent, width = CPU_WIDTH - 1),
        None => format!("{:>CPU_WIDTH$}", "-"),
    };
    // Blank at zero, `-` when unmeasured: an unprivileged masys cannot
    // read most processes' io at all, and showing that as `0B` would
    // claim they are idle.
    let io = match (rate, columns.split_io) {
        (Some(rate), true) => {
            format!(
                "{:>IO_WIDTH$}{:>IO_WIDTH$}",
                flow(rate.io_read_bytes_per_sec),
                flow(rate.io_write_bytes_per_sec)
            )
        }
        (Some(rate), false) => format!(
            "{:>IO_WIDTH$}",
            flow(rate.io_read_bytes_per_sec + rate.io_write_bytes_per_sec)
        ),
        (None, true) => format!("{:>IO_WIDTH$}{:>IO_WIDTH$}", "-", "-"),
        (None, false) => format!("{:>IO_WIDTH$}", "-"),
    };
    // Wall-clock age, not CPU time: a process up for a week having used
    // four seconds of CPU is a healthy daemon, and one up for forty
    // seconds is a service that just restarted. `TIME` cannot tell them
    // apart.
    let up = if columns.uptime {
        format!(
            "{:>UP_WIDTH$}",
            age_ms
                .map(human_duration)
                .unwrap_or_else(|| "-".to_string())
        )
    } else {
        String::new()
    };
    let ni = if columns.nice {
        format!("{:>NICE_WIDTH$}", notable(proc.nice))
    } else {
        String::new()
    };
    let oom = if columns.oom {
        format!("{:>OOM_WIDTH$}", notable(proc.oom_score))
    } else {
        String::new()
    };
    let mem = if proc.rss_bytes > 0 {
        human_bytes(proc.rss_bytes)
    } else {
        String::new()
    };
    Line::from(vec![
        Span::styled(
            format!("{:>PID_WIDTH$}  ", proc.pid),
            Style::default().fg(theme.info),
        ),
        Span::raw(format!(
            "{}{padding}{cpu}{mem:>MEM_WIDTH$}{io}{up}{ni}{oom}{:>THR_WIDTH$}{:>STATE_WIDTH$}{:>TIME_WIDTH$}",
            proc.comm,
            proc.threads,
            state_letter(proc.state),
            human_cpu_time(*cpu_seconds)
        )),
    ])
}

/// One ranking's rows, in the layout the terminal has room for.
///
/// The name column is widened to `columns.name_width` - which the caller
/// derived from the terminal - or to the widest name in the batch,
/// whichever is larger, so the numeric columns land in the same place for
/// every row. The floor is never per-batch: the status buffer renders two
/// rankings as separate batches that sit directly above one another, and
/// per-batch widths would put the same column in two different places on
/// one screen.
pub fn proc_lines(rows: &[ProcRow], theme: &Theme, columns: &ProcColumns) -> Vec<Line<'static>> {
    let widest = rows
        .iter()
        .map(|row| row.proc.comm.width())
        .max()
        .unwrap_or(0);
    let columns = ProcColumns {
        name_width: columns.name_width.max(widest).max(NAME_WIDTH),
        ..*columns
    };
    rows.iter()
        .map(|row| proc_line_padded(row, theme, &columns))
        .collect()
}

/// One cgroup, as the Procs buffer's group row: fold marker, name, and
/// the aggregates for everything under it.
///
/// The fold marker is `v`/`>` rather than a box-drawing glyph, matching
/// the design's mockup and magit's own outline - it survives a terminal
/// with no unicode and a font with no arrows, which a monitoring tool
/// running over a serial console has to.
///
/// Memory and IO blank at zero for the same reason they do on a process
/// row: kernel threads have neither, and a column of `0B` down the whole
/// list buries the groups that do.
///
/// `UP`, `NI` and `OOM` are left blank rather than aggregated. They are
/// facts about a single process - a cgroup has no nice value, and the
/// oldest member's age is not the group's age - and inventing a number
/// for them would make the group row lie in the one place it is meant to
/// summarise.
pub fn proc_group_line(node: &Node, theme: &Theme, columns: &ProcColumns) -> Line<'static> {
    let Node::ProcGroup {
        name,
        expanded,
        cpu_percent,
        mem_bytes,
        read_bytes_per_sec,
        write_bytes_per_sec,
        proc_count,
        ..
    } = node
    else {
        return Line::default();
    };
    let marker = if *expanded { "v" } else { ">" };
    // The leaf segment, not the whole path. A cgroup path is long and
    // front-loaded with the parts every row shares - truncating
    // `/user.slice/user-1000.slice/user@1000.service/app.slice/...` to
    // the column width yields `/user.slice/user-1000.`, which identifies
    // nothing. The full path stays the fold key; only the display shrinks.
    let leaf = name
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(name);
    let io = if columns.split_io {
        format!(
            "{:>IO_WIDTH$}{:>IO_WIDTH$}",
            flow(*read_bytes_per_sec),
            flow(*write_bytes_per_sec)
        )
    } else {
        format!(
            "{:>IO_WIDTH$}",
            flow(read_bytes_per_sec + write_bytes_per_sec)
        )
    };
    let mem = if *mem_bytes > 0 {
        human_bytes(*mem_bytes)
    } else {
        String::new()
    };
    let gap = columns.per_process_gap();
    Line::from(vec![
        Span::styled(
            format!("{marker} "),
            Style::default().fg(theme.section_header),
        ),
        Span::styled(
            // The name spans the PID and NAME columns; the rest line up
            // with the process rows beneath, and PROCS sits where THR
            // does because both answer "how many".
            format!(
                "{leaf:<width$.width$}{cpu_percent:>cpu$.1}%{mem:>MEM_WIDTH$}{io}{gap}{proc_count:>THR_WIDTH$}",
                width = PID_WIDTH + columns.name_width,
                cpu = CPU_WIDTH - 1
            ),
            Style::default()
                .fg(theme.section_header)
                .add_modifier(Modifier::BOLD),
        ),
    ])
}
