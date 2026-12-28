//! Wallpaper manager: renders images natively and sets the X root window
//! background. Runs as a thread of the session (own X connection).

use std::collections::HashMap;
use std::error::Error;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::*;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::config::{Config, Mode};
use crate::gfx;
use crate::msg::SessionMsg;
use crate::store::skin::{Skin, SKINS};
use crate::util;
use crate::xfmt::{self, Fmt};

pub const DEFAULT_SYSTEM_DIR: &str = "/usr/share/kyanite-desktop/wallpapers";

pub enum WallMsg {
    Next,
    Prev,
    Goto(usize), // 1-based
    Auto(bool),
    Interval(u64),
    Mode(Mode),
    Rescan,
    Resize,
}

fn is_image(name: &str) -> bool {
    let l = name.to_ascii_lowercase();
    l.ends_with(".png") || l.ends_with(".jpg") || l.ends_with(".jpeg")
}

/// All wallpapers (user dir first, then the system dir), naturally sorted by
/// file name. A file name found in the user dir hides the system one.
pub fn scan(cfg: &Config) -> Vec<PathBuf> {
    let mut by_name: HashMap<String, PathBuf> = HashMap::new();
    for dir in [cfg.wallpaper_dir.as_str(), cfg.wallpaper_system_dir.as_str()] {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !is_image(&name) {
                    continue;
                }
                let ok = e.metadata().map(|m| m.is_file() && m.len() > 0).unwrap_or(false);
                if ok {
                    by_name.entry(name).or_insert_with(|| e.path());
                }
            }
        }
    }
    let mut names: Vec<String> = by_name.keys().cloned().collect();
    names.sort_by(|a, b| util::natural_cmp(a, b));
    names
        .into_iter()
        .filter_map(|n| by_name.remove(&n))
        .collect()
}

pub fn list(cfg: &Config) -> String {
    let mut out = String::new();
    for (i, p) in scan(cfg).iter().enumerate() {
        out.push_str(&format!("{}  {}\n", i + 1, p.display()));
    }
    if out.is_empty() {
        out.push_str("(no wallpapers found)\n");
    }
    out
}

/// When the theme changes, show its wallpaper (the file called like the theme,
/// e.g. washi.jpg) and stop the slideshow. Done once per change, so whatever the
/// user picks afterwards stays.
pub fn apply_theme(cfg: &mut Config) {
    apply_theme_in(cfg, &util::config_dir());
}

fn apply_theme_in(cfg: &mut Config, dir: &str) {
    let theme = Skin::by_name(&cfg.theme).id;
    let applied = format!("{}/theme.applied", dir);
    if std::fs::read_to_string(&applied).map(|s| s.trim() == theme).unwrap_or(false) {
        return;
    }
    // not there (yet): try again next time
    let Some(i) = scan(cfg).iter().position(|p| p.file_stem().map_or(false, |n| n == theme)) else {
        return;
    };
    cfg.wp_index = i;
    cfg.wp_auto = false;
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(&applied, format!("{}\n", theme));
}

/// Fallback for first run without bundled wallpapers: download with an
/// external curl/wget when available. Returns true if something was fetched.
fn download_missing(cfg: &Config) -> bool {
    let dir = &cfg.wallpaper_dir;
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let mut got = false;
    for skin in SKINS.iter().take(cfg.wallpaper_remote_count as usize) {
        let file = format!("{}.jpg", skin.id);
        let dest = format!("{}/{}", dir, file);
        if std::fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
            continue;
        }
        let url = format!("{}/{}", cfg.wallpaper_url, file);
        let tmp = format!("{}.download", dest);
        let ok = Command::new("curl")
            .args(["-fLsS", "--connect-timeout", "8", "--max-time", "90", "-o", &tmp, &url])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
            || Command::new("wget")
                .args(["-q", "-T", "20", "-O", &tmp, &url])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        let size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
        if ok && size > 0 && std::fs::rename(&tmp, &dest).is_ok() {
            got = true;
        } else {
            let _ = std::fs::remove_file(&tmp);
            break; // offline or missing: do not keep waiting
        }
    }
    got
}

