//! `static-spaced`: runs only while a monitor has video. It owns the desktop
//! window and the player, and never loads a decoder or a GPU library.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    match daemon::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("static-spaced: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("static-spaced: video is not supported on this system yet");
    std::process::ExitCode::FAILURE
}

#[cfg(target_os = "linux")]
mod daemon {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::process::{ChildStdin, Command, Stdio};
    use std::sync::mpsc::{Sender, channel};
    use std::thread::{self, JoinHandle};

    use static_space_core::compose::video;
    use static_space_core::config::{Config, Fit};
    use static_space_core::ipc;
    use static_space_core::monitor::Rect;
    use static_space_platform::{VideoWindow, config_path, desktop, socket_path};

    type Wanted = (Rect, PathBuf, Fit);

    enum Event {
        Line(String),
        /// The player with this number has exited.
        Exited(u64),
    }

    struct Playing {
        wanted: Wanted,
        number: u64,
        /// The player quits when this closes, also if the daemon is killed.
        stdin: ChildStdin,
        waiter: JoinHandle<()>,
        // Destroyed last, after the player stopped drawing into it.
        _window: VideoWindow,
    }

    impl Playing {
        fn start(wanted: Wanted, number: u64, events: Sender<Event>) -> Result<Playing, String> {
            let (rect, file, fit) = &wanted;
            let window = VideoWindow::open(*rect).map_err(|e| e.to_string())?;
            let program = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .with_file_name("static-space-player");
            let fit = match fit {
                Fit::Fill => "fill",
                Fit::Fit => "fit",
                Fit::Stretch => "stretch",
                Fit::Center => "center",
            };
            let mut child = Command::new(&program)
                .arg(window.id().to_string())
                .arg(file)
                .arg(fit)
                .stdin(Stdio::piped())
                .spawn()
                .map_err(|e| format!("cannot start {}: {e}", program.display()))?;
            let stdin = child.stdin.take().ok_or("the player has no stdin")?;
            let waiter = thread::spawn(move || {
                match child.wait() {
                    Ok(status) if !status.success() => eprintln!("static-spaced: player: {status}"),
                    Ok(_) => {}
                    Err(e) => eprintln!("static-spaced: player: {e}"),
                }
                // Nobody listens once the daemon is on its way out.
                let _ = events.send(Event::Exited(number));
            });
            Ok(Playing {
                wanted,
                number,
                stdin,
                waiter,
                _window: window,
            })
        }

        fn stop(self) {
            drop(self.stdin);
            let _ = self.waiter.join();
        }
    }

    /// What the config asks for now.
    fn wanted() -> Result<Option<Wanted>, String> {
        let text = |e: static_space_platform::PlatformError| e.to_string();
        let config = Config::load(&config_path().map_err(text)?).map_err(|e| e.to_string())?;
        let monitors = desktop().and_then(|d| d.monitors()).map_err(text)?;
        Ok(video(&config, &monitors))
    }

    fn accept(listener: UnixListener, events: Sender<Event>) {
        for stream in listener.incoming().flatten() {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                if events.send(Event::Line(line)).is_err() {
                    return;
                }
            }
        }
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

    fn serve(
        events: &Sender<Event>,
        received: &std::sync::mpsc::Receiver<Event>,
    ) -> Result<(), String> {
        let mut playing: Option<Playing> = None;
        let mut started = 0;
        let mut reload = true;
        loop {
            if reload {
                match wanted() {
                    Ok(None) => break,
                    Ok(Some(next)) if playing.as_ref().is_some_and(|p| p.wanted == next) => {}
                    Ok(Some(next)) => {
                        if let Some(old) = playing.take() {
                            old.stop();
                        }
                        started += 1;
                        playing = Some(Playing::start(next, started, events.clone())?);
                    }
                    // A broken config leaves the running video alone.
                    Err(e) if playing.is_some() => eprintln!("static-spaced: {e}"),
                    Err(e) => return Err(e),
                }
            }
            reload = false;
            match received.recv().map_err(|e| e.to_string())? {
                Event::Line(line) if line.trim() == ipc::RELOAD => reload = true,
                Event::Line(line) if line.trim() == ipc::QUIT => break,
                Event::Line(line) => eprintln!("static-spaced: unknown message {line:?}"),
                // No restart: a file that cannot play would loop forever.
                Event::Exited(n) if playing.as_ref().is_some_and(|p| p.number == n) => break,
                Event::Exited(_) => {}
            }
        }
        if let Some(old) = playing {
            old.stop();
        }
        Ok(())
    }
}
