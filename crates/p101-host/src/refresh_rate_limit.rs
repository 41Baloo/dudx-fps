use p101_draw::{HwndExt, IS_LIMITED_TO_REFRESH_RATE};
use p101_hooks::Game;
use std::{
    cell::Cell,
    fs,
    path::Path,
    sync::atomic::Ordering::Relaxed,
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

thread_local! {
    static LAST_DUE: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub struct RefreshRateLimit;

impl RefreshRateLimit {
    const FILE: &str = "refresh_rate_limit.txt";
    const ON: &str = "on";
    const OFF: &str = "off";

    pub fn load(folder: &Path) {
        IS_LIMITED_TO_REFRESH_RATE.store(Self::is_saved_as_on(folder), Relaxed);
    }

    fn is_saved_as_on(folder: &Path) -> bool {
        let saved = fs::read_to_string(folder.join(Self::FILE));
        saved.is_ok_and(|text| text.trim() == Self::ON)
    }

    pub fn is_on() -> bool {
        IS_LIMITED_TO_REFRESH_RATE.load(Relaxed)
    }

    pub fn toggle(folder: &Path) {
        let is_on = !IS_LIMITED_TO_REFRESH_RATE.fetch_not(Relaxed);
        let text = if is_on { Self::ON } else { Self::OFF };
        if let Err(error) = fs::write(folder.join(Self::FILE), text) {
            tracing::warn!("{} not saved: {error}", Self::FILE);
        }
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
