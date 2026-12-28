//! Background data collection. Nothing in here ever runs on the UI thread.
pub mod cpu;
pub mod disk;
pub mod gpu;
pub mod memory;
pub mod meta;
pub mod net_etw;
pub mod network;
pub mod processes;
pub mod sensors;
pub mod worker;

/// Difference of two cumulative counters; a reset (or wrap) yields 0 instead of a spike.
pub fn delta(now: u64, before: u64) -> u64 {
    now.saturating_sub(before)
}

#[cfg(test)]
mod tests {
    #[test]
    fn counter_resets_do_not_spike() {
        assert_eq!(super::delta(10, 4), 6);
        assert_eq!(super::delta(3, 400), 0);
    }
}
