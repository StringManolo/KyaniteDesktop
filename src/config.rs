//! Configuration: defaults < config file < state file < command line.

use crate::util;

pub const USAGE: &str = "\
kyanite-desktop - Openbox session, wallpapers and panel in one binary

Usage: kyanite-desktop [options] [command]

Commands:
  start | session     start the desktop (default)
  panel               run only the panel (also: invoke as 'kyanite-panel')
  set-wallpaper FILE  set the root wallpaper once and exit
  next | prev         change wallpaper
  goto N              show wallpaper number N (see 'list')
  auto on|off         wallpaper slideshow
  interval 5m         slideshow interval (30s, 5m, 1h; bare number = minutes)
  mode blur|fill|fit  wallpaper rendering mode
  reload              regenerate Openbox config and reconfigure
  list | status       show wallpapers / session state
  agent               run the launch agent (inside the rootfs)
  deps                install Openbox with kpkg if missing (Kyanite only)
  store               open the Kyanite Store (needs the panel running)
  stop                stop the desktop

Options:
  --config FILE       configuration file
  --display D         X display (default: $DISPLAY or 127.0.0.1:1)
  --theme NAME        dojo | kyanite (panels and Store); the Store also has:
                      panel samurai washi sargadelos cies bandeira meigas
  --scale N           panel scale factor, 0.5 - 4.0
  --x11-socket PATH   connect to the X server through this unix socket
  --agent-socket PATH launch programs through the agent at this socket
  --no-top, --no-bottom, --no-panel, --no-desktop-icons
  -V, --version       print version
  -h, --help          print this help

Config file (key = value): ~/.config/kyanite/desktop.conf
  theme, scale, top, bottom, start_panel, start_terminal, terminal, openbox,
  file_manager, desktop_icons, desktop_dir, auto_install, kpkg_packages,
  x_wait, start_wm, agent_wm, x11_socket, agent_socket, wallpaper_system_dir, wallpaper_dir, wallpaper_url, wallpaper_remote_count,
  wallpaper_auto, wallpaper_interval, wallpaper_mode, wallpaper_random,\n  panel_override (default true: the bars are not managed by the window manager, which swallowed their clicks; false = managed),\n  log_dir (default: /run/kyanite/logs, <files>/run/logs and ~/logs; log file: desktop.log)";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Blur,
    Fill,
    Fit,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "blur" => Some(Mode::Blur),
            "fill" => Some(Mode::Fill),
            "fit" => Some(Mode::Fit),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Blur => "blur",
            Mode::Fill => "fill",
            Mode::Fit => "fit",
        }
    }
}

#[derive(Clone)]
pub struct Config {
    // Panel
    pub theme: String,
    pub scale: f32,
    pub top: bool,
    pub bottom: bool,
    // Session
    pub start_panel: bool,
    pub start_terminal: bool,
    pub terminal: String,
    pub terminal_color: String,
    pub terminal_opacity: u32,
    pub terminal_transparency: String,
    pub openbox: String,
    pub file_manager: String,
    pub auto_install: bool,
    pub kpkg_packages: String,
    pub x_wait: u64,
    pub start_wm: bool,
    pub agent_wm: bool,
    pub x11_socket: String,
    pub agent_socket: String,
    pub log_dir: String,
    pub panel_override: bool,
    // Desktop icons
    pub desktop_icons: bool,
    pub desktop_dir: String, // empty: XDG desktop folder, else ~/Desktop
    // Wallpapers
    pub wallpaper_dir: String,
    pub wallpaper_system_dir: String,
    pub wallpaper_url: String,
    pub wallpaper_remote_count: u32,
    pub wp_auto: bool,
    pub wp_interval: u64, // seconds
    pub wp_mode: Mode,
    pub wp_random: bool,
    pub wp_index: usize, // 0-based
}

pub struct Cli {
    pub cfg: Config,
    pub cmd: String,
    pub args: Vec<String>,
}

