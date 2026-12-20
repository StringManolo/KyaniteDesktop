//! Menu models (Applications, Places, System, window context menu).

use std::path::Path;

use crate::apps::{self, App};
use crate::config::Config;
use crate::util;

#[derive(Clone)]
pub enum TaskAct {
    Activate(u32),
    Minimize(u32),
    ToggleMax(u32),
    Close(u32),
    MoveTo(u32, u32), // window, desktop
}

/// File operations (built-in file manager and desktop).
#[derive(Clone)]
pub enum FileOp {
    Copy(String),
    Cut(String),
    Paste(String), // destination folder
    Trash(String),
    Rename(String),
    NewFolder(String), // in this folder
    NewFile(String),
    DeleteForever(String),
    Restore(String),
    EmptyTrash,
    OpenDir(String), // in the built-in file manager
    ToggleHidden,
    Refresh,
}

#[derive(Clone)]
pub enum Act {
    None,
    Run(Vec<String>, Option<String>), // argv, working directory
    Ctl(String),                      // command for this desktop's own control socket
    Task(TaskAct),
    AddToDesktop(String),  // .desktop file to copy to the desktop folder
    DeskRemove(String),    // shortcut on the desktop to delete
    DeskRefresh,
    File(FileOp),
    Store,               // open the Kyanite Store window
    Pin(String),         // .desktop file to pin to the top bar
    Unpin(String),       // pinned .desktop file to remove from the top bar
    PinMove(String, i32), // pinned .desktop file, places to move (negative: left)
}

#[derive(Clone)]
pub struct MItem {
    pub label: String,
    pub act: Act,
    pub sub: Vec<MItem>,
    pub sep: bool,
    /// Right-click menu of this item (empty: none).
    pub ctx: Vec<MItem>,
}

impl MItem {
    pub fn item(label: &str, act: Act) -> MItem {
        MItem {
            label: label.to_string(),
            act,
            sub: Vec::new(),
            sep: false,
            ctx: Vec::new(),
        }
    }
    pub fn sub(label: &str, sub: Vec<MItem>) -> MItem {
        MItem {
            label: label.to_string(),
            act: Act::None,
            sub,
            sep: false,
            ctx: Vec::new(),
        }
    }
    pub fn sep() -> MItem {
        MItem {
            label: String::new(),
            act: Act::None,
            sub: Vec::new(),
            sep: true,
            ctx: Vec::new(),
        }
    }
    pub fn with_ctx(mut self, ctx: Vec<MItem>) -> MItem {
        self.ctx = ctx;
        self
    }
}

/// Item that sends `<args>` to the running session (`kyanite-desktop next`...),
/// in-process: no program has to be started.
fn ctl(label: &str, args: &[&str]) -> MItem {
    MItem::item(label, Act::Ctl(args.join(" ")))
}

/// The menu of the logo button: applications by category, then Places and System.
pub fn main_menu(cfg: &Config) -> Vec<MItem> {
    let mut v = applications(cfg);
    v.push(MItem::sep());
    v.push(MItem::sub("Places", places(cfg)));
    let mut store = MItem::item("Kyanite Store", Act::Store);
    if let Some(path) = store_launcher() {
        let mut ctx = Vec::new();
        if cfg.top {
            ctx.push(MItem::item("Pin to panel", Act::Pin(path.clone())));
        }
        if cfg.desktop_icons {
            ctx.push(MItem::item("Add to desktop", Act::AddToDesktop(path)));
        }
        store = store.with_ctx(ctx);
    }
    v.push(store);
    v.push(MItem::sub("System", system()));
    v
}

static STORE_ICON: &[u8] = include_bytes!("../assets/store/kyanite-store.png");

/// The Kyanite Store as a `.desktop` file (with its icon next to it), so that it can be
/// pinned to the panel or added to the desktop like any app. `kyanite-desktop store`
/// asks the running panel to open the window.
pub fn store_launcher() -> Option<String> {
    let dir = format!("{}/launchers", util::config_dir());
    std::fs::create_dir_all(&dir).ok()?;
    let icon = format!("{}/kyanite-store.png", dir);
    if std::fs::read(&icon).ok().as_deref() != Some(STORE_ICON) {
        std::fs::write(&icon, STORE_ICON).ok()?;
    }
    let path = format!("{}/kyanite-store.desktop", dir);
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=Kyanite Store\nComment=Install apps\nExec=kyanite-desktop store\nIcon={}\nTerminal=false\nCategories=System;PackageManager;\n",
        icon
    );
    if std::fs::read_to_string(&path).ok().as_deref() != Some(content.as_str()) {
        std::fs::write(&path, content).ok()?;
    }
    Some(path)
}

/// The configured terminal as a `.desktop` file (kept in the config folder),
/// so that it can be pinned to the panel or added to the desktop like any app.
fn terminal_launcher(cfg: &Config) -> Option<String> {
    let dir = format!("{}/launchers", util::config_dir());
    let path = format!("{}/terminal.desktop", dir);
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=Terminal\nComment=Terminal emulator\nExec={}\nIcon=kyanite-terminal\nTerminal=false\nCategories=System;TerminalEmulator;\n",
        cfg.terminal
    );
    if std::fs::read_to_string(&path).ok().as_deref() != Some(content.as_str()) {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::write(&path, content).ok()?;
    }
    Some(path)
}

