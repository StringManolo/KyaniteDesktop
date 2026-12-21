//! Runs the install recipes of the store in a background thread, without any
//! terminal: the output of every program goes to a log file, the window only
//! shows the step that is running (see `State`).
//!
//! Programs run inside the rootfs: through the launch agent when the desktop
//! is native (`agent::exec`), directly otherwise.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::catalog::{Backend, Entry, Step};
use crate::{agent, apps, util};

#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// Queued behind another install, or the package manager is busy.
    Waiting(String),
    Running {
        step: usize,
        total: usize,
        label: String,
    },
    Done,
    Failed(String),
}

/// What the thread of an install tells the window.
pub enum Progress {
    Step(usize, usize, String),
    Waiting(String),
}

/// Install or remove.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Install,
    Uninstall,
}

/// Only one package operation runs at a time (kpkg and apt refuse parallel
/// ones: they hold a lock). The others wait here, in order of arrival.
static QUEUE: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

/// Is any install running or waiting? (the spinner has to keep turning)
pub fn any_running(jobs: &Jobs) -> bool {
    jobs.lock()
        .map(|g| g.values().any(is_active))
        .unwrap_or(false)
}

pub fn is_active(s: &State) -> bool {
    matches!(s, State::Running { .. } | State::Waiting(_))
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
        Ok((0, _)) => Ok(()),
        Ok((code, tail)) => Err(format!(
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
        )),
        Err(e) => Err(e),
    }
}

/// Does this error say that another package manager holds the lock?
pub fn is_busy(msg: &str) -> bool {
    let m = msg.to_lowercase();
    [
        "another kpkg operation",
        "cannot acquire lock",
        "could not get lock",
        "unable to acquire the dpkg frontend lock",
        "unable to lock",
        "is another process using it",
    ]
    .iter()
    .any(|p| m.contains(p))
}

/// Call `f` again (every `delay`, at most `tries` times) while it fails
/// because the package manager is busy. `note(true)` is called before each
/// wait and `note(false)` before each new attempt.
pub fn retry_busy<F>(
    mut f: F,
    note: &mut dyn FnMut(bool),
    tries: u32,
    delay: Duration,
) -> Result<(), String>
where
    F: FnMut() -> Result<(), String>,
{
    let mut n = 0;
    loop {
        match f() {
            Err(e) if is_busy(&e) && n < tries => {
                n += 1;
                note(true);
                std::thread::sleep(delay);
                note(false);
            }
            Err(e) if is_busy(&e) => {
                return Err(format!("The package manager stayed busy for too long: {}", e))
            }
            r => return r,
        }
    }
}

const BUSY_TRIES: u32 = 200;
const BUSY_DELAY: Duration = Duration::from_secs(3);

fn strs(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| expand(s)).collect()
}

fn pm(argv: Vec<String>, note: &mut dyn FnMut(bool)) -> Result<(), String> {
    retry_busy(|| exec(&argv, true), note, BUSY_TRIES, BUSY_DELAY)
}

