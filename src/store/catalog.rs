//! The apps of the Kyanite Store and how to install each one.
//!
//! An app is a list of steps. Nothing here goes through a shell (in Kyanite
//! /bin/sh is not a shell): every step is either a program with its
//! arguments or a small file operation done by the desktop itself. To add an
//! app, add an `Entry` to `ENTRIES`.

/// Package manager of the system the desktop runs on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Backend {
    /// Debian / Ubuntu images: `apt-get`.
    Apt,
    /// Kyanite rootfs: `kpkg` (Debian packages, no maintainer scripts).
    Kpkg,
}

impl Backend {
    pub fn name(self) -> &'static str {
        match self {
            Backend::Apt => "apt",
            Backend::Kpkg => "kpkg",
        }
    }
}

pub enum Step {
    /// Refresh the package lists.
    Update,
    /// Install packages from the repositories of the system.
    Install(&'static [&'static str]),
    /// Remove packages (apt-get remove / kpkg del).
    Remove(&'static [&'static str]),
    /// Delete a file or folder of the user. Only paths inside the home folder
    /// are accepted (`~/...`), anything else is refused.
    RemovePath(&'static str),
    /// Run a program as the current user. `~/` at the start of an argument
    /// is the home folder.
    Run(&'static [&'static str]),
    /// Run a program as root (sudo is used when the desktop is not root).
    RunRoot(&'static [&'static str]),
    /// Download a file with curl. One URL per CPU architecture
    /// (`std::env::consts::ARCH`), `"*"` matches any.
    Download {
        urls: &'static [(&'static str, &'static str)],
        dest: &'static str,
    },
    /// Download the newest GitHub release of `repo` and unpack it into `into`.
    /// The asset is `<name>-<tag>-<suffix>.tar.gz`, with one top folder inside.
    /// Nothing is downloaded when that tag is already installed.
    GithubRelease {
        repo: &'static str,
        /// Also the id of the entry (the installed tag is recorded under it).
        name: &'static str,
        suffixes: &'static [(&'static str, &'static str)],
        into: &'static str,
    },
    /// Append a line to a file unless the file already has it.
    AppendLine {
        path: &'static str,
        line: &'static str,
    },
    /// Create or replace a file. `{home}` in the content is the home folder.
    /// With `only_root` the file is written only when running as root.
    Write {
        path: &'static str,
        content: &'static str,
        only_root: bool,
    },
    /// Run another step but never fail the install because of it: an error
    /// is written to the store log and the next step runs anyway.
    Optional(&'static Step),
    /// Run another step only when the store uses this backend.
    On(Backend, &'static Step),
    /// Make GTK3 apps work in the rootfs (kpkg runs no maintainer scripts):
    /// GTK/pixbuf/icon dependencies, GSettings schemas, pixbuf loaders cache,
    /// icon caches, MIME database and /etc/machine-id. Every part is
    /// best-effort, this step never fails (see `installer::gtk_fixup`).
    GtkFixup,
    /// Install the Widevine CDM (DRM for Spotify, Netflix...) into
    /// /usr/lib/chromium/WidevineCdm, where Chromium looks for it. The
    /// current URL of Google's component is asked to its update server (the
    /// file names carry a hash and old ones return 404), see
    /// `installer::widevine`. Needs curl and unzip (installed if missing).
    Widevine,
}

pub struct Entry {
    /// Short unique id.
    pub id: &'static str,
    /// PNG of the app (assets/store/<id>.png, compiled in), so the store shows the
    /// real icon before the app is installed.
    pub icon: &'static [u8],
    pub name: &'static str,
    pub summary: &'static str,
    /// One of `CATEGORIES` (not "All").
    pub category: &'static str,
    /// The .desktop file the app has once installed (decides "installed",
    /// supplies the icon and the launch command).
    pub desktop: &'static str,
    /// Package whose version is shown (as in the package database).
    pub package: &'static str,
    /// Shown as the version while it cannot be read from the system.
    pub version_hint: &'static str,
    /// Package managers this recipe works with.
    pub backends: &'static [Backend],
    /// CPU architectures it is available for (empty: all).
    pub arches: &'static [&'static str],
    pub steps: &'static [Step],
    /// Steps that remove the app (what `Install` put on the system).
    pub uninstall: &'static [Step],
}

pub const CATEGORIES: [&str; 6] = [
    "All",
    "Internet",
    "Development",
    "Office",
    "Graphics",
    "Security",
];

const BOTH: &[Backend] = &[Backend::Apt, Backend::Kpkg];
const APT: &[Backend] = &[Backend::Apt];
const KPKG: &[Backend] = &[Backend::Kpkg];

// VS Code: the official tarball of Microsoft. The launcher runs the `code`
// binary itself (bin/code is a shell script). --no-sandbox and --disable-gpu
// for the same reasons as Chromium.
const VSCODE_X64: &str = "https://update.code.visualstudio.com/latest/linux-x64/stable";
const VSCODE_ARM64: &str = "https://update.code.visualstudio.com/latest/linux-arm64/stable";
const VSCODE_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Visual Studio Code\nComment=Code editor\nExec={home}/.local/opt/vscode/code --no-sandbox --disable-gpu --user-data-dir={home}/.vscode-data %F\nTerminal=false\nIcon={home}/.local/opt/vscode/resources/app/resources/linux/code.png\nCategories=Development;IDE;\nMimeType=text/plain;inode/directory;\nStartupWMClass=Code\n";

// Burp Suite Community: the official Linux installer of PortSwigger (it brings
// its own Java). Debian does not package it. If PortSwigger changes the URLs,
// this is the only place to fix.
const BURP_X64: &str = "https://portswigger.net/burp/releases/startdownload?product=community&type=LinuxX64";
const BURP_ARM64: &str = "https://portswigger.net/burp/releases/startdownload?product=community&type=LinuxArm64";

// Google only publishes Chrome for amd64.
const CHROME_DEB: &str = "https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb";

