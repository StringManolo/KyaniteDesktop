//! File-system side of the desktop icons: which folder is the desktop, listing
//! it, the icon grid, remembered icon positions and desktop shortcuts.
//! Only `std` is used here, so everything can be unit tested on its own.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub struct Entry {
    pub file: String,
    pub path: String,
    pub is_dir: bool,
}

/// `XDG_DESKTOP_DIR="$HOME/Desktop"` from ~/.config/user-dirs.dirs.
pub fn parse_user_dirs(content: &str, home: &str) -> Option<String> {
    for line in content.lines() {
        let l = line.trim();
        if let Some(v) = l.strip_prefix("XDG_DESKTOP_DIR=") {
            let v = v.trim().trim_matches('"');
            let v = match v.strip_prefix("$HOME") {
                Some(rest) => format!("{}{}", home.trim_end_matches('/'), rest),
                None => v.to_string(),
            };
            let v = v.trim_end_matches('/').to_string();
            if v.starts_with('/') {
                return Some(v);
            }
        }
    }
    None
}

/// The folder shown on the desktop: the configured one, else the XDG one,
/// else ~/Desktop. The home folder itself is never used (a user-dirs file
/// pointing at $HOME means "no desktop folder").
pub fn desktop_dir(configured: &str, home: &str, user_dirs: Option<&str>) -> String {
    let home = home.trim_end_matches('/');
    if !configured.is_empty() {
        return configured.trim_end_matches('/').to_string();
    }
    if let Some(d) = user_dirs.and_then(|c| parse_user_dirs(c, home)) {
        if d != home {
            return d;
        }
    }
    format!("{}/Desktop", home)
}

/// Entries of a folder (hidden ones only when asked): folders first, then by name.
pub fn list(dir: &str, hidden: bool) -> Vec<Entry> {
    let mut v = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            if !hidden && file.starts_with('.') {
                continue;
            }
            let path = format!("{}/{}", dir.trim_end_matches('/'), file);
            let is_dir = fs::metadata(&path).map(|m| m.is_dir()).unwrap_or(false);
            v.push(Entry { file, path, is_dir });
        }
    }
    v.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.file.to_lowercase().cmp(&b.file.to_lowercase()))
    });
    v
}

/// Grid cell (column, row) of every file. Remembered positions are kept when
/// they are inside the grid and not taken; the rest fill the free cells
/// column by column from the top left.
pub fn layout(
    files: &[String],
    saved: &HashMap<String, (i32, i32)>,
    cols: i32,
    rows: i32,
) -> Vec<(i32, i32)> {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let mut pos: Vec<Option<(i32, i32)>> = vec![None; files.len()];
    let mut used: HashSet<(i32, i32)> = HashSet::new();
    for (i, f) in files.iter().enumerate() {
        if let Some(&(c, r)) = saved.get(f) {
            if c >= 0 && c < cols && r >= 0 && r < rows && used.insert((c, r)) {
                pos[i] = Some((c, r));
            }
        }
    }
    let (mut c, mut r) = (0, 0);
    for p in pos.iter_mut() {
        if p.is_some() {
            continue;
        }
        while c < cols && used.contains(&(c, r)) {
            r += 1;
            if r >= rows {
                r = 0;
                c += 1;
            }
        }
        let cell = if c < cols { (c, r) } else { (cols - 1, rows - 1) };
        used.insert(cell);
        *p = Some(cell);
    }
    pos.into_iter().map(|p| p.unwrap_or((0, 0))).collect()
}

/// Lines `col<TAB>row<TAB>file name`.
pub fn load_positions(path: &str) -> HashMap<String, (i32, i32)> {
    let mut m = HashMap::new();
    if let Ok(s) = fs::read_to_string(path) {
        for line in s.lines() {
            let mut it = line.splitn(3, '\t');
            let c = it.next().and_then(|v| v.parse::<i32>().ok());
            let r = it.next().and_then(|v| v.parse::<i32>().ok());
            let f = it.next();
            if let (Some(c), Some(r), Some(f)) = (c, r, f) {
                if !f.is_empty() {
                    m.insert(f.to_string(), (c, r));
                }
            }
        }
    }
    m
}

