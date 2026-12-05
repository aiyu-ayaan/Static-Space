//! Blocking OS signal watchers for Linux (GNOME X11): window coverage,
//! screen lock, battery state, user idle time and monitor changes. No polling timers.

use std::collections::{BTreeSet, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use static_space_core::monitor::{Monitor, Rect};
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::sync::{self, ConnectionExt as _, CreateAlarmAux, Int64, TESTTYPE, VALUETYPE};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, MapState, Window,
};
use x11rb::rust_connection::RustConnection;

/// Watches EWMH windows on X11 and reports which monitor IDs are covered by a
/// visible fullscreen or maximised window.
pub fn spawn_coverage_watcher(
    monitors: Arc<Mutex<Vec<Monitor>>>,
    on_change: impl Fn(BTreeSet<String>) + Send + 'static,
) {
    thread::spawn(move || {
        if let Err(e) = watch_coverage(monitors, on_change) {
            eprintln!("static-spaced: coverage watcher stopped: {e}");
            // The X session is gone. Staying would keep the next login's daemon from starting.
            std::process::exit(1);
        }
    });
}

/// Calls `on_change` after monitors are plugged, unplugged, moved or rotated.
pub fn spawn_screen_watcher(on_change: impl Fn() + Send + 'static) {
    thread::spawn(move || {
        if let Err(e) = watch_screens(on_change) {
            eprintln!("static-spaced: screen watcher stopped: {e}");
        }
    });
}

fn watch_screens(on_change: impl Fn()) -> Result<(), Box<dyn std::error::Error>> {
    let (c, screen_num) = x11rb::connect(None)?;
    let root = c.setup().roots[screen_num].root;
    c.randr_query_version(1, 5)?.reply()?;
    c.randr_select_input(
        root,
        randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::CRTC_CHANGE,
    )?
    .check()?;
    loop {
        let event = c.wait_for_event()?;
        if matches!(
            event,
            Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)
        ) {
            // One change arrives as a burst of events; report it once, after it settles.
            thread::sleep(std::time::Duration::from_secs(1));
            while c.poll_for_event()?.is_some() {}
            on_change();
        }
    }
}

struct EwmhAtoms {
    client_list: Atom,
    current_desktop: Atom,
    wm_desktop: Atom,
    wm_state: Atom,
    state_hidden: Atom,
    state_fullscreen: Atom,
    state_max_vert: Atom,
    state_max_horz: Atom,
    window_type: Atom,
    type_desktop: Atom,
    type_dock: Atom,
}

impl EwmhAtoms {
    fn load(c: &RustConnection) -> Result<Self, Box<dyn std::error::Error>> {
        let atom = |name: &[u8]| -> Result<Atom, Box<dyn std::error::Error>> {
            Ok(c.intern_atom(false, name)?.reply()?.atom)
        };
        Ok(Self {
            client_list: atom(b"_NET_CLIENT_LIST")?,
            current_desktop: atom(b"_NET_CURRENT_DESKTOP")?,
            wm_desktop: atom(b"_NET_WM_DESKTOP")?,
            wm_state: atom(b"_NET_WM_STATE")?,
            state_hidden: atom(b"_NET_WM_STATE_HIDDEN")?,
            state_fullscreen: atom(b"_NET_WM_STATE_FULLSCREEN")?,
            state_max_vert: atom(b"_NET_WM_STATE_MAXIMIZED_VERT")?,
            state_max_horz: atom(b"_NET_WM_STATE_MAXIMIZED_HORZ")?,
            window_type: atom(b"_NET_WM_WINDOW_TYPE")?,
            type_desktop: atom(b"_NET_WM_WINDOW_TYPE_DESKTOP")?,
            type_dock: atom(b"_NET_WM_WINDOW_TYPE_DOCK")?,
        })
    }
}

