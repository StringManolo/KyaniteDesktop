//! Generation of the Openbox configuration (theme, rc.xml, root menu) and of
//! the X resources used by xterm. Replaces the old awk/xrdb shell logic.

use std::path::Path;

use crate::config::Config;
use crate::util;

pub const MARKER: &str = "kyanite-generated";

pub const THEMERC: &str = "\
# Kyanite Openbox Theme

border.width: 1
padding.width: 3
padding.height: 2

window.handle.width: 0
window.client.padding.width: 1
window.client.padding.height: 1

window.label.text.justify: center

window.active.title.bg: flat
window.active.title.bg.color: #263746
window.active.label.bg: parentrelative
window.active.label.text.color: #E8F7FA
window.active.border.color: #303942
window.active.client.color: #17232D

window.inactive.title.bg: flat
window.inactive.title.bg.color: #353B42
window.inactive.label.bg: parentrelative
window.inactive.label.text.color: #B5C0C8
window.inactive.border.color: #303942
window.inactive.client.color: #17232D

window.*.button.*.bg: parentrelative

window.active.button.*.image.color: #E8F7FA
window.inactive.button.*.image.color: #A0ADB7

window.active.button.*.hover.bg: flat
window.active.button.*.hover.bg.color: #36C5D8
window.active.button.*.hover.image.color: #10232B

window.active.button.*.pressed.bg: flat
window.active.button.*.pressed.bg.color: #208C9C

menu.border.width: 1
menu.border.color: #263746
menu.overlap: 0

menu.items.bg: flat
menu.items.bg.color: #202B35
menu.items.text.color: #E0EAF0
menu.items.disabled.text.color: #71818D

menu.items.active.bg: flat
menu.items.active.bg.color: #176F82
menu.items.active.text.color: #FFFFFF

menu.title.bg: flat
menu.title.bg.color: #263746
menu.title.text.color: #55D6E8

osd.border.width: 1
osd.border.color: #303942
osd.bg: flat
osd.bg.color: #202B35
osd.label.text.color: #E8F7FA
";

