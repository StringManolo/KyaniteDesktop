# Connecting to Kyanite VNC Server without Remmina

[Back to the README](../README.md#kyanite-vnc-server-kvncs)

Start the server on the phone first and keep its window open. The password has exactly 8 characters.

| You are | Server settings | What to use |
|---|---|---|
| Anywhere, no installs | a Cloudflare mode, **Browser ticked** | [Web browser](#web-browser) |
| On the same Wi-Fi or hotspot | any mode | [TigerVNC](#tigervnc-windows-linux-macos) or an [Android app](#android) |
| Far away, with a VNC viewer | mode *Remmina (bore)* | [SSH tunnel](#far-away-through-bore-and-ssh) |
| Far away, with a VNC viewer | a Cloudflare mode, **Browser unticked** | [cloudflared](#far-away-through-cloudflare) |

## Web browser

Works on Windows, Linux, macOS, Android and iOS. Open the link shown by the server, type the password, done.

A random link changes every time the server reconnects. For a fixed one, use your own domain (see *Help* in the server).

## TigerVNC (Windows, Linux, macOS)

Install it from [TigerVNC releases](https://github.com/TigerVNC/tigervnc/releases) or your package manager, open the viewer and enter:

```
PHONE_IP::5900
```

The two colons mean "port number". On a phone hotspot, `PHONE_IP` is the gateway shown in your Wi-Fi details.

This connection is not encrypted: use it only on networks you trust.

## Android

- **Any browser:** the easiest option, see [Web browser](#web-browser).
- **[AVNC](https://github.com/gujjwal00/avnc)** (open source): add a server with host `PHONE_IP`, port `5900` and the password. For access from far away, enable its SSH tunnel with the values in the next section.
- **Other VNC viewers:** use the same host, port and password. They only work on the same network unless they can create an SSH tunnel.

## Far away through bore and SSH

The traffic is encrypted by SSH, and only your key can log in.

1. Start the server in mode *Remmina (bore)*. It creates `~/kvncs_key` on the phone and shows `bore.pub:PORT`.
2. Before leaving, copy that key to your computer (for example, connect over the local network, open the file, copy and paste it). On Linux or macOS run `chmod 600 kvncs_key`.
3. Open the tunnel and leave that terminal open (Windows 10 and 11 include `ssh`):
   ```bash
   ssh -N -i kvncs_key -p PORT -L 5901:127.0.0.1:5901 root@bore.pub
   ```
4. Connect your VNC viewer to `localhost::5901`.

In an Android app: SSH host `bore.pub`, SSH port `PORT`, user `root`, private key `kvncs_key`, VNC host `127.0.0.1`, VNC port `5901`.

If you changed the server port, use that port plus 1 instead of `5901`.

If Windows says the key permissions are too open, run this in PowerShell:

```powershell
icacls kvncs_key /inheritance:r /grant:r "$($env:USERNAME):(R)"
```

`bore.pub` is a public third-party relay and its port can change after a reconnect.

## Far away through Cloudflare

1. Untick **Browser** in the server and press *Start*.
2. Install cloudflared on your computer (Windows: `winget install --id Cloudflare.cloudflared`).
3. Run, without `https://`, and leave it open:
   ```bash
   cloudflared access tcp --hostname NAME --url localhost:5901
   ```
4. Connect your VNC viewer to `localhost::5901`.

If you see `no such host`, wait two minutes and try again.
