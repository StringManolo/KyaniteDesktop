//! First-run dependencies on Kyanite: if Openbox is missing, install it
//! (and curl) with kpkg. Elsewhere we only report what is missing.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;

use crate::config::Config;
use crate::util;

/// Kyanite (or a variant such as KyaniteBlack) has "yanit" in its hostname.
pub fn is_kyanite() -> bool {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.to_lowercase().contains("yanit"))
        .unwrap_or(false)
}

fn is_exec(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

pub fn have(prog: &str) -> bool {
    if prog.contains('/') {
        return is_exec(Path::new(prog));
    }
    let path = std::env::var("PATH")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_string());
    path.split(':')
        .filter(|d| !d.is_empty())
        .any(|d| is_exec(&Path::new(d).join(prog)))
}

fn kpkg(args: &[&str]) -> bool {
    Command::new("kpkg")
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Make sure the window manager exists. Returns true if it is available.
pub fn ensure(cfg: &Config) -> bool {
    let ob = util::split_args(&cfg.openbox)
        .first()
        .cloned()
        .unwrap_or_else(|| "openbox".to_string());
    if have(&ob) && (have("urxvt") || !is_kyanite()) {
        return true;
    }
    if !cfg.auto_install || !is_kyanite() {
        klog!("[Desktop] '{}' not found; please install it.", ob);
        return false;
    }
    if !have("kpkg") {
        klog!("[Desktop] '{}' not found and kpkg is not available.", ob);
        return false;
    }

    let pkgs: Vec<&str> = cfg.kpkg_packages.split_whitespace().collect();
    let mut args: Vec<&str> = vec!["add"];
    args.extend(pkgs.iter().copied());
    args.push("--force");

    klog!("[Desktop] '{}' not found: kpkg {}", ob, args.join(" "));
    if !kpkg(&args) {
        klog!("[Desktop] kpkg add failed: running kpkg update and retrying...");
        let _ = kpkg(&["update"]);
        let _ = kpkg(&args);
    }
    let ok = have(&ob);
    if !ok {
        klog!("[Desktop] could not install '{}'.", ob);
    }
    ok
}