// Chromium-based browsers refuse to start as root without --no-sandbox, and
// the desktop of Kyanite runs as root inside proot. --disable-gpu: there is no
// GPU in proot, Chromium only works (YouTube included) with software rendering.
// A launcher in
// ~/.local/share/applications replaces the one of the package (same file
// name) and is only written when running as root.
const KYANITE_CHAT_DESKTOP: &str = "[Desktop Entry]\nType=Application\nName=Kyanite Chat\nExec=kyanite-chat\nTerminal=false\nIcon=kyanite-chat\nCategories=Network;\n";
const CHROMIUM_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Chromium\nComment=Web browser\nExec=chromium --no-sandbox --disable-gpu %U\nTerminal=false\nIcon=chromium\nCategories=Network;WebBrowser;\nMimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;\n";
const CHROME_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Google Chrome\nComment=Web browser\nExec=/usr/bin/google-chrome-stable --no-sandbox --disable-gpu %U\nTerminal=false\nIcon=google-chrome\nCategories=Network;WebBrowser;\nMimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;\n";
// Firefox in proot: the tabs crash (SIGSEGV) unless the content sandbox is
// off. This removes a protection against malicious pages, so like the
// Chromium launchers it is only written when running as root.
const FIREFOX_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Firefox ESR\nComment=Web browser\nExec=env MOZ_DISABLE_CONTENT_SANDBOX=1 MOZ_FAKE_NO_SANDBOX=1 firefox-esr %u\nTerminal=false\nIcon=firefox-esr\nCategories=Network;WebBrowser;\nMimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;\n";
// DB Browser for SQLite (Qt5) on Kyanite: its window never shows while Qt
// sets up OpenGL (there is no GPU in proot), so the OpenGL integration is off.
const SQLITEBROWSER_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=DB Browser for SQLite\nComment=SQLite database editor\nExec=env QT_XCB_GL_INTEGRATION=none sqlitebrowser %f\nTerminal=false\nIcon=sqlitebrowser\nCategories=Development;Database;\nMimeType=application/vnd.sqlite3;application/x-sqlite3;\n";
// Wireshark (Qt) on Kyanite: OpenGL integration off, as for DB Browser.
const WIRESHARK_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Wireshark\nComment=Network protocol analyzer\nExec=env QT_XCB_GL_INTEGRATION=none wireshark %f\nTerminal=false\nIcon=org.wireshark.Wireshark\nCategories=Network;Security;\nMimeType=application/vnd.tcpdump.pcap;application/x-pcapng;\n";
// ZAP: the "Core" package of the official releases (add-ons are added from
// inside ZAP). Java runs the jar directly, zap.sh is a shell script. To
// update, change the version in these lines.
const ZAP_URL: &str = "https://github.com/zaproxy/zaproxy/releases/download/v2.17.1/ZAP_2.17.1_Core.zip";
const ZAP_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=ZAP\nComment=Web security testing\nExec=java -jar {home}/.local/opt/ZAP_2.17.1/zap-2.17.1.jar\nTerminal=false\nIcon={home}/.local/share/icons/kyanite-store/zap128x128.png\nCategories=Network;Security;\n";
// kpkg runs no maintainer scripts, so nothing creates the `java` command
const JAVA_LINK: &str = "for j in /usr/lib/jvm/java-21-openjdk-*/bin/java; do ln -sf $j /usr/local/bin/java; done";
// Spotify: web player in a Chromium app window (there is no official client
// for arm64). Same flags as the Chromium launchers; own profile so the login
// is kept. The icon is downloaded next to the launcher (the store shows the
// embedded one before the install).
const SPOTIFY_ICON_URL: &str = "https://raw.githubusercontent.com/StringManolo/KyaniteDesktop/main/assets/store/spotify.png";
const SPOTIFY_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Spotify\nComment=Music streaming\nExec=chromium --no-sandbox --disable-gpu --user-data-dir={home}/.spotify-web --app=https://open.spotify.com\nTerminal=false\nIcon={home}/.local/share/icons/kyanite-store/spotify.png\nCategories=Network;AudioVideo;Audio;Player;\nStartupWMClass=open.spotify.com\n";
// GitKraken: official tarball (arm64 is a "preview" build for now). The page
// www.gitkraken.com/download/linux-gzip-arm is only HTML, this is the real
// file. The launcher registers gitkraken:// so the browser login can return.
const GITKRAKEN_ARM64: &str = "https://api.gitkraken.dev/releases/production/linux/arm64/active/gitkraken-aarch64.tar.gz";
const GITKRAKEN_ICON_URL: &str = "https://raw.githubusercontent.com/StringManolo/KyaniteDesktop/main/assets/store/gitkraken.png";
const GITKRAKEN_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=GitKraken\nComment=Git client\nExec={home}/.local/opt/gitkraken/gitkraken --no-sandbox --disable-gpu %U\nTerminal=false\nIcon={home}/.local/share/icons/kyanite-store/gitkraken.png\nCategories=Development;RevisionControl;\nMimeType=x-scheme-handler/gitkraken;\nStartupWMClass=GitKraken\n";
// Cutter (GUI of Rizin): Debian does not package it and there is no official
// aarch64 build, so .github/workflows/cutter.yml builds it (scripts/build-cutter.sh)
// and uploads it to the `store-cutter` release of this repo. The tarball is
// self-contained (Qt 6, Rizin, Graphviz inside, only glibc >= 2.39 from the
// system) and holds usr/bin/cutter. After running the workflow with a new
// Cutter tag, change CUTTER_VERSION here (it is only the label of the store).
const CUTTER_VERSION: &str = "2.5.0";
const CUTTER_URL: &str = "https://github.com/StringManolo/KyaniteDesktop/releases/download/store-cutter/kyanite-cutter-aarch64.tar.xz";
const CUTTER_ICON_URL: &str = "https://raw.githubusercontent.com/StringManolo/KyaniteDesktop/main/assets/store/cutter.png";
// OpenGL integration off, as for the other Qt apps (no GPU in proot).
const CUTTER_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Cutter\nComment=Reverse engineering platform powered by Rizin\nExec=env QT_XCB_GL_INTEGRATION=none {home}/.local/opt/cutter/usr/bin/cutter %f\nTerminal=false\nIcon={home}/.local/share/icons/kyanite-store/cutter.png\nCategories=Development;Security;\nStartupWMClass=cutter\n";
// Ghidra: the official release has no aarch64 natives, so .github/workflows/ghidra.yml
// builds them (scripts/build-ghidra.sh) and uploads a tarball with Ghidra and a JDK 25
// to the `store-ghidra` release. Java runs directly, ghidraRun is a bash script.
const GHIDRA_VERSION: &str = "12.2";
const GHIDRA_URL: &str = "https://github.com/StringManolo/KyaniteDesktop/releases/download/store-ghidra/kyanite-ghidra-aarch64.tar.xz";
const GHIDRA_ICON_URL: &str = "https://raw.githubusercontent.com/StringManolo/KyaniteDesktop/main/assets/store/ghidra.png";
const GHIDRA_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Ghidra\nComment=Software reverse engineering suite\nExec={home}/.local/opt/ghidra/jdk/bin/java @{home}/.local/opt/ghidra/java.args -cp {home}/.local/opt/ghidra/ghidra/Ghidra/Framework/Utility/lib/Utility.jar ghidra.Ghidra ghidra.GhidraRun\nTerminal=false\nIcon={home}/.local/share/icons/kyanite-store/ghidra.png\nCategories=Development;Security;\nStartupWMClass=ghidra-Ghidra\n";
// Remmina: the launcher of the package runs remmina-file-wrapper, a shell script.
// On Kyanite (no real shell) the binary is run directly.
const REMMINA_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Remmina\nComment=Remote desktop client\nExec=remmina\nTerminal=false\nIcon=org.remmina.Remmina\nCategories=Network;RemoteAccess;\n";
const BURP_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Burp Suite Community\nComment=Web security testing\nExec={home}/BurpSuite/BurpSuiteCommunity\nTerminal=false\nIcon={home}/BurpSuite/.install4j/BurpSuiteCommunity.png\nCategories=Network;Security;\n";
// Kyanite (kpkg): the shell is brush, so the launcher script is given to it.
const BURP_DESKTOP_KPKG: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Burp Suite Community\nComment=Web security testing\nExec=brush {home}/BurpSuite/BurpSuiteCommunity\nTerminal=false\nIcon={home}/BurpSuite/.install4j/BurpSuiteCommunity.png\nCategories=Network;Security;\n";
// The installer is a shell script with binary data appended. brush reads a
// whole script file as UTF-8 and fails, so it gets only the text part with
// -c, with the installer as $0 (it unpacks the data from that file).
const BURP_BRUSH_INSTALL: &str = r#"f="$1"; shift; exec brush -c "$(sed '/^exit \$returnCode/q' "$f")" "$f" "$@""#;
// The JNA of Burp loads "libudev.so", only libudev.so.1 is installed.
const BURP_LIBUDEV_LINK: &str = "d=/usr/lib/$(uname -m)-linux-gnu; [ -e $d/libudev.so ] || ln -s libudev.so.1 $d/libudev.so";

