//! Launch agent. The native desktop (panel, menus) may run outside the
//! rootfs / proot for speed, but the programs it starts live inside the
//! rootfs. `kyanite-desktop agent` runs inside the rootfs and starts programs
//! on request, through a unix socket shared with the native side.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::OnceLock;
use std::thread;

use crate::apps;

static AGENT: OnceLock<String> = OnceLock::new();

/// Client side: route launches through the agent at `path` (if not empty).
pub fn set_client(path: &str) {
    if !path.is_empty() {
        let _ = AGENT.set(path.to_string());
    }
}

/// The native desktop (outside the rootfs) knows rootfs files by their host path (KYANITE_ROOTFS); the agent runs
/// inside the rootfs, where the same files are at "/...". Translate such paths.
fn to_guest(s: &str) -> String {
    if let Ok(root) = std::env::var("KYANITE_ROOTFS") {
        let root = root.trim_end_matches('/');
        if !root.is_empty() {
            if s == root {
                return "/".to_string();
            }
            if let Some(rest) = s.strip_prefix(&format!("{}/", root)) {
                return format!("/{}", rest);
            }
        }
    }
    s.to_string()
}

/// Ask the agent to run `argv`. Returns false when no agent is configured or
/// reachable (the caller then runs the program locally).
pub fn request(argv: &[String], cwd: Option<&str>) -> bool {
    let path = match AGENT.get() {
        Some(p) => p,
        None => return false,
    };
    let mut s = match UnixStream::connect(path) {
        Ok(s) => s,
        Err(_) => return false,
    };
    let mut line = String::from("RUN\t");
    line.push_str(&to_guest(cwd.unwrap_or("")));
    for a in argv {
        line.push('\t');
        line.push_str(&to_guest(a).replace(|c: char| c == '\t' || c == '\n', " "));
    }
    line.push('\n');
    s.write_all(line.as_bytes()).is_ok()
}

/// Server side (runs inside the rootfs).
pub fn serve(path: &str) -> Result<(), String> {
    if UnixStream::connect(path).is_ok() {
        return Err("another agent is already listening".to_string());
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)
        .map_err(|e| format!("cannot create agent socket {}: {}", path, e))?;
    eprintln!("[Agent] listening on {}", path);
    for stream in listener.incoming() {
        let s = match stream {
            Ok(s) => s,
            Err(_) => continue,
        };
        thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let mut parts = line.trim_end_matches('\n').split('\t');
            if parts.next() != Some("RUN") {
                return;
            }
            let cwd = parts.next().unwrap_or("").to_string();
            let argv: Vec<String> = parts.map(|p| p.to_string()).collect();
            let cwd = if cwd.is_empty() { None } else { Some(cwd) };
            apps::spawn_local(&argv, cwd.as_deref());
        });
    }
    Ok(())
}
