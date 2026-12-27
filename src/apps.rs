//! .desktop entries, command-line cleanup and process spawning.
//! No shell is involved anywhere (in Kyanite /bin/sh is not a shell).

use std::collections::HashSet;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::util;

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub exec: Vec<String>,
    pub terminal: bool,
    pub cats: Vec<String>,
    /// `Icon=` value: an icon name or an absolute path (may be empty).
    pub icon: String,
    /// Path of the .desktop file this entry was read from.
    pub file: String,
}

impl App {
    /// The command line to run: inside the terminal when `Terminal=true`.
    pub fn command(&self, terminal: &str) -> Vec<String> {
        if self.terminal {
            in_terminal(terminal, &self.exec)
        } else {
            self.exec.clone()
        }
    }
}

/// Menu groups: label and the freedesktop categories that map to it.
pub const GROUPS: [(&str, &[&str]); 8] = [
    ("Accessories", &["Utility"]),
    ("Development", &["Development"]),
    ("Games", &["Game"]),
    ("Graphics", &["Graphics"]),
    ("Internet", &["Network", "WebBrowser", "Email"]),
    ("Multimedia", &["AudioVideo", "Audio", "Video"]),
    ("Office", &["Office"]),
    ("System Tools", &["System", "Settings"]),
];

pub fn group_of(app: &App) -> usize {
    for (i, (_, cats)) in GROUPS.iter().enumerate() {
        if app.cats.iter().any(|c| cats.contains(&c.as_str())) {
            return i;
        }
    }
    GROUPS.len()
}

fn app_dirs() -> Vec<String> {
    let mut v = Vec::new();
    match std::env::var("XDG_DATA_HOME") {
        Ok(d) if !d.is_empty() => v.push(format!("{}/applications", d.trim_end_matches('/'))),
        _ => v.push(format!("{}/.local/share/applications", util::home())),
    }
    let xdg = std::env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for d in xdg.split(':') {
        if !d.is_empty() {
            v.push(format!("{}/applications", d.trim_end_matches('/')));
        }
    }
    v
}

/// Split an Exec= line and drop the %f/%u/... field codes.
fn clean_exec(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for tok in util::split_args(s) {
        let mut t = String::new();
        let mut chars = tok.chars();
        while let Some(c) = chars.next() {
            if c == '%' {
                if let Some('%') = chars.next() {
                    t.push('%');
                }
            } else {
                t.push(c);
            }
        }
        if !t.is_empty() {
            out.push(t);
        }
    }
    out
}

pub fn parse(path: &Path) -> Option<App> {
    let s = fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name: Option<String> = None;
    let mut exec: Option<String> = None;
    let mut icon = String::new();
    let mut terminal = false;
    let mut hidden = false;
    let mut typ = "Application".to_string();
    let mut cats: Vec<String> = Vec::new();
    for line in s.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if l.starts_with('[') {
            in_entry = l == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            let v = v.trim();
            match k.trim() {
                "Name" => {
                    if name.is_none() {
                        name = Some(v.to_string());
                    }
                }
                "Exec" => exec = Some(v.to_string()),
                "Icon" => icon = v.to_string(),
                "Terminal" => terminal = v == "true",
                "NoDisplay" | "Hidden" => {
                    if v == "true" {
                        hidden = true;
                    }
                }
                "Type" => typ = v.to_string(),
                "Categories" => {
                    cats = v
                        .split(';')
                        .filter(|c| !c.is_empty())
                        .map(|c| c.to_string())
                        .collect()
                }
                _ => {}
            }
        }
    }
    if hidden || typ != "Application" {
        return None;
    }
    let exec = clean_exec(&exec?);
    if exec.is_empty() {
        return None;
    }
    Some(App {
        name: name?,
        exec,
        terminal,
        cats,
        icon,
        file: path.to_string_lossy().into_owned(),
    })
}

/// All visible applications (user entries hide system ones with the same id).
pub fn load() -> Vec<App> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut apps = Vec::new();
    for dir in app_dirs() {
        if let Ok(rd) = fs::read_dir(&dir) {
            let mut files: Vec<_> = rd.flatten().collect();
            files.sort_by_key(|e| e.file_name());
            for e in files {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.ends_with(".desktop") || !seen.insert(name) {
                    continue;
                }
                if let Some(a) = parse(&e.path()) {
                    apps.push(a);
                }
            }
        }
    }
    apps
}

