//! The unit poll's sequencing, driven against a recorded bus.
//!
//! `tests/live.rs` reaches this logic only when a system bus exists, and
//! only asserts invariants. These pin the specific behaviours that live in
//! comments in `poller.rs`: each one is a bug that already happened or a
//! round trip that was deliberately removed.

use std::cell::RefCell;
use std::collections::HashMap;

use masys_domain::error::MasysError;
use masys_domain::unit::{ActiveState, Unit};
use masys_systemd::poller::{COLD_TTL_MS, UnitPoller};
use masys_systemd::restarts::RestartHistory;
use masys_systemd::units::{ListedUnit, UnitBus};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const WINDOW_MS: u64 = 3_600_000;

fn value(v: impl Into<Value<'static>>) -> OwnedValue {
    OwnedValue::try_from(v.into()).expect("a plain value")
}

fn path_of(name: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("/unit/{}", name.replace(['.', '-'], "_"))).expect("a path")
}

/// A host that answers from tables and remembers what it was asked.
///
/// A property with no entry is a failed read, which is the whole point of
/// having a fake: a live bus cannot be made to fail one `Get` on demand.
#[derive(Default)]
struct FakeBus {
    listed: RefCell<Vec<ListedUnit>>,
    props: RefCell<HashMap<(String, &'static str), OwnedValue>>,
    reads: RefCell<Vec<(String, String)>>,
}

impl FakeBus {
    fn list(&self, name: &str, active: &str, sub: &str) {
        self.listed.borrow_mut().push((
            name.into(),
            String::new(),
            "loaded".into(),
            active.into(),
            sub.into(),
            String::new(),
            path_of(name),
            0,
            String::new(),
            OwnedObjectPath::try_from("/").expect("a path"),
        ));
    }

    fn unlist(&self, name: &str) {
        self.listed.borrow_mut().retain(|row| row.0 != name);
    }

    fn set(&self, name: &str, prop: &'static str, v: impl Into<Value<'static>>) {
        self.props
            .borrow_mut()
            .insert((path_of(name).to_string(), prop), value(v));
    }

    fn unset(&self, name: &str, prop: &'static str) {
        self.props
            .borrow_mut()
            .remove(&(path_of(name).to_string(), prop));
    }

    /// A unit that answers every property a poll asks of it.
    fn healthy_service(&self, name: &str, active: &str, sub: &str) {
        self.list(name, active, sub);
        self.set(name, "StateChangeTimestamp", 5_000_000u64);
        self.set(name, "NRestarts", 0u32);
        self.set(name, "UnitFileState", "enabled".to_string());
    }

    fn read_count(&self, name: &str, prop: &str) -> usize {
        let path = path_of(name).to_string();
        self.reads
            .borrow()
            .iter()
            .filter(|(p, q)| *p == path && q == prop)
            .count()
    }
}

impl UnitBus for FakeBus {
    fn list_units(&self) -> Result<Vec<ListedUnit>, MasysError> {
        Ok(self.listed.borrow().clone())
    }

    fn get(
        &self,
        path: &OwnedObjectPath,
        _iface: &str,
        prop: &str,
    ) -> Result<OwnedValue, MasysError> {
        self.reads
            .borrow_mut()
            .push((path.to_string(), prop.to_string()));
        let found = self
            .props
            .borrow()
            .iter()
            .find(|((p, q), _)| *p == path.as_str() && *q == prop)
            .map(|(_, v)| v.try_clone().expect("a clonable value"));
        found.ok_or_else(|| MasysError::System(format!("{prop}: no such property")))
    }

    fn unit_path(&self, unit: &str) -> Result<OwnedObjectPath, MasysError> {
        Ok(path_of(unit))
    }
}

fn poller() -> UnitPoller {
    UnitPoller::new(RestartHistory::new(), WINDOW_MS)
}

fn named<'a>(units: &'a [Unit], name: &str) -> &'a Unit {
    units
        .iter()
        .find(|u| u.name == name)
        .unwrap_or_else(|| panic!("{name} was not reported"))
}

