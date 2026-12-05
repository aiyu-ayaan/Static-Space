//! The parts of the daemon that can be tested without a desktop.

use std::io::{BufRead, BufReader};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

/// Where the daemon takes its messages: a Unix socket, or a named pipe on Windows.
#[cfg(unix)]
pub type Listener = UnixListener;

/// Binds the daemon's socket. `None` means another daemon already answers on it.
#[cfg(unix)]
pub fn listen(path: &std::path::Path) -> std::io::Result<Option<UnixListener>> {
    match UnixListener::bind(path) {
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if UnixStream::connect(path).is_ok() {
                return Ok(None);
            }
            // Left behind by a daemon that was killed.
            std::fs::remove_file(path)?;
            UnixListener::bind(path).map(Some)
        }
        bound => bound.map(Some),
    }
}

/// Hands every line any client sends to `each`, until it returns `false`.
#[cfg(unix)]
pub fn read_lines(listener: Listener, mut each: impl FnMut(String) -> bool) {
    for stream in listener.incoming().flatten() {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            if !each(line) {
                return;
            }
        }
    }
}

#[cfg(windows)]
pub use pipe::{Listener, listen};

/// Hands every line any client sends to `each`, until it returns `false`.
#[cfg(windows)]
pub fn read_lines(mut listener: Listener, mut each: impl FnMut(String) -> bool) {
    while let Ok(client) = listener.accept() {
        for line in BufReader::new(client).lines().map_while(Result::ok) {
            if !each(line) {
                return;
            }
        }
    }
}

#[cfg(windows)]
mod pipe {
    use std::fs::File;
    use std::os::windows::io::FromRawHandle;
    use std::path::Path;

    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_CONNECTED, HANDLE};
    use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS,
        PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::core::HSTRING;

    /// A named pipe that always has one instance waiting for the next client.
    pub struct Listener {
        name: HSTRING,
        next: HANDLE,
    }

    // SAFETY: a pipe handle may be used from any thread.
    unsafe impl Send for Listener {}

    fn instance(name: &HSTRING, first: bool) -> std::io::Result<HANDLE> {
        let mut mode = PIPE_ACCESS_INBOUND;
        if first {
            mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
        }
        // SAFETY: a terminated name; the default security lets only this user write.
        let handle = unsafe {
            CreateNamedPipeW(
                name,
                mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                0,
                4096,
                0,
                None,
            )
        };
        if handle.is_invalid() {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(handle)
        }
    }

    /// Creates the daemon's pipe. `None` means another daemon already owns it.
    pub fn listen(path: &Path) -> std::io::Result<Option<Listener>> {
        let name = HSTRING::from(path.as_os_str());
        match instance(&name, true) {
            Ok(next) => Ok(Some(Listener { name, next })),
            Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => Ok(None),
            Err(e) => Err(e),
        }
    }

    impl Listener {
        /// Waits for the next client and returns its end of the pipe.
        pub fn accept(&mut self) -> std::io::Result<File> {
            // SAFETY: a live pipe handle, waited on synchronously.
            if let Err(e) = unsafe { ConnectNamedPipe(self.next, None) }
                && e.code() != ERROR_PIPE_CONNECTED.to_hresult()
            {
                return Err(e.into());
            }
            let connected = self.next;
            // A new instance first, so a client arriving meanwhile still finds one.
            self.next = instance(&self.name, false)?;
            // SAFETY: the handle is owned from here on and closed with the file.
            Ok(unsafe { File::from_raw_handle(connected.0) })
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn listen_replaces_a_stale_socket_and_yields_to_a_live_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.sock");
        drop(listen(&path).unwrap().unwrap());
        assert!(path.exists(), "the file stays behind");
        let live = listen(&path).unwrap().unwrap();
        assert!(listen(&path).unwrap().is_none());
        drop(live);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    fn pipe_yields_to_a_live_daemon_and_carries_lines() {
        let path = std::path::PathBuf::from(format!(
            r"\\.\pipe\static-space-test-{}",
            std::process::id()
        ));
        let listener = listen(&path).unwrap().unwrap();
        assert!(listen(&path).unwrap().is_none());
        let client = path.clone();
        let writer = std::thread::spawn(move || {
            let mut pipe = std::fs::OpenOptions::new()
                .write(true)
                .open(client)
                .unwrap();
            writeln!(pipe, "\"Reload\"").unwrap();
        });
        let mut got = Vec::new();
        read_lines(listener, |line| {
            got.push(line);
            false
        });
        writer.join().unwrap();
        assert_eq!(got, ["\"Reload\""]);
    }
}
