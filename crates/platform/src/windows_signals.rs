//! Blocking signal watchers for Windows: window coverage, session lock, AC or
//! battery, display off (the idle signal), and monitor changes. Each runs a hidden
//! window on its own thread and waits for messages; there are no timers.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use static_space_core::monitor::{Monitor, Rect};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{POWERBROADCAST_SETTING, RegisterPowerSettingNotification};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::{GUID_ACDC_POWER_SOURCE, GUID_CONSOLE_DISPLAY_STATE};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DispatchMessageW,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EnumWindows, GA_ROOT, GWL_EXSTYLE,
    GWLP_USERDATA, GetAncestor, GetClassNameW, GetMessageW, GetWindowLongPtrW, GetWindowRect,
    IsIconic, IsWindowVisible, IsZoomed, MSG, OBJID_WINDOW, PBT_POWERSETTINGCHANGE, PM_REMOVE,
    PeekMessageW, RegisterClassW, RegisterWindowMessageW, SetWindowLongPtrW, TranslateMessage,
    WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_DISPLAYCHANGE,
    WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_OVERLAPPED,
};
use windows::core::{BOOL, GUID, w};

use crate::window_covers_monitor;

type Handler = Box<dyn FnMut(HWND, u32, WPARAM, LPARAM)>;

/// Runs a hidden top-level window on a new thread. `setup` registers for messages,
/// and `handle` sees each one. Top-level, so broadcasts such as display changes arrive.
fn spawn_window(
    name: &'static str,
    setup: impl FnOnce(HWND) + Send + 'static,
    handle: impl FnMut(HWND, u32, WPARAM, LPARAM) + Send + 'static,
) {
    thread::spawn(move || {
        crate::windows::dpi_aware();
        if let Err(e) = run_window(setup, Box::new(handle)) {
            eprintln!("static-spaced: {name} watcher stopped: {e}");
        }
    });
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the pointer was stored by `run_window`, whose stack outlives the window.
    unsafe {
        let handler = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Handler;
        if !handler.is_null() {
            (*handler)(hwnd, msg, wparam, lparam);
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn run_window(setup: impl FnOnce(HWND), mut handler: Handler) -> windows::core::Result<()> {
    let class = w!("StaticSpaceWatcher");
    // SAFETY: Win32 calls on this thread's own window; `handler` lives until the loop ends.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        // Fails harmlessly when another watcher registered it already.
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!(""),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut handler as *mut Handler as isize);
        setup(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// The value a power setting notification carries, when it is for `setting`.
///
/// # Safety
/// `lparam` must be the `POWERBROADCAST_SETTING` of a `PBT_POWERSETTINGCHANGE`.
unsafe fn power_value(lparam: LPARAM, setting: &GUID) -> Option<u32> {
    // SAFETY: as the caller promised; the data is at least a DWORD for these settings.
    unsafe {
        let data = &*(lparam.0 as *const POWERBROADCAST_SETTING);
        (data.PowerSetting == *setting && data.DataLength >= 4)
            .then(|| (data.Data.as_ptr() as *const u32).read_unaligned())
    }
}

fn watch_power(name: &'static str, setting: GUID, mut on_value: impl FnMut(u32) + Send + 'static) {
    spawn_window(
        name,
        move |hwnd| {
            // SAFETY: a live window; the current value is sent at once.
            let _ = unsafe {
                RegisterPowerSettingNotification(
                    HANDLE(hwnd.0),
                    &setting,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            };
        },
        move |_, msg, wparam, lparam| {
            if msg == WM_POWERBROADCAST && wparam.0 == PBT_POWERSETTINGCHANGE as usize {
                // SAFETY: this message carries a `POWERBROADCAST_SETTING`.
                if let Some(value) = unsafe { power_value(lparam, &setting) } {
                    on_value(value);
                }
            }
        },
    );
}

/// Reports `true` while the session is locked.
pub fn spawn_lock_watcher(on_change: impl Fn(bool) + Send + 'static) {
    const LOCK: usize = 7; // WTS_SESSION_LOCK
    const UNLOCK: usize = 8; // WTS_SESSION_UNLOCK
    spawn_window(
        "lock",
        |hwnd| {
            // SAFETY: a live window.
            let _ = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) };
        },
        move |_, msg, wparam, _| {
            if msg == WM_WTSSESSION_CHANGE && matches!(wparam.0, LOCK | UNLOCK) {
                on_change(wparam.0 == LOCK);
            }
        },
    );
}

/// Reports `true` while running on battery.
pub fn spawn_battery_watcher(on_change: impl Fn(bool) + Send + 'static) {
    // 0 is AC; 1 is battery and 2 a short-term source such as a UPS.
    watch_power("battery", GUID_ACDC_POWER_SOURCE, move |source| {
        on_change(source != 0)
    });
}

/// Windows has no idle-time event, so idle means "the display turned off", which
/// Windows does after its own idle time. The minutes only switch the rule on or off.
pub struct IdleWatcher {
    minutes: Arc<AtomicU32>,
}

impl IdleWatcher {
    pub fn spawn(initial_minutes: u32, on_change: impl Fn(bool) + Send + 'static) -> IdleWatcher {
        let minutes = Arc::new(AtomicU32::new(initial_minutes));
        let enabled = minutes.clone();
        watch_power("idle", GUID_CONSOLE_DISPLAY_STATE, move |state| {
            // 0 off, 1 on, 2 dimmed.
            match state {
                0 => on_change(enabled.load(Ordering::SeqCst) > 0),
                1 => on_change(false),
                _ => {}
            }
        });
        IdleWatcher { minutes }
    }

    pub fn set_minutes(&self, minutes: u32) {
        self.minutes.store(minutes, Ordering::SeqCst);
    }
}

/// Calls `on_change` after monitors change, and after Explorer restarts (which
/// destroys the desktop layer the videos are drawn in).
pub fn spawn_screen_watcher(on_change: impl Fn() + Send + 'static) {
    let taskbar = Arc::new(AtomicU32::new(0));
    let registered = taskbar.clone();
    spawn_window(
        "screen",
        move |_| {
            // SAFETY: a terminated string.
            registered.store(
                unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
                Ordering::SeqCst,
            );
        },
        move |hwnd, msg, _, _| {
            let created = taskbar.load(Ordering::SeqCst);
            if msg == WM_DISPLAYCHANGE || (created != 0 && msg == created) {
                // One change arrives as a burst; report it once, after it settles.
                thread::sleep(Duration::from_secs(1));
                let mut pending = MSG::default();
                // SAFETY: this thread's own window and queue.
                unsafe {
                    while PeekMessageW(
                        &mut pending,
                        Some(hwnd),
                        WM_DISPLAYCHANGE,
                        WM_DISPLAYCHANGE,
                        PM_REMOVE,
                    )
                    .as_bool()
                    {}
                }
                on_change();
            }
        },
    );
}

struct Coverage {
    monitors: Arc<Mutex<Vec<Monitor>>>,
    on_change: Box<dyn Fn(BTreeSet<String>)>,
    last: Option<BTreeSet<String>>,
}

thread_local! {
    // WinEvent callbacks carry no context, and run on the thread that set them.
    static COVERAGE: RefCell<Option<Coverage>> = const { RefCell::new(None) };
}

/// Reports which monitors are covered by a visible maximised or fullscreen window.
pub fn spawn_coverage_watcher(
    monitors: Arc<Mutex<Vec<Monitor>>>,
    on_change: impl Fn(BTreeSet<String>) + Send + 'static,
) {
    spawn_window(
        "coverage",
        move |_| {
            COVERAGE.with(|c| {
                *c.borrow_mut() = Some(Coverage {
                    monitors,
                    on_change: Box::new(on_change),
                    last: None,
                })
            });
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            for (first, last) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
                (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
                (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            ] {
                // SAFETY: an out-of-context hook delivered to this thread's message loop.
                unsafe { SetWinEventHook(first, last, None, Some(win_event), 0, 0, flags) };
            }
            recompute();
        },
        |_, _, _, _| {},
    );
}

unsafe extern "system" fn win_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    // Location changes fire for carets and cursors too; only top-level windows count.
    if event == EVENT_OBJECT_LOCATIONCHANGE
        && (object != OBJID_WINDOW.0 || child != 0 || unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd)
    {
        return;
    }
    recompute();
}

fn recompute() {
    COVERAGE.with(|c| {
        let mut slot = c.borrow_mut();
        let Some(state) = slot.as_mut() else { return };
        let monitors = state.monitors.lock().map(|g| g.clone()).unwrap_or_default();
        let mut covered = BTreeSet::new();
        for (rect, maximised) in covering_windows() {
            for m in &monitors {
                let fullscreen = rect.x <= m.rect.x
                    && rect.y <= m.rect.y
                    && i64::from(rect.x) + i64::from(rect.w)
                        >= i64::from(m.rect.x) + i64::from(m.rect.w)
                    && i64::from(rect.y) + i64::from(rect.h)
                        >= i64::from(m.rect.y) + i64::from(m.rect.h);
                if fullscreen || (maximised && window_covers_monitor(rect, m.rect)) {
                    covered.insert(m.id.clone());
                }
            }
        }
        if state.last.as_ref() != Some(&covered) {
            (state.on_change)(covered.clone());
            state.last = Some(covered);
        }
    });
}

/// Visible, uncloaked application windows: their bounds and whether maximised.
fn covering_windows() -> Vec<(Rect, bool)> {
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the vector passed below; the calls only read window state.
        unsafe {
            let found = &mut *(found.0 as *mut Vec<(Rect, bool)>);
            if let Some(window) = covering(hwnd) {
                found.push(window);
            }
        }
        true.into()
    }
    let mut found: Vec<(Rect, bool)> = Vec::new();
    // SAFETY: the callback only runs during this call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut found as *mut _ as isize)) };
    found
}

/// # Safety
/// `hwnd` must be a window handle from `EnumWindows`.
unsafe fn covering(hwnd: HWND) -> Option<(Rect, bool)> {
    // SAFETY: read-only queries on a window that may vanish; failures skip it.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
            return None;
        }
        // Windows on other virtual desktops, and suspended apps, are cloaked.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
        if cloaked != 0 {
            return None;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "StaticSpaceVideo"
        ) {
            return None;
        }
        let mut r = RECT::default();
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut r as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(hwnd, &mut r).ok()?;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        (w > 0 && h > 0).then(|| {
            (
                Rect {
                    x: r.left,
                    y: r.top,
                    w: w as u32,
                    h: h as u32,
                },
                IsZoomed(hwnd).as_bool(),
            )
        })
    }
}
