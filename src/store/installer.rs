//! Runs the install recipes of the store in a background thread, without any
//! terminal: the output of every program goes to a log file, the window only
//! shows the step that is running (see `State`).
//!
//! Programs run inside the rootfs: through the launch agent when the desktop
//! is native (`agent::exec`), directly otherwise.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::catalog::{Backend, Entry, Step};
use crate::{agent, apps, util};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    Running {
        step: usize,
        total: usize,
        label: String,
    },
    Done,
    Failed(String),
}

/// State of the installs, by entry id. Shared with the install threads.
pub type Jobs = Arc<Mutex<HashMap<&'static str, State>>>;

/// Called by the install thread whenever the state changes (wakes the UI).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

pub fn new_jobs() -> Jobs {
    Arc::new(Mutex::new(HashMap::new()))
}

pub fn snapshot(jobs: &Jobs) -> HashMap<&'static str, State> {
    jobs.lock().map(|g| g.clone()).unwrap_or_default()
}

pub fn any_running(jobs: &Jobs) -> bool {
    jobs.lock()
        .map(|g| g.values().any(|s| matches!(s, State::Running { .. })))
        .unwrap_or(false)
}

// ------------------------------------------------------------
// The system
// ------------------------------------------------------------

/// Host path of the rootfs when the desktop runs outside of it (see agent.rs).
fn rootfs() -> String {
    std::env::var("KYANITE_ROOTFS")
        .map(|r| r.trim_end_matches('/').to_string())
        .unwrap_or_default()
}

/// Is `prog` installed in the rootfs? (The PATH of a native desktop is the
/// PATH of the phone, so look in the usual folders of the rootfs instead.)
pub fn have_in_rootfs(prog: &str) -> bool {
    let root = rootfs();
    ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]
        .iter()
        .any(|d| Path::new(&format!("{}{}/{}", root, d, prog)).is_file())
}

fn is_kyanite_rootfs() -> bool {
    std::fs::read_to_string(format!("{}/etc/hostname", rootfs()))
        .map(|s| s.to_lowercase().contains("yanit"))
        .unwrap_or(false)
}

/// The package manager to use: kpkg on Kyanite, apt on Debian/Ubuntu images.
pub fn detect_backend() -> Option<Backend> {
    if is_kyanite_rootfs() && have_in_rootfs("kpkg") {
        Some(Backend::Kpkg)
    } else if have_in_rootfs("apt-get") {
        Some(Backend::Apt)
    } else if have_in_rootfs("kpkg") {
        Some(Backend::Kpkg)
    } else {
        None
    }
}

/// Is the entry installed? Its .desktop file is where the menus look for it.
pub fn desktop_file(entry: &Entry) -> Option<String> {
    apps::find_desktop(entry.desktop)
}

/// Upstream version of an installed package ("1:5.3.2-1" -> "5.3.2").
pub fn installed_version(package: &str) -> Option<String> {
    if package.is_empty() {
        return None;
    }
    let root = rootfs();
    if let Ok(s) = std::fs::read_to_string(format!("{}/var/lib/dpkg/status", root)) {
        if let Some(v) = parse_dpkg_status(&s, package) {
            return Some(short_version(&v));
        }
    }
    // kpkg keeps one record per package; use it when it is a plain text file.
    if let Ok(s) = std::fs::read_to_string(format!("{}/var/lib/kpkg/pkgs/{}", root, package)) {
        for l in s.lines() {
            let l = l.trim();
            if l.len() > 8 && l[..8].eq_ignore_ascii_case("version:") {
                return Some(short_version(l[8..].trim()));
            }
        }
    }
    None
}

pub fn parse_dpkg_status(status: &str, package: &str) -> Option<String> {
    for para in status.split("\n\n") {
        let mut is_pkg = false;
        let mut installed = false;
        let mut version = None;
        for l in para.lines() {
            if let Some(v) = l.strip_prefix("Package: ") {
                is_pkg = v.trim() == package;
            } else if let Some(v) = l.strip_prefix("Version: ") {
                version = Some(v.trim().to_string());
            } else if let Some(v) = l.strip_prefix("Status: ") {
                installed = v.trim() == "install ok installed";
            }
        }
        if is_pkg && installed {
            return version;
        }
    }
    None
}