pub fn applications(cfg: &Config) -> Vec<MItem> {
    let mut term = MItem::item("Terminal", Act::Run(util::split_args(&cfg.terminal), None));
    if let Some(path) = terminal_launcher(cfg) {
        let mut ctx = Vec::new();
        if cfg.top {
            ctx.push(MItem::item("Pin to panel", Act::Pin(path.clone())));
        }
        if cfg.desktop_icons {
            ctx.push(MItem::item("Add to desktop", Act::AddToDesktop(path)));
        }
        term = term.with_ctx(ctx);
    }
    let mut items = vec![term, MItem::sep()];
    let apps = apps::load();
    let mut groups: Vec<Vec<&App>> = vec![Vec::new(); apps::GROUPS.len() + 1];
    for a in &apps {
        groups[apps::group_of(a)].push(a);
    }
    for (i, g) in groups.iter_mut().enumerate() {
        if g.is_empty() {
            continue;
        }
        g.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let label = if i < apps::GROUPS.len() {
            apps::GROUPS[i].0
        } else {
            "Other"
        };
        let subs: Vec<MItem> = g
            .iter()
            .map(|a| {
                let it = MItem::item(&a.name, Act::Run(a.command(&cfg.terminal), None));
                let mut ctx = Vec::new();
                if cfg.top {
                    ctx.push(MItem::item("Pin to panel", Act::Pin(a.file.clone())));
                }
                if cfg.desktop_icons {
                    ctx.push(MItem::item(
                        "Add to desktop",
                        Act::AddToDesktop(a.file.clone()),
                    ));
                }
                it.with_ctx(ctx)
            })
            .collect();
        items.push(MItem::sub(label, subs));
    }
    items
}

/// What opening a folder does: `file_manager` empty or "builtin" = the
/// built-in file manager, "terminal" = a terminal in the folder, anything
/// else = that command with the folder as its argument.
pub fn open_dir_act(cfg: &Config, path: &str) -> Act {
    let fm = cfg.file_manager.trim();
    if fm.is_empty() || fm.eq_ignore_ascii_case("builtin") {
        Act::File(FileOp::OpenDir(path.to_string()))
    } else if fm.eq_ignore_ascii_case("terminal") {
        Act::Run(util::split_args(&cfg.terminal), Some(path.to_string()))
    } else {
        let mut argv = util::split_args(fm);
        argv.push(path.to_string());
        Act::Run(argv, None)
    }
}

/// Open a folder (see `open_dir_act`).
fn open_dir(cfg: &Config, label: &str, path: &str) -> MItem {
    MItem::item(label, open_dir_act(cfg, path))
}

pub fn places(cfg: &Config) -> Vec<MItem> {
    let home = util::home();
    let mut items = Vec::new();
    items.push(open_dir(cfg, "Home Folder", &home));
    for d in ["Documents", "Downloads", "Pictures", "Music", "Videos"] {
        let p = format!("{}/{}", home, d);
        if Path::new(&p).is_dir() {
            items.push(open_dir(cfg, d, &p));
        }
    }
    items.push(MItem::sep());
    items.push(open_dir(cfg, "Computer", "/"));
    items
}

pub fn wallpaper_menu() -> Vec<MItem> {
    vec![
        ctl("Next", &["next"]),
        ctl("Previous", &["prev"]),
        MItem::sep(),
        ctl("Slideshow: on", &["auto", "on"]),
        ctl("Slideshow: off", &["auto", "off"]),
        MItem::sep(),
        ctl("Mode: blur", &["mode", "blur"]),
        ctl("Mode: fill", &["mode", "fill"]),
        ctl("Mode: fit", &["mode", "fit"]),
    ]
}

pub fn system() -> Vec<MItem> {
    vec![
        MItem::sub("Wallpaper", wallpaper_menu()),
        MItem::sep(),
        ctl("Reload desktop", &["reload"]),
        ctl("Quit desktop", &["stop"]),
    ]
}

/// Right-click menu of a pinned icon of the top bar.
pub fn pin_menu(path: &str, can_left: bool, can_right: bool) -> Vec<MItem> {
    let mut v = Vec::new();
    if can_left {
        v.push(MItem::item("Move left", Act::PinMove(path.to_string(), -1)));
    }
    if can_right {
        v.push(MItem::item("Move right", Act::PinMove(path.to_string(), 1)));
    }
    if !v.is_empty() {
        v.push(MItem::sep());
    }
    v.push(MItem::item("Unpin from panel", Act::Unpin(path.to_string())));
    v
}

/// Right-click menu of a taskbar button.
pub fn task_menu(id: u32, hidden: bool, maximized: bool, n_desk: u32, cur: u32) -> Vec<MItem> {
    let mut v = Vec::new();
    if hidden {
        v.push(MItem::item("Restore", Act::Task(TaskAct::Activate(id))));
    } else {
        v.push(MItem::item("Minimize", Act::Task(TaskAct::Minimize(id))));
    }
    v.push(MItem::item(
        if maximized { "Unmaximize" } else { "Maximize" },
        Act::Task(TaskAct::ToggleMax(id)),
    ));
    let mut moves = Vec::new();
    for d in 0..n_desk.clamp(1, 12) {
        if d != cur {
            moves.push(MItem::item(
                &format!("Desktop {}", d + 1),
                Act::Task(TaskAct::MoveTo(id, d)),
            ));
        }
    }
    if !moves.is_empty() {
        v.push(MItem::sub("Move to desktop", moves));
    }
    v.push(MItem::sep());
    v.push(MItem::item("Close", Act::Task(TaskAct::Close(id))));
    v
}
