use crate::settings::Setting;
use p101_draw::{HwndExt, IS_LIMITED_TO_REFRESH_RATE};
use p101_hooks::Game;
use std::{
    cell::Cell,
    sync::atomic::Ordering::Relaxed,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

thread_local! {
    static LAST_DUE: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub struct RefreshRateLimit;

impl Setting for RefreshRateLimit {
    const KEY: &str = "limit_to_refresh_rate";
    type Value = bool;
    const DEFAULT: bool = false;
}

impl RefreshRateLimit {
    pub fn init() {
        IS_LIMITED_TO_REFRESH_RATE.store(Self::load(), Relaxed);
    }

    pub fn is_on() -> bool {
        IS_LIMITED_TO_REFRESH_RATE.load(Relaxed)
    }

    pub fn toggle() {
        let is_on = !IS_LIMITED_TO_REFRESH_RATE.fetch_not(Relaxed);
        Self::save(is_on);
    }

    pub fn wait_for_frame_end(_: Game<'_>, window: HWND) {
        if !Self::is_on() {
            return;
        }
        let Some(refresh_rate) = window.refresh_rate() else {
            return;
        };
        let interval = Duration::from_secs(1) / refresh_rate;
        let now = Instant::now();
        let due = Self::next_due(LAST_DUE.get(), now, interval);
        LAST_DUE.set(Some(due));
        if due > now {
            thread::sleep(due - now);
        }
    }

    fn next_due(last: Option<Instant>, now: Instant, interval: Duration) -> Instant {
        let planned = last.map_or(now, |last| last + interval);
        planned.max(now - interval)
    }
}