pub fn short_version(v: &str) -> String {
    let v = v.split_once(':').map_or(v, |(_, r)| r);
    let v = v.rsplit_once('-').map_or(v, |(a, _)| a);
    v.to_string()
}

// ------------------------------------------------------------
// Running programs
// ------------------------------------------------------------

/// Last lines of the store log, for the error message.
fn log_tail(lines: usize) -> String {
    let s = std::fs::read_to_string(util::log_path("store")).unwrap_or_default();
    let v: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    let from = v.len().saturating_sub(lines);
    let t = v[from..].join(" | ");
    if t.chars().count() > 240 {
        t.chars().skip(t.chars().count() - 240).collect()
    } else {
        t
    }
}

/// `~/x` and `{home}` -> the home folder.
pub fn expand(s: &str) -> String {
    util::expand_tilde(s).replace("{home}", &util::home())
}

/// Run a program and wait for it. `root`: it needs root (sudo when we are not).
pub fn exec(argv: &[String], root: bool) -> Result<(), String> {
    let mut argv = argv.to_vec();
    if root && util::uid() != 0 && !agent::configured() {
        if !have_in_rootfs("sudo") {
            return Err("This needs root and sudo is not installed".to_string());
        }
        argv.splice(0..0, ["sudo".to_string(), "-n".to_string()]);
    }
    klog!("[Store] run: {}", argv.join(" "));
    let r = match agent::exec(&argv, None) {
        Some(r) => r,
        None => apps::run_wait(&argv, None),
    };
    match r {
        Ok(0) => Ok(()),
        Ok(code) => {
            let tail = log_tail(3);
            Err(format!(
                "{} failed (exit {}){}",
                argv.iter()
                    .find(|a| !a.starts_with('-') && *a != "sudo")
                    .map(|s| s.as_str())
                    .unwrap_or("command"),
                code,
                if tail.is_empty() {
                    String::new()
                } else {
                    format!(": {}", tail)
                }
            ))
        }
        Err(e) => Err(e),
    }
}

fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| expand(s)).collect()
}

fn update(backend: Backend) -> Result<(), String> {
    match backend {
        Backend::Apt => exec(&strs(&["apt-get", "update"]), true),
        Backend::Kpkg => exec(&strs(&["kpkg", "update"]), true),
    }
}

fn install_argv(backend: Backend, pkgs: &[&str]) -> Vec<String> {
    let mut argv: Vec<String> = Vec::new();
    match backend {
        Backend::Apt => {
            argv.extend(strs(&["apt-get", "install", "-y"]));
            argv.extend(pkgs.iter().map(|s| s.to_string()));
        }
        Backend::Kpkg => {
            argv.extend(strs(&["kpkg", "add"]));
            argv.extend(pkgs.iter().map(|s| s.to_string()));
            argv.push("--force".to_string());
        }
    }
    argv
}

fn install(backend: Backend, pkgs: &[&str]) -> Result<(), String> {
    let argv = install_argv(backend, pkgs);
    if exec(&argv, true).is_ok() {
        return Ok(());
    }
    // like deps.rs: a stale package index is the usual reason, refresh and retry once
    let _ = update(backend);
    exec(&argv, true)
}

// ------------------------------------------------------------
// Steps
// ------------------------------------------------------------

/// Append `line` to `path` unless a line of the file is already equal to it.
pub fn append_line(path: &str, line: &str) -> Result<(), String> {
    let path = expand(path);
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    if old.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    let mut new = old;
    if !new.is_empty() && !new.ends_with('\n') {
        new.push('\n');
    }
    new.push_str(line);
    new.push('\n');
    write_file(&path, &new)
}

