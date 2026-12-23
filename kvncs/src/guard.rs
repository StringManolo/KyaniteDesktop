//! Filtering proxy in front of x11vnc: watches the RFB handshake, slows down and
//! blacklists password guessers, and keeps the access log.
use std::{collections::{HashMap, HashSet}, fs, io::{self, Read, Write}, net::{Shutdown, TcpListener, TcpStream},
    process::Command, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}, thread, time::{Duration, Instant}};

/// Name for tunnel connections without a client address: they all share it,
/// so it is delayed but never blacklisted (that would lock the owner out).
const TUNNEL: &str = "tunnel";

#[derive(Default)]
struct Peer { fails: u32, until: Option<Instant>, busy: bool }

#[derive(Default)]
pub struct Guard { peers: Mutex<HashMap<String, Peer>>, banned: Mutex<HashSet<String>>, conns: Mutex<Vec<TcpStream>>, pub dir: String }

/// Lock time after `fails` failures: none below 5, then 30 s doubling, at most 1 h.
fn delay(fails: u32) -> Duration {
    if fails < 5 { Duration::ZERO } else { Duration::from_secs((30u64 << (fails - 5).min(7)).min(3600)) }
}

impl Guard {
    pub fn new(dir: &str) -> Arc<Guard> {
        let banned = fs::read_to_string(format!("{dir}/blacklist")).unwrap_or_default().lines().map(String::from).collect();
        Arc::new(Guard { banned: Mutex::new(banned), dir: dir.into(), ..Default::default() })
    }
    pub fn log(&self, ip: &str, msg: &str) {
        let now = Command::new("date").arg("+%F %T").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let path = format!("{}/access.log", self.dir);
        if fs::metadata(&path).map_or(false, |m| m.len() > 1_000_000) { let _ = fs::rename(&path, format!("{path}.1")); }
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) { let _ = writeln!(f, "{now} {ip} {msg}"); }
    }
    pub fn clear_blacklist(&self) {
        self.banned.lock().unwrap().clear();
        self.peers.lock().unwrap().clear();
        let _ = fs::remove_file(format!("{}/blacklist", self.dir));
        self.log("-", "blacklist cleared");
    }
    pub fn disconnect_all(&self) {
        for c in self.conns.lock().unwrap().drain(..) { let _ = c.shutdown(Shutdown::Both); }
    }
    /// Accept loop; ends (closing the listener) when `stop` is set.
    pub fn serve(self: &Arc<Self>, l: TcpListener, backend: u16, stop: Arc<AtomicBool>) {
        let g = self.clone();
        let _ = l.set_nonblocking(true);
        // Loopback listeners are only fed by a relay: all clients look the same.
        let relay = l.local_addr().map_or(false, |a| a.ip().is_loopback());
        thread::spawn(move || while !stop.load(Ordering::Relaxed) {
            let Ok((c, addr)) = l.accept() else { thread::sleep(Duration::from_millis(100)); continue };
            let ip = if relay { TUNNEL.to_string() } else { addr.ip().to_string() };
            let g = g.clone();
            thread::spawn(move || match g.admit(&ip) {
                Ok(()) => g.client(c, ip, backend),
                Err(why) => g.log(&ip, why),
            });
        });
    }
    pub fn release(&self, ip: &str) {
        if let Some(p) = self.peers.lock().unwrap().get_mut(ip) { p.busy = false; }
    }
    /// One handshake at a time per address, so guesses cannot run in parallel.
    pub fn admit(&self, ip: &str) -> Result<(), &'static str> {
        if self.banned.lock().unwrap().contains(ip) { return Err("rejected: blacklisted"); }
        // Wait for a running handshake to end: guesses still go one at a time.
        let start = Instant::now();
        while self.peers.lock().unwrap().get(ip).map_or(false, |p| p.busy) && start.elapsed() < Duration::from_secs(35) {
            thread::sleep(Duration::from_millis(100));
        }
        let mut peers = self.peers.lock().unwrap();
        let p = peers.entry(ip.into()).or_default();
        if p.until.map_or(false, |t| Instant::now() < t) { return Err("rejected: locked out"); }
        if p.busy { return Err("rejected: handshake already in progress"); }
        p.busy = true;
        Ok(())
    }
    pub fn client(&self, mut c: TcpStream, ip: String, backend: u16) {
        let _ = c.set_nonblocking(false);
        let result = handshake(&mut c, backend);
        {
            let mut peers = self.peers.lock().unwrap();
            let p = peers.entry(ip.clone()).or_default();
            p.busy = false;
            match &result {
                Ok((_, true, _)) => { p.fails = 0; p.until = None; }
                Ok((_, false, _)) => { p.fails += 1; p.until = Some(Instant::now() + delay(p.fails)); }
                Err(_) => {}
            }
        }
        let (mut s, ok, version) = match result { Ok(r) => r, Err(e) => return self.log(&ip, &format!("handshake aborted: {e}")) };
        if !ok {
            let fails = self.peers.lock().unwrap()[&ip].fails;
            self.log(&ip, &format!("WRONG PASSWORD ({version}), failure {fails}, locked {} s", delay(fails).as_secs()));
            if fails > 20 && ip != TUNNEL {
                let mut b = self.banned.lock().unwrap();
                b.insert(ip.clone());
                let _ = fs::write(format!("{}/blacklist", self.dir), b.iter().cloned().collect::<Vec<_>>().join("\n"));
                self.log(&ip, "added to the blacklist");
            }
            return;
        }
        self.log(&ip, &format!("login OK ({version})"));
        let (Ok(mut c2), Ok(mut s2), Ok(c3), Ok(s3)) = (c.try_clone(), s.try_clone(), c.try_clone(), s.try_clone()) else { return };
        self.conns.lock().unwrap().extend([c3, s3]);
        let up = thread::spawn(move || { let _ = io::copy(&mut c2, &mut s2); let _ = s2.shutdown(Shutdown::Both); });
        let _ = io::copy(&mut s, &mut c);
        let _ = c.shutdown(Shutdown::Both);
        let _ = up.join();
        self.log(&ip, "disconnected");
    }
}

fn pass(from: &mut TcpStream, to: &mut TcpStream, n: usize) -> io::Result<Vec<u8>> {
    let mut b = vec![0; n];
    from.read_exact(&mut b)?;
    to.write_all(&b)?;
    Ok(b)
}

/// Relay the RFB handshake. Returns the server stream, whether the password was
/// accepted, and the client's protocol version.
fn handshake(c: &mut TcpStream, backend: u16) -> io::Result<(TcpStream, bool, String)> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    let mut s = TcpStream::connect(("127.0.0.1", backend))?;
    for t in [&s, &*c] { t.set_read_timeout(Some(Duration::from_secs(30)))?; }
    pass(&mut s, c, 12)?;
    let version = String::from_utf8_lossy(&pass(c, &mut s, 12)?).trim().to_string();
    if version.as_str() >= "RFB 003.007" {
        let n = pass(&mut s, c, 1)?[0] as usize;
        pass(&mut s, c, n)?;
        if pass(c, &mut s, 1)?[0] != 2 { return Err(bad("client refused password authentication")); }
    } else if pass(&mut s, c, 4)? != [0, 0, 0, 2] {
        return Err(bad("unexpected security type"));
    }
    pass(&mut s, c, 16)?; // challenge
    pass(c, &mut s, 16)?; // response: the password itself is never sent
    let ok = pass(&mut s, c, 4)? == [0, 0, 0, 0];
    for t in [&s, &*c] { t.set_read_timeout(None)?; }
    Ok((s, ok, version))
}
