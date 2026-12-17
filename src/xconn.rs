// X server connection. Besides the usual $DISPLAY (unix or TCP), a unix
// socket at an arbitrary path can be used (KYANITE_X11_SOCKET): on Android
// there is no /tmp/.X11-unix, the X server lives in the app's private dir.

use std::os::unix::net::UnixStream;

use x11rb::rust_connection::{DefaultStream, RustConnection};

pub fn connect() -> Result<(RustConnection, usize), String> {
    if let Ok(path) = std::env::var("KYANITE_X11_SOCKET") {
        if !path.is_empty() {
            let unix = UnixStream::connect(&path)
                .map_err(|e| format!("cannot connect to {}: {}", path, e))?;

            let (stream, _peer) = DefaultStream::from_unix_stream(unix)
                .map_err(|e| format!("{}: {}", path, e))?;

            let conn = RustConnection::connect_to_stream(stream, 0)
                .map_err(|e| format!("{}: {}", path, e))?;

            return Ok((conn, 0));
        }
    }

    RustConnection::connect(None).map_err(|e| e.to_string())
}