pub fn write_file(path: &str, content: &str) -> Result<(), String> {
    if let Some(dir) = Path::new(path).parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {}", dir.display(), e))?;
    }
    std::fs::write(path, content).map_err(|e| format!("cannot write {}: {}", path, e))
}

/// URL for this CPU out of a `(arch, url)` list.
pub fn pick_url(urls: &[(&'static str, &'static str)], arch: &str) -> Option<&'static str> {
    urls.iter()
        .find(|(a, _)| *a == arch)
        .or_else(|| urls.iter().find(|(a, _)| *a == "*"))
        .map(|(_, u)| *u)
}

fn run_step(backend: Backend, step: &Step) -> Result<(), String> {
    match step {
        Step::Update => update(backend),
        Step::Install(p) => install(backend, p),
        Step::Run(a) => exec(&strs(a), false),
        Step::RunRoot(a) => exec(&strs(a), true),
        Step::Download { urls, dest } => {
            let url = pick_url(urls, std::env::consts::ARCH)
                .ok_or_else(|| format!("No download for {}", std::env::consts::ARCH))?;
            if !have_in_rootfs("curl") {
                update(backend)?;
                install(backend, &["curl", "ca-certificates"])?;
            }
            let dest = expand(dest);
            if let Some(dir) = Path::new(&dest).parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            exec(
                &[
                    "curl".to_string(),
                    "-fL".to_string(),
                    "--retry".to_string(),
                    "3".to_string(),
                    "-o".to_string(),
                    dest,
                    url.to_string(),
                ],
                false,
            )
        }
        Step::AppendLine { path, line } => append_line(path, line),
        Step::Write {
            path,
            content,
            only_root,
        } => {
            if *only_root && util::uid() != 0 {
                return Ok(());
            }
            write_file(&expand(path), &expand(content))
        }
        Step::Optional(inner) => {
            if let Err(e) = run_step(backend, inner) {
                klog!("[Store] optional step failed (ignored): {}", e);
            }
            Ok(())
        }
        Step::GtkFixup => {
            gtk_fixup(backend);
            Ok(())
        }
    }
}

// ------------------------------------------------------------
// GTK fixup
// ------------------------------------------------------------

/// Packages GTK3 apps need at run time. kpkg installs them but runs no
/// maintainer scripts, so the caches below are never generated.
const GTK_PKGS: &[&str] = &[
    "librsvg2-common",         // SVG loader for gdk-pixbuf
    "libgdk-pixbuf2.0-bin",    // gdk-pixbuf-query-loaders
    "libgtk-3-bin",            // gtk-update-icon-cache
    "libgtk-3-common",         // GSettings schemas of GTK (file chooser, ...)
    "libglib2.0-bin",          // glib-compile-schemas
    "gsettings-desktop-schemas",
    "dconf-gsettings-backend",
    "adwaita-icon-theme",      // fallback icons (image-missing aborts GTK)
    "hicolor-icon-theme",
    "shared-mime-info",
];

/// Run a rootfs program as root; errors are only logged.
fn try_exec(argv: &[&str]) {
    let v: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    if let Err(e) = exec(&v, true) {
        klog!("[Store] gtk-fixup: ignored: {}", e);
    }
}

/// Path (inside the rootfs) of `gdk-pixbuf-query-loaders`: it is not in PATH
/// on Debian, it lives in /usr/lib/<multiarch>/gdk-pixbuf-2.0/.
fn find_pixbuf_query_loaders() -> Option<String> {
    let root = rootfs();
    if have_in_rootfs("gdk-pixbuf-query-loaders") {
        return Some("gdk-pixbuf-query-loaders".to_string());
    }
    let mut dirs = vec!["/usr/lib".to_string()];
    if let Ok(rd) = std::fs::read_dir(format!("{}/usr/lib", root)) {
        for e in rd.flatten() {
            dirs.push(format!("/usr/lib/{}", e.file_name().to_string_lossy()));
        }
    }
    dirs.into_iter()
        .map(|d| format!("{}/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders", d))
        .find(|p| Path::new(&format!("{}{}", root, p)).is_file())
}