fn pseudo_random(n: usize) -> usize {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64 ^ d.as_secs().wrapping_mul(0x9E37_79B9))
        .unwrap_or(0);
    (nanos % n.max(1) as u64) as usize
}

struct Wall {
    cfg: Config,
    conn: Arc<RustConnection>,
    root: u32,
    fmt: Fmt,
    a_xroot: u32,
    a_eset: u32,
    walls: Vec<PathBuf>,
    idx: usize,
    auto: bool,
    interval: u64,
    mode: Mode,
    cur_pm: u32,
    cur_name: String,
    w: u16,
    h: u16,
    last_change: Instant,
    status: Arc<Mutex<String>>,
}

impl Wall {
    fn read_geometry(&mut self) -> bool {
        match self.conn.get_geometry(self.root).ok().and_then(|c| c.reply().ok()) {
            Some(g) => {
                self.w = g.width;
                self.h = g.height;
                true
            }
            None => false,
        }
    }

    fn write_status(&self) {
        let s = format!(
            "resolution={}x{}\nwallpaper={}\nindex={}/{}\nauto={}\ninterval={}s\nmode={}\nrandom={}\n",
            self.w,
            self.h,
            self.cur_name,
            if self.walls.is_empty() { 0 } else { self.idx + 1 },
            self.walls.len(),
            self.auto,
            self.interval,
            self.mode.as_str(),
            self.cfg.wp_random
        );
        if let Ok(mut g) = self.status.lock() {
            *g = s;
        }
    }

    fn save_state(&self) {
        Config::save_state(self.idx, self.auto, self.interval, self.mode);
    }

    fn set_root(&mut self, img: &gfx::Img) -> Result<(), Box<dyn Error>> {
        let (w, h) = (img.w as u16, img.h as u16);
        let pm = self.conn.generate_id()?;
        self.conn.create_pixmap(self.fmt.depth, pm, self.root, w, h)?;
        let gc = self.conn.generate_id()?;
        self.conn.create_gc(gc, pm, &CreateGCAux::new())?;
        xfmt::upload(&self.conn, pm, gc, img.w, img.h, &img.px, self.fmt);
        self.conn.free_gc(gc)?;
        self.conn.change_window_attributes(
            self.root,
            &ChangeWindowAttributesAux::new().background_pixmap(pm),
        )?;
        self.conn.clear_area(false, self.root, 0, 0, 0, 0)?;
        // Pseudo-transparency hints used by some programs.
        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.a_xroot,
            AtomEnum::PIXMAP,
            &[pm],
        )?;
        self.conn.change_property32(
            PropMode::REPLACE,
            self.root,
            self.a_eset,
            AtomEnum::PIXMAP,
            &[pm],
        )?;
        if self.cur_pm != 0 {
            self.conn.free_pixmap(self.cur_pm)?;
        }
        self.cur_pm = pm;
        self.conn.flush()?;
        Ok(())
    }

    /// Render and show the current index (skipping files that fail).
    fn show(&mut self) {
        if self.walls.is_empty() {
            self.cur_name.clear();
            self.write_status();
            return;
        }
        if !self.read_geometry() {
            return;
        }
        for _ in 0..self.walls.len() {
            self.idx %= self.walls.len();
            let path = self.walls[self.idx].clone();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match gfx::render_file(&path, self.w as usize, self.h as usize, self.mode) {
                Ok(img) => {
                    if let Err(e) = self.set_root(&img) {
                        klog!("[Wallpaper] cannot set background: {}", e);
                    } else {
                        klog!("[Wallpaper] {} ({}x{}, {})", name, self.w, self.h, self.mode.as_str());
                        self.cur_name = name;
                        self.last_change = Instant::now();
                        self.save_state();
                        self.write_status();
                    }
                    return;
                }
                Err(e) => {
                    klog!("[Wallpaper] {}: {}", path.display(), e);
                    self.idx += 1;
                }
            }
        }
    }

    fn step(&mut self, forward: bool) {
        let n = self.walls.len();
        if n == 0 {
            return;
        }
        if self.cfg.wp_random && n > 1 && forward {
            let mut r = pseudo_random(n);
            if r == self.idx {
                r = (r + 1) % n;
            }
            self.idx = r;
        } else if forward {
            self.idx = (self.idx + 1) % n;
        } else {
            self.idx = (self.idx + n - 1) % n;
        }
        self.show();
    }

    fn rescan(&mut self) {
        let cur = self.walls.get(self.idx).cloned();
        self.walls = scan(&self.cfg);
        if let Some(c) = cur {
            if let Some(p) = self.walls.iter().position(|w| *w == c) {
                self.idx = p;
            }
        }
        if self.idx >= self.walls.len() {
            self.idx = 0;
        }
    }
}

