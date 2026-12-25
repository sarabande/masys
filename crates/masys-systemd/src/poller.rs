//! The unit poll: `ListUnits`, then the per-unit reads that cost a round
//! trip each, behind three caches that exist to avoid most of them.
//!
//! Split out of `SystemdService` so the sequencing can be driven against a
//! recorded [`UnitBus`] rather than a live system bus. Time comes in as
//! arguments for the same reason: the cold-cache expiry and the flapping
//! window both depend on it, and a test that cannot choose the clock
//! cannot reach either.

use masys_domain::error::MasysError;
use masys_domain::unit::Unit;

use crate::restarts::RestartHistory;
use crate::units::{self, ColdCache, StateStamps, UnitBus};

/// How long a unit's rarely-changing properties are trusted before being
/// re-read. Sixty seconds against a five-second unit poll means the extra
/// round-trips are paid on one poll in twelve; the design measured the
/// difference as 114 ms versus 70 ms.
pub const COLD_TTL_MS: u64 = 60_000;

/// The state a unit poll carries from one tick to the next.
pub struct UnitPoller {
    cold: ColdCache,
    restarts: RestartHistory,
    /// `StateChangeTimestamp` per unit, held against the state it
    /// describes - see `units::StateStamps` for why that is sound.
    stamps: StateStamps,
    flapping_window_ms: u64,
}

impl UnitPoller {
    /// `restarts` is whatever history was recovered from before masys
    /// started; `flapping_window_ms` is how far back it is retained.
    pub fn new(restarts: RestartHistory, flapping_window_ms: u64) -> Self {
        Self {
            cold: ColdCache::default(),
            restarts,
            stamps: StateStamps::default(),
            flapping_window_ms,
        }
    }

    /// One poll. `now_unix_ms` stamps restarts; `uptime_ms` is the
    /// monotonic clock the cold-cache TTL is measured against, and the
    /// two are different clocks on purpose - see `SystemdService::origin`.
    pub fn poll(
        &mut self,
        bus: &dyn UnitBus,
        now_unix_ms: u64,
        uptime_ms: u64,
    ) -> Result<Vec<Unit>, MasysError> {
        let listed = bus.list_units()?;

        // Re-read the rarely-changing properties periodically. Without
        // this a unit enabled outside masys would show its old state for
        // the life of the process, since nothing above can reach in and
        // refresh a service `App` has taken ownership of.
        self.cold.expire_if_stale(uptime_ms, COLD_TTL_MS);
        let mut out = Vec::new();
        let mut live: std::collections::HashSet<&str> = std::collections::HashSet::new();

        // Every unit systemd knows, `.device` included. They used to be
        // dropped here for costing a round trip each; nothing costs a
        // round trip each any more.
        for row in listed.iter() {
            let (name, path) = (&row.0, &row.6);
            let (raw_active, raw_sub) = (&row.3, &row.4);
            let kind = units::kind_of(name);
            let is_service = kind == masys_domain::unit::UnitKind::Service;
            live.insert(name.as_str());

            // Cold properties are fetched once per unit and reused; the
            // cache expires itself on a slow tick.
            let cached = match self.cold.get(name) {
                Some(properties) => properties.clone(),
                None => {
                    let fresh = units::read_cold(bus, path, kind);
                    self.cold.insert(name.clone(), fresh.clone());
                    fresh
                }
            };

            let active_state = units::active_state_of(raw_active);

            // Only a failed unit's exit code is worth a round trip. This
            // was read for every service and then discarded for all but
            // the failed ones - 137 of 138 on this host, every poll.
            let exit_code = units::wants_exit_code(active_state)
                .then(|| units::get_i32(bus, path, units::SERVICE_IF, "ExecMainStatus").ok())
                .flatten();

            // The restart counter is the one hot property with no cheaper
            // source: flapping is derived from it rising between polls.
            //
            // `None` is "could not read", and is *not* zero. This was
            // `unwrap_or(0)`, and the collapse fabricated findings: a
            // failed `Get` reads as a counter that fell to nothing,
            // `observe` re-baselines on the fall, and the next good poll
            // replays the unit's whole lifetime count as restarts dated
            // to that moment. Three lifetime restarts on a service that
            // has been up for months was enough to put `FlappingUnit` on
            // the Status buffer. `StateChangeTimestamp` below has always
            // treated its own failure as a failure; this now matches it.
            let n_restarts = match is_service {
                true => units::get_u32(bus, path, units::SERVICE_IF, "NRestarts").ok(),
                // Not a service: there is no counter to read, which is a
                // real answer rather than a failed look.
                false => Some(0),
            };
            // A rise means the unit went away and came back, which
            // `ListUnits` may not have caught between two polls - so the
            // cached timestamp describes a state it has since left.
            if is_service && n_restarts.is_some_and(|n| self.restarts.count_rose(name, n)) {
                self.stamps.forget(name);
            }

            let since_ms = match self.stamps.get(name, raw_active, raw_sub) {
                Some(cached) => cached,
                // A unit can vanish between ListUnits and the property
                // fetch; dropping it is correct, failing the poll is not.
                None => {
                    let Ok(since_us) =
                        units::get_u64(bus, path, units::UNIT_IF, "StateChangeTimestamp")
                    else {
                        continue;
                    };
                    self.stamps
                        .insert(name, raw_active, raw_sub, since_us / 1000);
                    since_us / 1000
                }
            };

            out.push(Unit {
                kind,
                active_state,
                sub_state: raw_sub.clone(),
                exit_code,
                enabled: cached.enabled,
                restart_timestamps_ms: self.restarts.observe(
                    name,
                    n_restarts,
                    now_unix_ms,
                    self.flapping_window_ms,
                ),
                since_ms,
                cgroup: cached.cgroup.clone(),
                slice: cached.slice.clone(),
                triggers: cached.triggers.clone(),
                timer: name
                    .ends_with(".timer")
                    .then(|| units::read_timer(bus, path))
                    .flatten(),
                name: name.clone(),
            });
        }
        self.restarts.retain_units(&live);
        self.cold.retain_units(&live);
        self.stamps.retain_units(&live);
        Ok(out)
    }
}