/// Path of the .desktop file called `name` (e.g. "SciTE.desktop") in the
/// application folders, if it exists and is a visible application.
pub fn find_desktop(name: &str) -> Option<String> {
    if name.is_empty() || name.contains('/') {
        return None;
    }
    for dir in app_dirs() {
        let p = Path::new(&dir).join(name);
        if p.is_file() {
            return parse(&p).map(|_| p.to_string_lossy().into_owned());
        }
    }
    None
}

/// `xterm -e prog args...`
fn in_path(prog: &str) -> bool {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_string());
    path.split(':')
        .any(|d| !d.is_empty() && Path::new(d).join(prog).is_file())
}

/// Command that opens a file: `xdg-open` when installed, otherwise the text
/// editor ($VISUAL, $EDITOR, nano, vi...) in a terminal.
pub fn open_file_argv(path: &str, terminal: &str) -> Vec<String> {
    if in_path("xdg-open") {
        return vec!["xdg-open".to_string(), path.to_string()];
    }
    let mut editors: Vec<String> = Vec::new();
    for k in ["VISUAL", "EDITOR"] {
        if let Ok(v) = std::env::var(k) {
            if !v.trim().is_empty() {
                editors.push(v);
            }
        }
    }
    for e in ["nano", "vim", "vi"] {
        editors.push(e.to_string());
    }
    for e in editors {
        let mut argv = crate::util::split_args(&e);
        if argv.is_empty() || !(argv[0].contains('/') || in_path(&argv[0])) {
            continue;
        }
        argv.push(path.to_string());
        return in_terminal(terminal, &argv);
    }
    vec!["xdg-open".to_string(), path.to_string()]
}

pub fn in_terminal(term: &str, argv: &[String]) -> Vec<String> {
    let mut t = util::split_args(term);
    t.push("-e".to_string());
    t.extend(argv.iter().cloned());
    t
}

/// Set by the panel: opens the Kyanite Store window of this process.
static STORE_OPENER: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

pub fn set_store_opener(f: Box<dyn Fn() + Send + Sync>) {
    let _ = STORE_OPENER.set(f);
}

/// Is this the command of the launcher of the store (`kyanite-desktop store`)?
pub fn is_store_command(argv: &[String]) -> bool {
    argv.len() == 2 && argv[0] == "kyanite-desktop" && argv[1] == "store"
}

/// Variables every program started by the desktop gets unless the
/// environment already sets them.
///
/// `GDK_GL=disable`: once Mesa/libGL is installed (Chromium pulls it in), GTK3
/// probes OpenGL (GLX/DRI3) when it opens the display. In proot there is no
/// GPU and no shared memory (shmget), so the probe blocks forever and the app
/// never shows a window (SciTE after installing Chromium).
const DEFAULT_ENV: &[(&str, &str)] = &[("GDK_GL", "disable")];

pub(crate) fn apply_default_env(cmd: &mut Command) {
    for (k, v) in DEFAULT_ENV {
        if std::env::var_os(k).is_none() {
            cmd.env(k, v);
        }
    }
}

/// Run a program: through the launch agent when one is configured (native
/// desktop outside the rootfs), otherwise directly.
pub fn spawn(argv: &[String], cwd: Option<&str>) {
    if argv.is_empty() {
        return;
    }
    // The launcher of the store: the panel opens the window itself, so it works
    // wherever the binary is (or is not) installed.
    if is_store_command(argv) {
        if let Some(f) = STORE_OPENER.get() {
            f();
            return;
        }
    }
    if crate::agent::request(argv, cwd) {
        return;
    }
    spawn_local(argv, cwd);
}

/// Last `max` characters of the last `lines` non-empty lines of `text`, on one line.
pub fn tail_of(text: &str, lines: usize, max: usize) -> String {
    let v: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
    let t = v[v.len().saturating_sub(lines)..].join(" | ");
    let n = t.chars().count();
    if n > max {
        t.chars().skip(n - max).collect()
    } else {
        t
    }
}

/// Run a program to completion (installs of the store). Returns its exit code
/// and the tail of what it printed. All its output is appended to the store
/// log, never shown.
pub fn run_wait(argv: &[String], cwd: Option<&str>) -> Result<(i32, String), String> {
    run_cancellable(argv, cwd, &|| false)
}

