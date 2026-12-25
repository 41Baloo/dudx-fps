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

#[derive(Clone, Copy, Debug)]
pub(crate) struct Refreshes {
    pub start: Instant,
    pub interval: Duration,
}

impl Refreshes {
    /// Estimates the start if compositor timing is missing or the refresh rates differ too much.
    pub fn of_window(window: HWND) -> Self {
        static GUESSED_START: LazyLock<Instant> = LazyLock::new(Instant::now);
        const FALLBACK_RATE: u32 = 60;
        let rate = window.refresh_rate().unwrap_or(FALLBACK_RATE);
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

    pub fn first_after(&self, time: Instant) -> Instant {
        let passed = time.saturating_duration_since(self.start);
        let count = passed.div_duration_f64(self.interval).ceil();
        self.start + self.interval.mul_f64(count)
    }
}
