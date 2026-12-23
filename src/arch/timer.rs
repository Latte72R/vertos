use crate::arch::csr::{enable_timer_interrupt, enable_user_time, read_time};
use crate::platform::set_timer;

const TIME_SLICE_TICKS: usize = 100_000;

pub fn init() {
    enable_user_time();
    schedule_next_tick();
    enable_timer_interrupt();
}

pub fn schedule_next_tick() {
    let deadline = read_time() + TIME_SLICE_TICKS;
    set_timer(deadline).expect("failed to set timer");
}
