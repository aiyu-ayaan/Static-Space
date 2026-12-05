//! `static-spaced`: runs only while a monitor has video. It owns the desktop
//! windows, watches power/coverage signals, and starts, pauses, or tears down
//! players. Never loads a decoder or a GPU library.

// No console window on Windows; errors go to the log file the caller opened.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(target_os = "linux", windows))]
fn main() -> std::process::ExitCode {
    match daemon::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("static-spaced: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn main() -> std::process::ExitCode {
    eprintln!("static-spaced: video is not supported on this system yet");
    std::process::ExitCode::FAILURE
}

#[cfg(any(target_os = "linux", windows))]
mod daemon {
    use std::collections::{BTreeMap, BTreeSet};
    use std::io::{BufRead, BufReader, Write};
    use std::path::Path;
    use std::process::{ChildStdin, Command, Stdio};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use static_space_core::compose::{VideoSlot, slots, videos};
    use static_space_core::config::{Config, DecodeMode, Fit};
    use static_space_core::ipc;
    use static_space_core::monitor::Monitor;
    use static_space_core::policy::{PlaybackState, Signals, evaluate, remaining_grace_secs};
    use static_space_platform::signals::{
        IdleWatcher, spawn_battery_watcher, spawn_coverage_watcher, spawn_lock_watcher,
        spawn_screen_watcher,
    };
    use static_space_platform::{
        VideoWindow, cache_dir, config_path, desktop, fill_stills, socket_path, still_file,
    };

    enum Event {
        Line(String),
        Covered(BTreeSet<String>),
        Locked(bool),
        Battery(bool),
        Idle(bool),
        /// Monitors were plugged, unplugged or moved.
        Screens,
        PlayerPos(String, String),
        /// The player with this number drew its first frame.
        Ready(String, u64),
        /// The player with this number saved its still frame (or could not).
        Still(String, u64, bool),
        /// The wallpaper now holds the still of the player with this number.
        StillShown(String, u64),
        /// The player with this number has exited.
        Exited(String, u64),
    }

    struct RunningPlayer {
        number: u64,
        stdin: ChildStdin,
        waiter: JoinHandle<()>,
        // Destroyed last, after the player stopped drawing into it.
        window: VideoWindow,
    }

    impl RunningPlayer {
        fn start(
            slot: &VideoSlot,
            decode: DecodeMode,
            start_pos: Option<&str>,
            number: u64,
            events: Sender<Event>,
        ) -> Result<RunningPlayer, String> {
            let window = VideoWindow::open(slot.rect).map_err(|e| e.to_string())?;
            let program = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .with_file_name(format!(
                    "static-space-player{}",
                    std::env::consts::EXE_SUFFIX
                ));
            let fit = match slot.fit {
                Fit::Fill => "fill",
                Fit::Fit => "fit",
                Fit::Stretch => "stretch",
                Fit::Center => "center",
            };
            let mut cmd = Command::new(&program);
            cmd.arg(window.id().to_string())
                .arg(&slot.path)
                .arg(fit)
                .arg(decode.as_str());
            if let Some(pos) = start_pos {
                cmd.arg(pos);
            }
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
            let stdin = child.stdin.take().ok_or("the player has no stdin")?;
            let stdout = child.stdout.take().ok_or("the player has no stdout")?;

            let pos_events = events.clone();
            let pos_monitor = slot.monitor_id.clone();
            thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Some(pos) = line.strip_prefix("pos ") {
                        let _ = pos_events
                            .send(Event::PlayerPos(pos_monitor.clone(), pos.trim().to_owned()));
                    } else if line == "ready" {
                        let _ = pos_events.send(Event::Ready(pos_monitor.clone(), number));
                    } else if let Some(result) = line.strip_prefix("still ") {
                        let _ = pos_events.send(Event::Still(
                            pos_monitor.clone(),
                            number,
                            result == "ok",
                        ));
                    }
                }
            });

            let exit_monitor = slot.monitor_id.clone();
            let waiter = thread::spawn(move || {
                match child.wait() {
                    Ok(status) if !status.success() => eprintln!("static-spaced: player: {status}"),
                    Ok(_) => {}
                    Err(e) => eprintln!("static-spaced: player: {e}"),
                }
                let _ = events.send(Event::Exited(exit_monitor, number));
            });

            Ok(RunningPlayer {
                number,
                stdin,
                waiter,
                window,
            })
        }

        fn send_cmd(&mut self, line: &str) {
            let _ = writeln!(self.stdin, "{line}");
            let _ = self.stdin.flush();
        }

        fn stop(mut self) {
            let _ = writeln!(self.stdin, "quit");
            let _ = self.stdin.flush();
            drop(self.stdin);
            let _ = self.waiter.join();
        }
    }

    struct MonitorEntry {
        slot: VideoSlot,
        decode: DecodeMode,
        state: PlaybackState,
        paused_since: Option<u64>,
        resume_pos: Option<String>,
        player: Option<RunningPlayer>,
        /// Never started yet. Started even while paused, to show its first frame.
        fresh: bool,
    }

    fn load_state() -> Result<(Config, Vec<Monitor>, Vec<VideoSlot>), String> {
        let text = |e: static_space_platform::PlatformError| e.to_string();
        let config = Config::load(&config_path().map_err(text)?).map_err(|e| e.to_string())?;
        let monitors = desktop().and_then(|d| d.monitors()).map_err(text)?;
        let wanted = videos(&config, &monitors);
        Ok((config, monitors, wanted))
    }

    fn accept(listener: static_spaced::Listener, events: Sender<Event>) {
        static_spaced::read_lines(listener, |line| events.send(Event::Line(line)).is_ok());
    }

    /// Removes stills of earlier videos on the same monitor.
    fn drop_other_stills(cache: &Path, keep: &Path) {
        let Some(prefix) = keep
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.rsplit_once('-'))
            .map(|(monitor, _)| format!("{monitor}-"))
        else {
            return;
        };
        for file in std::fs::read_dir(cache.join("stills"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if file.path() != keep && file.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    }

    /// Updates the OS wallpaper so torn-down video monitors show their last
    /// captured still frame while photo monitors keep their photos.
    fn apply_stills(
        cache: &Path,
        config: &Config,
        monitors: &[Monitor],
        done: impl FnOnce() + Send + 'static,
    ) {
        // One at a time: each write removes the older wallpaper files.
        static WRITING: Mutex<()> = Mutex::new(());
        let mut photo_slots = slots(config, monitors);
        fill_stills(cache, config, monitors, &mut photo_slots);
        // Never blacken a desktop that has nothing to show.
        if photo_slots.iter().all(|s| s.photo.is_none()) {
            done();
            return;
        }
        // Takes seconds, so it must not hold up a resume.
        thread::spawn(move || {
            if let Ok(d) = desktop() {
                let _guard = WRITING.lock();
                if let Err(e) = d.set_photos(&photo_slots) {
                    eprintln!("static-spaced: still: {e}");
                }
            }
            done();
        });
    }

    pub fn run() -> Result<(), String> {
        let socket = socket_path().map_err(|e| e.to_string())?;
        let Some(listener) = static_spaced::listen(&socket).map_err(|e| e.to_string())? else {
            return Ok(());
        };
        let (events, received) = channel();
        let lines = events.clone();
        thread::spawn(move || accept(listener, lines));
        let result = serve(&events, &received);
        let _ = std::fs::remove_file(socket);
        result
    }

    fn serve(events: &Sender<Event>, received: &Receiver<Event>) -> Result<(), String> {
        let epoch = Instant::now();
        let cache = cache_dir().unwrap_or_else(|_| std::env::temp_dir());
        let _ = std::fs::create_dir_all(cache.join("stills"));

        let shared_monitors: Arc<Mutex<Vec<Monitor>>> = Arc::default();
        let (cov_tx, lock_tx, bat_tx, idle_tx) = (
            events.clone(),
            events.clone(),
            events.clone(),
            events.clone(),
        );
        spawn_coverage_watcher(shared_monitors.clone(), move |covered| {
            let _ = cov_tx.send(Event::Covered(covered));
        });
        spawn_lock_watcher(move |locked| {
            let _ = lock_tx.send(Event::Locked(locked));
        });
        spawn_battery_watcher(move |on_battery| {
            let _ = bat_tx.send(Event::Battery(on_battery));
        });
        let screens_tx = events.clone();
        spawn_screen_watcher(move || {
            let _ = screens_tx.send(Event::Screens);
        });
        let idle_watcher = IdleWatcher::spawn(0, move |idle| {
            let _ = idle_tx.send(Event::Idle(idle));
        });

        let mut config = Config::default();
        let mut monitors: Vec<Monitor> = Vec::new();
        let mut entries: BTreeMap<String, MonitorEntry> = BTreeMap::new();
        let mut signals = Signals::default();
        let mut started: u64 = 0;
        let mut reload = true;
        // The stitched photo no longer fits the monitors and must be drawn again.
        let mut restitch = false;

        loop {
            if reload {
                match load_state() {
                    Ok((next_config, next_monitors, wanted)) if wanted.is_empty() => {
                        if restitch {
                            // Exiting next, so the photo is drawn before the threads die.
                            let (tx, rx) = channel();
                            apply_stills(&cache, &next_config, &next_monitors, move || {
                                let _ = tx.send(());
                            });
                            let _ = rx.recv();
                        }
                        break;
                    }
                    Ok((next_config, next_monitors, wanted)) => {
                        config = next_config;
                        monitors = next_monitors;
                        if restitch {
                            apply_stills(&cache, &config, &monitors, || {});
                        }
                        if let Ok(mut guard) = shared_monitors.lock() {
                            *guard = monitors.clone();
                        }
                        idle_watcher.set_minutes(config.performance.idle_pause_minutes);

                        let wanted_ids: BTreeSet<String> =
                            wanted.iter().map(|v| v.monitor_id.clone()).collect();
                        let stale: Vec<String> = entries
                            .keys()
                            .filter(|id| !wanted_ids.contains(*id))
                            .cloned()
                            .collect();
                        for id in stale {
                            if let Some(entry) = entries.remove(&id)
                                && let Some(player) = entry.player
                            {
                                player.stop();
                            }
                        }
                        let decode = config.performance.decode;
                        for slot in wanted {
                            let id = slot.monitor_id.clone();
                            let needs_restart = entries
                                .get(&id)
                                .is_some_and(|e| e.slot != slot || e.decode != decode);
                            if needs_restart
                                && let Some(old) = entries.remove(&id)
                                && let Some(player) = old.player
                            {
                                player.stop();
                            }
                            entries.entry(id).or_insert_with(|| MonitorEntry {
                                slot,
                                decode,
                                state: PlaybackState::Playing,
                                paused_since: None,
                                resume_pos: None,
                                player: None,
                                fresh: true,
                            });
                        }
                    }
                    // A broken config leaves running videos alone.
                    Err(e) if !entries.is_empty() => eprintln!("static-spaced: {e}"),
                    Err(e) => return Err(e),
                }
            }
            reload = false;
            restitch = false;

            let now = epoch.elapsed().as_secs();
            let mut next_timeout: Option<u64> = None;

            for (id, entry) in &mut entries {
                let (next_state, next_since) =
                    evaluate(&config.performance, &signals, id, entry.paused_since, now);
                entry.paused_since = next_since;
                let prev_state = entry.state;
                entry.state = next_state;

                if entry.player.is_none()
                    && (entry.fresh || matches!(next_state, PlaybackState::Playing))
                {
                    entry.fresh = false;
                    started += 1;
                    match RunningPlayer::start(
                        &entry.slot,
                        entry.decode,
                        entry.resume_pos.as_deref(),
                        started,
                        events.clone(),
                    ) {
                        Ok(player) => entry.player = Some(player),
                        Err(e) => eprintln!("static-spaced: {e}"),
                    }
                }

                match next_state {
                    PlaybackState::Playing => {
                        if let Some(player) = entry.player.as_mut()
                            && !matches!(prev_state, PlaybackState::Playing)
                        {
                            player.send_cmd("resume");
                        }
                    }
                    PlaybackState::Paused(_) => {
                        if let Some(player) = entry.player.as_mut()
                            && matches!(prev_state, PlaybackState::Playing)
                        {
                            player.send_cmd("pause");
                        }
                        if entry.player.is_some()
                            && let Some(rem) = remaining_grace_secs(
                                &config.performance,
                                next_state,
                                entry.paused_since,
                                now,
                            )
                        {
                            next_timeout = Some(match next_timeout {
                                Some(cur) => cur.min(rem),
                                None => rem,
                            });
                        }
                    }
                    PlaybackState::TornDown(_) => {
                        // The player keeps its picture up until the wallpaper holds the still.
                        if !matches!(prev_state, PlaybackState::TornDown(_))
                            && let Some(player) = entry.player.as_mut()
                        {
                            player.send_cmd("pause");
                            let still = still_file(&cache, id, &entry.slot.path);
                            player.send_cmd(&format!("still {}", still.display()));
                        }
                    }
                }
            }

            let event = match next_timeout {
                Some(secs) => match received.recv_timeout(Duration::from_secs(secs.max(1))) {
                    Ok(ev) => ev,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match received.recv() {
                    Ok(ev) => ev,
                    Err(_) => break,
                },
            };

            match event {
                Event::Line(line) => match line.trim() {
                    ipc::RELOAD => reload = true,
                    ipc::PAUSE_ALL => signals.manual_pause = true,
                    ipc::RESUME_ALL => signals.manual_pause = false,
                    ipc::QUIT => break,
                    other => eprintln!("static-spaced: unknown message {other:?}"),
                },
                Event::Covered(covered) => signals.covered = covered,
                Event::Locked(locked) => signals.locked = locked,
                Event::Battery(on_battery) => signals.on_battery = on_battery,
                Event::Idle(idle) => signals.idle = idle,
                Event::Screens => {
                    reload = true;
                    restitch = true;
                    // An Explorer restart destroys the desktop layer the videos are drawn in.
                    #[cfg(windows)]
                    for entry in entries.values_mut() {
                        if let Some(player) = entry.player.take() {
                            player.stop();
                        }
                        entry.fresh = true;
                    }
                }
                Event::PlayerPos(id, pos) => {
                    if let Some(entry) = entries.get_mut(&id) {
                        entry.resume_pos = Some(pos);
                    }
                }
                Event::Ready(id, n) => {
                    if let Some(player) = entries.get(&id).and_then(|e| e.player.as_ref())
                        && player.number == n
                        && let Err(e) = player.window.show()
                    {
                        eprintln!("static-spaced: {e}");
                    }
                }
                Event::Still(id, n, ok) => {
                    if let Some(entry) = entries.get_mut(&id)
                        && matches!(entry.state, PlaybackState::TornDown(_))
                        && entry.player.as_ref().is_some_and(|p| p.number == n)
                    {
                        if ok {
                            drop_other_stills(&cache, &still_file(&cache, &id, &entry.slot.path));
                        }
                        let done = events.clone();
                        apply_stills(&cache, &config, &monitors, move || {
                            let _ = done.send(Event::StillShown(id, n));
                        });
                    }
                }
                Event::StillShown(id, n) => {
                    if let Some(entry) = entries.get_mut(&id)
                        && matches!(entry.state, PlaybackState::TornDown(_))
                        && entry.player.as_ref().is_some_and(|p| p.number == n)
                        && let Some(player) = entry.player.take()
                    {
                        player.stop();
                    }
                }
                Event::Exited(id, n) => {
                    // Only treat unexpected exits while Playing as fatal for that player.
                    if let Some(entry) = entries.get_mut(&id)
                        && entry.player.as_ref().is_some_and(|p| p.number == n)
                    {
                        entry.player = None;
                        if entries.values().all(|e| {
                            e.player.is_none() && matches!(e.state, PlaybackState::Playing)
                        }) {
                            break;
                        }
                    }
                }
            }
        }

        for (_, entry) in entries {
            if let Some(player) = entry.player {
                player.stop();
            }
        }
        Ok(())
    }
}
