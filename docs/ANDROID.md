# Integration into the KyaniteAndroid APK

Implemented in KyaniteAndroid (see its `docs/DESKTOP.md`): one APK, the X server as a child process of the app, this
binary (`libkyanite-desktop.so`, bionic) as the native shell, and the musl build inside the rootfs as the launch agent.

## What the app does

| Piece | How |
|-------|-----|
| X server | Termux:X11's `libXlorie.so` started with `app_process` (`com.termux.x11.CmdEntryPoint`), socket `files/run/x/.X11-unix/X1` |
| Native shell | `libkyanite-desktop.so start`, started from `nativeLibraryDir` |
| Agent + Openbox | `kyanite-desktop agent --agent-socket /run/kyanite/agent.sock` inside proot; the shell asks it to start Openbox and every program launched from the panel |
| Shared | `files/run` is `/run/kyanite` in the rootfs (control and agent sockets); the X socket dir is `/tmp/.X11-unix` (`DISPLAY=:1`); the native shell's `HOME` is `<rootfs>/root`, so `~/.config/kyanite/desktop.conf` is one file for both sides |

## Environment of the native shell (set by the app, not by the config file)

```
HOME=<rootfs>/root                       KYANITE_ROOTFS=<rootfs>        (host paths are translated for the agent)
KYANITE_X11_SOCKET=<files>/run/x/.X11-unix/X1
KYANITE_DESKTOP_SOCK=<files>/run/ctl.sock    KYANITE_AGENT_SOCK=<files>/run/agent.sock
KYANITE_START_WM=0   KYANITE_AGENT_WM=1      (the window manager lives inside the rootfs)
KYANITE_WALLPAPER_SYSTEM_DIR=<rootfs>/usr/share/kyanite-desktop/wallpapers
XDG_DATA_DIRS=<rootfs>/usr/local/share:<rootfs>/usr/share        (.desktop files for the Applications menu)
```

Inside the rootfs, `kyanite-desktop next|prev|mode|auto|reload|stop|status` talk to the session through
`/run/kyanite/ctl.sock` (found automatically because `/run/kyanite` exists).

## Release assets the app's CI downloads (`bash/fetch-gui.sh` in KyaniteAndroid)

`libkyanite-desktop-android-{aarch64,armv7}.so`, `kyanite-desktop-linux-musl-{aarch64,armv7}`,
`kyanite-desktop-wallpapers.tar.gz` and `SHA256SUMS`: all produced by `.github/workflows/build.yml` on a `v*` tag.

## Constraints

* The app targets SDK 28, so executables may be run from the app's data directory; keep the binaries in `jniLibs` anyway.
* The X socket lives in the app's private directory (not TCP): no other app can reach the X server.
