//! What ExitBootServices does to a function, and in which order (#15): stop
//! its DMA in a bounded time, whatever the firmware answers. No UEFI here,
//! so `test/quiesce.rs` checks it on the host; `hca.rs` has the device.
//!
//! - TEARDOWN_HCA, panic close (PRM 12.3.7: the HCA stops bus mastering).
//! - Acknowledged: the function no longer touches memory (PRM 8.3), so
//!   DISABLE_HCA is not sent: the PRM does not say it is answered after a
//!   panic close, and one that is not costs its whole wait. The interface is
//!   set to `disabled` instead (PRM Table 8, nic_interface).
//! - Refused with a status: the firmware still answers, so DISABLE_HCA.
//! - Not answered: the queue is still the device's; nothing more is sent.
//! - In every case bus mastering goes off in the PCI Command register.

use crate::cmderr::Error;

/// The longest wait for one command. The PRM gives no bound; the kernel is
/// waiting, and bus mastering goes off after it either way.
pub const COMMAND_US: u64 = 1_000_000;
/// The longest wait for `nic_interface` to read `disabled`. Nothing depends
/// on the answer (the teardown was acknowledged), and the PRM calls the
/// field write-only, so it is short (docs/spec/cmd.md HW-CHECK 18).
pub const INTERFACE_US: u64 = 100_000;

pub trait Device {
    /// TEARDOWN_HCA with the panic profile, within `COMMAND_US`.
    fn panic_close(&mut self) -> Result<(), Error>;
    /// DISABLE_HCA, within `COMMAND_US`.
    fn disable(&mut self) -> Result<(), Error>;
    /// Set the interface to `disabled` and wait up to `INTERFACE_US` for it.
    fn interface_off(&mut self);
    /// Bus Master off in the PCI Command register.
    fn bus_master_off(&mut self);
}

/// Stop the function: `initialized` after INIT_HCA, `enabled` after
/// ENABLE_HCA.
pub fn run<D: Device>(d: &mut D, initialized: bool, enabled: bool) {
    let disable = match initialized.then(|| d.panic_close()) {
        Some(Ok(())) => {
            d.interface_off();
            false
        }
        Some(Err(e)) => enabled && e.refused(),
        None => enabled,
    };
    if disable {
        let _ = d.disable();
    }
    d.bus_master_off();
}