/// `run_wait` that ends the program (and its children) once `cancelled` says so.
pub fn run_cancellable(
    argv: &[String],
    cwd: Option<&str>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(i32, String), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    if argv.is_empty() {
        return Err("empty command".to_string());
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(Stdio::null());
    apply_default_env(&mut cmd);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let path = util::log_path("store");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .ok();
    let mut start = 0u64;
    match log.and_then(|f| f.try_clone().ok().map(|g| (f, g))) {
        Some((mut f, g)) => {
            let _ = writeln!(f, "$ {}", argv.join(" "));
            start = f.metadata().map(|m| m.len()).unwrap_or(0);
            cmd.stdout(f).stderr(g);
        }
        None => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    // own process group, so that cancelling reaches the children too
    cmd.process_group(0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot run {}: {}", argv[0], e))?;
    let group = -(child.id() as i32);
    let mut asked: Option<std::time::Instant> = None;
    let st = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(e) => return Err(format!("cannot wait for {}: {}", argv[0], e)),
        }
        match asked {
            None if cancelled() => {
                unsafe { libc::kill(group, libc::SIGTERM) };
                asked = Some(std::time::Instant::now());
            }
            Some(t) if t.elapsed().as_secs() >= 3 => {
                unsafe { libc::kill(group, libc::SIGKILL) };
            }
            _ => {}
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    // the leader is gone: do not leave anything of the group running
    if asked.is_some() {
        unsafe { libc::kill(group, libc::SIGKILL) };
    }
    let mut out = String::new();
    if let Ok(mut f) = std::fs::File::open(&path) {
        if f.seek(SeekFrom::Start(start)).is_ok() {
            let mut bytes = Vec::new();
            let _ = f.read_to_end(&mut bytes);
            out = String::from_utf8_lossy(&bytes).into_owned();
        }
    }
    Ok((st.code().unwrap_or(-1), tail_of(&out, 3, 240)))
}

/// Run a program detached (own process group), reaping it in a thread.
/// (Re)starts the compositor. It does not follow screen size changes, so this runs again after each one.
pub fn restart_compositor(cfg: &crate::config::Config) {
    if cfg.terminal_transparency == "real" {
        let cmd = "pkill -x xcompmgr; sleep 1; exec xcompmgr";
        spawn(&["sh".to_string(), "-c".to_string(), cmd.to_string()], None);
    }
}

pub fn spawn_local(argv: &[String], cwd: Option<&str>) {
    if argv.is_empty() {
        return;
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    apply_default_env(&mut cmd);
    cmd.process_group(0);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    match cmd.spawn() {
        Ok(mut c) => {
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        }
        Err(e) => klog!("[Panel] cannot run {}: {}", argv[0], e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_command_is_recognised() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(is_store_command(&v(&["kyanite-desktop", "store"])));
        assert!(!is_store_command(&v(&["kyanite-desktop", "next"])));
        assert!(!is_store_command(&v(&["kyanite-desktop"])));
    }

    #[test]
    fn tail_keeps_the_last_lines() {
        assert_eq!(tail_of("a\n\nb\nc\nd\n", 2, 100), "c | d");
        assert_eq!(tail_of("", 3, 10), "");
        assert_eq!(tail_of("0123456789", 1, 4), "6789");
    }
}

#[cfg(test)]
mod env_tests {
    use super::*;

    fn gdk_gl(cmd: &Command) -> Option<Option<String>> {
        cmd.get_envs()
            .find(|(k, _)| *k == "GDK_GL")
            .map(|(_, v)| v.map(|v| v.to_string_lossy().to_string()))
    }

    #[test]
    fn children_get_gdk_gl_disable_unless_already_set_and_see_it() {
        // single test: it changes the process environment
        std::env::remove_var("GDK_GL");
        let mut c = Command::new("true");
        apply_default_env(&mut c);
        assert_eq!(gdk_gl(&c), Some(Some("disable".to_string())));

        std::env::set_var("GDK_GL", "always");
        let mut c = Command::new("true");
        apply_default_env(&mut c);
        assert_eq!(gdk_gl(&c), None, "an explicit GDK_GL must be respected");
        std::env::remove_var("GDK_GL");

        // and a real child process sees it
        let out = std::env::temp_dir().join(format!("kyanite-env-test-{}", std::process::id()));
        let _ = std::fs::remove_file(&out);
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &format!("echo $GDK_GL > {}", out.display())]);
        apply_default_env(&mut cmd);
        assert!(cmd.status().unwrap().success());
        assert_eq!(std::fs::read_to_string(&out).unwrap().trim(), "disable");
        let _ = std::fs::remove_file(&out);
    }
}
