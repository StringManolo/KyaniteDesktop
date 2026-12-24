//! Runs the install recipes of the store in a background thread, without any
//! terminal: the output of every program goes to a log file, the window only
//! shows the step that is running (see `State`).
//!
//! Programs run inside the rootfs: through the launch agent when the desktop
//! is native (`agent::exec`), directly otherwise.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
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
pub fn rootfs() -> String {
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
    // kpkg: <name>/info is the index line, tab separated: name, version, ...
    let info = std::fs::read_to_string(format!("{}/var/lib/kpkg/pkgs/{}/info", root, package)).ok()?;
    info.lines().next()?.split('\t').nth(1).map(short_version)
}

// ------------------------------------------------------------
// Versions of the apps that are not packages
// ------------------------------------------------------------

fn marker(id: &str) -> String {
    format!("{}/.local/share/kyanite-store/versions/{}", util::home(), id)
}

/// Version recorded when the store installed the app.
pub fn recorded_version(id: &str) -> Option<String> {
    let s = std::fs::read_to_string(marker(id)).ok()?;
    Some(s.trim().to_string()).filter(|v| !v.is_empty())
}

/// Is an installed app older than the recipe? Packages are the business of the
/// package manager, and "latest" downloads cannot be compared without network.
pub fn is_outdated(entry: &Entry, recorded: Option<&str>) -> bool {
    entry.package.is_empty() && entry.version_hint != "latest" && recorded != Some(entry.version_hint)
}

/// The tag in the headers of `.../releases/latest`, which redirects to
/// `.../releases/tag/<tag>`. (The API would work too, but it limits requests
/// by IP address and phones often share one.)
pub fn parse_tag(headers: &str) -> Option<String> {
    let line = headers.lines().find(|l| l.to_ascii_lowercase().starts_with("location:"))?;
    let tag = line.split_once("/releases/tag/")?.1.trim();
    let safe = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    Some(tag.to_string()).filter(|t| !t.is_empty() && t.chars().all(safe))
}

fn curl(url: &str, dest: &str) -> Result<(), String> {
    exec(&strs(&["curl", "-fsSL", "--retry", "3", "-o", dest, url]), false)
}

fn github_release(repo: &str, name: &str, suffix: &str, into: &str) -> Result<(), String> {
    let cache = expand("~/.cache/kyanite-store");
    std::fs::create_dir_all(&cache).map_err(|e| format!("cannot create {}: {}", cache, e))?;
    let head = format!("{}/{}-release.txt", cache, name);
    let latest = format!("https://github.com/{}/releases/latest", repo);
    exec(&strs(&["curl", "-fsSI", "--retry", "3", "-o", &head, &latest]), false)?;
    let text = std::fs::read_to_string(&head).map_err(|e| format!("cannot read {}: {}", head, e))?;
    let _ = std::fs::remove_file(&head);
    let tag = parse_tag(&text).ok_or_else(|| format!("No release found in {}", repo))?;
    let dir = expand(into);
    if recorded_version(name).as_deref() == Some(tag.as_str()) && Path::new(&dir).join(name).is_file() {
        return Ok(());
    }
    let file = format!("{}-{}-{}.tar.gz", name, tag, suffix);
    let tar = format!("{}/{}", cache, file);
    if let Err(e) = curl(&format!("https://github.com/{}/releases/download/{}/{}", repo, tag, file), &tar) {
        let _ = std::fs::remove_file(&tar);
        return Err(e);
    }
    exec(&strs(&["mkdir", "-p", &dir]), false)?;
    // the running program cannot be overwritten, but it can be unlinked
    let _ = std::fs::remove_file(Path::new(&dir).join(name));
    exec(&strs(&["tar", "-xzf", &tar, "-C", &dir, "--strip-components=1"]), false)?;
    let _ = std::fs::remove_file(&tar);
    write_file(&marker(name), &tag)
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

/// `{home}` in a written file: programs run inside the rootfs, so they need the
/// guest path; `Icon=` is read by the desktop, outside of it (host path).
fn expand_content(s: &str) -> String {
    let host = util::home();
    let guest = agent::to_guest(&host);
    s.split_inclusive('\n')
        .map(|l| l.replace("{home}", if l.starts_with("Icon=") { &host } else { &guest }))
        .collect()
}

thread_local! {
    /// The cancel switch of the job this thread is running.
    static CANCEL: std::cell::RefCell<Option<Arc<AtomicBool>>> = Default::default();
}

/// Cancel switches of the running jobs.
static SWITCHES: Mutex<Vec<(&str, Arc<AtomicBool>)>> = Mutex::new(Vec::new());

pub const CANCELLED: &str = "Cancelled";

fn cancelled() -> bool {
    CANCEL.with(|c| c.borrow().as_ref().map_or(false, |f| f.load(Ordering::SeqCst)))
}

/// Stop the install of `id` (waiting or running).
pub fn cancel(id: &str) {
    if let Ok(g) = SWITCHES.lock() {
        for (_, f) in g.iter().filter(|(i, _)| *i == id) {
            f.store(true, Ordering::SeqCst);
        }
    }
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
    if cancelled() {
        return Err(CANCELLED.to_string());
    }
    let r = match agent::exec(&argv, None, &cancelled) {
        Some(r) => r,
        None => apps::run_cancellable(&argv, None, &cancelled),
    };
    if cancelled() {
        return Err(CANCELLED.to_string());
    }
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
                if cancelled() {
                    return Err(CANCELLED.to_string());
                }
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
        Step::GithubRelease { repo, name, suffixes, into } => {
            let suffix = pick_url(suffixes, std::env::consts::ARCH)
                .ok_or_else(|| format!("No download for {}", std::env::consts::ARCH))?;
            github_release(repo, name, suffix, into)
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
            write_file(&expand(path), &expand_content(content))
        }
        Step::Optional(inner) => {
            if let Err(e) = run_step(backend, inner, note) {
                klog!("[Store] optional step failed (ignored): {}", e);
            }
            Ok(())
        }
        Step::On(only, inner) => {
            if *only == backend {
                run_step(backend, inner, note)
            } else {
                Ok(())
            }
        }
        Step::GtkFixup => {
            gtk_fixup(backend);
            Ok(())
        }
        Step::Widevine => widevine(backend, note),
    }
}