fn watch_coverage(
    monitors: Arc<Mutex<Vec<Monitor>>>,
    on_change: impl Fn(BTreeSet<String>),
) -> Result<(), Box<dyn std::error::Error>> {
    let (c, screen_num) = x11rb::connect(None)?;
    let root = c.setup().roots[screen_num].root;
    let atoms = EwmhAtoms::load(&c)?;
    c.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new()
            .event_mask(EventMask::PROPERTY_CHANGE | EventMask::SUBSTRUCTURE_NOTIFY),
    )?
    .check()?;

    let mut subscribed: HashSet<Window> = HashSet::new();
    let mut last: Option<BTreeSet<String>> = None;

    let recompute = |subscribed: &mut HashSet<Window>, last: &mut Option<BTreeSet<String>>| {
        let clients = read_u32_prop(&c, root, atoms.client_list).unwrap_or_default();
        for &win in &clients {
            if subscribed.insert(win) {
                let _ = c.change_window_attributes(
                    win,
                    &ChangeWindowAttributesAux::new()
                        .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
                );
            }
        }
        subscribed.retain(|w| clients.contains(w));
        let _ = c.flush();

        let mons = monitors.lock().map(|g| g.clone()).unwrap_or_default();
        let covered = covered_monitors(&c, root, &atoms, &clients, &mons);
        if last.as_ref() != Some(&covered) {
            on_change(covered.clone());
            *last = Some(covered);
        }
    };

    recompute(&mut subscribed, &mut last);

    loop {
        match c.wait_for_event()? {
            Event::PropertyNotify(_)
            | Event::ConfigureNotify(_)
            | Event::MapNotify(_)
            | Event::UnmapNotify(_)
            | Event::DestroyNotify(_) => recompute(&mut subscribed, &mut last),
            _ => {}
        }
    }
}

fn covered_monitors(
    c: &RustConnection,
    root: Window,
    atoms: &EwmhAtoms,
    clients: &[Window],
    monitors: &[Monitor],
) -> BTreeSet<String> {
    let mut covered = BTreeSet::new();
    if monitors.is_empty() {
        return covered;
    }
    let current_desktop =
        read_u32_prop(c, root, atoms.current_desktop).and_then(|v| v.first().copied());

    for &win in clients {
        let Some(attrs) = c
            .get_window_attributes(win)
            .ok()
            .and_then(|ck| ck.reply().ok())
        else {
            continue;
        };
        if attrs.map_state != MapState::VIEWABLE {
            continue;
        }
        let types = read_u32_prop(c, win, atoms.window_type).unwrap_or_default();
        if types.contains(&atoms.type_desktop) || types.contains(&atoms.type_dock) {
            continue;
        }
        if let Some(cur) = current_desktop
            && let Some(desktop) =
                read_u32_prop(c, win, atoms.wm_desktop).and_then(|v| v.first().copied())
            && desktop != u32::MAX
            && desktop != cur
        {
            continue;
        }
        let states = read_u32_prop(c, win, atoms.wm_state).unwrap_or_default();
        if states.contains(&atoms.state_hidden) {
            continue;
        }
        let fullscreen = states.contains(&atoms.state_fullscreen);
        let maximised =
            states.contains(&atoms.state_max_vert) && states.contains(&atoms.state_max_horz);
        if !fullscreen && !maximised {
            continue;
        }
        let Some(geom) = c.get_geometry(win).ok().and_then(|ck| ck.reply().ok()) else {
            continue;
        };
        let Some(pos) = c
            .translate_coordinates(win, root, 0, 0)
            .ok()
            .and_then(|ck| ck.reply().ok())
        else {
            continue;
        };
        let win_rect = Rect {
            x: i32::from(pos.dst_x),
            y: i32::from(pos.dst_y),
            w: u32::from(geom.width),
            h: u32::from(geom.height),
        };
        for m in monitors {
            if window_covers_monitor(win_rect, m.rect) {
                covered.insert(m.id.clone());
            }
        }
    }
    covered
}

