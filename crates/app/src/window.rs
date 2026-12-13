//! Window details that egui does not cover.

use egui::{Color32, IconData};

/// A desk with a lit monitor, in the same pixel style as the office.
const ICON: [&str; 16] = [
    "................",
    "................",
    "..mmmmmmmmmmmm..",
    "..msssssssssmm..",
    "..msyysssssssm..",
    "..mssssyyyyssm..",
    "..msyyyyssssss..",
    "..mssssssssssm..",
    "..mmmmmmmmmmmm..",
    "......mmmm......",
    "....mmmmmmmm....",
    "wwwwwwwwwwwwwwww",
    "WWWWWWWWWWWWWWWW",
    ".WW..........WW.",
    ".WW..........WW.",
    ".WW..........WW.",
];

pub fn icon() -> IconData {
    const SCALE: usize = 4;
    let side = ICON.len() * SCALE;
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            rgba.extend(match ICON[y / SCALE].as_bytes()[x / SCALE] {
                b'm' => [0x8a, 0x91, 0xa0, 255],
                b's' => [0x1f, 0x24, 0x30, 255],
                b'y' => [0xe9, 0xb8, 0x72, 255],
                b'w' => [0xb9, 0x7a, 0x4a, 255],
                b'W' => [0x8a, 0x55, 0x33, 255],
                _ => [0; 4],
            });
        }
    }
    IconData { rgba, width: side as u32, height: side as u32 }
}

/// Paints the native title bar in the app's own colour (Windows 11; ignored elsewhere).
#[cfg(windows)]
pub fn set_caption_color(window: &impl raw_window_handle::HasWindowHandle, color: Color32) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DwmSetWindowAttribute};

    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
    let colorref = u32::from_le_bytes([color.r(), color.g(), color.b(), 0]);
    // SAFETY: the handle belongs to the live window we were given, and the value is a u32 as documented.
    unsafe {
        DwmSetWindowAttribute(
            handle.hwnd.get() as _,
            DWMWA_CAPTION_COLOR as u32,
            (&raw const colorref).cast(),
            size_of::<u32>() as u32,
        );
    }
}

#[cfg(not(windows))]
pub fn set_caption_color(_window: &impl raw_window_handle::HasWindowHandle, _color: Color32) {}

/// Whether the user turned animations off in the Windows accessibility settings.
#[cfg(windows)]
pub fn system_prefers_reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
    let mut enabled: i32 = 1;
    // SAFETY: this action writes one BOOL to the pointer.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0) };
    enabled == 0
}

#[cfg(not(windows))]
pub fn system_prefers_reduced_motion() -> bool {
    false
}

/// The time on the clock of this computer, such as 13.5 for half past one.
#[cfg(windows)]
pub fn local_hours() -> f32 {
    // SAFETY: the call only fills in the structure it is given, for which zeros are valid.
    let now = unsafe {
        let mut now = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&raw mut now);
        now
    };
    f32::from(now.wHour) + f32::from(now.wMinute) / 60.0 + f32::from(now.wSecond) / 3600.0
}

#[cfg(not(windows))]
pub fn local_hours() -> f32 {
    12.0
}

#[cfg(test)]
mod tests {
    #[test]
    fn icon_is_square() {
        assert!(super::ICON.iter().all(|row| row.len() == super::ICON.len()));
        let icon = super::icon();
        assert_eq!(icon.rgba.len() as u32, icon.width * icon.height * 4);
    }
}