/// Terminal look (set through RESOURCE_MANAGER, no xrdb needed).
pub fn xres(cfg: &Config) -> Vec<(&'static str, String)> {
    let color = cfg.terminal_color.clone();
    let opacity = cfg.terminal_opacity.min(100);
    // urxvt pseudo-transparency: shading darkens the wallpaper, the tint colours it (white = none).
    let tint = if color.eq_ignore_ascii_case("#000000") { "#ffffff".to_string() } else { color.clone() };
    let fixed = [
        ("XTerm*title", "Terminal"),
        ("XTerm*allowTitleOps", "false"),
        ("XTerm*faceName", "Monospace"),
        ("XTerm*faceSize", "10"),
        ("XTerm*foreground", "#E8F7FA"),
        ("XTerm*cursorColor", "#55D6E8"),
        ("XTerm*scrollBar", "false"),
        ("XTerm*saveLines", "10000"),
        ("XTerm*selectToClipboard", "true"),
        ("XTerm*metaSendsEscape", "true"),
        ("XTerm*utf8", "1"),
        ("XTerm*VT100.translations", "#override Ctrl Shift <Key>V: insert-selection(CLIPBOARD) \\n Shift <Key>Insert: insert-selection(CLIPBOARD) \\n Ctrl <Key>Insert: copy-selection(CLIPBOARD)"),
        ("URxvt*title", "Terminal"),
        ("URxvt*font", "xft:Monospace:size=10"),
        ("URxvt*foreground", "#E8F7FA"),
        ("URxvt*cursorColor", "#55D6E8"),
        ("URxvt*scrollBar", "false"),
        ("URxvt*saveLines", "10000"),
        ("URxvt*perl-ext-common", "default,kyanite-clip"),
        ("URxvt*keysym.Control-Shift-V", "eval:paste_clipboard"),
        ("URxvt*keysym.Shift-Insert", "eval:paste_clipboard"),
        ("URxvt*keysym.Control-Insert", "eval:selection_to_clipboard"),
        ("URxvt*keysym.Control-Shift-F9", "kyanite-clip:all"),
        ("URxvt*loginShell", "true"),
        ("URxvt*iso14755", "false"),
        ("URxvt*iso14755_52", "false"),
    ];
    let mut out: Vec<(&'static str, String)> =
        fixed.iter().map(|(k, v)| (*k, v.to_string())).collect();
    out.push(("XTerm*background", color.clone()));
    out.push(("URxvt*background", color));
    let real = cfg.terminal_transparency == "real";
    if real {
        // true alpha: a 32 bit window, blended by xcompmgr
        out.retain(|(k, _)| *k != "URxvt*background");
        out.push(("URxvt*background", format!("[{}]{}", opacity, cfg.terminal_color)));
    }
    out.push(("URxvt*depth", if real { "32" } else { "24" }.to_string()));
    out.push(("URxvt*transparent", (!real && opacity < 100).to_string()));
    out.push(("URxvt*shading", (100 - opacity).to_string()));
    out.push(("URxvt*tintColor", tint));
    out
}

const RC: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- kyanite-generated: put your own file in ~/.config/kyanite/openbox-rc.xml to override -->
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <resistance>
    <strength>10</strength>
    <screen_edge_strength>20</screen_edge_strength>
  </resistance>
  <focus>
    <focusNew>yes</focusNew>
    <followMouse>no</followMouse>
    <focusLast>yes</focusLast>
    <underMouse>no</underMouse>
    <focusDelay>200</focusDelay>
    <raiseOnFocus>no</raiseOnFocus>
  </focus>
  <placement>
    <policy>Smart</policy>
    <center>yes</center>
    <monitor>Primary</monitor>
    <primaryMonitor>1</primaryMonitor>
  </placement>
  <theme>
    <name>Kyanite</name>
    <titleLayout>LIMC</titleLayout>
    <keepBorder>yes</keepBorder>
    <animateIconify>no</animateIconify>
    <font place="ActiveWindow"><name>sans</name><size>9</size><weight>bold</weight><slant>normal</slant></font>
    <font place="InactiveWindow"><name>sans</name><size>9</size><weight>bold</weight><slant>normal</slant></font>
    <font place="MenuHeader"><name>sans</name><size>9</size><weight>normal</weight><slant>normal</slant></font>
    <font place="MenuItem"><name>sans</name><size>9</size><weight>normal</weight><slant>normal</slant></font>
    <font place="ActiveOnScreenDisplay"><name>sans</name><size>9</size><weight>bold</weight><slant>normal</slant></font>
    <font place="InactiveOnScreenDisplay"><name>sans</name><size>9</size><weight>bold</weight><slant>normal</slant></font>
  </theme>
  <desktops>
    <number>4</number>
    <firstdesk>1</firstdesk>
    <names>
      <name>1</name>
      <name>2</name>
      <name>3</name>
      <name>4</name>
    </names>
    <popupTime>875</popupTime>
  </desktops>
  <resize>
    <drawContents>yes</drawContents>
    <popupShow>Nonpixel</popupShow>
    <popupPosition>Center</popupPosition>
    <popupFixedPosition><x>10</x><y>10</y></popupFixedPosition>
  </resize>
  <margins>
    <top>@MARGIN_TOP@</top>
    <bottom>@MARGIN_BOTTOM@</bottom>
    <left>@MARGIN_LEFT@</left>
    <right>@MARGIN_RIGHT@</right>
  </margins>
  <dock>
    <position>TopLeft</position>
    <floatingX>0</floatingX>
    <floatingY>0</floatingY>
    <noStrut>no</noStrut>
    <stacking>Above</stacking>
    <direction>Vertical</direction>
    <autoHide>no</autoHide>
    <hideDelay>300</hideDelay>
    <showDelay>300</showDelay>
    <moveButton>Middle</moveButton>
  </dock>
  <keyboard>
    <chainQuitKey>C-g</chainQuitKey>
    <keybind key="C-A-Left"><action name="GoToDesktop"><to>left</to><wrap>no</wrap></action></keybind>
    <keybind key="C-A-Right"><action name="GoToDesktop"><to>right</to><wrap>no</wrap></action></keybind>
    <keybind key="W-F1"><action name="GoToDesktop"><to>1</to></action></keybind>
    <keybind key="W-F2"><action name="GoToDesktop"><to>2</to></action></keybind>
    <keybind key="W-F3"><action name="GoToDesktop"><to>3</to></action></keybind>
    <keybind key="W-F4"><action name="GoToDesktop"><to>4</to></action></keybind>
    <keybind key="A-Tab">
      <action name="NextWindow"><finalactions><action name="Focus"/><action name="Raise"/><action name="Unshade"/></finalactions></action>
    </keybind>
    <keybind key="A-S-Tab">
      <action name="PreviousWindow"><finalactions><action name="Focus"/><action name="Raise"/><action name="Unshade"/></finalactions></action>
    </keybind>
    <keybind key="A-F4"><action name="Close"/></keybind>
    <keybind key="A-Escape"><action name="Lower"/><action name="FocusToBottom"/><action name="Unfocus"/></keybind>
    <keybind key="A-space"><action name="ShowMenu"><menu>client-menu</menu></action></keybind>
    <keybind key="W-d"><action name="ToggleShowDesktop"/></keybind>
    <keybind key="W-Up"><action name="Maximize"/></keybind>
    <keybind key="W-Down"><action name="Unmaximize"/></keybind>
    <keybind key="W-Return"><action name="Execute"><command>@TERMINAL@</command></action></keybind>
    <keybind key="W-Right"><action name="Execute"><command>@SELF@ next</command></action></keybind>
    <keybind key="W-Left"><action name="Execute"><command>@SELF@ prev</command></action></keybind>
  </keyboard>
  <mouse>
    <dragThreshold>1</dragThreshold>
    <doubleClickTime>500</doubleClickTime>
    <screenEdgeWarpTime>0</screenEdgeWarpTime>
    <screenEdgeWarpMouse>false</screenEdgeWarpMouse>
    <context name="Frame">
      <mousebind button="A-Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="A-Left" action="Click"><action name="Unshade"/></mousebind>
      <mousebind button="A-Left" action="Drag"><action name="Move"/></mousebind>
      <mousebind button="A-Right" action="Press"><action name="Focus"/><action name="Raise"/><action name="Unshade"/></mousebind>
      <mousebind button="A-Right" action="Drag"><action name="Resize"/></mousebind>
      <mousebind button="A-Middle" action="Press"><action name="Lower"/><action name="FocusToBottom"/><action name="Unfocus"/></mousebind>
    </context>
    <context name="Titlebar">
      <mousebind button="Left" action="Drag"><action name="Move"/></mousebind>
      <mousebind button="Left" action="DoubleClick"><action name="ToggleMaximize"/></mousebind>
    </context>
    <context name="Titlebar Top Right Bottom Left TLCorner TRCorner BRCorner BLCorner">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/><action name="Unshade"/></mousebind>
      <mousebind button="Right" action="Press"><action name="Focus"/><action name="Raise"/><action name="ShowMenu"><menu>client-menu</menu></action></mousebind>
    </context>
    <context name="Top">
      <mousebind button="Left" action="Drag"><action name="Resize"><edge>top</edge></action></mousebind>
    </context>
    <context name="Left">
      <mousebind button="Left" action="Drag"><action name="Resize"><edge>left</edge></action></mousebind>
    </context>
    <context name="Right">
      <mousebind button="Left" action="Drag"><action name="Resize"><edge>right</edge></action></mousebind>
    </context>
    <context name="Bottom">
      <mousebind button="Left" action="Drag"><action name="Resize"><edge>bottom</edge></action></mousebind>
    </context>
    <context name="TRCorner BRCorner TLCorner BLCorner">
      <mousebind button="Left" action="Drag"><action name="Resize"/></mousebind>
    </context>
    <context name="Client">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Middle" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Right" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
    </context>
    <context name="Icon">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/><action name="ShowMenu"><menu>client-menu</menu></action></mousebind>
      <mousebind button="Right" action="Press"><action name="Focus"/><action name="Raise"/><action name="ShowMenu"><menu>client-menu</menu></action></mousebind>
    </context>
    <context name="AllDesktops">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Left" action="Click"><action name="ToggleOmnipresent"/></mousebind>
    </context>
    <context name="Shade">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Left" action="Click"><action name="ToggleShade"/></mousebind>
    </context>
    <context name="Iconify">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Left" action="Click"><action name="Iconify"/></mousebind>
    </context>
    <context name="Maximize">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Left" action="Click"><action name="ToggleMaximize"/></mousebind>
    </context>
    <context name="Close">
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
      <mousebind button="Left" action="Click"><action name="Close"/></mousebind>
    </context>
    <context name="Desktop">
      <mousebind button="Up" action="Click"><action name="GoToDesktop"><to>previous</to></action></mousebind>
      <mousebind button="Down" action="Click"><action name="GoToDesktop"><to>next</to></action></mousebind>
      <mousebind button="Left" action="Press"><action name="Focus"/><action name="Raise"/></mousebind>
    </context>
    <context name="Root">
      <mousebind button="Middle" action="Press"><action name="ShowMenu"><menu>client-list-combined-menu</menu></action></mousebind>
      <mousebind button="Right" action="Press"><action name="ShowMenu"><menu>root-menu</menu></action></mousebind>
    </context>
    <context name="MoveResize">
      <mousebind button="Up" action="Click"><action name="GoToDesktop"><to>previous</to></action></mousebind>
      <mousebind button="Down" action="Click"><action name="GoToDesktop"><to>next</to></action></mousebind>
    </context>
  </mouse>
  <menu>
    <file>menu.xml</file>
    <hideDelay>200</hideDelay>
    <middle>no</middle>
    <submenuShowDelay>100</submenuShowDelay>
    <submenuHideDelay>400</submenuHideDelay>
    <showIcons>yes</showIcons>
    <manageDesktops>yes</manageDesktops>
  </menu>
  <applications/>
</openbox_config>
"##;

fn menu_xml(terminal: &str, me: &str) -> String {
    let t = util::xml_escape(terminal);
    let m = util::xml_escape(me);
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<!-- kyanite-generated -->
<openbox_menu xmlns="http://openbox.org/3.4/menu">
  <menu id="root-menu" label="Kyanite">
    <item label="Terminal"><action name="Execute"><command>{t}</command></action></item>
    <separator/>
    <menu id="wallpaper-menu" label="Wallpaper">
      <item label="Next"><action name="Execute"><command>{m} next</command></action></item>
      <item label="Previous"><action name="Execute"><command>{m} prev</command></action></item>
      <separator/>
      <item label="Slideshow: on"><action name="Execute"><command>{m} auto on</command></action></item>
      <item label="Slideshow: off"><action name="Execute"><command>{m} auto off</command></action></item>
      <separator/>
      <item label="Mode: blur"><action name="Execute"><command>{m} mode blur</command></action></item>
      <item label="Mode: fill"><action name="Execute"><command>{m} mode fill</command></action></item>
      <item label="Mode: fit"><action name="Execute"><command>{m} mode fit</command></action></item>
    </menu>
    <separator/>
    <item label="Reload"><action name="Execute"><command>{m} reload</command></action></item>
    <item label="Quit desktop"><action name="Execute"><command>{m} stop</command></action></item>
  </menu>
</openbox_menu>
"##,
        t = t,
        m = m
    )
}