// liblapack.so.3 and libblas.so.3 are in subfolders of the library folder.
const OFFICE_BLAS_LINKS: &str = "d=/usr/lib/$(uname -m)-linux-gnu; for n in lapack blas; do [ -e $d/lib$n.so.3 ] || ln -sf $n/lib$n.so.3 $d/lib$n.so.3; done";
// share/registry/main.xcd is a link to /etc, the real file is in .registry.
const OFFICE_MAIN_XCD: &str = "f=/usr/lib/libreoffice/share/.registry/main.xcd; d=/etc/libreoffice/registry; mkdir -p $d && cp -f $f $d/main.xcd";

// Kyanite Browser: the release tarballs of its own repo. The icon comes inside.
const BROWSER_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=Kyanite Browser\nComment=Lightweight web browser\nExec={home}/.local/opt/kyanite-browser/kyanite-browser %u\nTerminal=false\nIcon={home}/.local/opt/kyanite-browser/kyanite-browser.png\nCategories=Network;WebBrowser;\nMimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;\n";

const KVNCS_DESKTOP: &str = "[Desktop Entry]\nVersion=1.0\nType=Application\nName=KyaniteDesktop VNC Server\nComment=Share this desktop over VNC\nExec={home}/.local/opt/kvncs/kvncs\nTerminal=false\nIcon={home}/.local/share/icons/kyanite-store/kvncs.png\nCategories=Network;RemoteAccess;\n";

/// Runs inside the rootfs: the downloads go next to Remmina's plugins and into PATH.
const KVNC_PLUGIN_INSTALL: &str = r#"d=$(dirname "$(find /usr/lib -name remmina-plugin-vnc.so | head -n1)"); if [ -f "$2" ]; then install -m 755 "$2" /usr/local/bin/cloudflared; fi; install -m 644 "$1" "$d/remmina-plugin-kyanite.so""#;

