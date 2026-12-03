//! `static-space-player <window> <file> <fit> [decode] [start]`: draws one
//! looping, muted video into an X11 window with libmpv. Reads line commands on
//! stdin (`pause`, `resume`, `still <path>`, `quit`) and exits when stdin closes.
//! Prints `ready` once the first frame is drawn.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.len() < 3 || args.len() > 5 {
        eprintln!(
            "usage: static-space-player <window> <file> <fill|fit|stretch|center> [auto|integrated|discrete|software] [start_secs]"
        );
        return std::process::ExitCode::FAILURE;
    }
    let window = &args[0];
    let file = &args[1];
    let fit = &args[2];
    let decode = args.get(3).map(std::ffi::OsString::as_os_str);
    let start = args.get(4).map(std::ffi::OsString::as_os_str);
    if let Err(message) = player::play(window, file, fit, decode, start) {
        eprintln!("static-space-player: {message}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("static-space-player: video is not supported on this system yet");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod player {
    use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
    use std::io::{BufRead, Write};
    use std::os::unix::ffi::OsStrExt;

    /// `mpv_event`.
    #[repr(C)]
    struct Event {
        id: c_int,
        error: c_int,
        reply_userdata: u64,
        data: *mut c_void,
    }
    /// `mpv_event_hook`.
    #[repr(C)]
    struct Hook {
        name: *const c_char,
        id: u64,
    }
    const SHUTDOWN: c_int = 1;
    const END_FILE: c_int = 7;
    const PLAYBACK_RESTART: c_int = 21;
    const HOOK: c_int = 25;

    unsafe extern "C" {
        fn nice(inc: c_int) -> c_int;
        fn _exit(status: c_int) -> !;
    }

    #[link(name = "mpv")]
    unsafe extern "C" {
        fn mpv_create() -> *mut c_void;
        fn mpv_set_option_string(
            handle: *mut c_void,
            name: *const c_char,
            value: *const c_char,
        ) -> c_int;
        fn mpv_set_property_string(
            handle: *mut c_void,
            name: *const c_char,
            data: *const c_char,
        ) -> c_int;
        fn mpv_get_property_string(handle: *mut c_void, name: *const c_char) -> *mut c_char;
        fn mpv_free(data: *mut c_void);
        fn mpv_initialize(handle: *mut c_void) -> c_int;
        fn mpv_command(handle: *mut c_void, args: *const *const c_char) -> c_int;
        fn mpv_wait_event(handle: *mut c_void, timeout: f64) -> *const Event;
        fn mpv_hook_add(
            handle: *mut c_void,
            reply: u64,
            name: *const c_char,
            priority: c_int,
        ) -> c_int;
        fn mpv_hook_continue(handle: *mut c_void, id: u64) -> c_int;
        fn mpv_error_string(error: c_int) -> *const c_char;
    }

    /// Wrapper so the raw libmpv handle (which is thread-safe for property and
    /// command calls) can be shared with the stdin control thread.
    #[derive(Clone, Copy)]
    struct MpvHandle(*mut c_void);
    // SAFETY: libmpv documents `mpv_set_property_string`, `mpv_get_property_string`,
    // and `mpv_command` as thread-safe on a single initialized `mpv_handle`.
    unsafe impl Send for MpvHandle {}
    unsafe impl Sync for MpvHandle {}

    /// Chosen by measurement, see `development/docs/measurements.md`.
    const OPTIONS: [(&str, &str); 19] = [
        ("config", "no"),
        ("load-scripts", "no"),
        ("ytdl", "no"),
        ("osc", "no"),
        ("osd-level", "0"),
        ("aid", "no"),
        ("sid", "no"),
        ("input-default-bindings", "no"),
        ("input-vo-keyboard", "no"),
        ("input-cursor", "no"),
        ("cursor-autohide", "no"),
        ("input-terminal", "no"),
        ("terminal", "yes"),
        ("msg-level", "all=error"),
        ("stop-screensaver", "no"),
        ("loop-file", "inf"),
        // The GPU outputs cost over 300 MB of RAM here. Xv costs a third of that.
        ("vo", "xv,x11"),
        ("demuxer-max-bytes", "8MiB"),
        ("demuxer-max-back-bytes", "0"),
    ];

    const NVIDIA_EGL: &str = "/usr/share/glvnd/egl_vendor.d/10_nvidia.json";

    fn check(code: c_int, what: &str) -> Result<(), String> {
        if code >= 0 {
            return Ok(());
        }
        // SAFETY: mpv returns a static string for every code.
        let reason = unsafe { CStr::from_ptr(mpv_error_string(code)) };
        Err(format!("{what}: {}", reason.to_string_lossy()))
    }

    fn text(value: &OsStr) -> Result<CString, String> {
        CString::new(value.as_bytes()).map_err(|e| e.to_string())
    }

    fn decode_options(mode: Option<&OsStr>) -> Result<Vec<(&'static str, &'static str)>, String> {
        match mode.and_then(OsStr::to_str).unwrap_or("auto") {
            "auto" | "software" => Ok(vec![("hwdec", "no"), ("vd-lavc-threads", "2")]),
            "integrated" => Ok(vec![("hwdec", "vaapi-copy")]),
            "discrete" => Ok(vec![("hwdec", "nvdec-copy")]),
            _ => Err("unknown decode mode".into()),
        }
    }

    /// Above about 1080p at 30 fps, decoding on the CPU costs more than the memory it saves.
    fn is_heavy(width: f64, height: f64, fps: f64) -> bool {
        width * height * fps > 1920.0 * 1080.0 * 31.0
    }

    /// Moves a heavy video to the NVIDIA GPU, before its decoder is opened.
    /// mpv falls back to Xv and the CPU when the GPU cannot be used.
    fn use_gpu_if_heavy(mpv: MpvHandle) {
        // shortcut: first track only; pick the video track when audio comes first matters.
        let number = |name: &str| {
            read_prop(mpv, &format!("track-list/0/{name}"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.0)
        };
        if is_heavy(number("demux-w"), number("demux-h"), number("demux-fps")) {
            set_prop(mpv, "gpu-api", "opengl");
            set_prop(mpv, "vo", "gpu,xv,x11");
            set_prop(mpv, "hwdec", "nvdec");
            // Spare decoded frames. The default, 6, costs more VRAM; 1 is too few for some videos.
            set_prop(mpv, "hwdec-extra-frames", "3");
            set_prop(mpv, "vd-lavc-threads", "4");
        }
    }

    fn read_prop(mpv: MpvHandle, name: &str) -> Option<String> {
        let prop = CString::new(name).ok()?;
        // SAFETY: `mpv` is initialized; returned pointer is freed with `mpv_free`.
        let raw = unsafe { mpv_get_property_string(mpv.0, prop.as_ptr()) };
        if raw.is_null() {
            return None;
        }
        let value = unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned();
        unsafe { mpv_free(raw.cast()) };
        Some(value)
    }

    fn set_prop(mpv: MpvHandle, name: &str, value: &str) {
        if let (Ok(n), Ok(v)) = (CString::new(name), CString::new(value)) {
            // SAFETY: `mpv` is initialized and both strings are NUL-terminated.
            unsafe {
                mpv_set_property_string(mpv.0, n.as_ptr(), v.as_ptr());
            }
        }
    }

    fn save_still(mpv: MpvHandle, path: &str) -> bool {
        let (Ok(cmd), Ok(file), Ok(flags)) = (
            CString::new("screenshot-to-file"),
            CString::new(path),
            CString::new("video"),
        ) else {
            return false;
        };
        let args = [
            cmd.as_ptr(),
            file.as_ptr(),
            flags.as_ptr(),
            std::ptr::null(),
        ];
        // SAFETY: null-terminated command array outliving the call.
        unsafe { mpv_command(mpv.0, args.as_ptr()) >= 0 }
    }

    fn spawn_control_loop(mpv: MpvHandle) {
        std::thread::spawn(move || {
            let stdin = std::io::stdin();
            let mut stdout = std::io::stdout();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let cmd = line.trim();
                if cmd == "pause" {
                    set_prop(mpv, "pause", "yes");
                    if let Some(pos) = read_prop(mpv, "time-pos") {
                        let _ = writeln!(stdout, "pos {pos}");
                        let _ = stdout.flush();
                    }
                } else if cmd == "resume" {
                    set_prop(mpv, "pause", "no");
                } else if let Some(path) = cmd.strip_prefix("still ") {
                    let ok = save_still(mpv, path.trim());
                    let _ = writeln!(stdout, "still {}", if ok { "ok" } else { "err" });
                    let _ = stdout.flush();
                } else if cmd == "quit" {
                    break;
                }
            }
            // Exit handlers would free the GPU driver under mpv's running threads
            // and crash. The kernel frees everything instead.
            // SAFETY: ends the process without running any more code.
            unsafe { _exit(0) };
        });
    }

    /// Runs the player until quit or playback failure.
    pub fn play(
        window: &OsStr,
        file: &OsStr,
        fit: &OsStr,
        decode: Option<&OsStr>,
        start: Option<&OsStr>,
    ) -> Result<(), String> {
        // Lower CPU scheduling priority so foreground apps stay responsive.
        unsafe {
            let _ = nice(10);
        }
        let window = window
            .to_str()
            .filter(|w| w.parse::<u32>().is_ok())
            .ok_or("the window must be a number")?;
        let fit = match fit.to_str() {
            Some("fill") => Some(("panscan", "1.0")),
            Some("fit") => None,
            Some("stretch") => Some(("keepaspect", "no")),
            Some("center") => Some(("video-unscaled", "yes")),
            _ => return Err("unknown fit".into()),
        };
        let decode_opts = decode_options(decode)?;
        let start_opt = start
            .and_then(OsStr::to_str)
            .filter(|s| s.parse::<f64>().is_ok_and(|v| v > 0.0))
            .map(|s| ("start", s));

        let nvidia = decode.is_none_or(|d| d == "auto")
            && std::path::Path::new(NVIDIA_EGL).exists()
            && std::path::Path::new("/proc/driver/nvidia/version").exists();
        if nvidia {
            // Without this, EGL picks software drawing on a hybrid laptop.
            // SAFETY: no other thread exists yet.
            unsafe { std::env::set_var("__EGL_VENDOR_LIBRARY_FILENAMES", NVIDIA_EGL) };
        }

        // SAFETY: a plain constructor; null is checked below.
        let mpv = unsafe { mpv_create() };
        if mpv.is_null() {
            return Err("cannot create mpv".into());
        }
        for (name, value) in [("wid", window)]
            .into_iter()
            .chain(OPTIONS)
            .chain(decode_opts)
            .chain(fit)
            .chain(start_opt)
        {
            let (n, v) = (text(name.as_ref())?, text(value.as_ref())?);
            // SAFETY: a live handle and two terminated strings.
            check(
                unsafe { mpv_set_option_string(mpv, n.as_ptr(), v.as_ptr()) },
                name,
            )?;
        }
        // SAFETY: a live handle.
        check(unsafe { mpv_initialize(mpv) }, "cannot start mpv")?;

        if nvidia {
            let name = text("on_preloaded".as_ref())?;
            // SAFETY: a live handle and a terminated string.
            check(unsafe { mpv_hook_add(mpv, 0, name.as_ptr(), 0) }, "hook")?;
        }

        spawn_control_loop(MpvHandle(mpv));

        let (command, file) = (text("loadfile".as_ref())?, text(file)?);
        let args = [command.as_ptr(), file.as_ptr(), std::ptr::null()];
        // SAFETY: a null terminated array of strings that outlive the call.
        check(unsafe { mpv_command(mpv, args.as_ptr()) }, "cannot load")?;
        let mut ready = false;
        loop {
            // SAFETY: the event is valid until the next call on this thread.
            let event = unsafe { &*mpv_wait_event(mpv, -1.0) };
            let id = event.id;
            if id == HOOK {
                use_gpu_if_heavy(MpvHandle(mpv));
                // SAFETY: a hook event always carries `mpv_event_hook`.
                unsafe { mpv_hook_continue(mpv, (*event.data.cast::<Hook>()).id) };
            }
            if id == PLAYBACK_RESTART && !ready {
                ready = true;
                let mut stdout = std::io::stdout();
                let _ = writeln!(stdout, "ready").and_then(|()| stdout.flush());
            }
            if id == END_FILE || id == SHUTDOWN {
                // The process exits next, which frees everything mpv holds.
                return Err("the video stopped".into());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::is_heavy;

        #[test]
        fn only_videos_above_1080p30_are_heavy() {
            assert!(!is_heavy(1920.0, 1080.0, 30.0));
            assert!(is_heavy(1920.0, 1080.0, 60.0));
            assert!(is_heavy(2560.0, 1440.0, 24.0));
            assert!(!is_heavy(0.0, 0.0, 0.0));
        }
    }
}
