//! Window that holds a plugin's own editor on Windows. Created, used and dropped on the UI
//! thread, whose event loop also delivers its messages.

use std::cell::Cell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CS_DBLCLKS, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GW_CHILD, GWL_STYLE,
    GWLP_USERDATA, GetClientRect, GetWindow, GetWindowLongPtrW, IDC_ARROW, LoadCursorW, RegisterClassW, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, ShowWindow, WM_CLOSE, WM_NCCREATE,
    WM_SIZE, WNDCLASSW, WS_CAPTION, WS_CLIPCHILDREN, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME,
};

const FIXED: u32 = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
const RESIZABLE: u32 = FIXED | WS_THICKFRAME | WS_MAXIMIZEBOX;

#[derive(Default)]
struct Events {
    close: Cell<bool>,
    resized: Cell<bool>,
}

pub struct PluginWindow {
    hwnd: HWND,
    /// The window procedure points at this, so it stays boxed until the window is destroyed.
    events: Box<Events>,
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the pointer is the boxed `Events` given to CreateWindowExW, which outlives the window.
    unsafe {
        if msg == WM_NCCREATE {
            let create = &*(lparam as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
        } else if let Some(events) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Events).as_ref() {
            match msg {
                // The plugin has to let go of its window first: see `take_close`.
                WM_CLOSE => {
                    events.close.set(true);
                    return 0;
                }
                WM_SIZE => events.resized.set(true),
                _ => {}
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().filter(|&c| c != 0).chain([0]).collect()
}

impl PluginWindow {
    /// A hidden window, owned by the main window so that it stays in front of it.
    pub fn new(title: &str, width: u32, height: u32) -> Result<Self, String> {
        let class = wide("AntiLogicPluginWindow");
        let events = Box::new(Events::default());
        // SAFETY: plain window creation; every pointer lives until the calls return, `events` longer.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let wc = WNDCLASSW {
                style: CS_DBLCLKS,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: instance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&wc); // fails when it is registered already, which is fine
            CreateWindowExW(
                0,
                class.as_ptr(),
                wide(title).as_ptr(),
                FIXED,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width as i32,
                height as i32,
                GetActiveWindow(),
                std::ptr::null_mut(),
                instance,
                std::ptr::from_ref::<Events>(&events).cast(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("Could not open a window: {}", std::io::Error::last_os_error()));
        }
        let window = Self { hwnd, events };
        window.fit(width, height);
        Ok(window)
    }

    pub fn handle(&self) -> *mut std::ffi::c_void {
        self.hwnd
    }

    /// 1.0 at 96 DPI.
    pub fn scale(&self) -> f32 {
        // SAFETY: the window exists as long as `self`.
        unsafe { GetDpiForWindow(self.hwnd) as f32 / 96.0 }.max(1.0)
    }

    pub fn set_resizable(&self, on: bool) {
        let (w, h) = self.client_size();
        // SAFETY: as above.
        unsafe { SetWindowLongPtrW(self.hwnd, GWL_STYLE, if on { RESIZABLE } else { FIXED } as isize) };
        self.fit(w, h);
    }

    /// Make the inside of the window this large, in pixels.
    pub fn fit(&self, width: u32, height: u32) {
        let mut r = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        // SAFETY: as above.
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32;
            AdjustWindowRectExForDpi(&mut r, style, 0, 0, GetDpiForWindow(self.hwnd));
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(self.hwnd, std::ptr::null_mut(), 0, 0, r.right - r.left, r.bottom - r.top, flags);
        }
        self.events.resized.set(false); // only report what the user does
    }

    pub fn show(&self) {
        // SAFETY: as above.
        unsafe { ShowWindow(self.hwnd, SW_SHOW) };
    }

    pub fn client_size(&self) -> (u32, u32) {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: as above.
        unsafe { GetClientRect(self.hwnd, &mut r) };
        (r.right.max(0) as u32, r.bottom.max(0) as u32)
    }

    /// Give the plugin's own window, inside ours, this size.
    pub fn size_child(&self, width: u32, height: u32) {
        // SAFETY: as above; the child is looked up right before its use, on its own thread.
        unsafe {
            let child = GetWindow(self.hwnd, GW_CHILD);
            if !child.is_null() {
                let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(child, std::ptr::null_mut(), 0, 0, width as i32, height as i32, flags);
            }
        }
    }

    /// The user asked to close the window. Detach the plugin, then drop this.
    pub fn take_close(&self) -> bool {
        self.events.close.take()
    }

    /// New inner size, if the user resized the window. Nothing while it is minimized.
    pub fn take_resize(&self) -> Option<(u32, u32)> {
        self.events.resized.take().then(|| self.client_size()).filter(|&(w, h)| w > 0 && h > 0)
    }
}

impl Drop for PluginWindow {
    fn drop(&mut self) {
        // SAFETY: created by this thread; fails harmlessly if Windows already destroyed it.
        unsafe { DestroyWindow(self.hwnd) };
    }
}