// ------------------------------------------------------------
// Widevine
// ------------------------------------------------------------

/// Where Chromium looks for the Widevine CDM (inside the rootfs).
const WIDEVINE_DIR: &str = "/usr/lib/chromium/WidevineCdm";
/// Component id of Widevine in Google's update service.
const WIDEVINE_APPID: &str = "oimompecagnajdejgnnjijobebaeigek";

/// Value after `"key":"` in a JSON text (first occurrence at or after `from`).
fn json_str(text: &str, key: &str, from: usize) -> Option<(String, usize)> {
    let pat = format!("\"{}\":\"", key);
    let start = text[from..].find(&pat)? + from + pat.len();
    let end = text[start..].find('"')? + start;
    Some((text[start..end].replace("\\u0026", "&").replace("\\/", "/"), end))
}

/// Download URL of the component out of the answer of the update server:
/// `codebase` + package `name`.
pub fn parse_component_url(resp: &str) -> Option<String> {
    let (base, _) = json_str(resp, "codebase", 0)?;
    // the order of `urls` and `manifest` is not fixed: look at every "name"
    let mut from = 0;
    while let Some((name, end)) = json_str(resp, "name", from) {
        if name.contains(".crx") {
            if !base.starts_with("https://") {
                return None;
            }
            return Some(format!("{}{}", base, name));
        }
        from = end;
    }
    None
}

