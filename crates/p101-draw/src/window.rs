use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::Gdi::{
            DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
            MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
        },
        UI::WindowsAndMessaging::GetClassNameW,
    },
    core::PCWSTR,
};

pub(crate) const GAME_WINDOW_CLASS: &str = "Wizard Graphical Client";

pub trait HwndExt {
    fn refresh_rate(self) -> Option<u32>;

    fn has_game_window_class(self) -> bool;
}

impl HwndExt for HWND {
    fn refresh_rate(self) -> Option<u32> {
        const HARDWARE_DEFAULT: u32 = 1;
        let mut monitor = MONITORINFOEXW::default();
        monitor.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        unsafe {
            let handle = MonitorFromWindow(self, MONITOR_DEFAULTTONEAREST);
            let info = &raw mut monitor.monitorInfo;
            GetMonitorInfoW(handle, info).ok().ok()?;
            let name = PCWSTR(monitor.szDevice.as_ptr());
            let settings = EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode);
            settings.ok().ok()?;
        }
        let rate = mode.dmDisplayFrequency;
        (rate > HARDWARE_DEFAULT).then_some(rate)
    }

    fn has_game_window_class(self) -> bool {
        let mut class = [0; 64];
        let length = unsafe { GetClassNameW(self, &mut class) };
        let class = class.into_iter().take(length as usize);
        class.eq(GAME_WINDOW_CLASS.encode_utf16())
    }
}
