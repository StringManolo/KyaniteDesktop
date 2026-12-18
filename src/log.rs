//! File logging that can be read without logcat/adb.
//!
//! The log goes to `<dir>/<name>.log` (the previous run is kept as
//! `<name>.log.old`) and is also echoed to stderr. The directory is, in order:
//! `$KYANITE_LOG_DIR`, `/run/kyanite/logs` (inside the rootfs), `logs/` next to
//! the control socket (`<files>/run/logs` in the Android app), `~/logs`.
//! The file is capped so a long session cannot fill the storage.

use std::fs::{self, File};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: usize = 512 * 1024;

struct Sink {
    file: Option<File>,
    written: usize,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();

#[macro_export]
macro_rules! klog {
    ($($arg:tt)*) => {
        $crate::log::write(&format!($($arg)*))
    };
}

fn stamp() -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        now.subsec_millis()
    )
}

/// Open the log file. Returns its path, or None if no directory is writable.
pub fn init(name: &str) -> Option<String> {
    let dirs = [
        crate::util::log_dir(),
        format!("{}/logs", crate::util::home()),
    ];
    for d in dirs {
        if fs::create_dir_all(&d).is_err() {
            continue;
        }
        let path = format!("{}/{}.log", d, name);
        let _ = fs::rename(&path, format!("{}.old", path));
        if let Ok(f) = File::create(&path) {
            let _ = SINK.set(Mutex::new(Sink {
                file: Some(f),
                written: 0,
            }));
            write(&format!(
                "log started: {} (kyanite-desktop {})",
                path,
                env!("CARGO_PKG_VERSION")
            ));
            return Some(path);
        }
    }
    None
}

pub fn write(msg: &str) {
    let line = format!("{} {}\n", stamp(), msg);
    if let Some(m) = SINK.get() {
        if let Ok(mut guard) = m.lock() {
            let sink = &mut *guard;
            if sink.written < MAX_BYTES {
                if let Some(f) = sink.file.as_mut() {
                    if f.write_all(line.as_bytes()).is_ok() {
                        let _ = f.flush();
                        sink.written += line.len();
                    }
                }
            }
        }
    }
    eprint!("{}", line);
}
