//! KyaniteDesktop VNC Server: a small window that configures and runs x11vnc.
use std::{env, fs, process::{Child, Command, Stdio}, thread, time::Duration};
use x11rb::{connection::Connection, protocol::{xproto::*, Event}, wrapper::ConnectionExt as _, COPY_DEPTH_FROM_PARENT};

const W: usize = 440;
const H: usize = 320;
const LABELS: [&str; 3] = ["IP (empty = all)", "Port", "Password"];

struct App { f: [String; 3], focus: usize, child: Option<Child>, status: String, ips: Vec<String>, buf: Vec<u8>, font: fontdue::Font, dir: String }

/// IPv4 addresses reported by ifconfig (Android may hide them).
fn ips() -> Vec<String> {
    let out = Command::new("ifconfig").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    out.lines().filter_map(|l| l.trim().strip_prefix("inet "))
        .filter_map(|l| l.split_whitespace().next())
        .map(|s| s.trim_start_matches("addr:").to_string())
        .filter(|s| !s.starts_with("127.")).collect()
}

impl App {
    fn rect(&mut self, x: usize, y: usize, w: usize, h: usize, c: u32) {
        for r in y..y + h { for col in x..(x + w).min(W) {
            let i = (r * W + col) * 4;
            self.buf[i..i + 4].copy_from_slice(&c.to_le_bytes());
        } }
    }
    fn text(&mut self, x: usize, base: i32, s: &str) {
        let mut pen = x;
        for ch in s.chars() {
            let (m, bm) = self.font.rasterize(ch, 16.0);
            for gy in 0..m.height { for gx in 0..m.width {
                let px = pen as i32 + m.xmin + gx as i32;
                let py = base - m.height as i32 - m.ymin + gy as i32;
                if px < 0 || py < 0 || px >= W as i32 || py >= H as i32 { continue; }
                let i = (py as usize * W + px as usize) * 4;
                let a = bm[gy * m.width + gx] as u32;
                for k in 0..3 { self.buf[i + k] = ((self.buf[i + k] as u32 * (255 - a) + 240 * a) / 255) as u8; }
            } }
            pen += m.advance_width.round() as usize;
        }
    }
    fn draw(&mut self) {
        self.rect(0, 0, W, H, 0x1e1e24);
        for i in 0..3 {
            let y = 20 + i * 50;
            self.text(16, y as i32 + 22, LABELS[i]);
            self.rect(160, y, 264, 34, if self.focus == i { 0x96263a } else { 0x34343e });
            let v = if i == 2 { "*".repeat(self.f[2].len()) } else { self.f[i].clone() };
            self.text(170, y as i32 + 22, &v);
        }
        let running = self.child.is_some();
        self.rect(16, 180, 196, 40, 0x44445a);
        self.text(62, 206, "Detect IP");
        self.rect(228, 180, 196, 40, if running { 0x96263a } else { 0x2c7a48 });
        self.text(300, 206, if running { "Stop" } else { "Start" });
        let lines: Vec<String> = self.status.chars().collect::<Vec<_>>().chunks(48).map(|c| c.iter().collect()).collect();
        for (n, l) in lines.iter().take(3).enumerate() { self.text(16, 250 + 22 * n as i32, l); }
    }
    fn stop(&mut self) {
        if let Some(mut c) = self.child.take() { let _ = c.kill(); let _ = c.wait(); }
    }
    fn start(&mut self) -> Result<(), String> {
        let [ip, port, pass] = self.f.clone();
        if port.parse::<u16>().map_or(true, |p| p < 1024) { return Err("Port must be 1024-65535".into()); }
        if pass.len() < 4 { return Err("Password: at least 4 characters".into()); }
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let pw = format!("{}/passwd", self.dir);
        let ok = Command::new("x11vnc").args(["-storepasswd", &pass, &pw]).stderr(Stdio::null()).status()
            .map_err(|e| format!("x11vnc: {e}"))?.success();
        if !ok { return Err("Could not store the password".into()); }
        let _ = fs::write(format!("{}/conf", self.dir), format!("{ip}\n{port}\n"));
        let log = fs::File::create(format!("{}/x11vnc.log", self.dir)).map_err(|e| e.to_string())?;
        let display = env::var("DISPLAY").unwrap_or_else(|_| ":1".into());
        let mut c = Command::new("x11vnc");
        c.args(["-display", &display, "-rfbauth", &pw, "-rfbport", &port, "-no6", "-forever", "-shared", "-noshm", "-noxdamage"]);
        if !ip.is_empty() { c.args(["-listen", &ip]); }
        c.stdout(Stdio::null()).stderr(log);
        self.child = Some(c.spawn().map_err(|e| e.to_string())?);
        self.status = "Starting...".into();
        Ok(())
    }
    /// Update the status from the process and its log.
    fn poll(&mut self) -> bool {
        let Some(c) = self.child.as_mut() else { return false };
        let dead = !matches!(c.try_wait(), Ok(None));
        let log = fs::read_to_string(format!("{}/x11vnc.log", self.dir)).unwrap_or_default();
        let new = if dead || log.contains("could not obtain listening port") {
            self.stop();
            "Failed. Check IP and port. Log: ~/.config/kvncs/x11vnc.log".to_string()
        } else if log.contains("Listening for VNC") || log.contains("screen setup finished") {
            let ip = if self.f[0].is_empty() { "<phone IP>" } else { &self.f[0] };
            format!("Running on {ip}:{}. Closing this window stops it.", self.f[1])
        } else { return false };
        let changed = new != self.status;
        self.status = new;
        changed
    }
    fn click(&mut self, x: i16, y: i16) {
        if (180..220).contains(&y) {
            if x >= 228 {
                if self.child.is_some() { self.stop(); self.status = "Stopped".into(); }
                else if let Err(e) = self.start() { self.status = e; }
            } else {
                if self.ips.is_empty() { self.ips = ips(); }
                if self.ips.is_empty() { self.status = "No IP found: type it, or leave it empty".into(); }
                else { self.f[0] = self.ips[0].clone(); self.ips.rotate_left(1); self.status = "Press again for the next IP".into(); }
            }
        } else if (20..154).contains(&y) { self.focus = ((y - 20) / 50) as usize; }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = format!("{}/.config/kvncs", env::var("HOME").unwrap_or_else(|_| "/root".into()));
    let conf = fs::read_to_string(format!("{dir}/conf")).unwrap_or_else(|_| "192.168.43.1\n5900\n".into());
    let mut l = conf.lines();
    let f = [l.next().unwrap_or("").into(), l.next().unwrap_or("5900").into(), String::new()];
    let font = fontdue::Font::from_bytes(&include_bytes!("../../assets/font.ttf")[..], Default::default())?;
    let mut app = App { f, focus: 2, child: None, status: "Set a password and press Start".into(), ips: vec![], buf: vec![0; W * H * 4], font, dir };

    let (conn, n) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[n];
    let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
    conn.create_window(COPY_DEPTH_FROM_PARENT, win, screen.root, 60, 60, W as u16, H as u16, 0, WindowClass::INPUT_OUTPUT, 0,
        &CreateWindowAux::new().event_mask(EventMask::EXPOSURE | EventMask::KEY_PRESS | EventMask::BUTTON_PRESS))?;
    conn.create_gc(gc, win, &Default::default())?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"KyaniteDesktop VNC Server")?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"kvncs\0kvncs\0")?;
    let protocols = conn.intern_atom(false, b"WM_PROTOCOLS")?.reply()?.atom;
    let delete = conn.intern_atom(false, b"WM_DELETE_WINDOW")?.reply()?.atom;
    conn.change_property32(PropMode::REPLACE, win, protocols, AtomEnum::ATOM, &[delete])?;
    conn.map_window(win)?;
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let keys = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
    let per = keys.keysyms_per_keycode as usize;
    let mut dirty = true;
    loop {
        while let Some(ev) = conn.poll_for_event()? {
            dirty = true;
            match ev {
                Event::ButtonPress(e) => app.click(e.event_x, e.event_y),
                Event::KeyPress(e) => {
                    let base = (e.detail - min) as usize * per;
                    let shift = u16::from(e.state) & 1 != 0;
                    let mut sym = keys.keysyms[base + shift as usize];
                    if sym == 0 { sym = keys.keysyms[base]; }
                    match sym {
                        0xff08 => { app.f[app.focus].pop(); }
                        0xff09 => app.focus = (app.focus + 1) % 3,
                        0x20..=0x7e if app.f[app.focus].len() < 24 => app.f[app.focus].push(sym as u8 as char),
                        _ => {}
                    }
                }
                Event::ClientMessage(e) if e.data.as_data32()[0] == delete => { app.stop(); return Ok(()); }
                _ => {}
            }
        }
        dirty |= app.poll();
        if dirty {
            app.draw();
            for (i, part) in app.buf.chunks(W * 4 * 40).enumerate() {
                conn.put_image(ImageFormat::Z_PIXMAP, win, gc, W as u16, (part.len() / (W * 4)) as u16, 0, (i * 40) as i16, 0, screen.root_depth, part)?;
            }
            conn.flush()?;
            dirty = false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}