fn parse_bool(v: &str) -> Option<bool> {
    match v {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

pub fn conf_path() -> String {
    if let Ok(p) = std::env::var("KYANITE_DESKTOP_CONF") {
        if !p.is_empty() {
            return p;
        }
    }
    format!("{}/desktop.conf", util::config_dir())
}

pub fn state_path() -> String {
    format!("{}/desktop.state", util::config_dir())
}

impl Config {
    pub fn defaults() -> Config {
        Config {
            theme: "dojo".to_string(),
            scale: 1.0,
            top: true,
            bottom: true,
            start_panel: true,
            start_terminal: true,
            terminal: "urxvt".to_string(),
            terminal_color: "#000000".to_string(),
            terminal_opacity: 75,
            terminal_transparency: "wallpaper".to_string(),
            openbox: "openbox".to_string(),
            file_manager: String::new(),
            auto_install: true,
            kpkg_packages: "curl openbox".to_string(),
            x_wait: 30,
            start_wm: true,
            agent_wm: false,
            x11_socket: String::new(),
            agent_socket: String::new(),
            log_dir: String::new(),
            panel_override: true,
            desktop_icons: true,
            desktop_dir: String::new(),
            wallpaper_dir: format!("{}/Pictures/Wallpapers", util::home()),
            wallpaper_system_dir: "/usr/share/kyanite-desktop/wallpapers".to_string(),
            wallpaper_url:
                "https://raw.githubusercontent.com/stringmanolo/KyaniteDesktop/main/art"
                    .to_string(),
            wallpaper_remote_count: 8,
            wp_auto: true,
            wp_interval: 300,
            wp_mode: Mode::Blur,
            wp_random: false,
            wp_index: 0,
        }
    }

    fn apply(&mut self, k: &str, v: &str) {
        match k {
            "theme" => self.theme = v.to_string(),
            "scale" => {
                if let Ok(s) = v.parse::<f32>() {
                    if (0.5..=4.0).contains(&s) {
                        self.scale = s;
                    }
                }
            }
            "top" => self.top = parse_bool(v).unwrap_or(self.top),
            "bottom" => self.bottom = parse_bool(v).unwrap_or(self.bottom),
            "start_panel" => self.start_panel = parse_bool(v).unwrap_or(self.start_panel),
            "start_terminal" => {
                self.start_terminal = parse_bool(v).unwrap_or(self.start_terminal)
            }
            "terminal" => self.terminal = v.to_string(),
            "terminal_color" => {
                if v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit()) {
                    self.terminal_color = v.to_string();
                }
            }
            "terminal_transparency" => self.terminal_transparency = v.to_string(),
            "terminal_opacity" => {
                if let Ok(n) = v.parse::<u32>() {
                    self.terminal_opacity = n.min(100);
                }
            }
            "openbox" => self.openbox = v.to_string(),
            "file_manager" => self.file_manager = v.to_string(),
            "auto_install" => self.auto_install = parse_bool(v).unwrap_or(self.auto_install),
            "kpkg_packages" => self.kpkg_packages = v.to_string(),
            "x_wait" => {
                if let Ok(n) = v.parse::<u64>() {
                    self.x_wait = n;
                }
            }
            "start_wm" => self.start_wm = parse_bool(v).unwrap_or(self.start_wm),
            "agent_wm" => self.agent_wm = parse_bool(v).unwrap_or(self.agent_wm),
            "x11_socket" => self.x11_socket = util::expand_tilde(v),
            "agent_socket" => self.agent_socket = util::expand_tilde(v),
            "log_dir" => self.log_dir = util::expand_tilde(v),
            "panel_override" => self.panel_override = parse_bool(v).unwrap_or(self.panel_override),
            "desktop_icons" => self.desktop_icons = parse_bool(v).unwrap_or(self.desktop_icons),
            "desktop_dir" => self.desktop_dir = util::expand_tilde(v),
            "wallpaper_system_dir" => self.wallpaper_system_dir = util::expand_tilde(v),
            "wallpaper_dir" => self.wallpaper_dir = util::expand_tilde(v),
            "wallpaper_url" => self.wallpaper_url = v.trim_end_matches('/').to_string(),
            "wallpaper_remote_count" => {
                if let Ok(n) = v.parse::<u32>() {
                    self.wallpaper_remote_count = n;
                }
            }
            "wallpaper_auto" | "auto" => self.wp_auto = parse_bool(v).unwrap_or(self.wp_auto),
            "wallpaper_interval" | "interval" => {
                if let Some(s) = util::parse_interval(v) {
                    self.wp_interval = s;
                }
            }
            "wallpaper_mode" | "mode" => {
                if let Some(m) = Mode::parse(v) {
                    self.wp_mode = m;
                }
            }
            "wallpaper_random" => self.wp_random = parse_bool(v).unwrap_or(self.wp_random),
            "index" => {
                if let Ok(n) = v.parse::<usize>() {
                    self.wp_index = n.saturating_sub(1);
                }
            }
            _ => {}
        }
    }

    fn load_file(&mut self, path: &str) {
        if let Ok(s) = std::fs::read_to_string(path) {
            for line in s.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    // Strip trailing comments ("value   # comment").
                    let cut = v.find(" #").or_else(|| v.find("\t#"));
                    let v = match cut {
                        Some(i) => &v[..i],
                        None => v,
                    };
                    self.apply(k.trim(), v.trim());
                }
            }
        }
    }

    /// Runtime state (written by the wallpaper manager): index, auto,
    /// interval, mode.
    pub fn save_state(index0: usize, auto: bool, interval: u64, mode: Mode) {
        let dir = util::config_dir();
        let _ = std::fs::create_dir_all(&dir);
        let s = format!(
            "index={}\nauto={}\ninterval={}s\nmode={}\n",
            index0 + 1,
            auto,
            interval,
            mode.as_str()
        );
        let _ = std::fs::write(state_path(), s);
    }
}

