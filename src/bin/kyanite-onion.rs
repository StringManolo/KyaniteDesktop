//! Onion transport for Kyanite Chat: runs its own Tor, serves the app on
//! 127.0.0.1 and carries opaque (already encrypted) bytes between onion
//! services. It never sees keys or plaintext. `from` is only a claim of the
//! sender: the app must authenticate every message.
//!
//! kyanite-onion --app DIR [--data DIR] [--port N] [--peer-port N] [--socks ADDR --onion NAME]
//! (--socks/--onion use an existing proxy and address; meant for tests.)

use std::collections::{HashMap, VecDeque};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const MAX_BODY: usize = 1024 * 1024;
const MAX_QUEUE: usize = 32;
const MAX_CONNS: usize = 64;

struct State {
    app: PathBuf,
    hs: PathBuf,
    onion: Option<String>,
    socks: String,
    token: String,
    port: u16,
    inbox: Mutex<VecDeque<(String, Vec<u8>)>>,
    ready: Condvar,
    /// Idle connections to peers: a new one through Tor costs a round trip or more.
    pool: Mutex<HashMap<String, TcpStream>>,
}

impl State {
    fn address(&self) -> Option<String> {
        self.onion.clone().or_else(|| {
            let s = std::fs::read_to_string(self.hs.join("hostname")).ok()?;
            Some(s.trim().to_string())
        })
    }
}

/// A v3 onion name: 56 base32 characters and ".onion".
fn is_onion(s: &str) -> bool {
    s.strip_suffix(".onion")
        .is_some_and(|n| n.len() == 56 && n.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7')))
}

struct Request {
    method: String,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }
}

fn read_request(s: &TcpStream) -> io::Result<Request> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "bad request");
    let mut r = BufReader::new(s.take((8192 + MAX_BODY) as u64));
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().ok_or_else(bad)?.to_string();
    let target = parts.next().ok_or_else(bad)?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (path, query) = (path.to_string(), query.to_string());
    let mut headers = Vec::new();
    let mut size = 0;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 {
            return Err(bad());
        }
        size += h.len();
        if size > 8192 {
            return Err(bad());
        }
        if h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let mut req = Request { method, path, query, headers, body: Vec::new() };
    let len: usize = req.header("content-length").map_or(Ok(0), str::parse).map_err(|_| bad())?;
    if len > MAX_BODY {
        return Err(bad());
    }
    req.body = vec![0; len];
    r.read_exact(&mut req.body)?;
    Ok(req)
}

