//! Messages sent to the session main loop.

pub enum SessionMsg {
    /// Stop the desktop.
    Shutdown,
    /// Regenerate Openbox config and reconfigure.
    Reload,
    /// The X server went away.
    XLost,
}