/// Ask Google's update service for the current Widevine component of this CPU
/// and unpack it into `WIDEVINE_DIR`. The CRX file names include a hash and
/// Google removes the old ones, so a fixed URL ends up as a 404.
fn widevine(backend: Backend, note: &mut dyn FnMut(bool)) -> Result<(), String> {
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        a => return Err(format!("Widevine is not available for {}", a)),
    };
    for prog in ["curl", "unzip"] {
        if !have_in_rootfs(prog) {
            update(backend, note)?;
            install(backend, &["curl", "ca-certificates", "unzip"], note)?;
            break;
        }
    }
    let dir = expand("~/.cache/kyanite-store");
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {}", dir, e))?;
    let (req, resp, crx) = (
        format!("{}/widevine-req.json", dir),
        format!("{}/widevine-resp.json", dir),
        format!("{}/widevine.crx3", dir),
    );
    write_file(
        &req,
        &format!(
            "{{\"request\":{{\"@os\":\"linux\",\"@updater\":\"chromium\",\"acceptformat\":\"crx3\",\"app\":[{{\"appid\":\"{}\",\"version\":\"0.0.0.0\",\"updatecheck\":{{}}}}],\"arch\":\"{}\",\"dedup\":\"cr\",\"hw\":{{\"physmemory\":8}},\"os\":{{\"arch\":\"{}\",\"platform\":\"Linux\",\"version\":\"6.0\"}},\"prodversion\":\"140.0.0.0\",\"protocol\":\"3.1\",\"updaterversion\":\"140.0.0.0\"}}}}",
            WIDEVINE_APPID, arch, arch
        ),
    )?;
    let result = (|| {
        exec(
            &strs(&[
                "curl", "-fsSL", "--retry", "3", "-X", "POST",
                "-H", "Content-Type: application/json",
                "--data", &format!("@{}", req),
                "-o", &resp,
                "https://update.googleapis.com/service/update2/json",
            ]),
            false,
        )?;
        let text = std::fs::read_to_string(&resp).map_err(|e| format!("cannot read {}: {}", resp, e))?;
        let url = parse_component_url(&text)
            .ok_or_else(|| "Google has no Widevine component for this CPU".to_string())?;
        klog!("[Store] widevine: {}", url);
        exec(&strs(&["curl", "-fsSL", "--retry", "3", "-o", &crx, &url]), false)?;
        exec(&strs(&["mkdir", "-p", WIDEVINE_DIR]), true)?;
        // unzip exits with 1 (warning) because of the CRX header before the
        // zip data, the files are extracted anyway: check the result instead
        let _ = exec(&strs(&["unzip", "-o", "-q", &crx, "-d", WIDEVINE_DIR]), true);
        let lib = format!(
            "{}{}/_platform_specific/linux_{}/libwidevinecdm.so",
            rootfs(), WIDEVINE_DIR, arch
        );
        if Path::new(&lib).is_file() {
            Ok(())
        } else {
            Err("Widevine was downloaded but libwidevinecdm.so was not unpacked".to_string())
        }
    })();
    for f in [&req, &resp, &crx] {
        let _ = std::fs::remove_file(f);
    }
    result
}

// ------------------------------------------------------------
// GTK fixup
// ------------------------------------------------------------

