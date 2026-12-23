//! KyaniteDesktop VNC Server: a small window that configures and runs x11vnc.
mod guard;
mod ssh;
mod web;
use std::{env, fs, net::{TcpListener, UdpSocket}, process::{Child, Command, Stdio}, thread, time::{Duration, Instant},
    sync::{Arc, atomic::{AtomicBool, Ordering}}};
use x11rb::{connection::Connection, protocol::{xproto::*, Event}, wrapper::ConnectionExt as _, COPY_DEPTH_FROM_PARENT};

const W: usize = 460;
const H: usize = 520;
const LABELS: [&str; 5] = ["IP (empty = all)", "Port", "Password (8)", "Retry every (s)", "Your hostname"];
const MODES: [&str; 4] = ["Local network only", "Internet: random URL", "Internet: my domain", "Internet: Remmina (bore)"];

struct App { f: [String; 5], focus: usize, mode: usize, auto: bool, on: bool, logs: bool, help: Option<(usize, usize)>, link: String, copy: bool, scale: f32, off: (usize, usize), size: (usize, usize), remember: bool, web: bool, status: String, url: String,
    ips: Vec<String>, buf: Vec<u8>, font: fontdue::Font, dir: String, guard: Arc<guard::Guard>,
    vnc: Option<Child>, cf: Option<Child>, ssh: Option<Child>, login: Option<Child>, stop: Arc<AtomicBool>, backend: u16, tunnel_port: u16,
    listening: bool, checked: Instant }

fn free_port() -> u16 { TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map(|a| a.port()).unwrap_or(5999) }
fn alive(c: &mut Option<Child>) -> bool { c.as_mut().map_or(false, |c| matches!(c.try_wait(), Ok(None))) }
fn kill(c: &mut Option<Child>) { if let Some(mut c) = c.take() { let _ = c.kill(); let _ = c.wait(); } }
fn cloudflared() -> String { format!("{}/.local/opt/kvncs/cloudflared", env::var("HOME").unwrap_or_else(|_| "/root".into())) }

