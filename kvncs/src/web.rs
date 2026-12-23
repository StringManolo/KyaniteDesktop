//! Browser access: serves noVNC and bridges its WebSocket to the guard. Only
//! listens on loopback, for cloudflared, so `Cf-Connecting-Ip` can be trusted.
use crate::guard::Guard;
use std::{fs, io::{self, BufRead, BufReader, Read, Write}, net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, atomic::{AtomicBool, Ordering}}, thread, time::Duration};

pub fn serve(l: TcpListener, guard: Arc<Guard>, backend: u16, stop: Arc<AtomicBool>) {
    let _ = l.set_nonblocking(true);
    thread::spawn(move || while !stop.load(Ordering::Relaxed) {
        let Ok((c, _)) = l.accept() else { thread::sleep(Duration::from_millis(100)); continue };
        let guard = guard.clone();
        thread::spawn(move || { let _ = request(c, guard, backend); });
    });
}

fn base64(d: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in d.chunks(3) {
        let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 { out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    out
}

fn request(c: TcpStream, guard: Arc<Guard>, backend: u16) -> io::Result<()> {
    c.set_nonblocking(false)?;
    c.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut r = BufReader::new(c.try_clone()?);
    let mut w = c;
    let (mut first, mut key, mut ip, mut total) = (String::new(), String::new(), "tunnel".to_string(), 0);
    (&mut r).take(2048).read_line(&mut first)?;
    loop {
        let mut line = String::new();
        total += (&mut r).take(8192).read_line(&mut line)?;
        if line.trim().is_empty() || total > 16384 { break; }
        if let Some((k, v)) = line.split_once(':') {
            match k.to_ascii_lowercase().as_str() {
                "sec-websocket-key" => key = v.trim().into(),
                "cf-connecting-ip" => ip = v.trim().parse::<std::net::IpAddr>().map_or(ip, |a| a.to_string()),
                _ => {}
            }
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/");
    if path == "/websockify" && !key.is_empty() {
        if let Err(why) = guard.admit(&ip) {
            guard.log(&ip, why);
            return w.write_all(b"HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n");
        }
        // A private loopback pair lets the guard treat this as a normal VNC client.
        let pair = TcpListener::bind("127.0.0.1:0").and_then(|l| {
            let a = TcpStream::connect(l.local_addr()?)?;
            Ok((a, l.accept()?.0))
        });
        let accept = base64(&sha1_smol::Sha1::from(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11")).digest().bytes());
        let (vnc, side) = match pair { Ok(p) => p, Err(e) => { guard.release(&ip); return Err(e); } };
        let g = guard.clone();
        thread::spawn(move || g.client(side, ip, backend));
        write!(w, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n")?;
        w.set_read_timeout(None)?;
        return bridge(r, w, vnc);
    }
    if path == "/" {
        return w.write_all(b"HTTP/1.1 302 Found\r\nLocation: /vnc.html?autoconnect=1&resize=scale&path=websockify\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    let root = format!("{}/.local/opt/kvncs/novnc", std::env::var("HOME").unwrap_or_else(|_| "/root".into()));
    match (!path.contains("..")).then(|| fs::read(format!("{root}{path}")).ok()).flatten() {
        Some(body) => {
            let kind = match path.rsplit('.').next() {
                Some("html") => "text/html; charset=utf-8", Some("js") => "application/javascript",
                Some("css") => "text/css", Some("svg") => "image/svg+xml", Some("json") => "application/json",
                Some("png") => "image/png", _ => "application/octet-stream" };
            write!(w, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
            w.write_all(&body)
        }
        None => w.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    }
}

fn frame(w: &mut TcpStream, opcode: u8, data: &[u8]) -> io::Result<()> {
    let mut h = vec![0x80 | opcode];
    match data.len() {
        n if n < 126 => h.push(n as u8),
        n if n < 65536 => { h.push(126); h.extend((n as u16).to_be_bytes()); }
        n => { h.push(127); h.extend((n as u64).to_be_bytes()); }
    }
    h.extend_from_slice(data);
    w.write_all(&h)
}

/// WebSocket frames from the browser <-> raw bytes to the guard.
fn bridge(mut r: BufReader<TcpStream>, w: TcpStream, mut vnc: TcpStream) -> io::Result<()> {
    let w = Arc::new(std::sync::Mutex::new(w));
    let (w2, mut from_vnc) = (w.clone(), vnc.try_clone()?);
    thread::spawn(move || {
        let mut buf = [0u8; 16384];
        while let Ok(n @ 1..) = from_vnc.read(&mut buf) {
            if frame(&mut w2.lock().unwrap(), 2, &buf[..n]).is_err() { break; }
        }
        let _ = w2.lock().unwrap().shutdown(Shutdown::Both);
    });
    let result = (|| -> io::Result<()> {
        loop {
            let mut h = [0u8; 2];
            r.read_exact(&mut h)?;
            let mut len = (h[1] & 127) as u64;
            if len >= 126 {
                let mut b = [0u8; 8];
                let n = if len == 126 { 2 } else { 8 };
                r.read_exact(&mut b[8 - n..])?;
                len = u64::from_be_bytes(b);
            }
            if h[1] & 128 == 0 || len > 1 << 20 { return Ok(()); }
            let mut mask = [0u8; 4];
            r.read_exact(&mut mask)?;
            let mut data = vec![0; len as usize];
            r.read_exact(&mut data)?;
            for (i, b) in data.iter_mut().enumerate() { *b ^= mask[i % 4]; }
            match h[0] & 15 {
                0..=2 => vnc.write_all(&data)?,
                8 => return Ok(()),
                9 => frame(&mut w.lock().unwrap(), 10, &data)?,
                _ => {}
            }
        }
    })();
    let _ = vnc.shutdown(Shutdown::Both);
    result
}