pub static ENTRIES: &[Entry] = &[
    Entry {
        id: "scite",
        icon: include_bytes!("../../assets/store/scite.png"),
        name: "SciTE",
        summary: "Fast, light text and code editor. Set as the default editor for text files.",
        category: "Development",
        desktop: "SciTE.desktop",
        package: "scite",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            Step::Install(&["mawk", "scite", "xdg-utils"]),
            Step::GtkFixup,
            Step::Run(&[
                "xdg-mime",
                "default",
                "SciTE.desktop",
                "text/plain",
                "inode/x-empty",
            ]),
            // UTF-8 by default
            Step::AppendLine {
                path: "~/.SciTEUser.properties",
                line: "code.page=65001",
            },
            Step::AppendLine {
                path: "~/.SciTEUser.properties",
                line: "character.set=0",
            },
        ],
        uninstall: &[Step::Remove(&["scite"])],
    },
    Entry {
        id: "vscode",
        icon: include_bytes!("../../assets/store/vscode.png"),
        name: "Visual Studio Code",
        summary: "Code editor from Microsoft. Official build, downloaded from Microsoft.",
        category: "Development",
        desktop: "vscode.desktop",
        package: "",
        version_hint: "latest",
        // Kyanite only: the recipe removes tar, never do that with apt
        backends: KPKG,
        arches: &["x86_64", "aarch64"],
        steps: &[
            Step::Update,
            // reinstall tar first, or unpacking VS Code fails
            Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"])),
            Step::Install(&["tar"]),
            Step::Install(&[
                "curl",
                "ca-certificates",
                "gzip",
                "libgtk-3-0t64",
                "libnss3",
                "libgbm1",
                "libasound2t64",
                "libxkbfile1",
                "libsecret-1-0",
                "xdg-utils",
            ]),
            Step::GtkFixup,
            Step::Download {
                urls: &[("x86_64", VSCODE_X64), ("aarch64", VSCODE_ARM64)],
                dest: "~/.cache/kyanite-store/vscode.tar.gz",
            },
            Step::RemovePath("~/.local/opt/vscode"),
            Step::Run(&["mkdir", "-p", "~/.local/opt/vscode"]),
            Step::Run(&[
                "tar",
                "-xzf",
                "~/.cache/kyanite-store/vscode.tar.gz",
                "-C",
                "~/.local/opt/vscode",
                "--strip-components=1",
            ]),
            Step::Write {
                path: "~/.local/share/applications/vscode.desktop",
                content: VSCODE_DESKTOP,
                only_root: false,
            },
            Step::RemovePath("~/.cache/kyanite-store/vscode.tar.gz"),
        ],
        uninstall: &[
            Step::RemovePath("~/.local/opt/vscode"),
            Step::RemovePath("~/.local/share/applications/vscode.desktop"),
            Step::RemovePath("~/.cache/kyanite-store/vscode.tar.gz"),
        ],
    },
    Entry {
        id: "firefox-esr",
        icon: include_bytes!("../../assets/store/firefox-esr.png"),
        name: "Firefox ESR",
        summary: "The Firefox web browser, Extended Support Release from Debian.",
        category: "Internet",
        desktop: "firefox-esr.desktop",
        package: "firefox-esr",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            Step::Install(&["firefox-esr"]),
            Step::GtkFixup,
            Step::Write {
                path: "~/.local/share/applications/firefox-esr.desktop",
                content: FIREFOX_DESKTOP,
                only_root: true,
            },
        ],
        uninstall: &[Step::Remove(&["firefox-esr"]), Step::RemovePath("~/.local/share/applications/firefox-esr.desktop")],
    },
    Entry {
        id: "chromium",
        icon: include_bytes!("../../assets/store/chromium.png"),
        name: "Chromium",
        summary: "Open source web browser (the base of Google Chrome).",
        category: "Internet",
        desktop: "chromium.desktop",
        package: "chromium",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            Step::Install(&["chromium"]),
            Step::GtkFixup,
            Step::Write {
                path: "~/.local/share/applications/chromium.desktop",
                content: CHROMIUM_DESKTOP,
                only_root: true,
            },
        ],
        uninstall: &[Step::Remove(&["chromium"]), Step::RemovePath("~/.local/share/applications/chromium.desktop")],
    },
    Entry {
        id: "kyanite-chat",
        icon: include_bytes!("../../assets/store/kyanite-chat.png"),
        name: "Kyanite Chat",
        summary: "Peer-to-peer encrypted chat.",
        category: "Internet",
        desktop: "kyanite-chat.desktop",
        package: "",
        version_hint: "latest",
        backends: BOTH,
        arches: &["x86_64", "aarch64", "arm"],
        steps: &[
            Step::Update,
            Step::Install(&["chromium", "tor", "curl", "tar", "gzip", "procps"]),
            Step::GtkFixup,
            // The agent turns newlines into spaces, so run the script from a file.
            Step::Write {
                path: "~/.cache/kyanite-home.sh",
                content: include_str!("../../assets/kyanite-home.sh"),
                only_root: false,
            },
            Step::RunRoot(&["sh", "-c", "sh ~/.cache/kyanite-home.sh"]),
            // The commit of the chat that was installed, shown as its version.
            Step::Run(&[
                "sh",
                "-c",
                "mkdir -p ~/.local/share/kyanite-store/versions && cp /usr/local/share/kyanite-chat/.commit ~/.local/share/kyanite-store/versions/kyanite-chat",
            ]),
            Step::Write {
                path: "~/.local/share/applications/chromium.desktop",
                content: CHROMIUM_DESKTOP,
                only_root: true,
            },
            Step::Write {
                path: "~/.local/share/applications/kyanite-chat.desktop",
                content: KYANITE_CHAT_DESKTOP,
                only_root: true,
            },
        ],
        uninstall: &[Step::RemovePath("~/.local/share/applications/kyanite-chat.desktop")],
    },
    Entry {
        id: "chrome",
        icon: include_bytes!("../../assets/store/chrome.png"),
        name: "Google Chrome",
        summary: "Google's web browser. Downloaded from Google (64-bit Intel/AMD only).",
        category: "Internet",
        desktop: "google-chrome.desktop",
        package: "google-chrome-stable",
        version_hint: "latest",
        backends: APT,
        arches: &["x86_64"],
        steps: &[
            Step::Update,
            Step::Download {
                urls: &[("*", CHROME_DEB)],
                dest: "~/.cache/kyanite-store/google-chrome.deb",
            },
            Step::RunRoot(&[
                "apt-get",
                "install",
                "-y",
                "~/.cache/kyanite-store/google-chrome.deb",
            ]),
            Step::GtkFixup,
            Step::Write {
                path: "~/.local/share/applications/google-chrome.desktop",
                content: CHROME_DESKTOP,
                only_root: true,
            },
        ],
        uninstall: &[Step::RunRoot(&["apt-get", "remove", "-y", "google-chrome-stable"]), Step::RemovePath("~/.local/share/applications/google-chrome.desktop"), Step::RemovePath("~/.cache/kyanite-store/google-chrome.deb")],
    },
    Entry {
        id: "thunderbird",
        icon: include_bytes!("../../assets/store/thunderbird.png"),
        name: "Thunderbird",
        summary: "Email, calendar and news client from Mozilla.",
        category: "Internet",
        desktop: "thunderbird.desktop",
        package: "thunderbird",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[Step::Update, Step::Install(&["thunderbird"]), Step::GtkFixup],
        uninstall: &[Step::Remove(&["thunderbird"])],
    },
    Entry {
        id: "geany",
        icon: include_bytes!("../../assets/store/geany.png"),
        name: "Geany",
        summary: "Lightweight IDE with syntax highlighting, build and project support.",
        category: "Development",
        desktop: "geany.desktop",
        package: "geany",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[Step::Update, Step::Install(&["geany"]), Step::GtkFixup],
        uninstall: &[Step::Remove(&["geany"])],
    },
    Entry {
        id: "libreoffice",
        icon: include_bytes!("../../assets/store/libreoffice.png"),
        name: "LibreOffice",
        summary: "Office suite: Writer (documents) and Calc (spreadsheets). Large download.",
        category: "Office",
        desktop: "libreoffice-writer.desktop",
        package: "libreoffice-writer",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // kpkg: ask for the GUI core first, or it also picks core-nogui
            Step::On(Backend::Kpkg, &Step::Install(&["libreoffice-core", "libreoffice-writer", "libreoffice-calc"])),
            Step::On(Backend::Apt, &Step::Install(&["libreoffice-writer", "libreoffice-calc"])),
            // kpkg runs no maintainer scripts: do what they would do
            Step::On(Backend::Kpkg, &Step::RunRoot(&["sh", "-c", OFFICE_BLAS_LINKS])),
            Step::On(Backend::Kpkg, &Step::RunRoot(&["sh", "-c", OFFICE_MAIN_XCD])),
            Step::GtkFixup,
        ],
        uninstall: &[Step::Remove(&["libreoffice-writer", "libreoffice-calc"])],
    },
    Entry {
        id: "evince",
        icon: include_bytes!("../../assets/store/evince.png"),
        name: "Evince",
        summary: "PDF and document viewer from GNOME. Set as the default PDF viewer.",
        category: "Office",
        desktop: "org.gnome.Evince.desktop",
        package: "evince",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // xdg-mime needs awk
            Step::Install(&["mawk", "evince", "xdg-utils"]),
            Step::GtkFixup,
            Step::Run(&["xdg-mime", "default", "org.gnome.Evince.desktop", "application/pdf"]),
        ],
        uninstall: &[Step::Remove(&["evince"])],
    },
    Entry {
        id: "xarchiver",
        icon: include_bytes!("../../assets/store/xarchiver.png"),
        name: "Xarchiver",
        summary: "Open, create and extract ZIP, 7z and other compressed files.",
        category: "Office",
        desktop: "xarchiver.desktop",
        package: "xarchiver",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // xdg-mime needs awk
            Step::Install(&["mawk", "xarchiver", "unzip", "7zip", "xdg-utils"]),
            Step::GtkFixup,
            Step::Run(&[
                "xdg-mime",
                "default",
                "xarchiver.desktop",
                "application/zip",
                "application/x-7z-compressed",
                "application/x-tar",
                "application/x-compressed-tar",
                "application/x-xz-compressed-tar",
            ]),
        ],
        // unzip stays: Spotify (Widevine) uses it
        uninstall: &[Step::Remove(&["xarchiver"])],
    },
    Entry {
        id: "ristretto",
        icon: include_bytes!("../../assets/store/ristretto.png"),
        name: "Ristretto",
        summary: "Fast, light image viewer from Xfce. Set as the default image viewer.",
        category: "Graphics",
        desktop: "org.xfce.ristretto.desktop",
        package: "ristretto",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // xdg-mime needs awk
            Step::Install(&["mawk", "ristretto", "xdg-utils"]),
            Step::GtkFixup,
            Step::Run(&[
                "xdg-mime",
                "default",
                "org.xfce.ristretto.desktop",
                "image/png",
                "image/jpeg",
                "image/gif",
                "image/bmp",
                "image/tiff",
            ]),
        ],
        uninstall: &[Step::Remove(&["ristretto"])],
    },
    Entry {
        id: "mpv",
        icon: include_bytes!("../../assets/store/mpv.png"),
        name: "mpv",
        summary: "Video and audio player. Set as the default player for common formats.",
        category: "Graphics",
        desktop: "mpv.desktop",
        package: "mpv",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // xdg-mime needs awk
            Step::Install(&["mawk", "mpv", "xdg-utils"]),
            Step::GtkFixup,
            // no GPU in proot: draw and decode in software. Lines are appended,
            // the rest of the user's mpv.conf is kept
            Step::On(Backend::Kpkg, &Step::AppendLine {
                path: "~/.config/mpv/mpv.conf",
                line: "vo=x11",
            }),
            Step::On(Backend::Kpkg, &Step::AppendLine {
                path: "~/.config/mpv/mpv.conf",
                line: "hwdec=no",
            }),
            Step::Run(&[
                "xdg-mime",
                "default",
                "mpv.desktop",
                "video/mp4",
                "video/x-matroska",
                "video/webm",
                "video/x-msvideo",
                "video/quicktime",
                "audio/mpeg",
                "audio/mp4",
                "audio/ogg",
                "audio/flac",
                "audio/x-wav",
            ]),
        ],
        uninstall: &[Step::Remove(&["mpv"])],
    },
    Entry {
        id: "sqlitebrowser",
        icon: include_bytes!("../../assets/store/sqlitebrowser.png"),
        name: "DB Browser for SQLite",
        summary: "Inspect and edit SQLite databases.",
        category: "Development",
        desktop: "sqlitebrowser.desktop",
        package: "sqlitebrowser",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // xdg-mime needs awk
            Step::Install(&["mawk", "sqlitebrowser", "xdg-utils"]),
            Step::GtkFixup,
            Step::On(Backend::Kpkg, &Step::Write {
                path: "~/.local/share/applications/sqlitebrowser.desktop",
                content: SQLITEBROWSER_DESKTOP,
                only_root: false,
            }),
            Step::Run(&[
                "xdg-mime",
                "default",
                "sqlitebrowser.desktop",
                "application/vnd.sqlite3",
                "application/x-sqlite3",
            ]),
        ],
        uninstall: &[Step::Remove(&["sqlitebrowser"]), Step::RemovePath("~/.local/share/applications/sqlitebrowser.desktop")],
    },
    Entry {
        id: "filezilla",
        icon: include_bytes!("../../assets/store/filezilla.png"),
        name: "FileZilla",
        summary: "Transfer files with FTP, FTPS and SFTP.",
        category: "Internet",
        desktop: "filezilla.desktop",
        package: "filezilla",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[Step::Update, Step::Install(&["filezilla"]), Step::GtkFixup],
        uninstall: &[Step::Remove(&["filezilla"])],
    },
    Entry {
        id: "wireshark",
        icon: include_bytes!("../../assets/store/wireshark.png"),
        name: "Wireshark",
        summary: "Open and analyse network captures. Live capture may not work without real root.",
        category: "Security",
        desktop: "org.wireshark.Wireshark.desktop",
        package: "wireshark",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // xdg-mime needs awk
            Step::Install(&["mawk", "wireshark", "xdg-utils"]),
            Step::GtkFixup,
            Step::On(Backend::Kpkg, &Step::Write {
                path: "~/.local/share/applications/org.wireshark.Wireshark.desktop",
                content: WIRESHARK_DESKTOP,
                only_root: false,
            }),
            Step::Run(&[
                "xdg-mime",
                "default",
                "org.wireshark.Wireshark.desktop",
                "application/vnd.tcpdump.pcap",
                "application/x-pcapng",
            ]),
        ],
        // older Debian keeps the window in wireshark-qt
        uninstall: &[
            Step::Remove(&["wireshark"]),
            Step::Optional(&Step::Remove(&["wireshark-qt"])),
            Step::RemovePath("~/.local/share/applications/org.wireshark.Wireshark.desktop"),
        ],
    },
    Entry {
        id: "gimp",
        icon: include_bytes!("../../assets/store/gimp.png"),
        name: "GIMP",
        summary: "Image editor for photos, drawing and graphics.",
        category: "Graphics",
        desktop: "gimp.desktop",
        package: "gimp",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            Step::Install(&["gimp"]),
            Step::GtkFixup,
            // GIMP wants an XDG documents folder for its file dialogs
            Step::Optional(&Step::Run(&["mkdir", "-p", "~/Documents", "~/Pictures"])),
        ],
        uninstall: &[Step::Remove(&["gimp"])],
    },
    Entry {
        id: "burpsuite",
        icon: include_bytes!("../../assets/store/burpsuite.png"),
        name: "Burp Suite Community",
        summary: "Web application security testing proxy. Official installer from PortSwigger.",
        category: "Security",
        desktop: "burpsuite.desktop",
        package: "",
        version_hint: "latest",
        backends: BOTH,
        arches: &["x86_64", "aarch64"],
        steps: &[
            Step::Update,
            // the tar of the image cannot unpack the installer: reinstall it
            Step::On(Backend::Kpkg, &Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"]))),
            Step::On(Backend::Kpkg, &Step::Install(&["tar"])),
            // libraries of the bundled Java
            Step::Install(&["libxtst6", "libxext6", "libxrender1", "libxi6", "fontconfig", "libfreetype6", "libudev1"]),
            Step::RunRoot(&["sh", "-c", BURP_LIBUDEV_LINK]),
            Step::Download {
                urls: &[("x86_64", BURP_X64), ("aarch64", BURP_ARM64)],
                dest: "~/.cache/kyanite-store/burpsuite-installer.sh",
            },
            // install4j unattended mode: -q (no questions), -dir (target folder)
            Step::On(Backend::Kpkg, &Step::Run(&[
                "brush",
                "-c",
                BURP_BRUSH_INSTALL,
                "burp-install",
                "~/.cache/kyanite-store/burpsuite-installer.sh",
                "-q",
                "-dir",
                "~/BurpSuite",
            ])),
            Step::On(Backend::Apt, &Step::Run(&[
                "sh",
                "~/.cache/kyanite-store/burpsuite-installer.sh",
                "-q",
                "-dir",
                "~/BurpSuite",
            ])),
            Step::On(Backend::Kpkg, &Step::Write {
                path: "~/.local/share/applications/burpsuite.desktop",
                content: BURP_DESKTOP_KPKG,
                only_root: false,
            }),
            Step::On(Backend::Apt, &Step::Write {
                path: "~/.local/share/applications/burpsuite.desktop",
                content: BURP_DESKTOP,
                only_root: false,
            }),
        ],
        uninstall: &[Step::RemovePath("~/BurpSuite"), Step::RemovePath("~/.local/share/applications/burpsuite.desktop"), Step::RemovePath("~/.cache/kyanite-store/burpsuite-installer.sh")],
    },
    Entry {
        id: "zap",
        icon: include_bytes!("../../assets/store/zap.png"),
        name: "ZAP",
        summary: "Web security proxy and scanner. Official build. Needs Java, large download.",
        category: "Security",
        desktop: "zap.desktop",
        package: "",
        version_hint: "2.17.1",
        // Kyanite only: the Java package name and link are those tested there
        backends: KPKG,
        arches: &["x86_64", "aarch64"],
        steps: &[
            Step::Update,
            // the full JRE: the headless one cannot open windows
            Step::Install(&["openjdk-21-jre", "curl", "ca-certificates", "unzip"]),
            Step::RunRoot(&["sh", "-c", JAVA_LINK]),
            Step::GtkFixup,
            Step::Download {
                urls: &[("*", ZAP_URL)],
                dest: "~/.cache/kyanite-store/zap.zip",
            },
            Step::RemovePath("~/.local/opt/ZAP_2.17.1"),
            Step::Run(&["mkdir", "-p", "~/.local/opt", "~/.local/share/icons/kyanite-store"]),
            // the zip holds a ZAP_2.17.1/ folder
            Step::Run(&["unzip", "-q", "-o", "~/.cache/kyanite-store/zap.zip", "-d", "~/.local/opt"]),
            // the icon is inside the jar
            Step::Run(&[
                "unzip",
                "-j",
                "-o",
                "~/.local/opt/ZAP_2.17.1/zap-2.17.1.jar",
                "resource/zap128x128.png",
                "-d",
                "~/.local/share/icons/kyanite-store",
            ]),
            Step::Write {
                path: "~/.local/share/applications/zap.desktop",
                content: ZAP_DESKTOP,
                only_root: false,
            },
            Step::RemovePath("~/.cache/kyanite-store/zap.zip"),
        ],
        // ~/.ZAP (sessions, settings, add-ons) and Java stay
        uninstall: &[
            Step::RemovePath("~/.local/opt/ZAP_2.17.1"),
            Step::RemovePath("~/.local/share/applications/zap.desktop"),
            Step::RemovePath("~/.local/share/icons/kyanite-store/zap128x128.png"),
            Step::RemovePath("~/.cache/kyanite-store/zap.zip"),
        ],
    },
    Entry {
        id: "spotify",
        icon: include_bytes!("../../assets/store/spotify.png"),
        name: "Spotify",
        summary: "Music streaming. Web player in its own window (Widevine is installed with it).",
        category: "Internet",
        desktop: "spotify.desktop",
        package: "chromium",
        version_hint: "web",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            Step::Install(&["chromium", "curl", "ca-certificates"]),
            Step::GtkFixup,
            Step::Widevine,
            Step::Run(&["mkdir", "-p", "~/.local/share/icons/kyanite-store"]),
            Step::Download {
                urls: &[("*", SPOTIFY_ICON_URL)],
                dest: "~/.local/share/icons/kyanite-store/spotify.png",
            },
            Step::Write {
                path: "~/.local/share/applications/spotify.desktop",
                content: SPOTIFY_DESKTOP,
                only_root: false,
            },
        ],
        // chromium is not removed: the Chromium entry and others may use it
        uninstall: &[
            Step::RemovePath("~/.local/share/applications/spotify.desktop"),
            Step::RemovePath("~/.local/share/icons/kyanite-store/spotify.png"),
            Step::RemovePath("~/.spotify-web"),
        ],
    },
    Entry {
        id: "gitkraken",
        icon: include_bytes!("../../assets/store/gitkraken.png"),
        name: "GitKraken",
        summary: "Graphical Git client. Official build from GitKraken (arm64 preview). Needs a GitKraken account.",
        category: "Development",
        desktop: "gitkraken.desktop",
        package: "",
        version_hint: "latest",
        // Kyanite only: the recipe reinstalls tar, never do that with apt
        backends: KPKG,
        arches: &["aarch64"],
        steps: &[
            Step::Update,
            // same as VS Code: reinstall tar first, or unpacking can fail
            Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"])),
            Step::Install(&["tar"]),
            Step::Install(&[
                "curl",
                "ca-certificates",
                "gzip",
                "git",
                "libgtk-3-0t64",
                "libnss3",
                "libgbm1",
                "libasound2t64",
                "libxkbfile1",
                "libsecret-1-0",
                "xdg-utils",
            ]),
            Step::GtkFixup,
            Step::Download {
                urls: &[("aarch64", GITKRAKEN_ARM64)],
                dest: "~/.cache/kyanite-store/gitkraken.tar.gz",
            },
            Step::RemovePath("~/.local/opt/gitkraken"),
            Step::Run(&["mkdir", "-p", "~/.local/opt"]),
            // the tarball holds a gitkraken/ folder
            Step::Run(&[
                "tar",
                "-xzf",
                "~/.cache/kyanite-store/gitkraken.tar.gz",
                "-C",
                "~/.local/opt",
            ]),
            Step::Run(&["mkdir", "-p", "~/.local/share/icons/kyanite-store"]),
            Step::Download {
                urls: &[("*", GITKRAKEN_ICON_URL)],
                dest: "~/.local/share/icons/kyanite-store/gitkraken.png",
            },
            Step::Write {
                path: "~/.local/share/applications/gitkraken.desktop",
                content: GITKRAKEN_DESKTOP,
                only_root: false,
            },
            Step::Optional(&Step::Run(&[
                "xdg-mime",
                "default",
                "gitkraken.desktop",
                "x-scheme-handler/gitkraken",
            ])),
            Step::RemovePath("~/.cache/kyanite-store/gitkraken.tar.gz"),
        ],
        uninstall: &[
            Step::RemovePath("~/.local/opt/gitkraken"),
            Step::RemovePath("~/.local/share/applications/gitkraken.desktop"),
            Step::RemovePath("~/.local/share/icons/kyanite-store/gitkraken.png"),
            Step::RemovePath("~/.cache/kyanite-store/gitkraken.tar.gz"),
        ],
    },
    Entry {
        id: "cutter",
        icon: include_bytes!("../../assets/store/cutter.png"),
        name: "Cutter",
        summary: "Reverse engineering GUI powered by Rizin: disassembler, decompiler view, graphs, hex editor. Built by Kyanite (large download).",
        category: "Security",
        desktop: "cutter.desktop",
        package: "",
        version_hint: CUTTER_VERSION,
        backends: BOTH,
        // the tarball is built for aarch64 only (cutter.yml)
        arches: &["aarch64"],
        steps: &[
            Step::Update,
            // kpkg: same as VS Code, reinstall tar first or unpacking can fail
            Step::On(Backend::Kpkg, &Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"]))),
            // xz-utils: tar needs `xz` for .tar.xz; fontconfig, fonts and xkb-data:
            // Qt needs fonts and keyboard layouts and the tarball does not carry them
            Step::Install(&[
                "tar",
                "xz-utils",
                "curl",
                "ca-certificates",
                "fontconfig",
                "fonts-dejavu-core",
                "xkb-data",
            ]),
            Step::Download {
                urls: &[("aarch64", CUTTER_URL)],
                dest: "~/.cache/kyanite-store/cutter.tar.xz",
            },
            Step::RemovePath("~/.local/opt/cutter"),
            Step::Run(&["mkdir", "-p", "~/.local/opt/cutter", "~/.local/share/icons/kyanite-store"]),
            // the tarball holds usr/bin/cutter, usr/lib, usr/plugins...
            Step::Run(&[
                "tar",
                "-xJf",
                "~/.cache/kyanite-store/cutter.tar.xz",
                "-C",
                "~/.local/opt/cutter",
            ]),
            Step::Download {
                urls: &[("*", CUTTER_ICON_URL)],
                dest: "~/.local/share/icons/kyanite-store/cutter.png",
            },
            Step::Write {
                path: "~/.local/share/applications/cutter.desktop",
                content: CUTTER_DESKTOP,
                only_root: false,
            },
            Step::RemovePath("~/.cache/kyanite-store/cutter.tar.xz"),
        ],
        // ~/.local/share/rizin (projects, settings) and the fonts stay
        uninstall: &[
            Step::RemovePath("~/.local/opt/cutter"),
            Step::RemovePath("~/.local/share/applications/cutter.desktop"),
            Step::RemovePath("~/.local/share/icons/kyanite-store/cutter.png"),
            Step::RemovePath("~/.cache/kyanite-store/cutter.tar.xz"),
        ],
    },
    Entry {
        id: "ghidra",
        icon: include_bytes!("../../assets/store/ghidra.png"),
        name: "Ghidra",
        summary: "Reverse engineering suite from the NSA: disassembler and decompiler. Java included (large download).",
        category: "Security",
        desktop: "ghidra.desktop",
        package: "",
        version_hint: GHIDRA_VERSION,
        backends: BOTH,
        // the tarball is built for aarch64 only (ghidra.yml)
        arches: &["aarch64"],
        steps: &[
            Step::Update,
            Step::On(Backend::Kpkg, &Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"]))),
            // libraries and fonts the Java GUI needs
            Step::Install(&[
                "tar",
                "xz-utils",
                "curl",
                "ca-certificates",
                "libxext6",
                "libxrender1",
                "libxtst6",
                "libxi6",
                "libfreetype6",
                "fontconfig",
                "fonts-dejavu-core",
            ]),
            Step::Download {
                urls: &[("aarch64", GHIDRA_URL)],
                dest: "~/.cache/kyanite-store/ghidra.tar.xz",
            },
            Step::RemovePath("~/.local/opt/ghidra"),
            Step::Run(&["mkdir", "-p", "~/.local/opt/ghidra", "~/.local/share/icons/kyanite-store"]),
            Step::Run(&[
                "tar",
                "-xJf",
                "~/.cache/kyanite-store/ghidra.tar.xz",
                "-C",
                "~/.local/opt/ghidra",
            ]),
            Step::Download {
                urls: &[("*", GHIDRA_ICON_URL)],
                dest: "~/.local/share/icons/kyanite-store/ghidra.png",
            },
            Step::Write {
                path: "~/.local/share/applications/ghidra.desktop",
                content: GHIDRA_DESKTOP,
                only_root: false,
            },
            Step::RemovePath("~/.cache/kyanite-store/ghidra.tar.xz"),
        ],
        // projects and settings of the user stay
        uninstall: &[
            Step::RemovePath("~/.local/opt/ghidra"),
            Step::RemovePath("~/.local/share/applications/ghidra.desktop"),
            Step::RemovePath("~/.local/share/icons/kyanite-store/ghidra.png"),
            Step::RemovePath("~/.cache/kyanite-store/ghidra.tar.xz"),
        ],
    },
    Entry {
        id: "remmina",
        icon: include_bytes!("../../assets/store/remmina.png"),
        name: "Remmina",
        summary: "Remote desktop client: RDP, VNC and SSH.",
        category: "Internet",
        desktop: "org.remmina.Remmina.desktop",
        package: "remmina",
        version_hint: "",
        backends: BOTH,
        arches: &[],
        steps: &[
            Step::Update,
            // the plugins are only "recommended" by the package: ask for them
            Step::Install(&["remmina", "remmina-plugin-rdp", "remmina-plugin-vnc"]),
            Step::GtkFixup,
            Step::On(Backend::Kpkg, &Step::Write {
                path: "~/.local/share/applications/org.remmina.Remmina.desktop",
                content: REMMINA_DESKTOP,
                only_root: false,
            }),
            // Kyanite VNC protocols: gtk-vnc viewer, ssh and cloudflared tunnels
            Step::Optional(&Step::Install(&["libgtk-vnc-2.0-0", "openssh-client", "ssh-askpass", "curl", "jq", "ca-certificates"])),
            Step::Run(&["mkdir", "-p", "~/.local/share"]),
            Step::Download {
                urls: &[("aarch64", "https://github.com/StringManolo/KyaniteDesktop/releases/download/store-kvncs/remmina-plugin-kyanite-aarch64.so"), ("arm", "https://github.com/StringManolo/KyaniteDesktop/releases/download/store-kvncs/remmina-plugin-kyanite-armv7.so")],
                dest: "~/.local/share/kyanite-kvnc.so",
            },
            Step::Optional(&Step::Download {
                urls: &[("aarch64", "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64"), ("arm", "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm")],
                dest: "~/.local/share/kyanite-cloudflared",
            }),
            Step::RunRoot(&["sh", "-c", KVNC_PLUGIN_INSTALL, "sh",
                "~/.local/share/kyanite-kvnc.so", "~/.local/share/kyanite-cloudflared"]),
        ],
        // saved connections stay
        uninstall: &[
            Step::Remove(&["remmina", "remmina-plugin-rdp", "remmina-plugin-vnc"]),
            Step::RemovePath("~/.local/share/applications/org.remmina.Remmina.desktop"),
            Step::Optional(&Step::RunRoot(&["sh", "-c", "rm -f /usr/lib/*/remmina/plugins/remmina-plugin-kyanite.so"])),
        ],
    },
    Entry {
        id: "kvncs",
        icon: include_bytes!("../../assets/store/kvncs.png"),
        name: "KyaniteDesktop VNC Server",
        summary: "KVNCS: see and control this desktop from another device over VNC.",
        category: "Internet",
        desktop: "kvncs.desktop",
        package: "",
        version_hint: "1.5",
        backends: BOTH,
        arches: &["aarch64", "arm"],
        steps: &[
            Step::Update,
            Step::On(Backend::Kpkg, &Step::RunRoot(&["kpkg", "add", "mawk", "net-tools", "grep", "xauth", "--force"])),
            Step::On(Backend::Kpkg, &Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"]))),
            Step::On(Backend::Kpkg, &Step::RunRoot(&["kpkg", "add", "tar", "--force"])),
            Step::On(Backend::Apt, &Step::Install(&["tar"])),
            Step::Install(&["x11vnc", "curl", "ca-certificates", "openssh-server", "openssh-client"]),
            Step::Run(&["mkdir", "-p", "~/.local/opt/kvncs", "~/.local/share/icons/kyanite-store"]),
            Step::Download {
                urls: &[("aarch64", "https://github.com/StringManolo/KyaniteDesktop/releases/download/store-kvncs/kvncs-aarch64"), ("arm", "https://github.com/StringManolo/KyaniteDesktop/releases/download/store-kvncs/kvncs-armv7")],
                dest: "~/.local/opt/kvncs/kvncs",
            },
            Step::Download {
                urls: &[("aarch64", "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm64"),
                    ("arm", "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-arm")],
                dest: "~/.local/opt/kvncs/cloudflared",
            },
            Step::Run(&["chmod", "+x", "~/.local/opt/kvncs/cloudflared"]),
            Step::Download {
                urls: &[("*", "https://github.com/novnc/noVNC/archive/refs/tags/v1.6.0.tar.gz")],
                dest: "~/.local/opt/kvncs/novnc.tar.gz",
            },
            Step::Download {
                urls: &[("aarch64", "https://github.com/ekzhang/bore/releases/download/v0.6.0/bore-v0.6.0-aarch64-unknown-linux-musl.tar.gz"),
                    ("arm", "https://github.com/ekzhang/bore/releases/download/v0.6.0/bore-v0.6.0-armv7-unknown-linux-musleabihf.tar.gz")],
                dest: "~/.local/opt/kvncs/bore.tar.gz",
            },
            Step::Run(&["tar", "-xzf", "~/.local/opt/kvncs/bore.tar.gz", "-C", "~/.local/opt/kvncs"]),
            Step::Run(&["mkdir", "-p", "~/.local/opt/kvncs/novnc"]),
            Step::Run(&["tar", "-xzf", "~/.local/opt/kvncs/novnc.tar.gz", "-C", "~/.local/opt/kvncs/novnc", "--strip-components=1"]),
            Step::Run(&["chmod", "+x", "~/.local/opt/kvncs/kvncs"]),
            Step::Download {
                urls: &[("*", "https://raw.githubusercontent.com/StringManolo/KyaniteDesktop/main/assets/store/kvncs.png")],
                dest: "~/.local/share/icons/kyanite-store/kvncs.png",
            },
            Step::Write {
                path: "~/.local/share/applications/kvncs.desktop",
                content: KVNCS_DESKTOP,
                only_root: false,
            },
        ],
        uninstall: &[
            Step::RemovePath("~/.local/opt/kvncs"),
            Step::RemovePath("~/.local/share/applications/kvncs.desktop"),
            Step::RemovePath("~/.local/share/icons/kyanite-store/kvncs.png"),
        ],
    },
    Entry {
        id: "kyanite-browser",
        icon: include_bytes!("../../assets/store/kyanite-browser.png"),
        name: "Kyanite Browser",
        summary: "Lightweight web browser rendered on the CPU (prototype).",
        category: "Internet",
        desktop: "kyanite-browser.desktop",
        package: "",
        version_hint: "latest",
        backends: BOTH,
        arches: &["aarch64", "arm"],
        steps: &[
            Step::Update,
            // same as VS Code: reinstall tar first, or unpacking can fail
            Step::On(Backend::Kpkg, &Step::Optional(&Step::RunRoot(&["kpkg", "del", "tar", "--force"]))),
            Step::Install(&["tar", "gzip", "curl"]),
            Step::Install(&[
                "libxkbcommon-x11-0",
                "libxkbcommon0",
                "libx11-6",
                "libx11-xcb1",
                "libxcb1",
                "libxcb-xkb1",
                "libxext6",
                "libxfixes3",
                "libxi6",
                "libxcursor1",
                "libfontconfig1",
                "fonts-dejavu-core",
                "ca-certificates",
                "fonts-noto-cjk",
                "fonts-noto-color-emoji",
            ]),
            Step::GithubRelease {
                repo: "StringManolo/kyanite-browser",
                name: "kyanite-browser",
                suffixes: &[("aarch64", "arm64"), ("arm", "armhf")],
                into: "~/.local/opt/kyanite-browser",
            },
            Step::Write {
                path: "~/.local/share/applications/kyanite-browser.desktop",
                content: BROWSER_DESKTOP,
                only_root: false,
            },
        ],
        uninstall: &[
            Step::RemovePath("~/.local/opt/kyanite-browser"),
            Step::RemovePath("~/.local/share/applications/kyanite-browser.desktop"),
        ],
    },
];

impl Entry {
    /// Is there a recipe for this package manager and CPU?
    pub fn available(&self, backend: Option<Backend>) -> Result<(), String> {
        let arch = std::env::consts::ARCH;
        if !self.arches.is_empty() && !self.arches.contains(&arch) {
            return Err(format!("Not available for {}", arch));
        }
        match backend {
            None => Err("No package manager found".to_string()),
            Some(b) if !self.backends.contains(&b) => {
                Err(format!("Not available with {}", b.name()))
            }
            Some(_) => Ok(()),
        }
    }
}

impl Step {
    /// What the store shows while the step runs.
    pub fn label(&self) -> String {
        match self {
            Step::Update => "Updating package lists".to_string(),
            Step::Install(_) => "Installing packages".to_string(),
            Step::Remove(_) => "Removing packages".to_string(),
            Step::RemovePath(_) => "Removing files".to_string(),
            Step::Run(a) | Step::RunRoot(a) => match a.first() {
                _ if a.iter().any(|p| p.ends_with("installer.sh")) => "Running the installer".to_string(),
                Some(p) if p.ends_with("xdg-mime") || *p == "xdg-mime" => {
                    "Setting default application".to_string()
                }
                Some(p) if p.contains("installer") => "Running the installer".to_string(),
                _ => "Configuring".to_string(),
            },
            Step::Download { .. } | Step::GithubRelease { .. } => "Downloading".to_string(),
            Step::AppendLine { .. } | Step::Write { .. } => "Configuring".to_string(),
            Step::Optional(s) => s.label(),
            Step::GtkFixup => "Preparing the graphical libraries".to_string(),
            Step::Widevine => "Installing Widevine (DRM)".to_string(),
            Step::On(_, inner) => inner.label(),
        }
    }
}

#[cfg(test)]
mod script_tests {
    /// The agent sends a command as one line: newlines in a script become spaces.
    #[test]
    fn plugin_script_is_one_line() {
        assert!(!super::KVNC_PLUGIN_INSTALL.contains(['\n', '\t']));
    }
}