fn read_u32_prop(c: &RustConnection, win: Window, prop: Atom) -> Option<Vec<u32>> {
    let reply = c
        .get_property(false, win, prop, AtomEnum::ANY, 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    reply.value32().map(Iterator::collect)
}

/// True when `window` covers at least half of `monitor`'s area.
pub fn window_covers_monitor(window: Rect, monitor: Rect) -> bool {
    let left = i64::from(window.x).max(i64::from(monitor.x));
    let top = i64::from(window.y).max(i64::from(monitor.y));
    let right = (i64::from(window.x) + i64::from(window.w))
        .min(i64::from(monitor.x) + i64::from(monitor.w));
    let bottom = (i64::from(window.y) + i64::from(window.h))
        .min(i64::from(monitor.y) + i64::from(monitor.h));
    if right <= left || bottom <= top {
        return false;
    }
    let overlap = (right - left) * (bottom - top);
    let monitor_area = i64::from(monitor.w) * i64::from(monitor.h);
    monitor_area > 0 && overlap * 2 >= monitor_area
}

/// Watches GNOME ScreenSaver lock state via `gdbus monitor` (blocking).
pub fn spawn_lock_watcher(on_change: impl Fn(bool) + Send + 'static) {
    thread::spawn(move || {
        let Ok(mut child) = Command::new("gdbus")
            .args([
                "monitor",
                "--session",
                "--dest",
                "org.gnome.ScreenSaver",
                "--object-path",
                "/org/gnome/ScreenSaver",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(locked) = parse_screensaver_line(&line) {
                on_change(locked);
            }
        }
        let _ = child.wait();
    });
}

pub fn parse_screensaver_line(line: &str) -> Option<bool> {
    if !line.contains("ActiveChanged") {
        return None;
    }
    if line.contains("(true,)") || line.contains("(true)") {
        Some(true)
    } else if line.contains("(false,)") || line.contains("(false)") {
        Some(false)
    } else {
        None
    }
}

/// Watches battery/AC state via `/sys/class/power_supply` and `upower --monitor` (blocking).
pub fn spawn_battery_watcher(on_change: impl Fn(bool) + Send + 'static) {
    thread::spawn(move || {
        let mut last = is_on_battery(Path::new("/sys/class/power_supply"));
        on_change(last);
        let Ok(mut child) = Command::new("upower")
            .arg("--monitor")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.contains("changed") || line.contains("added") || line.contains("removed") {
                let now = is_on_battery(Path::new("/sys/class/power_supply"));
                if now != last {
                    last = now;
                    on_change(now);
                }
            }
        }
        let _ = child.wait();
    });
}

/// Reads `/sys/class/power_supply` (or a test directory) to determine if the
/// machine is currently running on battery power.
pub fn is_on_battery(power_supply_dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(power_supply_dir) else {
        return false;
    };
    let mut has_battery = false;
    let mut discharging = false;
    let mut mains_online = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = std::fs::read_to_string(path.join("type")).unwrap_or_default();
        match kind.trim() {
            "Mains" => {
                if std::fs::read_to_string(path.join("online"))
                    .unwrap_or_default()
                    .trim()
                    == "1"
                {
                    mains_online = true;
                }
            }
            "Battery" => {
                has_battery = true;
                if std::fs::read_to_string(path.join("status"))
                    .unwrap_or_default()
                    .trim()
                    == "Discharging"
                {
                    discharging = true;
                }
            }
            _ => {}
        }
    }
    has_battery && !mains_online && discharging
}

/// Handle for updating the X11 `IDLETIME` alarm threshold without polling.
pub struct IdleWatcher {
    minutes: Arc<AtomicU32>,
    conn: Option<Arc<RustConnection>>,
    counter: u32,
    alarm: u32,
}

impl IdleWatcher {
    /// Starts a blocking X11 `SYNC` (`IDLETIME`) watcher thread.
    pub fn spawn(initial_minutes: u32, on_change: impl Fn(bool) + Send + 'static) -> IdleWatcher {
        let minutes = Arc::new(AtomicU32::new(initial_minutes));
        match setup_idle(minutes.clone(), on_change) {
            Ok((conn, counter, alarm)) => IdleWatcher {
                minutes,
                conn: Some(conn),
                counter,
                alarm,
            },
            Err(e) => {
                eprintln!("static-spaced: idle watcher unavailable: {e}");
                IdleWatcher {
                    minutes,
                    conn: None,
                    counter: 0,
                    alarm: 0,
                }
            }
        }
    }

    /// Updates the idle threshold in minutes (`0` disables idle firing).
    pub fn set_minutes(&self, mins: u32) {
        let prev = self.minutes.swap(mins, Ordering::SeqCst);
        if prev == mins {
            return;
        }
        let Some(conn) = &self.conn else { return };
        let ms = if mins == 0 {
            // Far future: effectively disabled until re-enabled.
            i64::MAX / 2
        } else {
            i64::from(mins) * 60_000
        };
        let _ = conn.sync_change_alarm(
            self.alarm,
            &sync::ChangeAlarmAux::new()
                .counter(self.counter)
                .value_type(VALUETYPE::ABSOLUTE)
                .value(to_int64(ms))
                .test_type(TESTTYPE::POSITIVE_COMPARISON),
        );
        let _ = conn.flush();
    }
}