pub fn save_positions(path: &str, items: &[(String, i32, i32)]) {
    if let Some(parent) = Path::new(path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut s = String::new();
    for (f, c, r) in items {
        s.push_str(&format!("{}\t{}\t{}\n", c, r, f));
    }
    let _ = fs::write(path, s);
}

/// Copy a `.desktop` file to the desktop folder (the classic desktop
/// shortcut). Returns the new path.
pub fn add_shortcut(src: &str, dir: &str) -> Result<String, String> {
    let name = Path::new(src)
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid launcher path")?
        .to_string();
    if !name.ends_with(".desktop") {
        return Err(format!("{} is not a .desktop file", src));
    }
    let content = fs::read_to_string(src).map_err(|e| format!("{}: {}", src, e))?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {}", dir, e))?;
    let dest = format!("{}/{}", dir.trim_end_matches('/'), name);
    if Path::new(&dest).exists() {
        return Err("already on the desktop".to_string());
    }
    fs::write(&dest, content).map_err(|e| format!("{}: {}", dest, e))?;
    let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
    Ok(dest)
}

/// A name that does not exist yet in `dir`: "New Folder", "New Folder 2", ...
pub fn unique_name(dir: &str, base: &str) -> String {
    let dir = dir.trim_end_matches('/');
    let mut n = 1;
    loop {
        let name = if n == 1 {
            base.to_string()
        } else {
            format!("{} {}", base, n)
        };
        if fs::symlink_metadata(format!("{}/{}", dir, name)).is_err() {
            return name;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> String {
        let d = format!("{}/kyadesk-test-{}-{}", std::env::temp_dir().display(), tag, std::process::id());
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn user_dirs() {
        let c = "# x\nXDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\n";
        assert_eq!(parse_user_dirs(c, "/root"), Some("/root/Escritorio".to_string()));
        assert_eq!(parse_user_dirs("XDG_DESKTOP_DIR=\"/data/desk/\"", "/root"), Some("/data/desk".to_string()));
        assert_eq!(parse_user_dirs("nothing", "/root"), None);
    }

    #[test]
    fn desktop_dir_rules() {
        assert_eq!(desktop_dir("/x/y/", "/root", None), "/x/y");
        assert_eq!(desktop_dir("", "/root", None), "/root/Desktop");
        let c = "XDG_DESKTOP_DIR=\"$HOME/Escritorio\"";
        assert_eq!(desktop_dir("", "/root", Some(c)), "/root/Escritorio");
        // $HOME means "no desktop folder"
        let c = "XDG_DESKTOP_DIR=\"$HOME\"";
        assert_eq!(desktop_dir("", "/root", Some(c)), "/root/Desktop");
    }

    #[test]
    fn layout_fills_column_major() {
        let files: Vec<String> = ["a", "b", "c", "d", "e"].iter().map(|s| s.to_string()).collect();
        let p = layout(&files, &HashMap::new(), 3, 2);
        assert_eq!(p, vec![(0, 0), (0, 1), (1, 0), (1, 1), (2, 0)]);
    }

    #[test]
    fn layout_keeps_saved_and_avoids_clashes() {
        let files: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let mut saved = HashMap::new();
        saved.insert("b".to_string(), (0, 0));
        saved.insert("c".to_string(), (0, 0)); // clash: c is auto placed
        saved.insert("zzz".to_string(), (1, 1)); // not on the desktop any more
        let p = layout(&files, &saved, 2, 2);
        assert_eq!(p[1], (0, 0));
        assert_eq!(p[0], (0, 1));
        assert_eq!(p[2], (1, 0));
    }

    #[test]
    fn layout_ignores_positions_outside_the_grid() {
        let files = vec!["a".to_string()];
        let mut saved = HashMap::new();
        saved.insert("a".to_string(), (9, 9));
        assert_eq!(layout(&files, &saved, 2, 2), vec![(0, 0)]);
    }

    #[test]
    fn layout_overflow_does_not_panic() {
        let files: Vec<String> = (0..10).map(|i| i.to_string()).collect();
        let p = layout(&files, &HashMap::new(), 2, 2);
        assert_eq!(p.len(), 10);
        assert!(p.iter().all(|&(c, r)| c < 2 && r < 2));
    }

    #[test]
    fn positions_roundtrip() {
        let d = tmp("pos");
        let f = format!("{}/icons", d);
        save_positions(&f, &[("My file.txt".to_string(), 2, 3), ("b".to_string(), 0, 1)]);
        let m = load_positions(&f);
        assert_eq!(m.get("My file.txt"), Some(&(2, 3)));
        assert_eq!(m.get("b"), Some(&(0, 1)));
        assert_eq!(load_positions("/nonexistent/x").len(), 0);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn shortcut_copy() {
        let d = tmp("sc");
        let src = format!("{}/firefox-esr.desktop", d);
        fs::write(&src, "[Desktop Entry]\nName=Firefox\nExec=firefox %u\n").unwrap();
        let dir = format!("{}/Desktop", d);
        let dest = add_shortcut(&src, &dir).unwrap();
        assert_eq!(dest, format!("{}/firefox-esr.desktop", dir));
        assert!(fs::read_to_string(&dest).unwrap().contains("Exec=firefox"));
        let mode = fs::metadata(&dest).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        assert!(add_shortcut(&src, &dir).is_err()); // already there
        assert!(add_shortcut(&format!("{}/nope.desktop", d), &dir).is_err());
        assert!(add_shortcut("/etc/passwd", &dir).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn list_order_and_hidden() {
        let d = tmp("ls");
        fs::create_dir(format!("{}/Zeta", d)).unwrap();
        fs::create_dir(format!("{}/alpha", d)).unwrap();
        fs::write(format!("{}/b.txt", d), "").unwrap();
        fs::write(format!("{}/A.txt", d), "").unwrap();
        fs::write(format!("{}/.hidden", d), "").unwrap();
        let names: Vec<String> = list(&d, false).into_iter().map(|e| e.file).collect();
        assert_eq!(names, vec!["alpha", "Zeta", "A.txt", "b.txt"]);
        let all: Vec<String> = list(&d, true).into_iter().map(|e| e.file).collect();
        assert_eq!(all, vec!["alpha", "Zeta", ".hidden", "A.txt", "b.txt"]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn unique_names() {
        let d = tmp("un");
        assert_eq!(unique_name(&d, "New Folder"), "New Folder");
        fs::create_dir(format!("{}/New Folder", d)).unwrap();
        assert_eq!(unique_name(&d, "New Folder"), "New Folder 2");
        fs::create_dir(format!("{}/New Folder 2", d)).unwrap();
        assert_eq!(unique_name(&d, "New Folder"), "New Folder 3");
        let _ = fs::remove_dir_all(&d);
    }
}
