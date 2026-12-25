use p101_draw::HwndExt;
use p101_hooks::Game;
use std::{
    cell::Cell,
    fs,
    path::Path,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;

static IS_ON: AtomicBool = AtomicBool::new(false);

thread_local! {
    static LAST_DUE: Cell<Option<Instant>> = const { Cell::new(None) };
}

pub struct RefreshRateLimit;

impl RefreshRateLimit {
    const FILE: &str = "refresh_rate_limit.txt";
    const ON: &str = "on";
    const OFF: &str = "off";

    pub fn load(folder: &Path) {
        IS_ON.store(Self::is_saved_as_on(folder), Relaxed);
    }

    fn is_saved_as_on(folder: &Path) -> bool {
        let saved = fs::read_to_string(folder.join(Self::FILE));
        saved.is_ok_and(|text| text.trim() == Self::ON)
    }

    pub fn is_on() -> bool {
        IS_ON.load(Relaxed)
    }

    pub fn toggle(folder: &Path) {
        let is_on = !IS_ON.fetch_not(Relaxed);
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

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);
    const INTERVAL: Duration = Duration::from_millis(10);

    fn frames_per_second(costs: &[Duration]) -> usize {
        let start = Instant::now();
        let (mut now, mut last_due) = (start, None);
        let ends = costs.iter().cycle().map(|cost| {
            now += *cost;
            let due = RefreshRateLimit::next_due(last_due, now, INTERVAL);
            last_due = Some(due);
            now = now.max(due);
            now
        });
        ends.take_while(|&end| end <= start + 1000 * MS).count()
    }

    #[test]
    fn fast_frames_come_at_refresh_rate() {
        for costs in [&[MS][..], &[9 * MS], &[6 * MS, 6 * MS, 6 * MS, 15 * MS]] {
            let count = frames_per_second(costs);
            assert!((99..=101).contains(&count), "{count} frames with {costs:?}");
        }
    }

    #[test]
    fn slow_frames_never_wait() {
        assert_eq!(frames_per_second(&[20 * MS]), 50);
    }

    #[test]
    fn only_saved_on_turns_limit_on() {
        const CASES: [(&[u8], bool); 4] = [
            (b"on", true),
            (b" on\r\n", true),
            (b"off", false),
            (b"on\xFF", false),
        ];
        let folder = tempfile::tempdir().unwrap();
        assert!(!RefreshRateLimit::is_saved_as_on(folder.path()));
        for (saved, is_on) in CASES {
            fs::write(folder.path().join(RefreshRateLimit::FILE), saved).unwrap();
            let found = RefreshRateLimit::is_saved_as_on(folder.path());
            assert_eq!(found, is_on, "{}", saved.escape_ascii());
        }
    }

    #[test]
    fn long_pause_brings_one_early_frame() {
        let start = Instant::now();
        let end = start + 500 * INTERVAL;
        let mut last_due = Some(start);
        let waits = [(); 3].map(|_| {
            let due = RefreshRateLimit::next_due(last_due, end, INTERVAL);
            last_due = Some(due);
            due.saturating_duration_since(end)
        });
        assert_eq!(waits, [Duration::ZERO, Duration::ZERO, INTERVAL]);
    }
}
