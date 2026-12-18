//! kyanite-desktop: the whole Kyanite desktop in one binary.
//!
//! * `start`    Openbox session + wallpaper manager + panel (one process)
//! * `panel`    only the panel (also when invoked as `kyanite-panel`)
//! * `next`, `prev`, `auto`, ... control the running session
//!
//! Pure Rust (x11rb, fontdue, png, jpeg-decoder): builds as a static binary
//! for musl, for glibc and for Android (bionic), on x86/x86_64/arm32/arm64.
//! No shell, no ImageMagick, no xdpyinfo/xprop/xrdb/xsetroot required.

#[macro_use]
mod log;

mod agent;
mod apps;
mod config;
mod ctl;
mod deps;
mod draw;
mod gfx;
mod menus;
mod msg;
mod openbox;
mod panel;
mod popup;
mod session;
mod theme;
mod util;
mod wallpaper;
mod xconn;
mod xfmt;

fn main() {
    let cli = match config::parse() {
        Ok(c) => c,
        Err(e) => {
            kerr!("kyanite-desktop: {}", e);
            std::process::exit(2);
        }
    };

    match cli.cmd.as_str() {
        "start" | "session" => {
            log::init("desktop", &cli.cfg.log_dir);
        }
        "panel" => {
            log::init("panel", &cli.cfg.log_dir);
        }
        _ => {}
    }
    if matches!(cli.cmd.as_str(), "start" | "session" | "panel") {
        let cp = config::conf_path();
        klog!(
            "[Desktop] config file: {} (exists: {}) panel_override={} log_dir={:?} HOME={:?} XDG_CONFIG_HOME={:?} KYANITE_DESKTOP_CONF={:?}",
            cp,
            std::path::Path::new(&cp).exists(),
            cli.cfg.panel_override,
            cli.cfg.log_dir,
            std::env::var("HOME").ok(),
            std::env::var("XDG_CONFIG_HOME").ok(),
            std::env::var("KYANITE_DESKTOP_CONF").ok()
        );
        klog!(
            "[Desktop] marker files in the logs folder: panel_override={} pad={} no_client_grab={}",
            log::flag("panel_override"),
            log::flag("pad"),
            log::flag("no_client_grab")
        );
    }

    if cli.cmd != "agent" {
        agent::set_client(&cli.cfg.agent_socket);
    }

    let code = match cli.cmd.as_str() {
        "start" | "session" => report(session::run(cli.cfg)),
        "panel" => report(panel::run(&cli.cfg)),
        "set-wallpaper" => match cli.args.first() {
            Some(f) => report(wallpaper::set_once(&cli.cfg, f)),
            None => {
                kerr!("usage: kyanite-desktop set-wallpaper FILE");
                2
            }
        },
        "next" | "prev" | "reload" | "stop" | "status" | "list" => ctl::client(&cli.cmd),
        "goto" | "auto" | "interval" | "mode" => {
            let line = format!("{} {}", cli.cmd, cli.args.join(" "));
            ctl::client(line.trim())
        }
        "agent" => {
            let path = if !cli.cfg.agent_socket.is_empty() {
                cli.cfg.agent_socket.clone()
            } else if let Some(d) = util::shared_dir() {
                format!("{}/agent.sock", d)
            } else {
                format!("{}/kyanite-agent-{}.sock", util::tmp_dir(), util::uid())
            };
            match agent::serve(&path) {
                Ok(()) => 0,
                Err(e) => {
                    kerr!("kyanite-desktop: {}", e);
                    1
                }
            }
        }
        "deps" => {
            if deps::ensure(&cli.cfg) {
                0
            } else {
                1
            }
        }
        "version" => {
            println!("kyanite-desktop {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "help" => {
            println!("{}", config::USAGE);
            0
        }
        other => {
            kerr!("kyanite-desktop: unknown command '{}' (see --help)", other);
            2
        }
    };
    std::process::exit(code);
}

fn report(r: Result<(), Box<dyn std::error::Error>>) -> i32 {
    match r {
        Ok(()) => 0,
        Err(e) => {
            kerr!("kyanite-desktop: {}", e);
            1
        }
    }
}
