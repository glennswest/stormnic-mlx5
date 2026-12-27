//! `src/quiesce.rs` and `src/wait.rs`: ExitBootServices stops the device in
//! a bounded time (#15). Run by `scripts/test-host.sh`.
#[allow(dead_code)]
#[path = "../src/cmderr.rs"]
mod cmderr;
#[allow(dead_code)]
#[path = "../src/layout.rs"]
mod layout;
#[path = "../src/quiesce.rs"]
mod quiesce;
#[path = "../src/wait.rs"]
mod wait;

use cmderr::Error;
use wait::{until, Clock};

/// A clock whose every pause takes `step` microseconds.
struct Fake {
    now: u64,
    step: u64,
}

impl Clock for Fake {
    fn pause(&mut self) {
        self.now += self.step;
    }
    fn elapsed_us(&mut self) -> u64 {
        self.now
    }
}

struct Dev {
    teardown: Result<(), Error>,
    disable: Result<(), Error>,
    calls: Vec<&'static str>,
}

impl quiesce::Device for Dev {
    fn panic_close(&mut self) -> Result<(), Error> {
        self.calls.push("teardown");
        self.teardown
    }
    fn disable(&mut self) -> Result<(), Error> {
        self.calls.push("disable");
        self.disable
    }
    fn interface_off(&mut self) {
        self.calls.push("interface off");
    }
    fn bus_master_off(&mut self) {
        self.calls.push("bus master off");
    }
}

fn calls(teardown: Result<(), Error>, initialized: bool, enabled: bool) -> Vec<&'static str> {
    let mut d = Dev { teardown, disable: Err(Error::Timeout), calls: Vec::new() };
    quiesce::run(&mut d, initialized, enabled);
    d.calls
}

#[test]
fn no_disable_after_an_acknowledged_teardown() {
    assert_eq!(calls(Ok(()), true, true), ["teardown", "interface off", "bus master off"]);
}

#[test]
fn nothing_is_sent_after_a_command_with_no_answer() {
    assert_eq!(calls(Err(Error::Timeout), true, true), ["teardown", "bus master off"]);
    assert_eq!(calls(Err(Error::Pci), true, true), ["teardown", "bus master off"]);
}

#[test]
fn a_refused_teardown_is_followed_by_disable() {
    let want = ["teardown", "disable", "bus master off"];
    assert_eq!(calls(Err(Error::Status(0x03, 0)), true, true), want);
    assert_eq!(calls(Err(Error::Delivery(0x01)), true, true), want);
}

#[test]
fn a_function_never_initialised() {
    assert_eq!(calls(Ok(()), false, true), ["disable", "bus master off"]);
    assert_eq!(calls(Ok(()), false, false), ["bus master off"]);
}

#[test]
fn a_wait_ends_at_its_limit() {
    let mut c = Fake { now: 0, step: 100 };
    assert!(!until(&mut c, quiesce::COMMAND_US, || false));
    assert_eq!(c.now, quiesce::COMMAND_US);
    let mut c = Fake { now: 0, step: 100 };
    assert!(!until(&mut c, quiesce::INTERFACE_US, || false));
    assert_eq!(c.now, quiesce::INTERFACE_US);
}

#[test]
fn a_wait_ends_when_done() {
    let mut c = Fake { now: 0, step: 100 };
    let mut polls = 0;
    assert!(until(&mut c, 1_000_000, || {
        polls += 1;
        polls == 4
    }));
    assert_eq!(c.now, 300);
}

#[test]
fn a_pause_past_the_limit_still_polls_once_more() {
    let mut c = Fake { now: 0, step: 5_000_000 };
    let mut polls = 0;
    assert!(until(&mut c, 1_000_000, || {
        polls += 1;
        polls == 2
    }));
}