/// 32 hex characters, as in /etc/machine-id.
fn new_machine_id() -> String {
    let from_kernel = std::fs::read_to_string("/proc/sys/kernel/random/uuid")
        .map(|s| s.replace('-', "").trim().to_string())
        .unwrap_or_default();
    if from_kernel.len() == 32 {
        return from_kernel;
    }
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:016x}{:016x}", t as u64, (t >> 64) as u64 ^ std::process::id() as u64)
}

/// Make GTK3 apps start in the rootfs. Never fails: a missing package or
/// program is logged and the install goes on.
pub fn gtk_fixup(backend: Backend) {
    let root = rootfs();
    klog!("[Store] gtk-fixup: start");

    // 1. packages: all at once, then one by one (no update/retry per package)
    if exec(&install_argv(backend, GTK_PKGS), true).is_err() {
        klog!("[Store] gtk-fixup: bulk install failed, trying one by one");
        for p in GTK_PKGS {
            if let Err(e) = exec(&install_argv(backend, &[p]), true) {
                klog!("[Store] gtk-fixup: {} skipped: {}", p, e);
            }
        }
    }

    // 2. /etc/machine-id (dbus and GLib want it; dbus-uuidgen not needed)
    let mid = format!("{}/etc/machine-id", root);
    if std::fs::read_to_string(&mid).map(|s| s.trim().is_empty()).unwrap_or(true) {
        if let Err(e) = write_file(&mid, &format!("{}\n", new_machine_id())) {
            klog!("[Store] gtk-fixup: machine-id: {}", e);
        }
    }
    let dbus_id = format!("{}/var/lib/dbus/machine-id", root);
    if !Path::new(&dbus_id).exists() {
        let _ = std::fs::create_dir_all(format!("{}/var/lib/dbus", root));
        let _ = std::os::unix::fs::symlink("/etc/machine-id", &dbus_id);
    }

    // 3. GSettings schemas: without them GLib aborts ("No GSettings schemas are installed")
    if have_in_rootfs("glib-compile-schemas") {
        try_exec(&["glib-compile-schemas", "/usr/share/glib-2.0/schemas"]);
    }

    // 4. gdk-pixbuf loaders cache (PNG/SVG decoding)
    if let Some(q) = find_pixbuf_query_loaders() {
        try_exec(&[q.as_str(), "--update-cache"]);
    }

    // 5. icon caches of every installed theme
    if have_in_rootfs("gtk-update-icon-cache") {
        if let Ok(rd) = std::fs::read_dir(format!("{}/usr/share/icons", root)) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                if e.path().join("index.theme").is_file() {
                    let dir = format!("/usr/share/icons/{}", name);
                    try_exec(&["gtk-update-icon-cache", "-f", "-t", dir.as_str()]);
                }
            }
        }
    }

    // 6. MIME database
    if have_in_rootfs("update-mime-database") {
        try_exec(&["update-mime-database", "/usr/share/mime"]);
    }
    klog!("[Store] gtk-fixup: done");
}

/// Run all the steps of an entry. `progress(step, total, label)` is called
/// before each one.
pub fn run_all(
    entry: &Entry,
    backend: Backend,
    progress: &mut dyn FnMut(usize, usize, String),
) -> Result<(), String> {
    entry.available(Some(backend))?;
    let total = entry.steps.len();
    for (i, step) in entry.steps.iter().enumerate() {
        progress(i, total, step.label());
        run_step(backend, step).map_err(|e| {
            klog!("[Store] {}: step {} failed: {}", entry.id, i + 1, e);
            e
        })?;
    }
    Ok(())
}

