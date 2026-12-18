//! Small helpers: paths, argument splitting, natural sort, intervals.

use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

pub fn uid() -> u32 {
    unsafe { libc::getuid() as u32 }
}

pub fn home() -> String {
    if let Ok(h) = std::env::var("HOME") {
        if !h.is_empty() {
            return h;
        }
    }
    if uid() == 0 {
        "/root".to_string()
    } else {
        "/tmp".to_string()
    }
}

/// Directory with our configuration files.
pub fn config_dir() -> String {
    if let Ok(x) = std::env::var("XDG_CONFIG_HOME") {
        if !x.is_empty() {
            return format!("{}/kyanite", x.trim_end_matches('/'));
        }
    }
    format!("{}/.config/kyanite", home())
}

/// Writable directory for sockets and logs.
pub fn tmp_dir() -> String {
    for k in ["XDG_RUNTIME_DIR", "TMPDIR"] {
        if let Ok(d) = std::env::var(k) {
            if !d.is_empty() && std::path::Path::new(&d).is_dir() {
                return d.trim_end_matches('/').to_string();
            }
        }
    }
    "/tmp".to_string()
}

pub fn ctl_socket_path() -> String {
    if let Ok(p) = std::env::var("KYANITE_DESKTOP_SOCK") {
        if !p.is_empty() {
            return p;
        }
    }
    if let Some(d) = shared_dir() {
        return format!("{}/ctl.sock", d);
    }
    format!("{}/kyanite-desktop-{}.sock", tmp_dir(), uid())
}

/// Directory shared between the native desktop and the programs inside the rootfs (KyaniteAndroid binds it here).
pub fn shared_dir() -> Option<String> {
    let d = "/run/kyanite";
    if std::path::Path::new(d).is_dir() {
        Some(d.to_string())
    } else {
        None
    }
}

/// Directory for the log files (see `log.rs`).
pub fn log_dir() -> String {
    if let Ok(d) = std::env::var("KYANITE_LOG_DIR") {
        if !d.is_empty() {
            return d.trim_end_matches('/').to_string();
        }
    }
    if let Some(d) = shared_dir() {
        return format!("{}/logs", d);
    }
    if let Ok(s) = std::env::var("KYANITE_DESKTOP_SOCK") {
        if let Some(parent) = std::path::Path::new(&s).parent() {
            if !parent.as_os_str().is_empty() {
                return format!("{}/logs", parent.display());
            }
        }
    }
    format!("{}/kyanite-logs", tmp_dir())
}

pub fn log_path(name: &str) -> String {
    format!("{}/kyanite-{}-{}.log", tmp_dir(), name, uid())
}

/// Split a command line into arguments (single/double quotes, backslash).
/// No shell is involved (in Kyanite /bin/sh is not a shell).
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_tok = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                    in_tok = true;
                } else if c == '\\' {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                        in_tok = true;
                    }
                } else if c.is_whitespace() {
                    if in_tok {
                        out.push(std::mem::take(&mut cur));
                        in_tok = false;
                    }
                } else {
                    cur.push(c);
                    in_tok = true;
                }
            }
        }
    }
    if in_tok {
        out.push(cur);
    }
    out
}

fn take_num(it: &mut Peekable<Chars<'_>>) -> u64 {
    let mut n = 0u64;
    while let Some(&c) = it.peek() {
        if let Some(d) = c.to_digit(10) {
            n = n.saturating_mul(10).saturating_add(d as u64);
            it.next();
        } else {
            break;
        }
    }
    n
}

/// "kyawall2" < "kyawall10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                if x.is_ascii_digit() && y.is_ascii_digit() {
                    let na = take_num(&mut ai);
                    let nb = take_num(&mut bi);
                    match na.cmp(&nb) {
                        Ordering::Equal => {}
                        o => return o,
                    }
                } else {
                    match x.cmp(&y) {
                        Ordering::Equal => {
                            ai.next();
                            bi.next();
                        }
                        o => return o,
                    }
                }
            }
        }
    }
}

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// "30s", "5m", "1h"; a bare number means minutes. Returns seconds.
pub fn parse_interval(s: &str) -> Option<u64> {
    let s = s.trim();
    let (num, mult) = if let Some(n) = s.strip_suffix('s') {
        (n, 1)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 60)
    } else if let Some(n) = s.strip_suffix('h') {
        (n, 3600)
    } else {
        (s, 60)
    };
    let v: u64 = num.trim().parse().ok()?;
    if v == 0 {
        None
    } else {
        Some(v.saturating_mul(mult))
    }
}

/// "~/x" -> "$HOME/x".
pub fn expand_tilde(p: &str) -> String {
    if p == "~" {
        home()
    } else if let Some(rest) = p.strip_prefix("~/") {
        format!("{}/{}", home(), rest)
    } else {
        p.to_string()
    }
}
