//! `static-space-player <window> <file> <fit>`: draws one looping, muted video
//! into an X11 window with libmpv. It quits when its stdin closes.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let [window, file, fit] = &args[..] else {
        eprintln!("usage: static-space-player <window> <file> <fill|fit|stretch|center>");
        return std::process::ExitCode::FAILURE;
    };
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    });
    if let Err(message) = player::play(window, file, fit) {
        eprintln!("static-space-player: {message}");
    }
    // A looping video never ends by itself.
    std::process::ExitCode::FAILURE
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("static-space-player: video is not supported on this system yet");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod player {
    use std::ffi::{CStr, CString, OsStr, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;

    /// The head of `mpv_event`; the rest is not read.
    #[repr(C)]
    struct Event {
        id: c_int,
    }
    const SHUTDOWN: c_int = 1;
    const END_FILE: c_int = 7;

    #[link(name = "mpv")]
    unsafe extern "C" {
        fn mpv_create() -> *mut c_void;
        fn mpv_set_option_string(
            handle: *mut c_void,
            name: *const c_char,
            value: *const c_char,
        ) -> c_int;
        fn mpv_initialize(handle: *mut c_void) -> c_int;
        fn mpv_command(handle: *mut c_void, args: *const *const c_char) -> c_int;
        fn mpv_wait_event(handle: *mut c_void, timeout: f64) -> *const Event;
        fn mpv_error_string(error: c_int) -> *const c_char;
    }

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
        ("input-terminal", "no"),
        ("terminal", "yes"),
        ("msg-level", "all=error"),
        ("stop-screensaver", "no"),
        ("loop-file", "inf"),
        // The GPU outputs cost over 300 MB of RAM here. Xv costs a third of that.
        ("vo", "xv,x11"),
        // shortcut: software decode on two threads; offer hardware decode when
        // large videos drop frames or battery use matters.
        ("vd-lavc-threads", "2"),
        ("demuxer-max-bytes", "8MiB"),
        ("demuxer-max-back-bytes", "0"),
    ];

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

    /// Returns only when the video cannot be played any more.
    pub fn play(window: &OsStr, file: &OsStr, fit: &OsStr) -> Result<(), String> {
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
        // SAFETY: a plain constructor; null is checked below.
        let mpv = unsafe { mpv_create() };
        if mpv.is_null() {
            return Err("cannot create mpv".into());
        }
        for (name, value) in [("wid", window)].into_iter().chain(OPTIONS).chain(fit) {
            let (n, v) = (text(name.as_ref())?, text(value.as_ref())?);
            // SAFETY: a live handle and two terminated strings.
            check(
                unsafe { mpv_set_option_string(mpv, n.as_ptr(), v.as_ptr()) },
                name,
            )?;
        }
        // SAFETY: a live handle.
        check(unsafe { mpv_initialize(mpv) }, "cannot start mpv")?;
        let (command, file) = (text("loadfile".as_ref())?, text(file)?);
        let args = [command.as_ptr(), file.as_ptr(), std::ptr::null()];
        // SAFETY: a null terminated array of strings that outlive the call.
        check(unsafe { mpv_command(mpv, args.as_ptr()) }, "cannot load")?;
        loop {
            // SAFETY: the event is valid until the next call on this thread.
            let id = unsafe { (*mpv_wait_event(mpv, -1.0)).id };
            if id == END_FILE || id == SHUTDOWN {
                // The process exits next, which frees everything mpv holds.
                return Err("the video stopped".into());
            }
        }
    }
}