fn setup_idle(
    minutes: Arc<AtomicU32>,
    on_change: impl Fn(bool) + Send + 'static,
) -> Result<(Arc<RustConnection>, u32, u32), Box<dyn std::error::Error>> {
    let (conn, _) = x11rb::connect(None)?;
    let conn = Arc::new(conn);
    conn.sync_initialize(3, 1)?.reply()?;
    let counters = conn.sync_list_system_counters()?.reply()?.counters;
    let idletime = counters
        .into_iter()
        .find(|c| c.name == b"IDLETIME")
        .ok_or("X11 IDLETIME counter not found")?
        .counter;

    let alarm = conn.generate_id()?;
    let mins = minutes.load(Ordering::SeqCst);
    let threshold_ms = if mins == 0 {
        i64::MAX / 2
    } else {
        i64::from(mins) * 60_000
    };
    conn.sync_create_alarm(
        alarm,
        &CreateAlarmAux::new()
            .counter(idletime)
            .value_type(VALUETYPE::ABSOLUTE)
            .value(to_int64(threshold_ms))
            .test_type(TESTTYPE::POSITIVE_COMPARISON)
            .delta(to_int64(0))
            .events(1),
    )?
    .check()?;
    conn.flush()?;

    let thread_conn = conn.clone();
    thread::spawn(move || {
        let mut is_idle = false;
        while let Ok(event) = thread_conn.wait_for_event() {
            let Event::SyncAlarmNotify(notify) = event else {
                continue;
            };
            if notify.alarm != alarm {
                continue;
            }
            let mins = minutes.load(Ordering::SeqCst);
            if mins == 0 {
                if is_idle {
                    is_idle = false;
                    on_change(false);
                }
                continue;
            }
            let threshold_ms = i64::from(mins) * 60_000;
            let current_ms = from_int64(notify.counter_value);
            if !is_idle && current_ms >= threshold_ms {
                is_idle = true;
                on_change(true);
                // Arm negative transition so any input immediately wakes us.
                let _ = thread_conn.sync_change_alarm(
                    alarm,
                    &sync::ChangeAlarmAux::new()
                        .counter(idletime)
                        .value_type(VALUETYPE::ABSOLUTE)
                        .value(to_int64(threshold_ms))
                        .test_type(TESTTYPE::NEGATIVE_TRANSITION)
                        .delta(to_int64(0)),
                );
                let _ = thread_conn.flush();
            } else if is_idle && current_ms < threshold_ms {
                is_idle = false;
                on_change(false);
                // Re-arm positive comparison for the next idle period.
                let _ = thread_conn.sync_change_alarm(
                    alarm,
                    &sync::ChangeAlarmAux::new()
                        .counter(idletime)
                        .value_type(VALUETYPE::ABSOLUTE)
                        .value(to_int64(threshold_ms))
                        .test_type(TESTTYPE::POSITIVE_COMPARISON)
                        .delta(to_int64(0)),
                );
                let _ = thread_conn.flush();
            }
        }
    });

    Ok((conn, idletime, alarm))
}

fn to_int64(value: i64) -> Int64 {
    Int64 {
        hi: (value >> 32) as i32,
        lo: value as u32,
    }
}

fn from_int64(value: Int64) -> i64 {
    (i64::from(value.hi) << 32) | i64::from(value.lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_coverage_checks_monitor_overlap() {
        let mon = Rect {
            x: 1920,
            y: 0,
            w: 2560,
            h: 1440,
        };
        assert!(window_covers_monitor(mon, mon));
        // Maximised window minus top bar still covers > 50%.
        assert!(window_covers_monitor(
            Rect {
                x: 1920,
                y: 32,
                w: 2560,
                h: 1408,
            },
            mon
        ));
        // Window on a different monitor does not cover this one.
        assert!(!window_covers_monitor(
            Rect {
                x: 0,
                y: 0,
                w: 1920,
                h: 1080,
            },
            mon
        ));
        // Small corner overlap does not count.
        assert!(!window_covers_monitor(
            Rect {
                x: 1920,
                y: 0,
                w: 400,
                h: 300,
            },
            mon
        ));
    }

    #[test]
    fn screensaver_parser_reads_active_changed() {
        assert_eq!(
            parse_screensaver_line(
                "/org/gnome/ScreenSaver: org.gnome.ScreenSaver.ActiveChanged (true,)"
            ),
            Some(true)
        );
        assert_eq!(
            parse_screensaver_line(
                "/org/gnome/ScreenSaver: org.gnome.ScreenSaver.ActiveChanged (false,)"
            ),
            Some(false)
        );
        assert_eq!(parse_screensaver_line("unrelated signal"), None);
    }

    #[test]
    fn battery_check_reads_sysfs_layout() {
        let dir = tempfile::tempdir().unwrap();
        let ac = dir.path().join("AC");
        let bat = dir.path().join("BAT0");
        std::fs::create_dir_all(&ac).unwrap();
        std::fs::create_dir_all(&bat).unwrap();
        std::fs::write(ac.join("type"), "Mains\n").unwrap();
        std::fs::write(ac.join("online"), "1\n").unwrap();
        std::fs::write(bat.join("type"), "Battery\n").unwrap();
        std::fs::write(bat.join("status"), "Charging\n").unwrap();
        assert!(!is_on_battery(dir.path()));

        std::fs::write(ac.join("online"), "0\n").unwrap();
        std::fs::write(bat.join("status"), "Discharging\n").unwrap();
        assert!(is_on_battery(dir.path()));
    }
}