fn reply(mut s: &TcpStream, status: &str, kind: &str, extra: &str, body: &[u8]) -> io::Result<()> {
    write!(s, "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{extra}Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)
}

fn empty(s: &TcpStream, status: &str) -> io::Result<()> {
    reply(s, status, "text/plain", "", b"")
}

/// SOCKS5 CONNECT by name, so the onion address is resolved by Tor.
fn socks_connect(proxy: &str, host: &str) -> io::Result<TcpStream> {
    let fail = || io::Error::new(io::ErrorKind::Other, "SOCKS failed");
    let mut s = TcpStream::connect(proxy)?;
    s.set_read_timeout(Some(Duration::from_secs(90)))?;
    s.write_all(&[5, 1, 0])?;
    let mut hello = [0; 2];
    s.read_exact(&mut hello)?;
    if hello != [5, 0] {
        return Err(fail());
    }
    let mut req = vec![5, 1, 0, 3, host.len() as u8];
    req.extend_from_slice(host.as_bytes());
    req.extend_from_slice(&80u16.to_be_bytes());
    s.write_all(&req)?;
    let mut head = [0; 4];
    s.read_exact(&mut head)?;
    if head[1] != 0 {
        return Err(fail());
    }
    let rest = match head[3] {
        1 => 6,
        4 => 18,
        _ => return Err(fail()),
    };
    s.read_exact(&mut vec![0; rest])?;
    Ok(s)
}

/// One delivery on an open connection; the whole response is consumed.
fn deliver(mut s: &TcpStream, me: &str, to: &str, body: &[u8]) -> io::Result<()> {
    write!(s, "POST /msg?from={me} HTTP/1.1\r\nHost: {to}\r\nContent-Length: {}\r\n\r\n", body.len())?;
    s.write_all(body)?;
    let mut r = BufReader::new(s);
    let (mut status, mut line) = (String::new(), String::new());
    r.read_line(&mut status)?;
    while r.read_line(&mut line)? > 0 && !line.trim().is_empty() {
        line.clear();
    }
    if status.contains(" 204") {
        Ok(())
    } else {
        Err(io::ErrorKind::ConnectionRefused.into())
    }
}

fn send(st: &State, to: &str, body: &[u8]) -> io::Result<()> {
    let me = st.address().ok_or(io::ErrorKind::NotConnected)?;
    let idle = st.pool.lock().unwrap().remove(to);
    // A kept connection may have died meanwhile: then open a new one.
    let s = match idle.filter(|s| deliver(s, &me, to, body).is_ok()) {
        Some(s) => s,
        None => {
            let s = socks_connect(&st.socks, to)?;
            deliver(&s, &me, to, body)?;
            s
        }
    };
    st.pool.lock().unwrap().insert(to.to_string(), s);
    Ok(())
}

/// The side reachable through the onion service: it can only deliver messages.
/// The connection stays open for more until it is idle for a minute.
fn peer(st: &State, s: &TcpStream) -> io::Result<()> {
    loop {
        let req = read_request(s)?;
        let from = req.query.strip_prefix("from=").unwrap_or("");
        if req.method != "POST" || req.path != "/msg" || !is_onion(from) {
            return empty(s, "404 Not Found");
        }
        let mut q = st.inbox.lock().unwrap();
        if q.len() >= MAX_QUEUE {
            return empty(s, "503 Busy");
        }
        q.push_back((from.to_string(), req.body));
        st.ready.notify_one();
        drop(q);
        let mut w = s;
        w.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n")?;
    }
}

/// True once the other end closed: a reloaded page leaves its long poll behind.
fn gone(s: &TcpStream) -> bool {
    if s.set_nonblocking(true).is_err() {
        return true;
    }
    let closed = matches!(s.peek(&mut [0]), Ok(0));
    closed || s.set_nonblocking(false).is_err()
}

fn local(st: &State, s: &TcpStream) -> io::Result<()> {
    let req = read_request(s)?;
    // Refuse other Host names (DNS rebinding).
    let host = format!("127.0.0.1:{}", st.port);
    if req.header("host") != Some(host.as_str()) {
        return empty(s, "403 Forbidden");
    }
    if let Some(api) = req.path.strip_prefix("/api/") {
        // Other web pages and programs do not know the token.
        if req.header("x-token") != Some(st.token.as_str()) {
            return empty(s, "403 Forbidden");
        }
        return match (req.method.as_str(), api) {
            ("GET", "self") => match st.address() {
                Some(a) => reply(s, "200 OK", "text/plain", "", a.as_bytes()),
                None => empty(s, "503 Starting"),
            },
            ("POST", "send") => match req.query.strip_prefix("to=").filter(|t| is_onion(t)) {
                Some(to) => match send(st, to, &req.body) {
                    Ok(()) => empty(s, "204 No Content"),
                    Err(_) => empty(s, "502 Unreachable"),
                },
                None => empty(s, "400 Bad Request"),
            },
            ("GET", "inbox") => {
                let q = st.inbox.lock().unwrap();
                let (mut q, _) = st.ready.wait_timeout_while(q, Duration::from_secs(25), |q| q.is_empty()).unwrap();
                // Never hand a message to a request nobody reads: leave it for the next one.
                if gone(s) {
                    st.ready.notify_one();
                    return Ok(());
                }
                match q.pop_front() {
                    Some((from, body)) => {
                        drop(q);
                        reply(s, "200 OK", "application/octet-stream", &format!("X-From: {from}\r\n"), &body)
                    }
                    None => empty(s, "204 No Content"),
                }
            }
            _ => empty(s, "404 Not Found"),
        };
    }
    let rel = req.path.trim_start_matches('/');
    let rel = if rel.is_empty() { "index.html" } else { rel };
    if req.method != "GET" || rel.split('/').any(|p| p.is_empty() || p.starts_with('.')) {
        return empty(s, "404 Not Found");
    }
    let kind = match rel.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("jpg") => "image/jpeg",
        _ => "application/octet-stream",
    };
    match std::fs::read(st.app.join(rel)) {
        Ok(data) => reply(s, "200 OK", kind, "", &data),
        Err(_) => empty(s, "404 Not Found"),
    }
}