/// The regression the `n_restarts` comment describes. A failed `Get` used
/// to read as zero, so the next good poll saw the counter "rise" from
/// nothing to its lifetime total and replayed all of it as restarts dated
/// to that moment - enough to put `FlappingUnit` on a service that had
/// been up for months.
#[test]
fn a_failed_restart_counter_read_does_not_fabricate_restarts() {
    let bus = FakeBus::default();
    bus.healthy_service("db.service", "active", "running");
    bus.unset("db.service", "NRestarts");
    let mut poller = poller();

    let first = poller.poll(&bus, 1_000, 0).expect("a poll");
    assert!(named(&first, "db.service").restart_timestamps_ms.is_empty());

    bus.set("db.service", "NRestarts", 3u32);
    let second = poller.poll(&bus, 6_000, 5_000).expect("a poll");
    assert!(
        named(&second, "db.service")
            .restart_timestamps_ms
            .is_empty(),
        "a lifetime count seen for the first time is a baseline, not restarts"
    );
}

/// A unit can vanish between `ListUnits` and its property fetch. Dropping
/// it is correct; failing the poll would blank the whole buffer for it.
#[test]
fn a_unit_that_vanishes_mid_poll_is_dropped_and_the_poll_succeeds() {
    let bus = FakeBus::default();
    bus.healthy_service("a.service", "active", "running");
    bus.healthy_service("gone.service", "active", "running");
    bus.unset("gone.service", "StateChangeTimestamp");

    let units = poller().poll(&bus, 1_000, 0).expect("a poll");

    assert_eq!(units.len(), 1);
    assert_eq!(units[0].name, "a.service");
}

/// The exit code is one round trip per service. It was read for every
/// service and discarded for all but the failed ones.
#[test]
fn only_a_failed_unit_pays_for_its_exit_code() {
    let bus = FakeBus::default();
    bus.healthy_service("ok.service", "active", "running");
    bus.healthy_service("bad.service", "failed", "failed");
    bus.set("bad.service", "ExecMainStatus", 3i32);
    bus.set("ok.service", "ExecMainStatus", 9i32);

    let units = poller().poll(&bus, 1_000, 0).expect("a poll");

    assert_eq!(named(&units, "bad.service").exit_code, Some(3));
    assert_eq!(
        named(&units, "bad.service").active_state,
        ActiveState::Failed
    );
    assert_eq!(bus.read_count("ok.service", "ExecMainStatus"), 0);
    assert_eq!(named(&units, "ok.service").exit_code, None);
}

/// Cold properties are read once, trusted for the TTL, then re-read - so a
/// unit enabled outside masys does not show its old state for the life of
/// the process.
#[test]
fn cold_properties_are_cached_until_the_ttl_expires() {
    let bus = FakeBus::default();
    bus.healthy_service("a.service", "active", "running");
    let mut poller = poller();

    poller.poll(&bus, 1_000, 0).expect("a poll");
    poller.poll(&bus, 2_000, COLD_TTL_MS / 2).expect("a poll");
    assert_eq!(bus.read_count("a.service", "UnitFileState"), 1);

    bus.set("a.service", "UnitFileState", "disabled".to_string());
    let after = poller
        .poll(&bus, 3_000, COLD_TTL_MS + 10_000)
        .expect("a poll");

    assert_eq!(bus.read_count("a.service", "UnitFileState"), 2);
    assert!(
        !named(&after, "a.service").enabled,
        "the re-read took effect"
    );
}

/// `StateChangeTimestamp` is cached against the state it describes, so a
/// unit that is unchanged costs no round trip - and one that leaves the
/// listing must not leave a stale entry behind to be served on its return.
#[test]
fn a_unit_that_leaves_the_listing_is_forgotten_by_every_cache() {
    let bus = FakeBus::default();
    bus.healthy_service("a.service", "active", "running");
    bus.healthy_service("b.service", "active", "running");
    let mut poller = poller();

    poller.poll(&bus, 1_000, 0).expect("a poll");
    poller.poll(&bus, 2_000, 1_000).expect("a poll");
    assert_eq!(
        bus.read_count("b.service", "StateChangeTimestamp"),
        1,
        "an unchanged unit is not re-read"
    );

    bus.unlist("b.service");
    poller.poll(&bus, 3_000, 2_000).expect("a poll");
    bus.healthy_service("b.service", "active", "running");
    poller.poll(&bus, 4_000, 3_000).expect("a poll");

    assert_eq!(bus.read_count("b.service", "StateChangeTimestamp"), 2);
    assert_eq!(bus.read_count("b.service", "UnitFileState"), 2);
}