fn update(backend: Backend, note: &mut dyn FnMut(bool)) -> Result<(), String> {
    match backend {
        Backend::Apt => pm(strs(&["apt-get", "update"]), note),
        Backend::Kpkg => pm(strs(&["kpkg", "update"]), note),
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

fn install(backend: Backend, pkgs: &[&str], note: &mut dyn FnMut(bool)) -> Result<(), String> {
    let argv = install_argv(backend, pkgs);
    if pm(argv.clone(), note).is_ok() {
        return Ok(());
    }
    // like deps.rs: a stale package index is the usual reason, refresh and retry once
    let _ = update(backend, note);
    pm(argv, note)
}

fn remove(backend: Backend, pkgs: &[&str], note: &mut dyn FnMut(bool)) -> Result<(), String> {
    let mut argv: Vec<String> = Vec::new();
    match backend {
        Backend::Apt => argv.extend(strs(&["apt-get", "remove", "-y"])),
        Backend::Kpkg => argv.extend(strs(&["kpkg", "del"])),
    }
    argv.extend(pkgs.iter().map(|s| s.to_string()));
    pm(argv, note)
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

/// Delete `path` (`~/...`) if it is inside `home`. Anything else is refused,
/// so that a wrong recipe can never remove more than the user's own files.
pub fn remove_path_in(home: &str, path: &str) -> Result<(), String> {
    let home = home.trim_end_matches('/');
    let full = match path.strip_prefix("~/") {
        Some(rest) => format!("{}/{}", home, rest),
        None => return Err(format!("refusing to remove {}", path)),
    };
    let rel = &full[home.len() + 1..];
    if home.is_empty()
        || rel.is_empty()
        || rel.split('/').any(|c| c == ".." || c == ".")
    {
        return Err(format!("refusing to remove {}", path));
    }
    let p = Path::new(&full);
    match std::fs::symlink_metadata(p) {
        Err(_) => Ok(()), // already gone
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p).map_err(|e| format!("cannot remove {}: {}", full, e)),
        Ok(_) => std::fs::remove_file(p).map_err(|e| format!("cannot remove {}: {}", full, e)),
    }
}

/// URL for this CPU out of a `(arch, url)` list.
pub fn pick_url(urls: &[(&'static str, &'static str)], arch: &str) -> Option<&'static str> {
    urls.iter()
        .find(|(a, _)| *a == arch)
        .or_else(|| urls.iter().find(|(a, _)| *a == "*"))
        .map(|(_, u)| *u)
}

fn run_step(backend: Backend, step: &Step, note: &mut dyn FnMut(bool)) -> Result<(), String> {
    match step {
        Step::Update => update(backend, note),
        Step::Install(p) => install(backend, p, note),
        Step::Remove(p) => remove(backend, p, note),
        Step::RemovePath(p) => remove_path_in(&util::home(), p),
        Step::Run(a) => exec(&strs(a), false),
        Step::RunRoot(a) => pm(strs(a), note),
        Step::Download { urls, dest } => {
            let url = pick_url(urls, std::env::consts::ARCH)
                .ok_or_else(|| format!("No download for {}", std::env::consts::ARCH))?;
            if !have_in_rootfs("curl") {
                update(backend, note)?;
                install(backend, &["curl", "ca-certificates"], note)?;
            }
            let dest = expand(dest);
            if let Some(dir) = Path::new(&dest).parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            exec(
                &[
                    "curl".to_string(),
                    "-fsSL".to_string(),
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
            // With an agent the desktop is outside proot (its uid is the one of
            // the Android app) and the programs run inside it as root.
            if *only_root && util::uid() != 0 && !agent::configured() {
                return Ok(());
            }
            write_file(&expand(path), &expand(content))
        }
        Step::Optional(inner) => {
            if let Err(e) = run_step(backend, inner, note) {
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
    "fontconfig",              // fc-cache
    "fontconfig-config",       // /etc/fonts
    "fonts-dejavu-core",       // at least one usable font (Firefox tabs)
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
    // 7. font cache
    if have_in_rootfs("fc-cache") {
        try_exec(&["fc-cache", "-f"]);
    }
    klog!("[Store] gtk-fixup: done");
}

/// Run `steps` in order, stopping at the first failure. `progress` is called
/// before each step and whenever the package manager makes us wait.
pub fn run_steps(
    entry: &Entry,
    steps: &[Step],
    backend: Backend,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), String> {
    let total = steps.len();
    for (i, step) in steps.iter().enumerate() {
        let label = step.label();
        progress(Progress::Step(i, total, label.clone()));
        let mut note = |waiting: bool| {
            if waiting {
                progress(Progress::Waiting(
                    "Waiting for another package operation to finish".to_string(),
                ));
            } else {
                progress(Progress::Step(i, total, label.clone()));
            }
        };
        run_step(backend, step, &mut note).map_err(|e| {
            klog!("[Store] {}: step {} failed: {}", entry.id, i + 1, e);
            e
        })?;
    }
    Ok(())
}

/// Install an entry (all the steps of its recipe).
pub fn run_all(
    entry: &Entry,
    backend: Backend,
    progress: &mut dyn FnMut(Progress),
) -> Result<(), String> {
    entry.available(Some(backend))?;
    run_steps(entry, entry.steps, backend, progress)
}

/// Install or remove an entry in a background thread. If another one is in
/// progress it waits for its turn (state `Waiting`).
pub fn start(entry: &'static Entry, backend: Backend, mode: Mode, jobs: &Jobs, notify: Notify) {
    {
        let mut g = match jobs.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if g.get(entry.id).map_or(false, is_active) {
            return;
        }
        g.insert(entry.id, State::Waiting("Starting".to_string()));
    }
    notify();
    let jobs = Arc::clone(jobs);
    std::thread::spawn(move || {
        let set = |st: State| {
            if let Ok(mut g) = jobs.lock() {
                g.insert(entry.id, st);
            }
            notify();
        };
        // wait for our turn
        let _turn = match QUEUE.try_lock() {
            Ok(g) => g,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => {
                set(State::Waiting("Waiting for other installs to finish".to_string()));
                QUEUE.lock().unwrap_or_else(|e| e.into_inner())
            }
        };
        klog!(
            "[Store] {} {} with {}",
            if mode == Mode::Install { "installing" } else { "removing" },
            entry.id,
            backend.name()
        );
        let steps = if mode == Mode::Install { entry.steps } else { entry.uninstall };
        let mut progress = |p: Progress| {
            set(match p {
                Progress::Step(step, total, label) => State::Running { step, total, label },
                Progress::Waiting(m) => State::Waiting(m),
            })
        };
        progress(Progress::Step(0, steps.len(), "Starting".to_string()));
        let result = if mode == Mode::Install {
            run_all(entry, backend, &mut progress)
        } else {
            run_steps(entry, steps, backend, &mut progress)
        };
        match result {
            Ok(()) => {
                klog!("[Store] {} done", entry.id);
                set(State::Done)
            }
            Err(e) => set(State::Failed(e)),
        }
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
            uninstall: &[],
        };
        let mut seen = Vec::new();
        let r = run_all(&E, Backend::Apt, &mut |p| {
            if let Progress::Step(i, n, _) = p {
                seen.push((i, n))
            }
        });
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
    fn gtk_apps_run_the_gtk_fixup() {
        use super::super::catalog::{Step, ENTRIES};
        for id in [
            "scite",
            "firefox-esr",
            "chromium",
            "chrome",
            "thunderbird",
            "geany",
            "libreoffice",
            "gimp",
        ] {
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
            uninstall: &[],
        };
        let mut seen = Vec::new();
        let r = run_all(&E, Backend::Apt, &mut |p| {
            if let Progress::Step(i, n, _) = p {
                seen.push((i, n))
            }
        });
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

    #[test]
    fn busy_detection_matches_kpkg_and_apt_messages() {
        assert!(is_busy("kpkg failed (exit 1): cannot acquire lock /var/lib/kpkg/lock: another kpkg operation may be running (Resource temporarily unavailable)"));
        assert!(is_busy("E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 12"));
        assert!(!is_busy("kpkg failed (exit 1): package scite not found"));
        assert!(!is_busy(""));
    }

    #[test]
    fn retry_busy_waits_then_succeeds() {
        let mut calls = 0;
        let mut notes: Vec<bool> = Vec::new();
        let r = retry_busy(
            || {
                calls += 1;
                if calls < 3 {
                    Err("cannot acquire lock x: another kpkg operation may be running".to_string())
                } else {
                    Ok(())
                }
            },
            &mut |w| notes.push(w),
            10,
            Duration::from_millis(1),
        );
        assert!(r.is_ok());
        assert_eq!(calls, 3);
        assert_eq!(notes, [true, false, true, false]);
    }

    #[test]
    fn retry_busy_does_not_retry_other_errors_and_gives_up() {
        let mut calls = 0;
        let r = retry_busy(
            || {
                calls += 1;
                Err("kpkg failed (exit 1): no such package".to_string())
            },
            &mut |_| {},
            10,
            Duration::from_millis(1),
        );
        assert!(r.is_err());
        assert_eq!(calls, 1);
        let mut calls = 0;
        let r = retry_busy(
            || {
                calls += 1;
                Err("another kpkg operation may be running".to_string())
            },
            &mut |_| {},
            3,
            Duration::from_millis(1),
        );
        assert_eq!(calls, 4);
        assert!(r.unwrap_err().contains("too long"));
    }

    #[test]
    fn remove_path_is_confined_to_home() {
        let home = tmp("rm");
        std::fs::create_dir_all(format!("{}/BurpSuite/sub", home)).unwrap();
        std::fs::write(format!("{}/BurpSuite/sub/f", home), "x").unwrap();
        std::fs::write(format!("{}/keep", home), "x").unwrap();
        assert!(remove_path_in(&home, "~/BurpSuite").is_ok());
        assert!(!Path::new(&format!("{}/BurpSuite", home)).exists());
        assert!(remove_path_in(&home, "~/BurpSuite").is_ok()); // already gone
        for bad in ["/etc/passwd", "~/", "~", "~/../x", "~/a/../../x", "relative", "~/."] {
            assert!(remove_path_in(&home, bad).is_err(), "{}", bad);
        }
        assert!(Path::new(&format!("{}/keep", home)).exists());
    }

    #[test]
    fn installs_run_one_at_a_time_in_order() {
        use super::super::catalog::Entry;
        static A: Entry = Entry {
            id: "qa",
            icon: &[],
            name: "a",
            summary: "",
            category: "Internet",
            desktop: "a.desktop",
            package: "",
            version_hint: "",
            backends: &[Backend::Apt, Backend::Kpkg],
            arches: &[],
            steps: &[Step::Run(&["sleep", "0.4"])],
            uninstall: &[Step::Run(&["true"])],
        };
        static B: Entry = Entry {
            id: "qb",
            icon: &[],
            name: "b",
            summary: "",
            category: "Internet",
            desktop: "b.desktop",
            package: "",
            version_hint: "",
            backends: &[Backend::Apt, Backend::Kpkg],
            arches: &[],
            steps: &[Step::Run(&["true"])],
            uninstall: &[Step::Run(&["true"])],
        };
        let jobs = new_jobs();
        let n: Notify = Arc::new(|| {});
        start(&A, Backend::Apt, Mode::Install, &jobs, Arc::clone(&n));
        std::thread::sleep(Duration::from_millis(100));
        start(&B, Backend::Apt, Mode::Install, &jobs, Arc::clone(&n));
        std::thread::sleep(Duration::from_millis(100));
        let snap = snapshot(&jobs);
        assert!(matches!(snap.get("qa"), Some(State::Running { .. })), "{:?}", snap);
        assert!(matches!(snap.get("qb"), Some(State::Waiting(m)) if m.contains("Waiting for other installs")), "{:?}", snap);
        // the same one cannot be started twice
        start(&B, Backend::Apt, Mode::Install, &jobs, Arc::clone(&n));
        for _ in 0..100 {
            if !any_running(&jobs) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let snap = snapshot(&jobs);
        assert_eq!(snap.get("qa"), Some(&State::Done));
        assert_eq!(snap.get("qb"), Some(&State::Done));
        // uninstall uses the other recipe
        start(&A, Backend::Apt, Mode::Uninstall, &jobs, n);
        for _ in 0..100 {
            if !any_running(&jobs) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(snapshot(&jobs).get("qa"), Some(&State::Done));
    }

    #[test]
    fn output_tail_is_reported_in_errors() {
        let e = exec(&["sh".to_string(), "-c".to_string(), "echo oops-from-test >&2; exit 3".to_string()], false).unwrap_err();
        assert!(e.contains("exit 3") && e.contains("oops-from-test"), "{}", e);
    }
}
