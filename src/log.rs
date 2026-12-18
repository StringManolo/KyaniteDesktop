//! File logging that can be read without logcat/adb.
//!
//! The log goes to `<dir>/<name>.log` (the previous run is kept as
//! `<name>.log.old`) and is also echoed to stderr. It is written to EVERY
//! directory below that can be created, so it is easy to find:
//!   1. `log_dir` in desktop.conf (or `$KYANITE_LOG_DIR`)
//!   2. `/run/kyanite/logs` (inside the rootfs)
//!   3. `logs/` next to the control socket (`<files>/run/logs` in the app,
//!      which is `/run/kyanite/logs` inside the rootfs)
//!   4. `~/logs` (for the native shell HOME is `<rootfs>/root`)
//! Each file is capped so a long session cannot fill the storage.
//!
//! Nothing here can panic: `eprintln!` panics when stderr is a closed pipe
//! (the app stops reading it when the desktop is switched off) and with
//! `panic = "abort"` that killed the whole process with SIGABRT.

use std::fs::{self, File};
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: usize = 512 * 1024;

struct Sink {
    files: Vec<File>,
    written: usize,
}

static SINK: OnceLock<Mutex<Sink>> = OnceLock::new();

/// Timestamped line: file(s) + stderr.
#[macro_export]
macro_rules! klog {
    ($($arg:tt)*) => {
        $crate::log::write(&format!($($arg)*))
    };
}

/// Plain message to stderr, never panics (for command-line errors).
#[macro_export]
macro_rules! kerr {
    ($($arg:tt)*) => {
        $crate::log::err(&format!($($arg)*))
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

/// Marker files: `touch ~/logs/<name>` switches a diagnostic option on without
/// touching the configuration. Looked up in every log directory.
pub fn flag(name: &str) -> bool {
    let mut dirs = vec![
        crate::util::log_dir(),
        format!("{}/logs", crate::util::home()),
    ];
    if let Some(d) = crate::util::shared_dir() {
        dirs.push(format!("{}/logs", d));
    }
    dirs.iter()
        .any(|d| std::path::Path::new(&format!("{}/{}", d, name)).exists())
}

pub fn err(msg: &str) {
    let _ = writeln!(std::io::stderr(), "{}", msg);
}

/// Open the log files. `conf_dir` is the `log_dir` key of desktop.conf
/// (empty if unset). Returns the paths that could be created.
pub fn init(name: &str, conf_dir: &str) -> Vec<String> {
    let mut dirs: Vec<String> = Vec::new();
    if !conf_dir.is_empty() {
        dirs.push(conf_dir.trim_end_matches('/').to_string());
    }
    dirs.push(crate::util::log_dir());
    if let Some(d) = crate::util::shared_dir() {
        dirs.push(format!("{}/logs", d));
    }
    dirs.push(format!("{}/logs", crate::util::home()));

    let mut files = Vec::new();
    let mut paths: Vec<String> = Vec::new();
    for d in dirs {
        if paths.iter().any(|p| p.starts_with(&format!("{}/", d))) {
            continue; // same directory twice
        }
        if fs::create_dir_all(&d).is_err() {
            continue;
        }
        let path = format!("{}/{}.log", d, name);
        let _ = fs::rename(&path, format!("{}.old", path));
        if let Ok(f) = File::create(&path) {
            files.push(f);
            paths.push(path);
        }
    }
    let _ = SINK.set(Mutex::new(Sink { files, written: 0 }));
    write(&format!(
        "log started (kyanite-desktop {}): {}",
        env!("CARGO_PKG_VERSION"),
        if paths.is_empty() {
            "no writable log directory, stderr only".to_string()
        } else {
            paths.join(", ")
        }
    ));
    paths
}

pub fn write(msg: &str) {
    let line = format!("{} {}\n", stamp(), msg);
    if let Some(m) = SINK.get() {
        if let Ok(mut guard) = m.lock() {
            let sink = &mut *guard;
            if sink.written < MAX_BYTES {
                for f in sink.files.iter_mut() {
                    let _ = f.write_all(line.as_bytes());
                    let _ = f.flush();
                }
                sink.written += line.len();
            }
        }
    }
    let _ = std::io::stderr().write_all(line.as_bytes());
}
