//! How a buffer takes a port's answer.

use masys_domain::error::MasysError;

/// Takes a port's answer, and keeps the last good one where the read
/// failed.
///
/// The rule every declarative read follows, named once rather than
/// restated seven times. `Err` from these methods means "could not find
/// out", and storing what `unwrap_or_default` would produce - no
/// generations, no reboot pending, no gc policy, nothing pinning the
/// store - turns a read failure into a positive claim about the host.
/// Every one of those claims is actionable, and every one of them is
/// wrong.
///
/// `Ok(None)` still overwrites, and has to: the port documents `None` as
/// a real answer wherever it returns one - booted and current are the same
/// store path, this configuration pins nothing - so holding a stale `Some`
/// over it would leave a reboot showing as pending after the reboot.
pub(crate) fn keep_last_good<T>(slot: &mut T, read: Result<T, MasysError>) {
    if let Ok(reading) = read {
        *slot = reading;
    }
}