/// Packages GTK3 apps need at run time. kpkg installs them but runs no
/// maintainer scripts, so the caches below are never generated.
pub const GTK_PKGS: &[&str] = &[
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

/// `glib-compile-schemas`: in PATH or only in /usr/lib/<multiarch>/glib-2.0/.
fn find_compile_schemas() -> Option<String> {
    if have_in_rootfs("glib-compile-schemas") {
        return Some("glib-compile-schemas".to_string());
    }
    let root = rootfs();
    std::fs::read_dir(format!("{}/usr/lib", root))
        .ok()?
        .flatten()
        .map(|e| {
            format!(
                "/usr/lib/{}/glib-2.0/glib-compile-schemas",
                e.file_name().to_string_lossy()
            )
        })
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
    if let Some(c) = find_compile_schemas() {
        try_exec(&[c.as_str(), "/usr/share/glib-2.0/schemas"]);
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
        if cancelled() {
            return Err(CANCELLED.to_string());
        }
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
    let switch = Arc::new(AtomicBool::new(false));
    if let Ok(mut g) = SWITCHES.lock() {
        g.retain(|(i, _)| *i != entry.id);
        g.push((entry.id, Arc::clone(&switch)));
    }
    std::thread::spawn(move || {
        CANCEL.with(|c| *c.borrow_mut() = Some(Arc::clone(&switch)));
        let set = |st: State| {
            if let Ok(mut g) = jobs.lock() {
                g.insert(entry.id, st);
            }
            notify();
        };
        // wait for our turn (and stay cancellable meanwhile)
        let mut told = false;
        let _turn = loop {
            match QUEUE.try_lock() {
                Ok(g) => break g,
                Err(std::sync::TryLockError::Poisoned(p)) => break p.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
            if cancelled() {
                return set(State::Done);
            }
            if !told {
                set(State::Waiting("Waiting for other installs to finish".to_string()));
                told = true;
            }
            std::thread::sleep(Duration::from_millis(150));
        };
        // an app that was not there before is cleaned up if the install is cancelled
        let fresh = mode == Mode::Install && desktop_file(entry).is_none();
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
                if mode == Mode::Uninstall {
                    let _ = std::fs::remove_file(marker(entry.id));
                } else if entry.package.is_empty() && entry.version_hint != "latest" {
                    let _ = write_file(&marker(entry.id), entry.version_hint);
                }
                set(State::Done)
            }
            Err(_) if cancelled() => {
                klog!("[Store] {} cancelled", entry.id);
                CANCEL.with(|c| *c.borrow_mut() = None);
                // remove half downloaded files
                for step in entry.steps {
                    if let Step::Download { dest, .. } = step {
                        if dest.contains("/.cache/") {
                            let _ = std::fs::remove_file(expand(dest));
                        }
                    }
                }
                if fresh {
                    for step in entry.uninstall {
                        if let Step::RemovePath(_) = step {
                            let _ = run_step(backend, step, &mut |_| {});
                        }
                    }
                }
                // a stopped dpkg needs this before it works again
                if backend == Backend::Apt {
                    let _ = exec(&strs(&["dpkg", "--configure", "-a"]), true);
                }
                set(State::Done)
            }
            Err(e) => set(State::Failed(e)),
        }
    });
}

/// Job id of "Update all" (the package manager part).
pub const SYSTEM_UPDATE: &str = "system-update";

/// Refresh the lists and upgrade every package (on Kyanite, the base system too).
pub fn start_system_update(backend: Backend, jobs: &Jobs, notify: Notify) {
    {
        let mut g = match jobs.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if g.get(SYSTEM_UPDATE).map_or(false, is_active) {
            return;
        }
        g.insert(SYSTEM_UPDATE, State::Waiting("Waiting to update".to_string()));
    }
    notify();
    let jobs = Arc::clone(jobs);
    std::thread::spawn(move || {
        let set = |st: State| {
            if let Ok(mut g) = jobs.lock() {
                g.insert(SYSTEM_UPDATE, st);
            }
            notify();
        };
        let _turn = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        let busy = |waiting: bool| {
            if waiting {
                set(State::Waiting("Waiting for the package manager".to_string()));
            }
        };
        let mut note = busy;
        set(State::Running { step: 0, total: 2, label: "Updating lists".to_string() });
        let result = update(backend, &mut note).and_then(|()| {
            set(State::Running { step: 1, total: 2, label: "Upgrading packages".to_string() });
            let argv: &[&str] = match backend {
                Backend::Apt => &["apt-get", "upgrade", "-y"],
                Backend::Kpkg => &["kpkg", "upgrade"],
            };
            pm(strs(argv), &mut note)
        });
        match result {
            Ok(()) => set(State::Done),
            Err(e) => {
                klog!("[Store] system update failed: {}", e);
                set(State::Failed(e))
            }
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
    fn release_tags_and_outdated_apps() {
        let h = "HTTP/2 302\r\nlocation: https://github.com/a/b/releases/tag/v0.0.2\r\n\r\n";
        assert_eq!(parse_tag(h).as_deref(), Some("v0.0.2"));
        assert_eq!(parse_tag("Location: https://github.com/a/b/releases/tag/x%20y\r\n"), None);
        assert_eq!(parse_tag("location: https://github.com/a/b/releases\r\n"), None);
        let e = |id| super::super::catalog::ENTRIES.iter().find(|e| e.id == id).unwrap();
        assert!(is_outdated(e("zap"), None));
        assert!(!is_outdated(e("zap"), Some("2.17.1")));
        assert!(!is_outdated(e("scite"), None));
        assert!(!is_outdated(e("kyanite-browser"), Some("v0.0.1")));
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
    fn widevine_url_from_update_response() {
        let r = ")]}'\n{\"response\":{\"app\":[{\"appid\":\"x\",\"updatecheck\":{\"manifest\":{\"packages\":{\"package\":[{\"name\":\"f_1.crx3\"}]},\"version\":\"4.10\"},\"status\":\"ok\",\"urls\":{\"url\":[{\"codebase\":\"https://dl.google.com/release2/chrome_component/abc/\"}]}}}]}}";
        assert_eq!(
            parse_component_url(r).as_deref(),
            Some("https://dl.google.com/release2/chrome_component/abc/f_1.crx3")
        );
        assert_eq!(parse_component_url("{\"status\":\"noupdate\"}"), None);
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
            "evince",
            "xarchiver",
            "ristretto",
            "mpv",
            "sqlitebrowser",
            "filezilla",
            "wireshark",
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