pub fn parse() -> Result<Cli, String> {
    let argv: Vec<String> = std::env::args().collect();

    // argv[0] == kyanite-panel  ->  panel mode (busybox style).
    let prog = argv
        .first()
        .map(|a| a.rsplit('/').next().unwrap_or("").to_string())
        .unwrap_or_default();
    let mut cmd = if prog == "kyanite-panel" {
        "panel".to_string()
    } else {
        String::new()
    };

    // Pass 1: where is the config file?
    let mut conf = conf_path();
    let mut i = 1;
    while i < argv.len() {
        if argv[i] == "--config" {
            if let Some(v) = argv.get(i + 1) {
                conf = v.clone();
            }
        }
        i += 1;
    }

    let mut cfg = Config::defaults();
    cfg.load_file(&conf);
    cfg.load_file(&state_path());

    // Pass 2: options and command.
    let mut args: Vec<String> = Vec::new();
    let mut it = argv.into_iter().skip(1);
    while let Some(a) = it.next() {
        if !cmd.is_empty() && !a.starts_with('-') {
            args.push(a);
            continue;
        }
        match a.as_str() {
            "--config" => {
                it.next();
            }
            "--display" => {
                let v = it.next().ok_or("--display needs a value")?;
                std::env::set_var("DISPLAY", v);
            }
            "--theme" => cfg.theme = it.next().ok_or("--theme needs a value")?,
            "--scale" => {
                let v = it.next().ok_or("--scale needs a value")?;
                cfg.apply("scale", &v);
            }
            "--x11-socket" => {
                cfg.x11_socket = it.next().ok_or("--x11-socket needs a value")?;
            }
            "--agent-socket" => {
                cfg.agent_socket = it.next().ok_or("--agent-socket needs a value")?;
            }
            "--no-top" => cfg.top = false,
            "--no-bottom" => cfg.bottom = false,
            "--no-panel" => cfg.start_panel = false,
            "--no-desktop-icons" => cfg.desktop_icons = false,
            "-V" | "--version" => {
                println!("kyanite-desktop {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-h" | "--help" => {
                println!("{}", USAGE);
                std::process::exit(0);
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {} (see --help)", other));
            }
            other => {
                if cmd.is_empty() {
                    cmd = other.to_string();
                } else {
                    args.push(other.to_string());
                }
            }
        }
    }

    if std::env::var("DISPLAY").map(|d| d.is_empty()).unwrap_or(true) {
        std::env::set_var("DISPLAY", "127.0.0.1:1");
    }
    if !cfg.x11_socket.is_empty() && std::env::var("KYANITE_X11_SOCKET").is_err() {
        std::env::set_var("KYANITE_X11_SOCKET", &cfg.x11_socket);
    }
    if cfg.agent_socket.is_empty() {
        if let Ok(a) = std::env::var("KYANITE_AGENT_SOCK") {
            cfg.agent_socket = a;
        }
    }
    // Embedded use (KyaniteAndroid): the app sets these for the native process only; the config file is shared
    // with the programs running inside the rootfs, so they must not live there.
    if std::env::var("KYANITE_START_WM").map(|v| v == "0").unwrap_or(false) {
        cfg.start_wm = false;
    }
    if std::env::var("KYANITE_AGENT_WM").map(|v| v == "1").unwrap_or(false) {
        cfg.agent_wm = true;
    }
    if let Ok(d) = std::env::var("KYANITE_WALLPAPER_SYSTEM_DIR") {
        if !d.is_empty() {
            cfg.wallpaper_system_dir = d;
        }
    }
    if cmd.is_empty() {
        cmd = "start".to_string();
    }
    Ok(Cli { cfg, cmd, args })
}

/// Height of the panel bars in pixels (shared by the panel and the Openbox
/// margins, so both always agree).
pub fn bar_height(scale: f32) -> u16 {
    (26.0 * scale).round().max(16.0) as u16
}

/// Are the bars created as unmanaged (override-redirect) windows?
/// Managed bars never received a pointer event under Openbox, so unmanaged is
/// the default; Openbox is told to keep windows off the bars via its margins.
/// `KYANITE_PANEL_OVERRIDE=0|1` wins over the `panel_override` key.
pub fn panel_unmanaged(cfg: &Config) -> bool {
    match std::env::var("KYANITE_PANEL_OVERRIDE").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => cfg.panel_override,
    }
}
