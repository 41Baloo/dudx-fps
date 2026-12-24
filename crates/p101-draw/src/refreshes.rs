use std::{
    sync::LazyLock,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Dwm::{DWM_TIMING_INFO, DwmGetCompositionTimingInfo},
            Gdi::{
                DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
                MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
            },
        },
        System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    },
    core::PCWSTR,
};

/// Returns how often a second the monitor that shows the window refreshes, or 60 if that is
/// unknown. Asking is cheap enough for every frame, and the answer may change with each.
pub fn refresh_rate(window: HWND) -> u32 {
    const DEFAULT: u32 = 60;
    find_refresh_rate(window).unwrap_or(DEFAULT)
}

fn find_refresh_rate(window: HWND) -> Option<u32> {
    let mut monitor = MONITORINFOEXW::default();
    monitor.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    unsafe {
        let handle = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(handle, &raw mut monitor.monitorInfo)
            .ok()
            .ok()?;
        let name = PCWSTR(monitor.szDevice.as_ptr());
        EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode)
            .ok()
            .ok()?;
    }
    /// Windows gives 0 or 1 for the default rate of the hardware, without saying what that is.
    const HARDWARE_DEFAULT: u32 = 1;
    Some(mode.dmDisplayFrequency).filter(|&rate| rate > HARDWARE_DEFAULT)
}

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
        let rate = if cfg!(test) {
            144
        } else {
            refresh_rate(window)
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
