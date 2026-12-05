//! The window a video is drawn into on Windows: a child of the desktop layer
//! behind the icons (the `WorkerW` technique), found for both the layout before
//! Windows 11 24H2 and the 24H2 one.

use std::sync::mpsc::channel;
use std::thread::{self, JoinHandle};

use static_space_core::monitor::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH, ScreenToClient};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows, FindWindowExW, FindWindowW,
    GetMessageW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SMTO_NORMAL, SW_SHOWNA,
    SendMessageTimeoutW, ShowWindow, TranslateMessage, WM_CLOSE, WM_DESTROY, WNDCLASSW, WS_CHILD,
    WS_CLIPSIBLINGS, WS_DISABLED, WS_EX_NOACTIVATE, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::PlatformError;

/// A desktop window over one monitor that takes no input. Dropping it destroys
/// the window. Its own thread answers its messages, so Explorer never waits on us.
pub struct VideoWindow {
    id: isize,
    thread: Option<JoinHandle<()>>,
}

impl VideoWindow {
    pub fn open(rect: Rect) -> Result<VideoWindow, PlatformError> {
        let (sent, received) = channel();
        let thread = thread::spawn(move || {
            crate::windows::dpi_aware();
            // SAFETY: Win32 calls on this thread's own window.
            unsafe {
                match create(rect) {
                    Ok(hwnd) => {
                        let _ = sent.send(Ok(hwnd.0 as isize));
                        let mut msg = MSG::default();
                        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    Err(e) => {
                        let _ = sent.send(Err(e.to_string()));
                    }
                }
            }
        });
        let id = received
            .recv()
            .map_err(|e| e.to_string())
            .and_then(|r| r)
            .map_err(|e| PlatformError::Desktop(format!("video window: {e}")))?;
        Ok(VideoWindow {
            id,
            thread: Some(thread),
        })
    }

    /// The window handle, as a number for the player's `wid`.
    pub fn id(&self) -> isize {
        self.id
    }

    /// Makes the window visible. It starts hidden, so the photo wallpaper shows
    /// instead of black until the first frame is drawn.
    pub fn show(&self) -> Result<(), PlatformError> {
        // SAFETY: the window lives until `drop`; showing never activates it.
        unsafe {
            let _ = ShowWindow(HWND(self.id as _), SW_SHOWNA);
        }
        Ok(())
    }
}

impl Drop for VideoWindow {
    fn drop(&mut self) {
        // SAFETY: posting to a window that may already be gone fails harmlessly.
        let _ = unsafe { PostMessageW(Some(HWND(self.id as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: called by Windows for this thread's window.
    unsafe {
        if msg == WM_DESTROY {
            PostQuitMessage(0);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

/// # Safety
/// Creates a window owned by the calling thread, which must pump its messages.
unsafe fn create(rect: Rect) -> windows::core::Result<HWND> {
    // SAFETY: as the caller promised.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = w!("StaticSpaceVideo");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        // Fails harmlessly when an earlier window registered it.
        RegisterClassW(&wc);
        let parent = desktop_layer();
        let mut origin = POINT {
            x: rect.x,
            y: rect.y,
        };
        let _ = ScreenToClient(parent, &mut origin);
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class,
            w!("Static-Space video"),
            WS_CHILD | WS_DISABLED | WS_CLIPSIBLINGS,
            origin.x,
            origin.y,
            rect.w as i32,
            rect.h as i32,
            Some(parent),
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// The window behind the desktop icons.
///
/// # Safety
/// Plain Win32 queries; any thread.
unsafe fn desktop_layer() -> HWND {
    // SAFETY: as above; every result is checked.
    unsafe {
        let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) else {
            return HWND::default();
        };
        // Asks Explorer to create the layer between the wallpaper and the icons.
        let mut result = 0usize;
        let _ = SendMessageTimeoutW(
            progman,
            0x052C,
            WPARAM(0xD),
            LPARAM(1),
            SMTO_NORMAL,
            1000,
            Some(&mut result),
        );
        // Windows 11 24H2: the layer is a WorkerW child of Progman.
        if let Ok(layer) = FindWindowExW(Some(progman), None, w!("WorkerW"), PCWSTR::null()) {
            return layer;
        }
        // Earlier: the top-level WorkerW right after the one holding the icons.
        let mut layer = HWND::default();
        let _ = EnumWindows(Some(after_icons), LPARAM(&mut layer as *mut HWND as isize));
        if layer.is_invalid() { progman } else { layer }
    }
}

unsafe extern "system" fn after_icons(top: HWND, out: LPARAM) -> BOOL {
    // SAFETY: `out` is the handle passed by `desktop_layer`, alive during the enumeration.
    unsafe {
        if FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), PCWSTR::null()).is_ok()
            && let Ok(layer) = FindWindowExW(None, Some(top), w!("WorkerW"), PCWSTR::null())
        {
            *(out.0 as *mut HWND) = layer;
            return false.into();
        }
        true.into()
    }
}
