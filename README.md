# KyaniteDesktop

![screenshot](./kya_screenshot.jpg)

The Kyanite desktop in **one static binary** written in Rust: Openbox session
manager, wallpaper manager and panel. No shell, no ImageMagick, no
`xdpyinfo`/`xprop`/`xrdb`/`xsetroot`: the only external programs are Openbox
(window manager) and a terminal (xterm by default).

    kyanite-desktop                  # start the desktop (DISPLAY=127.0.0.1:1 by default)
    kyanite-desktop panel            # only the panel (or run it as `kyanite-panel`)
    kyanite-desktop next|prev|goto N|auto on|off|interval 5m|mode blur|fill|fit
    kyanite-desktop reload|list|status|stop
    kyanite-desktop set-wallpaper FILE.png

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

## Wallpapers

`art/` holds the wallpapers. They are looked up in `wallpaper_dir`
(default `~/Pictures/Wallpapers`) and in `/usr/share/kyanite-desktop/wallpapers`.
Package them there. Only if none is found and `curl`/`wget` exist, the first
8 `kyawallN.png` are downloaded from `wallpaper_url`.

## Android

See [docs/ANDROID.md](docs/ANDROID.md): one APK, X server in a foreground service, native shell
outside proot, launch agent inside the rootfs.

## Testing without a device

`.github/workflows/gui-test.yml` runs the real binary under Xvfb + Openbox, clicks the
panel with xdotool and uploads screenshots.

## Build

    cargo build --release
