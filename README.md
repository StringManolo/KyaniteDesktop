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
| `store` | **Kyanite Store** (search box, Uninstall, one install at a time, own launcher/icon; pin it or add it to the desktop with right click on its menu entry) (icons in `assets/store`, see its README for licenses) (menu: *Kyanite Store*): apps with icon, name and version that install with one click, no terminal visible (spinner + current step). Recipes are in `src/store/catalog.rs`: apt on Debian/Ubuntu images, `kpkg` on Kyanite. Output goes to `kyanite-store-<uid>.log` in the temp dir. Current apps: SciTE, Firefox ESR, Chromium, Google Chrome (amd64), Thunderbird, Geany, LibreOffice, Evince, Xarchiver, Ristretto, mpv, DB Browser for SQLite, FileZilla, Remmina, Wireshark, ZAP, GIMP, Burp Suite Community (official installer), Cutter (aarch64, built by `.github/workflows/cutter.yml` with `scripts/build-cutter.sh`, downloaded from the `store-cutter` release), Ghidra (aarch64, packed by `.github/workflows/ghidra.yml` with `scripts/build-ghidra.sh`, downloaded from the `store-ghidra` release) |
| `deps` | on Kyanite (hostname contains `yanit`) installs Openbox + curl with `kpkg add curl openbox --force` when Openbox is missing (runs `kpkg update` and retries if it fails) |

## Panel features

* **Menus**: *Applications* (generated from the installed `.desktop` files, grouped
  by category, long menus scroll with the wheel or the arrows), *Places* (opens the built-in
  file manager; `file_manager` can be `terminal` or an external command) and *System* (wallpaper controls, reload, quit).
* **Show desktop** button. The terminal is not pinned by default: *K -> Terminal* (or any
  terminal in *System Tools*), right click -> *Pin to panel*; terminals use the `>_` icon.
* **Taskbar**: click = focus / minimise, middle click = close, right click = window menu
  (minimise/restore, maximise, move to desktop, close). Wheel over the bar switches desktop.
* Escape or a click outside closes menus. No shell is used to launch anything.
* **Desktop icons**: the files of your desktop folder (`XDG_DESKTOP_DIR`, else `~/Desktop`,
  or `desktop_dir`) are shown over the wallpaper: `.desktop` launchers with their icon (PNG
  from `Icon=`, otherwise a coloured tile with the first letter), folders and files.
  Double click opens, drag moves an icon (positions are saved in
  `~/.config/kyanite/desktop-icons`), right click on an icon: Open / Remove from desktop
  (only deletes the shortcut), right click on the empty desktop: terminal here, refresh,
  wallpaper. **Right click an application in the *Applications* menu -> *Add to desktop***
  copies its `.desktop` file to the desktop folder. The icon layer is a full-screen unmanaged
  window below everything else, so Openbox's own root menu is replaced by ours; turn it
  off with `desktop_icons = false` or `--no-desktop-icons`. SVG icons are not supported yet.

* **Pinned launchers**: right click an application in the *Applications* menu (or a launcher
  icon on the desktop / in the file manager) -> *Pin to panel*. The icons appear in the top
  bar after `>_`; click launches, right click: *Move left* / *Move right* / *Unpin from panel*.
  The order is saved in `~/.config/kyanite/pinned` (one `.desktop` path per line).
* **File manager** (built in, one window): toolbar Back / Up / Home / Desktop / Trash, icon
  grid, double click opens (folders navigate, launchers run, files go to `xdg-open`). Right
  click: Open, Cut, Copy, Paste, Rename, Move to Trash, New Folder, New Text File, Open
  terminal here, Show hidden files; inside the Trash: Restore, Delete permanently, Empty
  Trash (freedesktop trash in `$XDG_DATA_HOME/Trash`). Keys: Enter, Backspace, F2, F5, Delete,
  Ctrl+C/X/V, Ctrl+H, Ctrl+N, Alt+Left/Up, arrows. The same New Folder / Paste / Cut / Copy /
  Rename / Trash entries exist on the desktop. No drag and drop between windows yet.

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