/// Write a generated file unless the user replaced it with their own
/// (no marker in the existing file).
fn write_generated(path: &str, content: &str) {
    if let Ok(old) = std::fs::read_to_string(path) {
        if !old.contains(MARKER) {
            klog!("[Desktop] keeping your own {}", path);
            return;
        }
    }
    if let Err(e) = std::fs::write(path, content) {
        klog!("[Desktop] cannot write {}: {}", path, e);
    }
}

pub fn write_config(cfg: &Config) {
    let home = util::home();
    let theme_dir = format!("{}/.themes/Kyanite/openbox-3", home);
    let rc_dir = format!("{}/.config/openbox", home);
    let _ = std::fs::create_dir_all(&theme_dir);
    let _ = std::fs::create_dir_all(&rc_dir);

    // Openbox runs inside the rootfs (launch agent) when KYANITE_AGENT_WM is set:
    // there the native binary's path does not exist, the rootfs copy does.
    let me = if std::env::var_os("KYANITE_AGENT_WM").is_some() {
        "/usr/local/bin/kyanite-desktop".to_string()
    } else {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.to_str().map(|s| s.to_string()))
            .unwrap_or_else(|| "kyanite-desktop".to_string())
    };

    if let Err(e) = std::fs::write(format!("{}/themerc", theme_dir), THEMERC) {
        klog!("[Desktop] cannot write theme: {}", e);
    }

    // rc.xml: user override > generated.
    let custom = format!("{}/openbox-rc.xml", util::config_dir());
    let rc_path = format!("{}/rc.xml", rc_dir);
    if Path::new(&custom).is_file() {
        if let Ok(s) = std::fs::read_to_string(&custom) {
            let s = if s.contains(MARKER) { s } else { format!("{}\n<!-- {} -->", s, MARKER) };
            let _ = std::fs::write(&rc_path, s);
        }
    } else {
        // Unmanaged bars are invisible to Openbox, so it must be told to keep
        // windows (maximise, placement) off them.
        let m = if crate::config::panel_unmanaged(cfg) {
            crate::layout::margins(&cfg.theme, cfg.top, cfg.bottom, cfg.scale)
        } else {
            Default::default()
        };
        let rc = RC
            .replace("@MARGIN_TOP@", &m.top.to_string())
            .replace("@MARGIN_BOTTOM@", &m.bottom.to_string())
            .replace("@MARGIN_LEFT@", &m.left.to_string())
            .replace("@MARGIN_RIGHT@", &m.right.to_string())
            .replace("@TERMINAL@", &util::xml_escape(&cfg.terminal))
            .replace("@SELF@", &util::xml_escape(&me));
        write_generated(&rc_path, &rc);
    }

    write_generated(&format!("{}/menu.xml", rc_dir), &menu_xml(&cfg.terminal, &me));
}
