//! Messages to the daemon: one JSON value per line.

/// Read the config again.
pub const RELOAD: &str = "\"Reload\"";
pub const PAUSE_ALL: &str = "\"PauseAll\"";
pub const RESUME_ALL: &str = "\"ResumeAll\"";
pub const STATUS: &str = "\"Status\"";
pub const QUIT: &str = "\"Quit\"";
