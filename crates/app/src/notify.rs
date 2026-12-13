//! Windows notifications through a notification area icon that exists only while one is open.
//!
//! This needs no registration, shortcut or extra process. Everything runs on the window's thread,
//! whose message loop also serves the small hidden window below.

use llmdesk_core::agents::AgentId;

#[derive(Default)]
pub struct Notifier {
    icon: Option<imp::Icon>,
    about: Option<AgentId>,
}

impl Notifier {
    /// A newer notification replaces an older one.
    pub fn show(&mut self, ctx: &egui::Context, title: &str, body: &str, about: Option<AgentId>) {
        if self.icon.is_none() {
            self.icon = imp::Icon::new(ctx);
        }
        if self.icon.as_mut().is_some_and(|icon| icon.show(title, body)) {
            self.about = about;
        }
    }

    /// The agent whose notification the user clicked.
    pub fn clicked(&mut self) -> Option<AgentId> {
        self.icon.as_ref()?.take_click().then(|| self.about.take())?
    }

    pub fn hide(&mut self) {
        if let Some(icon) = &mut self.icon {
            icon.hide();
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::ptr::{null, null_mut};

    use egui::Context;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK,
        NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIcon, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, HICON, HWND_MESSAGE, RegisterClassW,
        WM_APP, WM_LBUTTONUP, WNDCLASSW,
    };

    const CALLBACK: u32 = WM_APP + 1;

    thread_local! {
        static CLICKED: Cell<bool> = const { Cell::new(false) };
        static WAKE: RefCell<Option<Context>> = const { RefCell::new(None) };
    }

    pub struct Icon {
        window: HWND,
        icon: HICON,
        shown: bool,
    }

    /// Cuts `text` to the fixed size of the target, keeping the final zero.
    fn fill(target: &mut [u16], text: &str) {
        let mut used = 0;
        for c in text.chars() {
            let mut buffer = [0; 2];
            let units = c.encode_utf16(&mut buffer);
            if used + units.len() >= target.len() {
                break;
            }
            target[used..used + units.len()].copy_from_slice(units);
            used += units.len();
        }
        target[used] = 0;
    }

    unsafe extern "system" fn handle(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if message == CALLBACK && matches!(l as u32, NIN_BALLOONUSERCLICK | WM_LBUTTONUP) {
            CLICKED.set(true);
            WAKE.with_borrow(|ctx| ctx.iter().for_each(Context::request_repaint));
        }
        // SAFETY: passes on exactly what Windows handed us.
        unsafe { DefWindowProcW(window, message, w, l) }
    }

    impl Icon {
        pub fn new(ctx: &Context) -> Option<Self> {
            WAKE.set(Some(ctx.clone()));
            let class: Vec<u16> = "LLMDeskNotifications\0".encode_utf16().collect();
            let class = class.as_ptr();
            let image = crate::window::icon();
            let bgra: Vec<u8> = image.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
            // Not used for images with transparency, but it must be there: one bit per pixel.
            let mask = vec![0u8; (image.width * image.height / 8) as usize];
            // SAFETY: all pointers refer to live buffers of the documented size, and strings end in zero.
            unsafe {
                let module = GetModuleHandleW(null());
                let description = WNDCLASSW {
                    lpfnWndProc: Some(handle),
                    hInstance: module,
                    lpszClassName: class,
                    ..std::mem::zeroed()
                };
                RegisterClassW(&description);
                let parent = HWND_MESSAGE;
                let window = CreateWindowExW(0, class, null(), 0, 0, 0, 0, 0, parent, null_mut(), module, null());
                if window.is_null() {
                    return None;
                }
                let (width, height) = (image.width as i32, image.height as i32);
                let icon = CreateIcon(module, width, height, 1, 32, mask.as_ptr(), bgra.as_ptr());
                Some(Self { window, icon, shown: false })
            }
        }

        fn data(&self) -> NOTIFYICONDATAW {
            NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.window,
                uID: 1,
                // SAFETY: plain data, for which zeroes mean "not set".
                ..unsafe { std::mem::zeroed() }
            }
        }

        pub fn show(&mut self, title: &str, body: &str) -> bool {
            let mut data = self.data();
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_INFO;
            data.uCallbackMessage = CALLBACK;
            data.hIcon = self.icon;
            data.dwInfoFlags = NIIF_USER;
            fill(&mut data.szTip, "LLMDesk");
            fill(&mut data.szInfoTitle, title);
            fill(&mut data.szInfo, body);
            CLICKED.set(false);
            // SAFETY: the structure is complete and its window is ours.
            let done = unsafe { Shell_NotifyIconW(if self.shown { NIM_MODIFY } else { NIM_ADD }, &data) } != 0;
            self.shown |= done;
            done
        }

        pub fn hide(&mut self) {
            if std::mem::take(&mut self.shown) {
                // SAFETY: removes the icon added above.
                unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
            }
        }

        pub fn take_click(&self) -> bool {
            CLICKED.take()
        }
    }

    impl Drop for Icon {
        fn drop(&mut self) {
            self.hide();
            // SAFETY: both belong to this thread and are not used afterwards.
            unsafe {
                DestroyWindow(self.window);
                DestroyIcon(self.icon);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn long_text_is_cut_between_characters() {
            let mut target = [9u16; 5];
            super::fill(&mut target, "abc😀");
            assert_eq!(target, [97, 98, 99, 0, 9]);
            super::fill(&mut target, "abcdefg");
            assert_eq!(target, [97, 98, 99, 100, 0]);
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Icon;

    impl Icon {
        pub fn new(_: &egui::Context) -> Option<Self> {
            None
        }
        pub fn show(&mut self, _: &str, _: &str) -> bool {
            false
        }
        pub fn hide(&mut self) {}
        pub fn take_click(&self) -> bool {
            false
        }
    }
}