/// Split a guide line at spaces so that it fits the window.
fn wrap(line: &str) -> Vec<String> {
    let mut rows = vec![String::new()];
    for word in line.split(' ') {
        let row = rows.last_mut().unwrap();
        if !row.is_empty() && row.chars().count() + word.chars().count() >= 48 { rows.push(word.into()); }
        else { if !row.is_empty() || word.is_empty() { row.push(' '); } row.push_str(word); }
    }
    rows
}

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
        let p = |v: usize| (v as f32 * self.scale) as usize;
        let (x0, x1, y0, y1) = (self.off.0 + p(x), self.off.0 + p(x + w), self.off.1 + p(y), self.off.1 + p(y + h));
        for r in y0..y1.min(self.size.1) { for col in x0..x1.min(self.size.0) {
            let i = (r * self.size.0 + col) * 4;
            self.buf[i..i + 4].copy_from_slice(&c.to_le_bytes());
        } }
    }
    fn text(&mut self, x: usize, base: i32, s: &str) {
        let mut pen = self.off.0 as i32 + (x as f32 * self.scale) as i32;
        let base = self.off.1 as i32 + (base as f32 * self.scale) as i32;
        let (w, h) = (self.size.0 as i32, self.size.1 as i32);
        for ch in s.chars() {
            let (m, bm) = self.font.rasterize(ch, 16.0 * self.scale);
            for gy in 0..m.height { for gx in 0..m.width {
                let px = pen + m.xmin + gx as i32;
                let py = base - m.height as i32 - m.ymin + gy as i32;
                if px < 0 || py < 0 || px >= w || py >= h { continue; }
                let i = (py * w + px) as usize * 4;
                let a = bm[gy * m.width + gx] as u32;
                for k in 0..3 { self.buf[i + k] = ((self.buf[i + k] as u32 * (255 - a) + 240 * a) / 255) as u8; }
            } }
            pen += m.advance_width.round() as i32;
        }
    }
    fn resize(&mut self, w: usize, h: usize) {
        self.size = (w.max(1), h.max(1));
        self.scale = (w as f32 / W as f32).min(h as f32 / H as f32).max(0.3);
        self.off = (w.saturating_sub((W as f32 * self.scale) as usize) / 2, 0);
        self.buf = [0x24, 0x1e, 0x1e, 0].repeat(self.size.0 * self.size.1);
    }
    fn button(&mut self, x: usize, y: usize, w: usize, c: u32, label: &str) {
        self.rect(x, y, w, 34, c);
        self.text(x + 10, y as i32 + 22, label);
    }
    fn lines(&mut self, y: i32, max: usize, s: &str) {
        let chars: Vec<char> = s.chars().collect();
        for (n, l) in chars.chunks(50).take(max).enumerate() { self.text(16, y + 20 * n as i32, &l.iter().collect::<String>()); }
    }
    fn draw(&mut self) {
        self.resize(self.size.0, self.size.1);
        if !self.link.is_empty() {
            let (status, link) = (self.status.clone(), self.link.clone());
            self.lines(30, 2, &status);
            for (n, part) in link.chars().collect::<Vec<_>>().chunks(42).take(18).enumerate() { self.text(16, 80 + 20 * n as i32, &part.iter().collect::<String>()); }
            self.button(16, 468, 134, 0x2c7a48, "Open browser");
            self.button(163, 468, 134, 0x44445a, "Copy");
            self.button(310, 468, 134, 0x96263a, "Close");
            return;
        }
        if let Some((tab, page)) = self.help {
            let sections: Vec<&str> = include_str!("../help.txt").split("== ").skip(1).collect();
            for (i, sec) in sections.iter().enumerate() {
                self.button(16 + i * 86, 10, 82, if i == tab { 0x96263a } else { 0x34343e }, sec.lines().next().unwrap_or(""));
            }
            let rows: Vec<String> = sections[tab].lines().skip(1).flat_map(wrap).collect();
            for (n, l) in rows.iter().skip(page * 20).take(20).enumerate() { self.text(16, 68 + 20 * n as i32, l); }
            self.button(16, 474, 208, 0x44445a, "Back");
            if rows.len() > 20 { self.button(236, 474, 208, 0x44445a, "More"); }
            return;
        }
        if self.logs {
            let log = fs::read_to_string(format!("{}/access.log", self.dir)).unwrap_or_else(|_| "No entries yet".into());
            let chars: Vec<String> = log.lines().rev().take(22).map(String::from).collect();
            let mut y = 24;
            for l in chars {
                let n = l.chars().count().div_ceil(50).max(1);
                if y + 20 * n as i32 > 460 { break; }
                self.lines(y, n, &l);
                y += 20 * n as i32;
            }
            self.button(16, 474, 208, 0x44445a, "Back");
            self.button(236, 474, 208, 0x44445a, "Clear blacklist");
            return;
        }
        for i in 0..5 {
            let y = 12 + i * 40;
            self.text(16, y as i32 + 22, LABELS[i]);
            let v = if i == 2 && self.f[2].is_empty() && fs::metadata(format!("{}/passwd", self.dir)).is_ok() { "(saved)".into() }
                else if i == 2 { "*".repeat(self.f[2].len()) } else { self.f[i].clone() };
            self.button(160, y, 284, if self.focus == i { 0x96263a } else { 0x34343e }, &v);
        }
        self.button(16, 216, 194, 0x34343e, if self.auto { "[x] Auto-reconnect" } else { "[ ] Auto-reconnect" });
        self.button(218, 216, 226, 0x34343e, if self.remember { "[x] Remember password" } else { "[ ] Remember password" });
        self.button(16, 258, 298, 0x34343e, &format!("Mode: {}", MODES[self.mode]));
        self.button(322, 258, 122, 0x34343e, if self.web { "[x] Browser" } else { "[ ] Browser" });
        self.button(16, 300, 134, 0x44445a, "Detect IP");
        self.button(163, 300, 134, 0x44445a, "CF login");
        self.button(310, 300, 134, 0x44445a, "Logs");
        let (c, label) = if self.on { (0x96263a, "Stop") } else { (0x2c7a48, "Start") };
        self.button(16, 342, 428, c, label);
        self.button(16, 468, 428, 0x44445a, "Help");
        let (status, url) = (self.status.clone(), self.url.clone());
        self.lines(394, 2, &status);
        self.lines(438, 2, &url);
        if self.mode == 3 {
            self.rect(16, 446, 428, 20, 0x96263a);
            self.text(22, 462, "Public relay: SSH tunnel only, key ~/kvncs_key");
        }
    }
    /// Where the relay ends: the web viewer or the guard. In bore mode it is a
    /// fixed port (Port + 1) that SSH clients forward to.
    fn vnc_port(&self) -> u16 {
        if self.mode == 3 { self.f[1].parse::<u16>().unwrap_or(5900).saturating_add(1) } else { self.tunnel_port }
    }
    fn open_tunnel(&self) -> Result<(), String> {
        let t = TcpListener::bind(("127.0.0.1", self.vnc_port())).map_err(|e| format!("Cannot listen: {e}"))?;
        let (g, stop) = (self.guard.clone(), self.stop.clone());
        if self.web && self.mode != 3 { web::serve(t, g, self.backend, stop); } else { g.serve(t, self.backend, stop); }
        Ok(())
    }
    fn spawn_ssh(&mut self) -> Result<(), String> {
        kill(&mut self.ssh);
        let home = env::var("HOME").unwrap_or_else(|_| "/root".into());
        self.ssh = Some(ssh::spawn(&self.dir, &home, self.tunnel_port, self.vnc_port())?);
        Ok(())
    }
    /// Listener for LAN clients; fails while the IP does not exist (network down).
    fn listen(&mut self) -> Result<(), String> {
        let ip = if self.f[0].is_empty() { "0.0.0.0" } else { &self.f[0] };
        let l = TcpListener::bind(format!("{ip}:{}", self.f[1])).map_err(|e| format!("Cannot listen: {e}"))?;
        self.stop = Arc::new(AtomicBool::new(false));
        self.guard.serve(l, self.backend, self.stop.clone());
        self.listening = true;
        Ok(())
    }
    fn spawn_vnc(&mut self) -> Result<(), String> {
        let display = env::var("DISPLAY").unwrap_or_else(|_| ":1".into());
        let log = fs::File::create(format!("{}/x11vnc.log", self.dir)).map_err(|e| e.to_string())?;
        kill(&mut self.vnc);
        self.vnc = Some(Command::new("x11vnc")
            .args(["-display", &display, "-rfbauth", &format!("{}/passwd", self.dir), "-rfbport", &self.backend.to_string()])
            .args(["-localhost", "-no6", "-forever", "-shared", "-noshm", "-noxdamage"])
            .stdout(Stdio::null()).stderr(log).spawn().map_err(|e| format!("x11vnc: {e}"))?);
        Ok(())
    }
    fn spawn_tunnel(&mut self) -> Result<(), String> {
        kill(&mut self.cf);
        if self.mode == 0 { return Ok(()); }
        if self.mode == 3 { return self.spawn_bore(); }
        let log = fs::File::create(format!("{}/cloudflared.log", self.dir)).map_err(|e| e.to_string())?;
        let target = format!("{}://127.0.0.1:{}", if self.web { "http" } else { "tcp" }, self.tunnel_port);
        let mut c = Command::new(cloudflared());
        c.args(["tunnel", "--no-autoupdate"]);
        if self.mode == 1 {
            c.args(["--url", &target]);
            self.url = "Waiting for the URL...".into();
        } else {
            let host = self.f[4].clone();
            let home = env::var("HOME").unwrap_or_else(|_| "/root".into());
            if !fs::metadata(format!("{home}/.cloudflared/cert.pem")).is_ok() { return Err("Press CF login first".into()); }
            if !host.contains('.') { return Err("Type your hostname, e.g. vnc.example.com".into()); }
            let name = format!("kvncs-{}", host.replace('.', "-"));
            let cred = format!("{}/{name}.json", self.dir);
            let run = |args: &[&str]| Command::new(cloudflared()).args(args).output()
                .map_err(|e| e.to_string()).and_then(|o| if o.status.success() { Ok(()) } else {
                    Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("cloudflared failed").to_string()) });
            if fs::metadata(&cred).is_err() { run(&["tunnel", "--credentials-file", &cred, "create", &name])?; }
            run(&["tunnel", "route", "dns", &name, &host])?;
            c.args(["run", "--credentials-file", &cred, "--url", &target, &name]);
            self.url = if self.web { format!("Open in any browser: https://{host}") }
                else { format!("Client: cloudflared access tcp --hostname {host} --url localhost:5901") };
        }
        self.cf = Some(c.stdout(Stdio::null()).stderr(log).spawn().map_err(|e| format!("cloudflared: {e}"))?);
        Ok(())
    }
    /// Raw TCP through the public relay bore.pub: any VNC viewer can connect.
    fn spawn_bore(&mut self) -> Result<(), String> {
        let log = fs::File::create(format!("{}/bore.log", self.dir)).map_err(|e| e.to_string())?;
        // Ask for the same public port as last time, so the address stays put.
        let want = fs::read_to_string(format!("{}/boreport", self.dir)).unwrap_or_else(|_| "0".into());
        let bore = format!("{}/.local/opt/kvncs/bore", env::var("HOME").unwrap_or_else(|_| "/root".into()));
        self.cf = Some(Command::new(bore).env("NO_COLOR", "1")
            .args(["local", &self.tunnel_port.to_string(), "--to", "bore.pub", "--port", want.trim()])
            .stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log).spawn().map_err(|e| format!("bore: {e}"))?);
        self.url = "Waiting for the address...".into();
        Ok(())
    }
    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.guard.disconnect_all();
        kill(&mut self.vnc);
        kill(&mut self.cf);
        kill(&mut self.ssh);
        (self.on, self.listening) = (false, false);
        if !self.remember { let _ = fs::remove_file(format!("{}/passwd", self.dir)); }
        self.url.clear();
    }
    fn start(&mut self) -> Result<(), String> {
        let [ip, port, pass, retry, host] = self.f.clone();
        if port.parse::<u16>().map_or(true, |p| p < 1024) { return Err("Port must be 1024-65535".into()); }
        let pw = format!("{}/passwd", self.dir);
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        if !pass.is_empty() || fs::metadata(&pw).is_err() {
            if pass.len() != 8 { return Err("Password: exactly 8 characters (VNC ignores the rest)".into()); }
            let ok = Command::new("x11vnc").args(["-storepasswd", &pass, &pw]).stderr(Stdio::null()).status()
                .map_err(|e| format!("x11vnc: {e}"))?.success();
            if !ok { return Err("Could not store the password".into()); }
        }
        let _ = fs::write(format!("{}/conf", self.dir),
            format!("{ip}\n{port}\n{retry}\n{host}\n{}\n{}\n{}\n{}\n", self.mode, self.auto as u8, self.remember as u8, self.web as u8));
        self.backend = free_port();
        let t = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        self.tunnel_port = t.local_addr().map_err(|e| e.to_string())?.port();
        drop(t);
        self.listen()?;
        self.open_tunnel()?;
        self.on = true;
        self.checked = Instant::now();
        self.spawn_vnc()?;
        if self.mode == 3 { self.spawn_ssh()?; }
        self.spawn_tunnel()?;
        self.status = format!("Running on port {port}. Closing this window stops it.");
        self.guard.log("-", "server started");
        Ok(())
    }
    /// Restart whatever died or lost its address.
    fn reconnect(&mut self) {
        let ip = self.f[0].clone();
        let ip_gone = !ip.is_empty() && UdpSocket::bind((ip.as_str(), 0)).is_err();
        let mut fixed = vec![];
        if ip_gone && self.listening {
            // The tunnel listener shares the stop flag, so reopen both.
            self.stop.store(true, Ordering::Relaxed);
            self.listening = false;
            thread::sleep(Duration::from_millis(300));
            self.stop = Arc::new(AtomicBool::new(false));
            let _ = self.open_tunnel();
            self.status = "Network lost, waiting for the IP".into();
            self.guard.log("-", "IP disappeared");
        } else if !ip_gone && !self.listening {
            let l = TcpListener::bind(format!("{}:{}", if ip.is_empty() { "0.0.0.0" } else { &ip }, self.f[1]));
            if let Ok(l) = l { self.guard.serve(l, self.backend, self.stop.clone()); self.listening = true; fixed.push("listener"); }
        }
        if !alive(&mut self.vnc) && self.spawn_vnc().is_ok() { fixed.push("x11vnc"); }
        if self.mode == 3 && !alive(&mut self.ssh) && self.spawn_ssh().is_ok() { fixed.push("sshd"); }
        if self.mode != 0 && !alive(&mut self.cf) && self.spawn_tunnel().is_ok() { fixed.push("cloudflared"); }
        if !fixed.is_empty() {
            self.status = format!("Reconnected: {}", fixed.join(", "));
            let msg = self.status.clone();
            self.guard.log("-", &msg);
        }
    }
    fn login(&mut self) -> Result<(), String> {
        kill(&mut self.login);
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let log = fs::File::create(format!("{}/login.log", self.dir)).map_err(|e| e.to_string())?;
        let out = log.try_clone().map_err(|e| e.to_string())?;
        self.login = Some(Command::new(cloudflared()).args(["tunnel", "login"]).stdout(out).stderr(log)
            .spawn().map_err(|e| format!("cloudflared: {e}"))?);
        self.status = "Waiting for the login URL...".into();
        Ok(())
    }
    /// Pick up URLs from the logs, login result and periodic reconnection.
    fn poll(&mut self) -> bool {
        let mut changed = false;
        if self.on && self.mode == 3 && self.url.starts_with("Waiting") {
            let log = fs::read_to_string(format!("{}/bore.log", self.dir)).unwrap_or_default();
            if let Some(addr) = log.split("listening at ").nth(1).and_then(|l| l.split_whitespace().next()) {
                if let Some(port) = addr.rsplit(':').next() { let _ = fs::write(format!("{}/boreport", self.dir), port); }
                let _ = fs::write(format!("{}/url.txt", self.dir), addr);
                self.url = format!("SSH tunnel: {addr}  VNC: 127.0.0.1:{}", self.vnc_port());
                changed = true;
            } else if !alive(&mut self.cf) {
                // The old port may be taken: ask for a random one next time.
                let _ = fs::remove_file(format!("{}/boreport", self.dir));
                self.url = format!("bore failed: {}", log.lines().last().unwrap_or("no output"));
                changed = true;
            }
        }
        let find = |file: String, key: &str| fs::read_to_string(file).ok()
            .and_then(|l| l.split_whitespace().find(|w| w.starts_with("https://") && w.contains(key)).map(String::from));
        if self.mode == 1 && self.url.starts_with("Waiting") {
            if let Some(u) = find(format!("{}/cloudflared.log", self.dir), ".trycloudflare.com") {
                self.url = u;
                let _ = fs::write(format!("{}/url.txt", self.dir), &self.url);
                changed = true;
            }
        }
        if self.login.is_some() {
            if !alive(&mut self.login) {
                let ok = self.login.take().map_or(false, |mut c| c.wait().map_or(false, |s| s.success()));
                self.link.clear();
                self.status = if ok { "Logged in".into() } else { "Login failed, see ~/.config/kvncs/login.log".into() };
                self.url.clear();
                changed = true;
            } else if self.status.starts_with("Waiting") {
                if let Some(u) = find(format!("{}/login.log", self.dir), "argotunnel") {
                    let file = format!("{}/login-url.txt", self.dir);
                    let _ = fs::write(&file, &u);
                    self.status = "Authorize your domain in the browser".into();
                    self.link = u;
                    changed = true;
                }
            }
        }
        let every = self.f[3].parse::<u64>().unwrap_or(30).max(5);
        if self.on && self.auto && self.checked.elapsed().as_secs() >= every {
            self.checked = Instant::now();
            self.reconnect();
            changed = true;
        }
        changed
    }
    fn click(&mut self, x: i16, y: i16) {
        let (x, y) = (x as usize, y as usize);
        if !self.link.is_empty() {
            if y >= 468 && x < 156 {
                let ok = Command::new("xdg-open").arg(&self.link).status().map_or(false, |s| s.success());
                if !ok { self.status = "No browser found: use Copy".into(); }
            } else if y >= 468 && x < 303 { self.copy = true; self.status = "Copied: paste it in a browser".into(); }
            else if y >= 468 { self.link.clear(); }
            return;
        }
        if let Some((tab, page)) = self.help {
            if y < 44 { self.help = Some(((x.saturating_sub(16) / 86).min(4), 0)); }
            else if y >= 474 { self.help = if x < 230 { None } else { Some((tab, (page + 1) % 3)) }; }
            return;
        }
        if self.logs {
            if y >= 474 { if x < 230 { self.logs = false; } else { self.guard.clear_blacklist(); } }
            return;
        }
        match y {
            12..=211 if (y - 12) % 40 < 34 => self.focus = (y - 12) / 40,
            216..=249 if x < 214 => self.auto = !self.auto,
            216..=249 => self.remember = !self.remember,
            468..=501 => self.help = Some((0, 0)),
            258..=291 if !self.on && x < 318 => self.mode = (self.mode + 1) % 4,
            258..=291 if !self.on => self.web = !self.web,
            300..=333 if x < 150 => {
                if self.ips.is_empty() { self.ips = ips(); }
                if self.ips.is_empty() { self.status = "No IP found: type it, or leave it empty".into(); }
                else { self.f[0] = self.ips[0].clone(); self.ips.rotate_left(1); }
            }
            300..=333 if x < 300 => { if let Err(e) = self.login() { self.status = e; } }
            300..=333 => self.logs = true,
            342..=375 => {
                if self.on { self.halt(); self.status = "Stopped".into(); self.guard.log("-", "server stopped"); }
                else if let Err(e) = self.start() {
                    // With auto-reconnect, a tunnel or x11vnc failure is retried.
                    if !(self.on && self.auto) { self.halt(); }
                    self.status = e;
                }
            }
            _ => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = format!("{}/.config/kvncs", env::var("HOME").unwrap_or_else(|_| "/root".into()));
    let conf = fs::read_to_string(format!("{dir}/conf")).unwrap_or_else(|_| "192.168.43.1\n5900\n30\n\n0\n1\n".into());
    let l: Vec<&str> = conf.lines().collect();
    let get = |i: usize, d: &str| l.get(i).map_or(d.to_string(), |v| v.to_string());
    let f = [get(0, ""), get(1, "5900"), String::new(), get(2, "30"), get(3, "")];
    let (mode, auto) = (get(4, "0").parse().unwrap_or(0) % 4, get(5, "1") == "1");
    fs::create_dir_all(&dir)?;
    let (remember, web) = (get(6, "1") == "1", get(7, "1") == "1");
    let guard = guard::Guard::new(&dir);
    let font = fontdue::Font::from_bytes(&include_bytes!("../../assets/font.ttf")[..], Default::default())?;
    let mut app = App { f, focus: 2, mode, auto, on: false, logs: false, help: None, link: String::new(), copy: false, scale: 1.0, off: (0, 0), size: (W, H), remember, web, status: "Set a password and press Start".into(), url: String::new(),
        ips: vec![], buf: vec![0; W * H * 4], font, dir, guard, vnc: None, cf: None, ssh: None, login: None, stop: Default::default(),
        backend: 0, tunnel_port: 0, listening: false, checked: Instant::now() };

    let (conn, n) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[n];
    let (win, gc) = (conn.generate_id()?, conn.generate_id()?);
    conn.create_window(COPY_DEPTH_FROM_PARENT, win, screen.root, 60, 60, W as u16, H as u16, 0, WindowClass::INPUT_OUTPUT, 0,
        &CreateWindowAux::new().event_mask(EventMask::EXPOSURE | EventMask::STRUCTURE_NOTIFY | EventMask::KEY_PRESS | EventMask::BUTTON_PRESS))?;
    conn.create_gc(gc, win, &Default::default())?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"KyaniteDesktop VNC Server")?;
    conn.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"kvncs\0kvncs\0")?;
    let protocols = conn.intern_atom(false, b"WM_PROTOCOLS")?.reply()?.atom;
    let delete = conn.intern_atom(false, b"WM_DELETE_WINDOW")?.reply()?.atom;
    conn.change_property32(PropMode::REPLACE, win, protocols, AtomEnum::ATOM, &[delete])?;
    let clipboard = conn.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;
    let utf8 = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let targets = conn.intern_atom(false, b"TARGETS")?.reply()?.atom;
    let mut copied = String::new();
    conn.map_window(win)?;
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let keys = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
    let per = keys.keysyms_per_keycode as usize;
    let mut dirty = true;
    loop {
        while let Some(ev) = conn.poll_for_event()? {
            dirty = true;
            match ev {
                Event::ConfigureNotify(e) => app.resize(e.width as usize, e.height as usize),
                Event::ButtonPress(e) => {
                    let to = |v: i16, o: usize| ((v as f32 - o as f32) / app.scale).max(0.0) as i16;
                    let (x, y) = (to(e.event_x, app.off.0), to(e.event_y, app.off.1));
                    app.click(x, y);
                }
                Event::KeyPress(e) => {
                    let base = (e.detail - min) as usize * per;
                    let shift = u16::from(e.state) & 1 != 0;
                    let mut sym = keys.keysyms[base + shift as usize];
                    if sym == 0 { sym = keys.keysyms[base]; }
                    match sym {
                        0xff08 => { app.f[app.focus].pop(); }
                        0xff09 => app.focus = (app.focus + 1) % 5,
                        0x20..=0x7e if app.f[app.focus].len() < 64 => app.f[app.focus].push(sym as u8 as char),
                        _ => {}
                    }
                }
                Event::ClientMessage(e) if e.data.as_data32()[0] == delete => { app.halt(); kill(&mut app.login); return Ok(()); }
                Event::SelectionRequest(e) => {
                    let mut property = e.property;
                    if e.target == targets { conn.change_property32(PropMode::REPLACE, e.requestor, property, AtomEnum::ATOM, &[utf8])?; }
                    else if e.target == utf8 { conn.change_property8(PropMode::REPLACE, e.requestor, property, utf8, copied.as_bytes())?; }
                    else { property = x11rb::NONE; }
                    conn.send_event(false, e.requestor, EventMask::NO_EVENT, SelectionNotifyEvent {
                        response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: e.time, requestor: e.requestor,
                        selection: e.selection, target: e.target, property })?;
                    conn.flush()?;
                }
                _ => {}
            }
        }
        if std::mem::take(&mut app.copy) {
            copied = app.link.clone();
            conn.set_selection_owner(win, clipboard, x11rb::CURRENT_TIME)?;
            conn.flush()?;
        }
        dirty |= app.poll();
        if dirty {
            app.draw();
            let (w, rows) = (app.size.0, (200_000 / (app.size.0 * 4)).max(1));
            for (i, part) in app.buf.chunks(w * 4 * rows).enumerate() {
                conn.put_image(ImageFormat::Z_PIXMAP, win, gc, w as u16, (part.len() / (w * 4)) as u16, 0, (i * rows) as i16, 0, screen.root_depth, part)?;
            }
            conn.flush()?;
            dirty = false;
        }
        thread::sleep(Duration::from_millis(50));
    }
}
