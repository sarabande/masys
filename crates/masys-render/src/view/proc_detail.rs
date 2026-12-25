//! Line builders for the proc detail cluster.

use super::format::local_datetime;
use super::unit::fit_block;
use crate::theme::Theme;
use masys_domain::proc_detail::{Fd, FdTarget, ProcDetail};
use masys_domain::sample::Proc;
use masys_view::format::human_bytes;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

/// One open descriptor, as it appears in the detail block.
///
/// A socket reads as its address rather than its inode: `socket:[38271]`
/// names a number, `tcp 0.0.0.0:5432 LISTEN` names the reason the process
/// is running.
fn fd_target_text(target: &FdTarget) -> String {
    match target {
        FdTarget::Path(path) => path.clone(),
        FdTarget::Tcp { local, peer, state } => match peer {
            Some(peer) => format!("tcp {local} -> {peer} {state}"),
            None => format!("tcp {local} {state}"),
        },
        FdTarget::Udp { local } => format!("udp {local}"),
        FdTarget::Unix { path, .. } => match path {
            Some(path) => format!("unix {path}"),
            // Almost every unix socket on a host is one of these, and
            // naming them all `unix` would be a wall of identical rows.
            None => "unix (unnamed)".to_string(),
        },
        FdTarget::Pipe => "pipe".to_string(),
        FdTarget::Other(raw) => raw.clone(),
    }
}

/// The three descriptors the shell hands every process, by the names
/// people actually use for them.
fn standard_stream(number: u32) -> &'static str {
    match number {
        0 => "stdin",
        1 => "stdout",
        _ => "stderr",
    }
}

/// How many descriptors past the standard three and the listening sockets
/// the block lists before summarising.
///
/// A process can hold thousands, and a detail block that scrolls the
/// buffer off the screen has stopped being a detail block. The count line
/// above always states the true total, so what is dropped is visible
/// rather than silent - the rule the footer's action row is built on.
const FD_SAMPLE: usize = 6;

/// Everything an open process row shows beneath itself.
///
/// `detail` is `None` when the read failed - for an unprivileged masys
/// looking at another user's process, the common case. The block still
/// draws what `Proc` alone carries, because a process is still worth
/// looking at when only half of it is readable.
///
/// Environment values are shown verbatim, secrets included. This reads
/// `/proc/[pid]/environ`, which the kernel already restricts to the
/// process's own uid or `CAP_SYS_PTRACE`, so the block can only show an
/// operator what `cat` would show them anyway - and redacting it would
/// hide the value exactly when someone is debugging why a service has the
/// wrong one.
pub fn proc_detail_lines(
    proc: &Proc,
    detail: Option<&ProcDetail>,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let mut facts: Vec<(&str, String)> = Vec::new();
    let detail = detail.cloned().unwrap_or_default();

    // The headline. `Proc::comm` is capped at 15 bytes by the kernel, so
    // this is the first line that says which `python3` this is.
    if let Some(cmdline) = &detail.cmdline {
        facts.push(("cmdline", cmdline.clone()));
    }
    // Separate from `cmdline`, which reports whatever `argv[0]` was set
    // to and can be a lie - on NixOS it also names the store path, and
    // therefore the generation.
    if let Some(exe) = &detail.exe {
        facts.push(("exe", exe.clone()));
    }
    if let Some(cwd) = &detail.cwd {
        facts.push(("cwd", cwd.clone()));
    }
    if let Some(cgroup) = &proc.cgroup {
        facts.push(("cgroup", cgroup.clone()));
    }

    // Resident beside mapped beside swapped: a process that has reserved
    // a lot and one that is using a lot look identical in RSS alone, and
    // one being squeezed shows only in swap.
    let mut memory = vec![format!("{} rss", human_bytes(proc.rss_bytes))];
    if let Some(virt) = detail.virt_bytes {
        memory.push(format!("{} virt", human_bytes(virt)));
    }
    if let Some(swap) = detail.swap_bytes.filter(|swap| *swap > 0) {
        memory.push(format!("{} swap", human_bytes(swap)));
    }
    facts.push(("memory", memory.join("  .  ")));

    // Cumulative totals, not the per-second rates the table already
    // carries. Absent rather than zero when unreadable, the rule the
    // whole tree follows.
    if proc.io_read_bytes + proc.io_write_bytes > 0 {
        facts.push((
            "io",
            format!(
                "{} read  .  {} written",
                human_bytes(proc.io_read_bytes),
                human_bytes(proc.io_write_bytes)
            ),
        ));
    }

    let mut process = vec![
        format!("{} threads", proc.threads),
        format!("nice {}", proc.nice),
        format!("oom {}", proc.oom_score),
    ];
    if let Some(ppid) = detail.ppid {
        process.insert(0, format!("parent {ppid}"));
    }
    facts.push(("process", process.join("  .  ")));
    if proc.started_at_ms > 0 {
        facts.push(("started", local_datetime(proc.started_at_ms)));
    }

    // Descriptors. The counts first, because "four hundred open files"
    // and "four hundred open sockets" are different problems, then the
    // ones worth naming: the three standard streams and anything
    // listening, which is a service's whole reason for running.
    if !detail.fds.is_empty() {
        let counts = detail.fd_counts();
        let mut summary = vec![format!("{} open", counts.total())];
        for (count, label) in [
            (counts.files, "files"),
            (counts.sockets, "sockets"),
            (counts.pipes, "pipes"),
            (counts.other, "other"),
        ] {
            if count > 0 {
                summary.push(format!("{count} {label}"));
            }
        }
        facts.push(("fds", summary.join("  .  ")));

        let listening: Vec<&Fd> = detail.listening().collect();
        for fd in detail.fds.iter().filter(|fd| fd.is_standard()) {
            facts.push((
                "",
                format!(
                    "{:<8}{}",
                    standard_stream(fd.number),
                    fd_target_text(&fd.target)
                ),
            ));
        }
        for fd in listening.iter().take(FD_SAMPLE) {
            facts.push((
                "",
                format!("{:<8}{}", fd.number, fd_target_text(&fd.target)),
            ));
        }
        // Never a silent truncation: the count line above states the
        // true total, and this says what is not shown.
        if listening.len() > FD_SAMPLE {
            facts.push((
                "",
                format!("... and {} more listening", listening.len() - FD_SAMPLE),
            ));
        }
    }

    // Last, and deliberately: it is the longest block here, and putting
    // it above the descriptors would push them off a short screen.
    if !detail.env.is_empty() {
        facts.push(("environ", format!("{} vars", detail.env.len())));
        for (key, value) in &detail.env {
            facts.push(("", format!("{key}={value}")));
        }
    }

    // Bounded, and never silently: a block long enough to run off the
    // frame has lines nobody can scroll to, and claiming to list them
    // would be worse than saying how many there are.
    fit_block(facts)
        .into_iter()
        .map(|(label, value)| {
            Line::from(vec![
                Span::styled(format!("    {label:<10}"), Style::default().fg(theme.info)),
                Span::raw(value),
            ])
        })
        .collect()
}
