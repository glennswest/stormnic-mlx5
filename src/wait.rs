//! Bounded waiting: poll until something is done or a clock says stop.
//! No UEFI here, so `test/quiesce.rs` checks it on the host; the clocks are
//! in `cmd.rs`.

/// Time since the wait began.
pub trait Clock {
    /// Let some time pass between two polls.
    fn pause(&mut self);
    /// Microseconds since the clock was made.
    fn elapsed_us(&mut self) -> u64;
}

/// Poll `done` until it holds (true) or `limit_us` has passed (false). It is
/// polled at least once, and once more after the limit, so a long pause
/// cannot hide something that is done.
pub fn until<C: Clock>(clock: &mut C, limit_us: u64, mut done: impl FnMut() -> bool) -> bool {
    loop {
        let over = clock.elapsed_us() >= limit_us;
        if done() {
            return true;
        }
        if over {
            return false;
        }
        clock.pause();
    }
}
