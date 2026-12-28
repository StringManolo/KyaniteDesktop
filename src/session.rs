//! The desktop session: X wait, Openbox (supervised), wallpaper manager,
//! panel, terminal and the control socket, all in one process. Signal
//! handling uses a self-pipe, so it does not depend on shell traps.

use std::error::Error;
use std::fs::File;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::config::Config;
use crate::msg::SessionMsg;
use crate::wallpaper::WallMsg;
use crate::{ctl, deps, openbox, panel, util, wallpaper};

// ------------------------------------------------------------
// Signals (self-pipe)
// ------------------------------------------------------------

static SIG_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_signal(_sig: libc::c_int) {
    let fd = SIG_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = 1u8;
        unsafe {
            libc::write(fd, &b as *const u8 as *const libc::c_void, 1);
        }
    }
}

fn install_signals(tx: Sender<SessionMsg>) {
    let mut fds = [0 as libc::c_int; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        klog!("[Desktop] warning: cannot create signal pipe");
        return;
    }
    SIG_FD.store(fds[1], Ordering::Relaxed);
    unsafe {
        let h = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGINT, h);
        libc::signal(libc::SIGTERM, h);
        libc::signal(libc::SIGHUP, h);
    }
    let rfd = fds[0];
    thread::spawn(move || {
        let mut b = [0u8; 1];
        loop {
            let n = unsafe { libc::read(rfd, b.as_mut_ptr() as *mut libc::c_void, 1) };
            if n > 0 {
                let _ = tx.send(SessionMsg::Shutdown);
                break;
            }
            if n < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            break;
        }
    });
}

// ------------------------------------------------------------
// X helpers
// ------------------------------------------------------------

