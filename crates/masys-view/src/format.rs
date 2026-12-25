//! Turning a reading into the words a row shows.
//!
//! Not a decision, which is the only thing this crate refuses: a byte
//! count rendered as `11G` is the same fact in fewer characters, and
//! nothing here compares anything against a threshold or picks a colour.
//! Those stay in masys-domain and masys-render respectively.
//!
//! Here rather than in the renderer because the text of a row is part of
//! what the row *is*: `Presentation` answers what a finding says, and it
//! cannot answer that from a layer the renderer sits above. The renderer
//! re-exports these, so `masys_render::view::human_bytes` still resolves.

use masys_domain::finding::PressureResource;

pub fn human_bytes(bytes: u64) -> String {
    const UNITS: &[(u64, &str)] = &[
        (1u64 << 40, "T"),
        (1u64 << 30, "G"),
        (1u64 << 20, "M"),
        (1u64 << 10, "K"),
    ];
    for &(scale, suffix) in UNITS {
        if bytes >= scale {
            let value = bytes as f64 / scale as f64;
            return if value >= 10.0 {
                format!("{value:.0}{suffix}")
            } else {
                format!("{value:.1}{suffix}")
            };
        }
    }
    format!("{bytes}B")
}

/// `10_800_000 -> "3h"`, `187_200_000 -> "2d 4h"` - the biggest one or two
/// non-zero units, matching the mockup's `3h ago`/`2d 4h`.
pub fn human_duration(ms: u64) -> String {
    let total_mins = ms / 60_000;
    let days = total_mins / (60 * 24);
    let hours = (total_mins / 60) % 24;
    let minutes = total_mins % 60;
    if days > 0 {
        return if hours > 0 {
            format!("{days}d {hours}h")
        } else {
            format!("{days}d")
        };
    }
    if hours > 0 {
        return if minutes > 0 {
            format!("{hours}h {minutes}m")
        } else {
            format!("{hours}h")
        };
    }
    format!("{minutes}m")
}

pub fn pressure_word(resource: PressureResource) -> &'static str {
    match resource {
        PressureResource::Cpu => "cpu",
        PressureResource::Io => "io",
        PressureResource::Memory => "memory",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_bytes_under_a_kilobyte_is_plain() {
        assert_eq!(human_bytes(0), "0B");
        assert_eq!(human_bytes(500), "500B");
        assert_eq!(human_bytes(1023), "1023B");
    }

    /// The one-decimal-vs-none split happens at 10 of whatever unit, not
    /// at the unit boundary itself.
    #[test]
    fn human_bytes_switches_precision_at_ten() {
        assert_eq!(human_bytes(9 * 1024), "9.0K");
        assert_eq!(human_bytes(10 * 1024), "10K");
    }

    #[test]
    fn human_bytes_picks_the_largest_unit_that_fits() {
        assert_eq!(human_bytes(1024), "1.0K");
        assert_eq!(human_bytes(1024 * 1024), "1.0M");
        assert_eq!(human_bytes(1024 * 1024 * 1024), "1.0G");
        assert_eq!(human_bytes(1u64 << 40), "1.0T");
    }

    #[test]
    fn human_duration_under_an_hour_is_minutes_only() {
        assert_eq!(human_duration(0), "0m");
        assert_eq!(human_duration(30 * 60_000), "30m");
    }

    /// Exactly on the hour must not print "1h 0m".
    #[test]
    fn human_duration_drops_a_zero_minute_remainder() {
        assert_eq!(human_duration(60 * 60_000), "1h");
        assert_eq!(human_duration(90 * 60_000), "1h 30m");
    }

    /// Exactly on the day must not print "1d 0h", and the doc's own
    /// worked example - the biggest two non-zero units - holds.
    #[test]
    fn human_duration_drops_a_zero_hour_remainder() {
        assert_eq!(human_duration(24 * 60 * 60_000), "1d");
        assert_eq!(human_duration(187_200_000), "2d 4h");
    }

    #[test]
    fn pressure_word_names_each_resource() {
        assert_eq!(pressure_word(PressureResource::Cpu), "cpu");
        assert_eq!(pressure_word(PressureResource::Io), "io");
        assert_eq!(pressure_word(PressureResource::Memory), "memory");
    }
}
