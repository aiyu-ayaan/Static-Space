//! The X11 window a video is drawn into.

use static_space_core::monitor::Rect;
use x11rb::COPY_DEPTH_FROM_PARENT;
use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    AtomEnum, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, PropMode,
    StackMode, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::PlatformError;

/// A desktop window over one monitor that lets every click through.
/// Dropping it closes the connection, which destroys the window.
pub struct VideoWindow {
    connection: RustConnection,
    id: u32,
    opacity: u32,
}

impl VideoWindow {
    pub fn open(rect: Rect) -> Result<VideoWindow, PlatformError> {
        create(rect).map_err(|e| PlatformError::Desktop(format!("video window: {e}")))
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// Makes the window visible. It starts see-through, so the wallpaper
    /// shows instead of black until the first frame is drawn.
    pub fn show(&self) -> Result<(), PlatformError> {
        self.connection
            .delete_property(self.id, self.opacity)
            .and_then(|_| self.connection.flush())
            .map_err(|e| PlatformError::Desktop(format!("video window: {e}")))
    }
}

fn create(rect: Rect) -> Result<VideoWindow, Box<dyn std::error::Error>> {
    let (c, screen) = x11rb::connect(None)?;
    let screen = &c.setup().roots[screen];
    let atom = |name: &str| -> Result<u32, Box<dyn std::error::Error>> {
        Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom)
    };
    let id = c.generate_id()?;
    let (x, y) = (i16::try_from(rect.x)?, i16::try_from(rect.y)?);
    let (w, h) = (u16::try_from(rect.w)?, u16::try_from(rect.h)?);
    c.create_window(
        COPY_DEPTH_FROM_PARENT,
        id,
        screen.root,
        x,
        y,
        w,
        h,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(screen.black_pixel),
    )?
    .check()?;
    let atoms = |property: &str, values: &[&str]| -> Result<(), Box<dyn std::error::Error>> {
        let values = values
            .iter()
            .map(|v| atom(v))
            .collect::<Result<Vec<_>, _>>()?;
        c.change_property32(
            PropMode::REPLACE,
            id,
            atom(property)?,
            AtomEnum::ATOM,
            &values,
        )?;
        Ok(())
    };
    atoms("_NET_WM_WINDOW_TYPE", &["_NET_WM_WINDOW_TYPE_DESKTOP"])?;
    atoms(
        "_NET_WM_STATE",
        &[
            "_NET_WM_STATE_BELOW",
            "_NET_WM_STATE_STICKY",
            "_NET_WM_STATE_SKIP_TASKBAR",
            "_NET_WM_STATE_SKIP_PAGER",
        ],
    )?;
    c.change_property32(
        PropMode::REPLACE,
        id,
        atom("_NET_WM_DESKTOP")?,
        AtomEnum::CARDINAL,
        &[u32::MAX],
    )?;
    // WM_NORMAL_HINTS with USPosition and PPosition, so the window manager does not place it.
    let mut hints = [0u32; 18];
    hints[0] = 1 | 4;
    c.change_property32(
        PropMode::REPLACE,
        id,
        AtomEnum::WM_NORMAL_HINTS,
        AtomEnum::WM_SIZE_HINTS,
        &hints,
    )?;
    c.change_property8(
        PropMode::REPLACE,
        id,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        b"Static-Space video",
    )?;
    c.change_property8(
        PropMode::REPLACE,
        id,
        AtomEnum::WM_CLASS,
        AtomEnum::STRING,
        b"static-spaced\0static-space\0",
    )?;
    let opacity = atom("_NET_WM_WINDOW_OPACITY")?;
    c.change_property32(PropMode::REPLACE, id, opacity, AtomEnum::CARDINAL, &[0])?;
    // An empty input shape also covers the child window the player creates.
    c.shape_rectangles(
        shape::SO::SET,
        shape::SK::INPUT,
        ClipOrdering::UNSORTED,
        id,
        0,
        0,
        &[],
    )?;
    c.map_window(id)?;
    // Under other desktop widgets, such as conky.
    c.configure_window(id, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW))?;
    // A round trip, so the window exists before the player asks for it.
    c.get_input_focus()?.reply()?;
    Ok(VideoWindow {
        connection: c,
        id,
        opacity,
    })
}