/// Install an entry in a background thread.
pub fn start(entry: &'static Entry, backend: Backend, jobs: &Jobs, notify: Notify) {
    {
        let mut g = match jobs.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if matches!(g.get(entry.id), Some(State::Running { .. })) {
            return;
        }
        g.insert(
            entry.id,
            State::Running {
                step: 0,
                total: entry.steps.len(),
                label: "Starting".to_string(),
            },
        );
    }
    notify();
    let jobs = Arc::clone(jobs);
    std::thread::spawn(move || {
        klog!("[Store] installing {} with {}", entry.id, backend.name());
        let j2 = Arc::clone(&jobs);
        let n2 = Arc::clone(&notify);
        let mut progress = move |step: usize, total: usize, label: String| {
            if let Ok(mut g) = j2.lock() {
                g.insert(entry.id, State::Running { step, total, label });
            }
            n2();
        };
        let result = run_all(entry, backend, &mut progress);
        let state = match result {
            Ok(()) => {
                klog!("[Store] {} installed", entry.id);
                State::Done
            }
            Err(e) => State::Failed(e),
        };
        if let Ok(mut g) = jobs.lock() {
            g.insert(entry.id, state);
        }
        notify();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> String {
        let d = format!(
            "{}/kyanite-store-test-{}-{}",
            std::env::temp_dir().display(),
            std::process::id(),
            name
        );
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn append_line_is_idempotent() {
        let d = tmp("append");
        let f = format!("{}/.SciTEUser.properties", d);
        append_line(&f, "code.page=65001").unwrap();
        append_line(&f, "character.set=0").unwrap();
        append_line(&f, "code.page=65001").unwrap();
        append_line(&f, "character.set=0").unwrap();
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "code.page=65001\ncharacter.set=0\n"
        );
    }

    #[test]
    fn append_line_keeps_existing_content() {
        let d = tmp("append2");
        let f = format!("{}/p", d);
        std::fs::write(&f, "font=x").unwrap(); // no trailing newline
        append_line(&f, "code.page=65001").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "font=x\ncode.page=65001\n");
    }

    #[test]
    fn dpkg_status_and_versions() {
        let st = "Package: scite\nStatus: install ok installed\nVersion: 1:5.3.2-1\n\nPackage: other\nStatus: deinstall ok config-files\nVersion: 9\n\nPackage: firefox-esr\nStatus: install ok installed\nVersion: 128.4.0esr-1~deb12u1\n";
        assert_eq!(parse_dpkg_status(st, "scite").as_deref(), Some("1:5.3.2-1"));
        assert_eq!(parse_dpkg_status(st, "other"), None);
        assert_eq!(parse_dpkg_status(st, "missing"), None);
        assert_eq!(short_version("1:5.3.2-1"), "5.3.2");
        assert_eq!(short_version("128.4.0esr-1~deb12u1"), "128.4.0esr");
        assert_eq!(short_version("2.0"), "2.0");
    }

    #[test]
    fn urls_by_arch() {
        let u: &[(&'static str, &'static str)] = &[("x86_64", "a"), ("aarch64", "b"), ("*", "c")];
        assert_eq!(pick_url(u, "aarch64"), Some("b"));
        assert_eq!(pick_url(u, "arm"), Some("c"));
        assert_eq!(pick_url(&[("x86_64", "a")], "aarch64"), None);
    }

    #[test]
    fn catalog_is_consistent() {
        let ids: Vec<_> = super::super::catalog::ENTRIES.iter().map(|e| e.id).collect();
        for (i, a) in ids.iter().enumerate() {
            assert!(!ids[i + 1..].contains(a), "duplicate id {}", a);
        }
        for e in super::super::catalog::ENTRIES {
            assert!(
                super::super::catalog::CATEGORIES[1..].contains(&e.category),
                "{}: unknown category {}",
                e.id,
                e.category
            );
            assert!(e.desktop.ends_with(".desktop"));
            assert!(
                crate::logo::from_png(e.icon, 48).is_some(),
                "{}: icon is not a valid PNG",
                e.id
            );
            assert!(!e.steps.is_empty());
            assert!(!e.backends.is_empty());
        }
    }

    #[test]
    fn scite_recipe_matches_the_requested_commands() {
        use super::super::catalog::{Step, ENTRIES};
        let e = ENTRIES.iter().find(|e| e.id == "scite").unwrap();
        let mut pkgs: Vec<&str> = Vec::new();
        let mut mime = false;
        let mut lines: Vec<&str> = Vec::new();
        for s in e.steps {
            match s {
                Step::Install(p) => pkgs.extend(p.iter().copied()),
                Step::Run(a) if a.first() == Some(&"xdg-mime") => {
                    assert_eq!(
                        *a,
                        &["xdg-mime", "default", "SciTE.desktop", "text/plain", "inode/x-empty"]
                    );
                    mime = true;
                }
                Step::AppendLine { path, line } => {
                    assert_eq!(*path, "~/.SciTEUser.properties");
                    lines.push(line);
                }
                _ => {}
            }
        }
        assert_eq!(pkgs, ["mawk", "scite", "xdg-utils"]);
        assert!(mime);
        assert_eq!(lines, ["code.page=65001", "character.set=0"]);
    }

    #[test]
    fn optional_step_never_fails_the_install() {
        use super::super::catalog::{Entry, Step};
        static E: Entry = Entry {
            id: "t2",
            icon: &[],
            name: "t2",
            summary: "",
            category: "Internet",
            desktop: "t.desktop",
            package: "",
            version_hint: "",
            backends: &[Backend::Apt, Backend::Kpkg],
            arches: &[],
            steps: &[
                Step::Run(&["true"]),
                Step::Optional(&Step::Run(&["false"])),
                Step::Optional(&Step::Run(&["/nonexistent/prog"])),
                Step::Run(&["true"]),
            ],
        };
        let mut seen = Vec::new();
        let r = run_all(&E, Backend::Apt, &mut |i, n, _| seen.push((i, n)));
        assert!(r.is_ok(), "{:?}", r);
        assert_eq!(seen.len(), 4);
    }

    #[test]
    fn machine_id_has_32_hex_chars() {
        let id = new_machine_id();
        assert_eq!(id.len(), 32, "{}", id);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn gimp_and_geany_run_the_gtk_fixup() {
        use super::super::catalog::{Step, ENTRIES};
        for id in ["gimp", "geany"] {
            let e = ENTRIES.iter().find(|e| e.id == id).unwrap();
            assert!(e.steps.iter().any(|s| matches!(s, Step::GtkFixup)), "{}", id);
        }
    }

    #[test]
    fn exec_reports_exit_codes() {
        assert!(exec(&["true".to_string()], false).is_ok());
        let e = exec(&["false".to_string()], false).unwrap_err();
        assert!(e.contains("exit 1"), "{}", e);
        assert!(exec(&["/nonexistent/prog".to_string()], false).is_err());
    }

    #[test]
    fn run_all_stops_at_the_first_failure() {
        use super::super::catalog::{Entry, Step};
        static E: Entry = Entry {
            id: "t",
            icon: &[],
            name: "t",
            summary: "",
            category: "Internet",
            desktop: "t.desktop",
            package: "",
            version_hint: "",
            backends: &[Backend::Apt, Backend::Kpkg],
            arches: &[],
            steps: &[
                Step::Run(&["true"]),
                Step::Run(&["false"]),
                Step::Run(&["true"]),
            ],
        };
        let mut seen = Vec::new();
        let r = run_all(&E, Backend::Apt, &mut |i, n, _| seen.push((i, n)));
        assert!(r.is_err());
        assert_eq!(seen, [(0, 3), (1, 3)]);
    }

    #[test]
    fn availability() {
        use super::super::catalog::ENTRIES;
        let chrome = ENTRIES.iter().find(|e| e.id == "chrome").unwrap();
        assert!(chrome.available(Some(Backend::Kpkg)).is_err());
        assert!(chrome.available(None).is_err());
        let ff = ENTRIES.iter().find(|e| e.id == "firefox-esr").unwrap();
        assert!(ff.available(Some(Backend::Kpkg)).is_ok());
    }
}
