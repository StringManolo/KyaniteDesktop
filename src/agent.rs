//! Launch agent. The native desktop (panel, menus) may run outside the
//! rootfs / proot for speed, but the programs it starts live inside the
//! rootfs. `kyanite-desktop agent` runs inside the rootfs and starts programs
//! on request, through a unix socket shared with the native side.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::OnceLock;
use std::thread;
use std::time::Duration;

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
pub fn to_guest(s: &str) -> String {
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

/// Is a launch agent configured? (The desktop is then outside the rootfs.)
pub fn configured() -> bool {
    AGENT.get().is_some()
}

/// Ask the agent to run `argv` and wait for it (installs of the store).
/// `None`: no agent configured or reachable (the caller runs it locally);
/// otherwise the exit code of the program, as seen inside the rootfs.
pub fn exec(
    argv: &[String],
    cwd: Option<&str>,
    cancelled: &dyn Fn() -> bool,
) -> Option<Result<(i32, String), String>> {
    let path = AGENT.get()?;
    exec_at(path, argv, cwd, cancelled)
}

fn exec_at(
    path: &str,
    argv: &[String],
    cwd: Option<&str>,
    cancelled: &dyn Fn() -> bool,
) -> Option<Result<(i32, String), String>> {
    let mut s = UnixStream::connect(path).ok()?;
    let mut line = String::from("EXEC\t");
    line.push_str(&to_guest(cwd.unwrap_or("")));
    for a in argv {
        line.push('\t');
        line.push_str(&to_guest(a).replace(|c: char| c == '\t' || c == '\n', " "));
    }
    line.push('\n');
    if s.write_all(line.as_bytes()).is_err() {
        return None;
    }
    let mut reply = String::new();
    // closing our side of the socket tells the agent to stop the program
    let _ = s.set_read_timeout(Some(Duration::from_millis(200)));
    let mut reader = BufReader::new(&s);
    let mut told = false;
    let read = loop {
        match reader.read_line(&mut reply) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {
                if !told && cancelled() {
                    let _ = s.shutdown(Shutdown::Write);
                    told = true;
                }
            }
            r => break r,
        }
    };
    if read.is_err() || reply.is_empty() {
        return Some(Err("the launch agent closed the connection".to_string()));
    }
    let mut p = reply.trim_end_matches('\n').split('\t');
    match (p.next(), p.next()) {
        (Some("EXIT"), Some(code)) => {
            let tail = p.next().unwrap_or("").to_string();
            Some(
                code.parse()
                    .map(|c| (c, tail))
                    .map_err(|_| "bad reply from the agent".to_string()),
            )
        }
        (Some("ERR"), Some(msg)) => Some(Err(msg.to_string())),
        _ => Some(Err("bad reply from the agent".to_string())),
    }
}

/// Server side (runs inside the rootfs).
pub fn serve(path: &str) -> Result<(), String> {
    if UnixStream::connect(path).is_ok() {
        return Err("another agent is already listening".to_string());
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)
        .map_err(|e| format!("cannot create agent socket {}: {}", path, e))?;
    klog!("[Agent] listening on {}", path);
    for stream in listener.incoming() {
        let s = match stream {
            Ok(s) => s,
            Err(_) => continue,
        };
        thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            let mut parts = line.trim_end_matches('\n').split('\t');
            let cmd = parts.next().unwrap_or("").to_string();
            if cmd != "RUN" && cmd != "EXEC" {
                return;
            }
            let cwd = parts.next().unwrap_or("").to_string();
            let argv: Vec<String> = parts.map(|p| p.to_string()).collect();
            let cwd = if cwd.is_empty() { None } else { Some(cwd) };
            if cmd == "RUN" {
                apps::spawn_local(&argv, cwd.as_deref());
            } else {
                // run to completion, then report the exit code
                let _ = s.set_nonblocking(true);
                let gone = || matches!((&s).read(&mut [0u8; 1]), Ok(0));
                let result = apps::run_cancellable(&argv, cwd.as_deref(), &gone);
                let _ = s.set_nonblocking(false);
                let reply = match result {
                    Ok((code, tail)) => format!(
                        "EXIT\t{}\t{}\n",
                        code,
                        tail.replace(|c: char| c == '\t' || c == '\n', " ")
                    ),
                    Err(e) => format!("ERR\t{}\n", e.replace(|c: char| c == '\t' || c == '\n', " ")),
                };
                let _ = (&s).write_all(reply.as_bytes());
            }
        });
    }
    Ok(())
}
