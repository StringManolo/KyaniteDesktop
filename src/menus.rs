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

#[derive(Clone)]
pub enum Act {
    None,
    Run(Vec<String>, Option<String>), // argv, working directory
    Ctl(String),                      // command for this desktop's own control socket
    Task(TaskAct),
}

#[derive(Clone)]
pub struct MItem {
    pub label: String,
    pub act: Act,
    pub sub: Vec<MItem>,
    pub sep: bool,
}

impl MItem {
    pub fn item(label: &str, act: Act) -> MItem {
        MItem {
            label: label.to_string(),
            act,
            sub: Vec::new(),
            sep: false,
        }
    }
    pub fn sub(label: &str, sub: Vec<MItem>) -> MItem {
        MItem {
            label: label.to_string(),
            act: Act::None,
            sub,
            sep: false,
        }
    }
    pub fn sep() -> MItem {
        MItem {
            label: String::new(),
            act: Act::None,
            sub: Vec::new(),
            sep: true,
        }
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
    v.push(MItem::sub("System", system()));
    v
}

pub fn applications(cfg: &Config) -> Vec<MItem> {
    let mut items = vec![
        MItem::item("Terminal", Act::Run(util::split_args(&cfg.terminal), None)),
        MItem::sep(),
    ];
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
                let argv = if a.terminal {
                    apps::in_terminal(&cfg.terminal, &a.exec)
                } else {
                    a.exec.clone()
                };
                MItem::item(&a.name, Act::Run(argv, None))
            })
            .collect();
        items.push(MItem::sub(label, subs));
    }
    items
}

/// Open a folder: with the configured file manager, or a terminal in it.
fn open_dir(cfg: &Config, label: &str, path: &str) -> MItem {
    let fm = util::split_args(&cfg.file_manager);
    if fm.is_empty() {
        MItem::item(
            label,
            Act::Run(util::split_args(&cfg.terminal), Some(path.to_string())),
        )
    } else {
        let mut argv = fm;
        argv.push(path.to_string());
        MItem::item(label, Act::Run(argv, None))
    }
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

pub fn system() -> Vec<MItem> {
    vec![
        MItem::sub(
            "Wallpaper",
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
            ],
        ),
        MItem::sep(),
        ctl("Reload desktop", &["reload"]),
        ctl("Quit desktop", &["stop"]),
    ]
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
