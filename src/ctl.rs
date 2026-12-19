//! Control socket: `kyanite-desktop next|prev|...` talks to the running
//! session through a unix socket (no files polled, no signals needed).

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::config::{Config, Mode};
use crate::msg::SessionMsg;
use crate::util;
use crate::wallpaper::{self, WallMsg};

/// Bind the socket; fails if another session is already listening.
pub fn bind(path: &str) -> Result<UnixListener, String> {
    if UnixStream::connect(path).is_ok() {
        return Err("kyanite-desktop is already running".to_string());
    }
    let _ = std::fs::remove_file(path); // stale socket from a crashed session
    UnixListener::bind(path).map_err(|e| format!("cannot create control socket {}: {}", path, e))
}

fn handle(
    line: &str,
    cfg: &Config,
    wall: &Sender<WallMsg>,
    sess: &Sender<SessionMsg>,
    status: &Arc<Mutex<String>>,
) -> String {
    let mut it = line.split_whitespace();
    let cmd = it.next().unwrap_or("");
    let arg = it.next();
    let ok = "ok\n".to_string();
    match cmd {
        "next" => {
            let _ = wall.send(WallMsg::Next);
            ok
        }
        "prev" => {
            let _ = wall.send(WallMsg::Prev);
            ok
        }
        "goto" => match arg.and_then(|a| a.parse::<usize>().ok()) {
            Some(n) => {
                let _ = wall.send(WallMsg::Goto(n));
                ok
            }
            None => "error: usage: goto N\n".to_string(),
        },
        "auto" => match arg {
            Some("on") => {
                let _ = wall.send(WallMsg::Auto(true));
                ok
            }
            Some("off") => {
                let _ = wall.send(WallMsg::Auto(false));
                ok
            }
            _ => "error: usage: auto on|off\n".to_string(),
        },
        "interval" => match arg.and_then(util::parse_interval) {
            Some(s) => {
                let _ = wall.send(WallMsg::Interval(s));
                ok
            }
            None => "error: usage: interval 5m (or 30s, 1h)\n".to_string(),
        },
        "mode" => match arg.and_then(Mode::parse) {
            Some(m) => {
                let _ = wall.send(WallMsg::Mode(m));
                ok
            }
            None => "error: usage: mode blur|fill|fit\n".to_string(),
        },
        "reload" => {
            let _ = sess.send(SessionMsg::Reload);
            ok
        }
        "stop" => {
            let _ = sess.send(SessionMsg::Shutdown);
            ok
        }
        "list" => wallpaper::list(cfg),
        "status" => {
            let body = status.lock().map(|g| g.clone()).unwrap_or_default();
            format!(
                "running pid={} display={}\n{}",
                std::process::id(),
                std::env::var("DISPLAY").unwrap_or_default(),
                body
            )
        }
        _ => "error: unknown command\n".to_string(),
    }
}

pub fn serve(
    listener: UnixListener,
    cfg: Config,
    wall: Sender<WallMsg>,
    sess: Sender<SessionMsg>,
    status: Arc<Mutex<String>>,
) {
    thread::Builder::new()
        .name("ctl".to_string())
        .spawn(move || {
            for stream in listener.incoming() {
                let mut s = match stream {
                    Ok(s) => s,
                    Err(_) => continue,
                };
                let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
                let mut line = String::new();
                let _ = BufReader::new(&s).read_line(&mut line);
                let reply = handle(&line, &cfg, &wall, &sess, &status);
                let _ = s.write_all(reply.as_bytes());
            }
        })
        .ok();
}

/// Send a command to the running session from inside the process (the panel
/// menus use this: the desktop's own binary may not exist inside the rootfs,
/// where programs started from the panel run).
pub fn send(line: &str) {
    let path = util::ctl_socket_path();
    let line = line.to_string();
    thread::spawn(move || match UnixStream::connect(&path) {
        Ok(mut s) => {
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = s.write_all(format!("{}\n", line).as_bytes());
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            if out.starts_with("error") {
                klog!("[Panel] command {:?}: {}", line, out.trim());
            }
        }
        Err(e) => klog!("[Panel] command {:?}: control socket {}: {}", line, path, e),
    });
}

/// Client side. Returns the process exit code.
pub fn client(line: &str) -> i32 {
    let path = util::ctl_socket_path();
    match UnixStream::connect(&path) {
        Ok(mut s) => {
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = s.write_all(format!("{}\n", line).as_bytes());
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            print!("{}", out);
            if out.starts_with("error") {
                1
            } else {
                0
            }
        }
        Err(_) => {
            kerr!("kyanite-desktop is not running");
            1
        }
    }
}
