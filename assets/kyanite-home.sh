#!/bin/sh
# Run as root inside Kyanite. Sets the homepage for Chromium and Firefox ESR.
set -e
D=/usr/share/kyanite/home
URL=file://$D/index.html
mkdir -p $D
cat > $D/index.html <<'HTML'
<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Kyanite Home</title>
<style>
:root{--bg:#dfe7f3;--win:#fff;--ink:#14213d;--dim:#516080;--blue:#2456c8;--line:#b9c7e0}
@media(prefers-color-scheme:dark){:root{--bg:#0e1730;--win:#17223f;--ink:#e8eefc;--dim:#9fb0d4;--blue:#7ea6ff;--line:#2c3d66}}
body{margin:0;min-height:100vh;display:grid;place-items:center;background:linear-gradient(115deg,var(--bg) 60%,var(--line) 60%);color:var(--ink);font:16px/1.5 "Segoe UI",Ubuntu,sans-serif}
main{width:min(720px,94vw);background:var(--win);border:1px solid var(--line);border-top:6px solid var(--blue);border-radius:8px 8px 2px 2px;padding:28px}
h1{margin:0;font-size:2.4rem;font-weight:300}h2{font-size:1rem;margin:28px 0 8px}
input{box-sizing:border-box;width:100%;padding:10px;margin-top:16px;font:inherit;color:inherit;background:transparent;border:1px solid var(--line);border-radius:4px}
ul{list-style:none;margin:0;padding:0}li a{display:flex;flex-wrap:wrap;gap:4px 16px;padding:10px 4px;border-bottom:1px solid var(--line);color:var(--blue);text-decoration:none}
li a:hover,li a:focus-visible{background:var(--bg)}b{min-width:150px}span,p{color:var(--dim)}
</style>
<main><h1>Welcome to Kyanite</h1><p>Your apps and guides, one click away.</p>
<form action="https://duckduckgo.com/"><input name="q" aria-label="Search the web" placeholder="Search the web"></form>
<h2>Apps</h2><ul>
<li><a href="https://stringmanolo.github.io/KyaniteChat/"><b>Kyanite Chat</b><span>Peer-to-peer chat. Currently the original P2P Chat.</span></a></li></ul>
<h2>Documentation</h2><ul>
<li><a href="https://github.com/stringmanolo/kyanitedesktop#readme"><b>Desktop guide</b><span>Commands and components</span></a></li>
<li><a href="https://github.com/stringmanolo/kyanitedesktop/blob/HEAD/docs/ANDROID.md"><b>Android</b><span>Running Kyanite on Android</span></a></li>
<li><a href="https://github.com/stringmanolo/kyanitedesktop/blob/HEAD/docs/VNC_CLIENTS.md"><b>VNC clients</b><span>Connecting to the desktop</span></a></li></ul>
</main></html>
HTML
mkdir -p /etc/chromium/policies/managed /etc/firefox-esr/policies
cat > /etc/chromium/policies/managed/kyanite.json <<J
{"HomepageLocation":"$URL","HomepageIsNewTabPage":false,"ShowHomeButton":true,"RestoreOnStartup":4,"RestoreOnStartupURLs":["$URL"]}
J
P=/etc/firefox-esr/policies/policies.json
if [ -e $P ]; then echo "Kept existing $P"; else
echo "{\"policies\":{\"Homepage\":{\"URL\":\"$URL\",\"StartPage\":\"homepage\"}}}" > $P; fi
cat > /usr/local/bin/kyanite-chat <<'L'
#!/bin/sh
# Own profile, so the proxy flags apply even if Chromium is already open.
tor --RunAsDaemon 1 >/dev/null 2>&1
exec chromium --no-sandbox --disable-gpu --user-data-dir="$HOME/.config/kyanite-chat" --proxy-server=socks5://127.0.0.1:9050 --force-webrtc-ip-handling-policy=disable_non_proxied_udp --app=https://stringmanolo.github.io/KyaniteChat/
L
chmod 755 /usr/local/bin/kyanite-chat