fn serve(listener: TcpListener, st: Arc<State>, handler: fn(&State, &TcpStream) -> io::Result<()>) {
    // Each listener has its own limit, so peers cannot lock out the app.
    let open = Arc::new(AtomicUsize::new(0));
    for s in listener.incoming().flatten() {
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
            open.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (st, open) = (st.clone(), open.clone());
        std::thread::spawn(move || {
            let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
            let _ = handler(&st, &s);
            open.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn private_dir(p: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(p)?;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))
}

fn run() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let opt = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned();
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    let data = PathBuf::from(opt("--data").unwrap_or_else(|| format!("{home}/.config/kyanite-onion")));
    let app = PathBuf::from(opt("--app").ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "--app DIR is required"))?);
    let port: u16 = opt("--port").and_then(|p| p.parse().ok()).unwrap_or(8787);
    let peer_port: u16 = opt("--peer-port").and_then(|p| p.parse().ok()).unwrap_or(8788);
    private_dir(&data)?;

    let local_listener = TcpListener::bind(("127.0.0.1", port))?;
    let peer_listener = TcpListener::bind(("127.0.0.1", peer_port))?;

    let mut random = [0u8; 24];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut random)?;
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();

    let hs = data.join("hs");
    let mut socks = opt("--socks").unwrap_or_default();
    let mut tor = None;
    if socks.is_empty() {
        // 9050 if it is free, else any free port.
        let free = TcpListener::bind("127.0.0.1:9050").or_else(|_| TcpListener::bind("127.0.0.1:0"))?;
        socks = free.local_addr()?.to_string();
        drop(free);
        private_dir(&hs)?;
        private_dir(&data.join("tor"))?;
        let torrc = data.join("torrc");
        std::fs::write(&torrc, format!(
            "SocksPort {socks}\nDataDirectory \"{}\"\nHiddenServiceDir \"{}\"\nHiddenServicePort 80 127.0.0.1:{peer_port}\n",
            data.join("tor").display(), hs.display()))?;
        tor = Some(Command::new("tor")
            .arg("-f").arg(&torrc)
            // Tor exits when this process does.
            .arg("__OwningControllerProcess").arg(std::process::id().to_string())
            .stdout(Stdio::null())
            .spawn()?);
    }

    let st = Arc::new(State {
        app, hs, onion: opt("--onion"), socks, token, port,
        inbox: Mutex::new(VecDeque::new()), ready: Condvar::new(), pool: Mutex::new(HashMap::new()),
    });
    println!("http://127.0.0.1:{port}/#onion={}", st.token);
    let for_peers = st.clone();
    std::thread::spawn(move || serve(peer_listener, for_peers, peer));
    if let Some(mut child) = tor {
        std::thread::spawn(move || {
            let status = child.wait();
            eprintln!("kyanite-onion: tor stopped: {status:?}");
            std::process::exit(1);
        });
    }
    serve(local_listener, st, local);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("kyanite-onion: {e}");
        std::process::exit(1);
    }
}
