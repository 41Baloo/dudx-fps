use crate::HwndExt;
use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo},
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
};

/// The refreshes of a monitor. The compositor takes a window's last frame when one begins.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Refreshes {
    /// When one of them begins.
    pub start: Instant,
    pub interval: Duration,
}

impl Refreshes {
    /// Returns the refreshes of the monitor that shows the window. The compositor knows only those
    /// of one monitor, so if the window's has another rate, the start is a guess. For the tests of this
    /// crate every monitor has 144 Hz.
    pub fn of_window(window: HWND) -> Self {
        /// The same in every frame, so that the refreshes stay evenly spaced.
        static GUESSED_START: LazyLock<Instant> = LazyLock::new(Instant::now);
        const FALLBACK_RATE: u32 = 60;
        let rate = if cfg!(test) {
            144
        } else {
            window.refresh_rate().unwrap_or(FALLBACK_RATE)
        };
        let interval = Duration::from_secs(1) / rate;
        let has_same_rate = |found: &Self| found.interval.abs_diff(interval) < interval / 32;
        Self::from_compositor()
            .filter(has_same_rate)
            .unwrap_or(Self {
                start: *GUESSED_START,
                interval,
            })
    }

    fn from_compositor() -> Option<Self> {
        let mut timing = DWM_TIMING_INFO {
            cbSize: size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        let (mut ticks, mut frequency) = (0, 0);
        unsafe {
            DwmGetCompositionTimingInfo(HWND::default(), &mut timing).ok()?;
            QueryPerformanceFrequency(&mut frequency).ok()?;
            QueryPerformanceCounter(&mut ticks).ok()?;
        }
        let now = Instant::now();
        let duration = |ticks: u64| Duration::from_secs_f64(ticks as f64 / frequency as f64);
        let ahead = timing.qpcVBlank.checked_signed_diff(ticks as u64)?;
        let distance = duration(ahead.unsigned_abs());
        Some(Self {
            start: if ahead < 0 {
                now.checked_sub(distance)?
            } else {
                now + distance
            },
            interval: duration(timing.qpcRefreshPeriod),
        })
    }

    /// Returns the start of the first refresh that begins at `time` or later, or [`Self::start`] if
    /// `time` is before it.
    pub fn first_after(&self, time: Instant) -> Instant {
        let passed = time.saturating_duration_since(self.start);
        let count = passed.div_duration_f64(self.interval).ceil();
        self.start + self.interval.mul_f64(count)
    }
}
