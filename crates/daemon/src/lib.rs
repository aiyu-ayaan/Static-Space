//! The parts of the daemon that can be tested without a desktop.

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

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