fn wait_for_x(secs: u64) -> Result<(RustConnection, usize), String> {
    let start = Instant::now();
    let mut warned = false;
    loop {
        match crate::xconn::connect() {
            Ok(c) => return Ok(c),
            Err(e) => {
                if start.elapsed() >= Duration::from_secs(secs) {
                    return Err(format!(
                        "cannot connect to the X server ({}): {}",
                        std::env::var("DISPLAY").unwrap_or_default(),
                        e
                    ));
                }
                if !warned {
                    klog!("[Desktop] waiting for the X server...");
                    warned = true;
                }
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

fn wait_for_wm(conn: &RustConnection, root: u32, secs: u64) -> bool {
    let atom = match conn
        .intern_atom(false, b"_NET_SUPPORTING_WM_CHECK")
        .ok()
        .and_then(|c| c.reply().ok())
    {
        Some(r) => r.atom,
        None => return false,
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        let ready = conn
            .get_property(false, root, atom, AtomEnum::WINDOW, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
            .map_or(false, |r| r.value_len > 0);
        if ready {
            return true;
        }
        thread::sleep(Duration::from_millis(300));
    }
    false
}

/// RESOURCE_MANAGER: replace our keys, keep everything else (xrdb -merge).
fn set_resources(conn: &RustConnection, root: u32, cfg: &Config) {
    let xres = openbox::xres(cfg);
    let old = conn
        .get_property(false, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 65536)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
        .unwrap_or_default();
    let mut out = String::new();
    for line in old.lines() {
        let key = line.split(':').next().unwrap_or("").trim();
        if xres.iter().any(|(k, _)| *k == key) || line.trim().is_empty() {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    for (k, v) in xres.iter() {
        out.push_str(&format!("{}: {}\n", k, v));
    }
    let _ = conn.change_property8(
        PropMode::REPLACE,
        root,
        AtomEnum::RESOURCE_MANAGER,
        AtomEnum::STRING,
        out.as_bytes(),
    );
    let _ = conn.flush();
}

/// Root cursor: left_ptr instead of the default X (xsetroot -cursor_name).
fn set_root_cursor(conn: &RustConnection, root: u32) {
    let font = match conn.generate_id() {
        Ok(f) => f,
        Err(_) => return,
    };
    let opened = conn
        .open_font(font, b"cursor")
        .ok()
        .map_or(false, |c| c.check().is_ok());
    if !opened {
        return;
    }
    if let Ok(cur) = conn.generate_id() {
        let made = conn
            .create_glyph_cursor(cur, font, font, 68, 69, 0, 0, 0, 0xFFFF, 0xFFFF, 0xFFFF)
            .ok()
            .map_or(false, |c| c.check().is_ok());
        if made {
            let _ = conn.change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().cursor(cur),
            );
            let _ = conn.free_cursor(cur);
        }
    }
    let _ = conn.close_font(font);
    let _ = conn.flush();
}

// ------------------------------------------------------------
// Process helpers
// ------------------------------------------------------------

fn term(pid: i32) {
    if pid > 0 {
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
}

fn alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

fn open_log(name: &str) -> Stdio {
    match File::create(util::log_path(name)) {
        Ok(f) => Stdio::from(f),
        Err(_) => Stdio::null(),
    }
}

/// Keep Openbox alive (restarts it; gives up after 5 crashes in a minute).
fn supervise_openbox(cmdline: String, pid: Arc<AtomicI32>, stop: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut argv = util::split_args(&cmdline);
        if argv.is_empty() {
            return;
        }
        let is_openbox = argv[0].rsplit('/').next() == Some("openbox");
        if is_openbox && !argv.iter().any(|a| a == "--replace") {
            argv.push("--replace".to_string());
        }
        let mut starts: Vec<Instant> = Vec::new();
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            starts.retain(|t| t.elapsed() < Duration::from_secs(60));
            if starts.len() >= 5 {
                klog!("[Desktop] {} keeps crashing; giving up.", argv[0]);
                break;
            }
            starts.push(Instant::now());
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..])
                .stdin(Stdio::null())
                .stdout(open_log("openbox"))
                .stderr(open_log("openbox"));
            // programs started from openbox menus and keys inherit this
            crate::apps::apply_default_env(&mut cmd);
            let child = cmd.spawn();
            match child {
                Ok(mut c) => {
                    pid.store(c.id() as i32, Ordering::SeqCst);
                    let _ = c.wait();
                    pid.store(0, Ordering::SeqCst);
                }
                Err(e) => {
                    klog!("[Desktop] cannot start {}: {}", argv[0], e);
                    break;
                }
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            klog!("[Desktop] {} exited; restarting...", argv[0]);
            thread::sleep(Duration::from_secs(1));
        }
    });
}

fn start_terminal(cfg: &Config) -> Option<i32> {
    let argv = util::split_args(&cfg.terminal);
    if argv.is_empty() {
        return None;
    }
    if crate::agent::request(&argv, None) {
        return None; // started inside the rootfs by the agent
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if argv[0].rsplit('/').next().is_some_and(|p| p == "urxvt" || p == "xterm") && argv.len() == 1 {
        cmd.args(["-geometry", "80x24+10+40"]);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(open_log("terminal"));
    crate::apps::apply_default_env(&mut cmd);
    match cmd.spawn() {
        Ok(mut c) => {
            let pid = c.id() as i32;
            thread::spawn(move || {
                let _ = c.wait();
            });
            Some(pid)
        }
        Err(e) => {
            klog!("[Desktop] cannot start {}: {}", argv[0], e);
            None
        }
    }
}

fn reconfigure_openbox(cfg: &Config) {
    let argv = util::split_args(&cfg.openbox);
    if let Some(prog) = argv.first() {
        let _ = Command::new(prog)
            .arg("--reconfigure")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

// ------------------------------------------------------------
// Session
// ------------------------------------------------------------

pub fn run(cfg: Config) -> Result<(), Box<dyn Error>> {
    let sock = util::ctl_socket_path();
    let listener = ctl::bind(&sock)?; // single instance

    klog!("[Desktop] Kyanite Desktop {}", env!("CARGO_PKG_VERSION"));

    // First run on Kyanite: install Openbox (+curl) with kpkg if missing.
    if cfg.start_wm {
        deps::ensure(&cfg);
    }

    let (conn, sn) = match wait_for_x(cfg.x_wait) {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&sock);
            return Err(e.into());
        }
    };
    let root = conn.setup().roots[sn].root;

    openbox::write_config(&cfg);
    set_resources(&conn, root, &cfg);
    crate::apps::restart_compositor(&cfg);
    set_root_cursor(&conn, root);

    let (stx, srx) = mpsc::channel::<SessionMsg>();
    install_signals(stx.clone());

    // Window manager.
    let ob_pid = Arc::new(AtomicI32::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    if cfg.start_wm {
        supervise_openbox(cfg.openbox.clone(), Arc::clone(&ob_pid), Arc::clone(&stop));
    } else if cfg.agent_wm {
        // Embedded: the window manager lives inside the rootfs; the launch agent starts it for us.
        let mut argv = util::split_args(&cfg.openbox);
        if !argv.is_empty() {
            let is_ob = argv[0].rsplit('/').next() == Some("openbox");
            if is_ob && !argv.iter().any(|a| a == "--replace") {
                argv.push("--replace".to_string());
            }
            if !crate::agent::request(&argv, None) {
                klog!("[Desktop] cannot reach the launch agent to start the window manager");
            }
        }
    }
    if wait_for_wm(&conn, root, 10) {
        klog!("[Desktop] window manager ready");
    } else {
        klog!("[Desktop] warning: no window manager announced itself");
    }

    // Wallpapers + control socket.
    let status = Arc::new(Mutex::new(String::new()));
    let mut wall_cfg = cfg.clone();
    wallpaper::apply_theme(&mut wall_cfg);
    let wall_tx: Sender<WallMsg> =
        wallpaper::spawn(wall_cfg, Arc::clone(&status), stx.clone());
    ctl::serve(
        listener,
        cfg.clone(),
        wall_tx.clone(),
        stx.clone(),
        Arc::clone(&status),
    );

    // Terminal and panel.
    let term_pid = if cfg.start_terminal {
        start_terminal(&cfg).unwrap_or(0)
    } else {
        0
    };
    if cfg.start_panel {
        let c = cfg.clone();
        thread::Builder::new()
            .name("panel".to_string())
            .spawn(move || {
                if let Err(e) = panel::run(&c) {
                    klog!("[Panel] stopped: {}", e);
                }
            })
            .ok();
    }
    klog!("[Desktop] started. Ctrl+C or 'kyanite-desktop stop' to quit.");

    // Main loop.
    loop {
        match srx.recv() {
            Ok(SessionMsg::Reload) => {
                openbox::write_config(&cfg);
                set_resources(&conn, root, &cfg);
                crate::apps::restart_compositor(&cfg);
                reconfigure_openbox(&cfg);
                let _ = wall_tx.send(WallMsg::Rescan);
                klog!("[Desktop] reloaded");
            }
            Ok(SessionMsg::Shutdown) | Ok(SessionMsg::XLost) | Err(_) => break,
        }
    }

    // Shutdown.
    klog!("[Desktop] shutting down...");
    stop.store(true, Ordering::SeqCst);
    let pids = [ob_pid.load(Ordering::SeqCst), term_pid];
    for p in pids {
        term(p);
    }
    for _ in 0..10 {
        if !pids.iter().any(|&p| alive(p)) {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    for p in pids {
        if alive(p) {
            unsafe {
                libc::kill(p, libc::SIGKILL);
            }
        }
    }
    let _ = std::fs::remove_file(&sock);
    klog!("[Desktop] stopped.");
    std::process::exit(0);
}
