# KyaniteDesktop

![screenshot](./art/kya_screenshot.jpg)

> **Work in progress.** KyaniteDesktop is the graphical desktop of [Kyanite Linux](https://github.com/StringManolo/kyanite). It is planned as an optional feature of the Android app and, later, of the images.

The Kyanite desktop in **one static binary** written in Rust: Openbox session
manager, wallpaper manager and panel. No shell, no ImageMagick, no
`xdpyinfo`/`xprop`/`xrdb`/`xsetroot`: the only external programs are Openbox
(window manager) and a terminal (xterm by default).

    kyanite-desktop                  # start the desktop (DISPLAY=127.0.0.1:1 by default)
    kyanite-desktop panel            # only the panel (or run it as `kyanite-panel`)
    kyanite-desktop next|prev|goto N|auto on|off|interval 5m|mode blur|fill|fit
    kyanite-desktop reload|list|status|stop
    kyanite-desktop set-wallpaper FILE.png
    kyanite-desktop deps                   # install Openbox if missing (Kyanite only)
    kyanite-desktop --help | --version

Options: `--config FILE`, `--display D`, `--theme dojo|kyanite`, `--scale N` (0.5 to 4.0),
`--no-top`, `--no-bottom`, `--no-panel`. Command line options win over the configuration file.

An X server must be running: the session waits `x_wait` seconds (30) for it. Only one
session can run at a time. `Ctrl+C` or `kyanite-desktop stop` ends it.

## What is inside

| Part | What it does |
|------|--------------|
| `session` | waits for X, writes the Openbox theme/rc/menu, xterm resources and cursor, supervises Openbox, starts everything, handles Ctrl+C/SIGTERM without shell traps |
| `wallpaper` | decodes PNG/JPEG, renders (blur / fill / fit) and sets the root pixmap; slideshow, resolution changes (debounced) |
| `panel` | top bar (menus, user, clock) and bottom bar (taskbar, pager), EWMH struts, 2 themes (`dojo`, `kyanite`) |
| `ctl` | unix-socket control of the running session |
| `deps` | on Kyanite (hostname contains `yanit`) installs Openbox + curl with `kpkg add curl openbox --force` when Openbox is missing (runs `kpkg update` and retries if it fails) |

## Panel features

* **Menus**: *Applications* (generated from the installed `.desktop` files, grouped
  by category, long menus scroll with the wheel or the arrows), *Places* (opens the file
  manager, or a terminal in the folder) and *System* (wallpaper controls, reload, quit).
* **Launcher** (`>_`) for the terminal, **show desktop** button.
* **Taskbar**: click = focus / minimise, middle click = close, right click = window menu
  (minimise/restore, maximise, move to desktop, close). Wheel over the bar switches desktop.
* Escape or a click outside closes menus. No shell is used to launch anything.

## Platforms (CI builds all of them)

| libc | x86_64 | aarch64 | armv7 (32-bit) | i686 |
|------|:------:|:-------:|:--------------:|:----:|
| musl (static) | ✓ | ✓ | ✓ | ✓ |
| glibc (>= 2.17) | ✓ | ✓ | ✓ | ✓ |
| Android bionic | ✓ | ✓ | ✓ | ✓ |

All dependencies are pure Rust (`x11rb`, `fontdue`, `png`, `jpeg-decoder`) plus
`libc`, so cross-compiling needs no C toolchain. Works with any `$DISPLAY`
(unix socket or TCP such as `127.0.0.1:1`).

## Configuration

`~/.config/kyanite/desktop.conf` (see `examples/desktop.conf`). Runtime changes
(slideshow, mode, index) are stored in `~/.config/kyanite/desktop.state`.
Put your own Openbox config in `~/.config/kyanite/openbox-rc.xml` to override the
generated one.

| Key | Default | Meaning |
|-----|---------|---------|
| `theme` | `dojo` | Panel theme: `dojo` or `kyanite` |
| `scale` | `1.0` | Panel scale, 0.5 to 4.0 (1.3 to 2.0 is comfortable on a phone) |
| `top`, `bottom` | `true` | Show the top / bottom bar |
| `start_panel`, `start_terminal` | `true` | Start the panel / a terminal with the session |
| `terminal` | `xterm` | Terminal command |
| `openbox` | `openbox` | Window manager command |
| `file_manager` | empty | Used by *Places*; empty opens a terminal in the folder |
| `auto_install` | `true` | On Kyanite, install missing packages with `kpkg` |
| `kpkg_packages` | `curl openbox` | Packages installed when Openbox is missing |
| `x_wait` | `30` | Seconds to wait for the X server |
| `wallpaper_dir` | `~/Pictures/Wallpapers` | Your wallpapers (PNG or JPEG) |
| `wallpaper_auto` | `true` | Slideshow |
| `wallpaper_interval` | `5m` | `30s`, `5m`, `1h`; a bare number means minutes |
| `wallpaper_mode` | `blur` | `blur`, `fill` or `fit` |
| `wallpaper_random` | `false` | Random order |
| `wallpaper_url`, `wallpaper_remote_count` | this repo's `art/`, `8` | Download source when there are no wallpapers |

`XDG_CONFIG_HOME` is honored. `KYANITE_DESKTOP_CONF` selects another configuration file and
`KYANITE_DESKTOP_SOCK` another control socket.

### Files the session writes

* `~/.themes/Kyanite/openbox-3/themerc` (rewritten on every start and reload).
* `~/.config/openbox/rc.xml` and `menu.xml`. A file of yours without the `kyanite-generated`
  marker is kept, except that `~/.config/kyanite/openbox-rc.xml`, if present, is copied over `rc.xml`.
* Sockets and logs (`kyanite-openbox-UID.log`, `kyanite-terminal-UID.log`) go to
  `$XDG_RUNTIME_DIR`, else `$TMPDIR`, else `/tmp`.

## Wallpapers

`art/` holds the wallpapers. They are looked up in `wallpaper_dir`
(default `~/Pictures/Wallpapers`) and in `/usr/share/kyanite-desktop/wallpapers`.
Package them there. Only if none is found and `curl`/`wget` exist, the first
8 `kyawallN.png` are downloaded from `wallpaper_url`.

## Releases

Pushing a `v*` tag publishes one binary per platform (`kyanite-desktop-<platform>`, for example
`kyanite-desktop-linux-musl-aarch64`), `libkyanite-desktop-android-*.so` copies for APK packaging,
`kyanite-desktop-wallpapers.tar.gz` and `SHA256SUMS`.

## Build

    cargo build --release