fn run(
    cfg: Config,
    rx: Receiver<WallMsg>,
    tx: Sender<WallMsg>,
    status: Arc<Mutex<String>>,
    notify: Sender<SessionMsg>,
) -> Result<(), Box<dyn Error>> {
    let (conn, sn) = crate::xconn::connect()?;
    let conn = Arc::new(conn);
    let setup = conn.setup().clone();
    let screen = setup.roots[sn].clone();
    let fmt = xfmt::detect(&setup, &screen)?;
    let a_xroot = conn.intern_atom(false, b"_XROOTPMAP_ID")?.reply()?.atom;
    let a_eset = conn.intern_atom(false, b"ESETROOT_PMAP_ID")?.reply()?.atom;
    let root = screen.root;

    conn.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::STRUCTURE_NOTIFY),
    )?;
    conn.flush()?;

    // Watcher: resolution changes and X server loss.
    {
        let c = Arc::clone(&conn);
        let tx = tx.clone();
        let notify = notify.clone();
        thread::spawn(move || loop {
            match c.wait_for_event() {
                Ok(Event::ConfigureNotify(e)) => {
                    if e.window == root {
                        let _ = tx.send(WallMsg::Resize);
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    let _ = notify.send(SessionMsg::XLost);
                    break;
                }
            }
        });
    }

    let mut wall = Wall {
        walls: scan(&cfg),
        idx: cfg.wp_index,
        auto: cfg.wp_auto,
        interval: cfg.wp_interval,
        mode: cfg.wp_mode,
        cfg: cfg.clone(),
        conn,
        root,
        fmt,
        a_xroot,
        a_eset,
        cur_pm: 0,
        cur_name: String::new(),
        w: 0,
        h: 0,
        last_change: Instant::now(),
        status,
    };

    if wall.walls.is_empty() {
        // First run without bundled wallpapers: fetch them in the background.
        let cfg2 = cfg.clone();
        let tx2 = tx.clone();
        thread::spawn(move || {
            if download_missing(&cfg2) {
                let _ = tx2.send(WallMsg::Rescan);
            }
        });
    }
    wall.show();

    let debounce = Duration::from_millis(400);
    let mut resize_at: Option<Instant> = None;

    loop {
        // Time until the next thing we must do on our own.
        let mut wait = Duration::from_secs(3600);
        if wall.auto && wall.walls.len() > 1 {
            let due = Duration::from_secs(wall.interval);
            wait = wait.min(due.saturating_sub(wall.last_change.elapsed()));
        }
        if let Some(t) = resize_at {
            wait = wait.min(t.saturating_duration_since(Instant::now()));
        }

        match rx.recv_timeout(wait) {
            Ok(msg) => match msg {
                WallMsg::Next => wall.step(true),
                WallMsg::Prev => wall.step(false),
                WallMsg::Goto(n) => {
                    if n >= 1 && n <= wall.walls.len() {
                        wall.idx = n - 1;
                        wall.show();
                    }
                }
                WallMsg::Auto(on) => {
                    wall.auto = on;
                    wall.last_change = Instant::now();
                    wall.save_state();
                    wall.write_status();
                }
                WallMsg::Interval(s) => {
                    wall.interval = s;
                    wall.save_state();
                    wall.write_status();
                }
                WallMsg::Mode(m) => {
                    wall.mode = m;
                    wall.show();
                }
                WallMsg::Rescan => {
                    wall.rescan();
                    wall.show();
                }
                WallMsg::Resize => resize_at = Some(Instant::now() + debounce),
            },
            Err(RecvTimeoutError::Timeout) => {
                if let Some(t) = resize_at {
                    if Instant::now() >= t {
                        resize_at = None;
                        let (ow, oh) = (wall.w, wall.h);
                        if wall.read_geometry() && (wall.w != ow || wall.h != oh) {
                            wall.show();
                        }
                    }
                }
                if wall.auto
                    && wall.walls.len() > 1
                    && wall.last_change.elapsed() >= Duration::from_secs(wall.interval)
                {
                    wall.step(true);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    Ok(())
}

/// Start the wallpaper manager thread; returns the command channel.
pub fn spawn(
    cfg: Config,
    status: Arc<Mutex<String>>,
    notify: Sender<SessionMsg>,
) -> Sender<WallMsg> {
    let (tx, rx) = mpsc::channel::<WallMsg>();
    let tx2 = tx.clone();
    thread::Builder::new()
        .name("wallpaper".to_string())
        .spawn(move || {
            if let Err(e) = run(cfg, rx, tx2, status, notify) {
                klog!("[Wallpaper] stopped: {}", e);
            }
        })
        .ok();
    tx
}

/// One-shot: set the wallpaper and exit (the pixmap is kept by the server).
pub fn set_once(cfg: &Config, file: &str) -> Result<(), Box<dyn Error>> {
    let (conn, sn) = crate::xconn::connect()?;
    let setup = conn.setup().clone();
    let screen = setup.roots[sn].clone();
    let fmt = xfmt::detect(&setup, &screen)?;
    let geo = conn.get_geometry(screen.root)?.reply()?;
    let img = gfx::render_file(
        std::path::Path::new(file),
        geo.width as usize,
        geo.height as usize,
        cfg.wp_mode,
    )?;
    let pm = conn.generate_id()?;
    conn.create_pixmap(fmt.depth, pm, screen.root, img.w as u16, img.h as u16)?;
    let gc = conn.generate_id()?;
    conn.create_gc(gc, pm, &CreateGCAux::new())?;
    xfmt::upload(&conn, pm, gc, img.w, img.h, &img.px, fmt);
    conn.change_window_attributes(
        screen.root,
        &ChangeWindowAttributesAux::new().background_pixmap(pm),
    )?;
    conn.clear_area(false, screen.root, 0, 0, 0, 0)?;
    let a = conn.intern_atom(false, b"_XROOTPMAP_ID")?.reply()?.atom;
    conn.change_property32(PropMode::REPLACE, screen.root, a, AtomEnum::PIXMAP, &[pm])?;
    conn.set_close_down_mode(CloseDown::RETAIN_PERMANENT)?;
    conn.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_theme_picks_its_wallpaper_once() {
        let dir = std::env::temp_dir().join(format!("kyanite-theme-{}", std::process::id()));
        let walls = dir.join("walls");
        std::fs::create_dir_all(&walls).unwrap();
        for n in ["dojo.jpg", "washi.jpg"] {
            std::fs::write(walls.join(n), b"x").unwrap();
        }
        let d = dir.to_string_lossy().into_owned();
        let mut cfg = Config::defaults();
        cfg.wallpaper_dir = walls.to_string_lossy().into_owned();
        cfg.wallpaper_system_dir = String::new();
        cfg.theme = "washi".into();
        apply_theme_in(&mut cfg, &d);
        assert_eq!((cfg.wp_index, cfg.wp_auto), (1, false));
        // the same theme again leaves the user's choice alone
        cfg.wp_index = 0;
        cfg.wp_auto = true;
        apply_theme_in(&mut cfg, &d);
        assert_eq!((cfg.wp_index, cfg.wp_auto), (0, true));
        // no picture for it yet: nothing changes and it is tried again later
        cfg.theme = "meigas".into();
        apply_theme_in(&mut cfg, &d);
        assert_eq!((cfg.wp_index, cfg.wp_auto), (0, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
