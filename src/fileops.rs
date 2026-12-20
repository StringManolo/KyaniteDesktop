//! File operations of the desktop and the file manager: copy, move, rename,
//! create, trash (freedesktop.org Trash layout) and restore. Only `std`, so
//! they are unit tested on their own. Nothing here asks questions: deleting
//! goes through the trash, and permanent deletes are explicit menu entries.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn parent(path: &str) -> String {
    match Path::new(path).parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_string_lossy().into_owned(),
        _ => "/".to_string(),
    }
}

pub fn valid_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("the name is empty".to_string());
    }
    if name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err("invalid name".to_string());
    }
    Ok(())
}

fn exists(path: &str) -> bool {
    fs::symlink_metadata(path).is_ok()
}

pub fn remove_all(path: &str) -> io::Result<()> {
    let md = fs::symlink_metadata(path)?;
    if md.file_type().is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let md = fs::symlink_metadata(src)?;
    let ft = md.file_type();
    if ft.is_symlink() {
        symlink(fs::read_link(src)?, dst)?;
    } else if ft.is_dir() {
        fs::create_dir(dst)?;
        for e in fs::read_dir(src)? {
            let e = e?;
            copy_recursive(&e.path(), &dst.join(e.file_name()))?;
        }
        let _ = fs::set_permissions(dst, md.permissions());
    } else {
        fs::copy(src, dst)?;
    }
    Ok(())
}

/// Path of a name in `dir` that does not exist yet: the name itself, else
/// "name (copy).ext", "name (copy 2).ext", ...
pub fn unique_dest(dir: &str, name: &str) -> String {
    let dir = dir.trim_end_matches('/');
    let first = format!("{}/{}", dir, name);
    if !exists(&first) {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut n = 1;
    loop {
        let cand = if n == 1 {
            format!("{}/{} (copy){}", dir, stem, ext)
        } else {
            format!("{}/{} (copy {}){}", dir, stem, n, ext)
        };
        if !exists(&cand) {
            return cand;
        }
        n += 1;
    }
}

/// Copy (or move, with `cut`) `src` into the folder `dir`. Returns the new path.
pub fn paste(src: &str, dir: &str, cut: bool) -> Result<String, String> {
    if !exists(src) {
        return Err(format!("{} does not exist any more", src));
    }
    let name = file_name(src);
    if name.is_empty() {
        return Err("cannot paste the root folder".to_string());
    }
    let dir_t = dir.trim_end_matches('/');
    let src_t = src.trim_end_matches('/');
    if cut && parent(src_t) == dir_t {
        return Ok(src.to_string()); // moved onto itself
    }
    if dir_t == src_t || dir_t.starts_with(&format!("{}/", src_t)) {
        return Err("cannot put a folder inside itself".to_string());
    }
    let dest = unique_dest(dir, &name);
    if cut {
        if fs::rename(src, &dest).is_ok() {
            return Ok(dest);
        }
        // another file system: copy, then remove the original
        copy_recursive(Path::new(src), Path::new(&dest)).map_err(|e| format!("{}: {}", src, e))?;
        remove_all(src).map_err(|e| format!("{}: {}", src, e))?;
    } else {
        copy_recursive(Path::new(src), Path::new(&dest)).map_err(|e| format!("{}: {}", src, e))?;
    }
    Ok(dest)
}

pub fn rename(path: &str, new_name: &str) -> Result<String, String> {
    valid_name(new_name)?;
    let dest = format!("{}/{}", parent(path).trim_end_matches('/'), new_name);
    if dest == path {
        return Ok(dest);
    }
    if exists(&dest) {
        return Err(format!("{} already exists", new_name));
    }
    fs::rename(path, &dest).map_err(|e| format!("{}: {}", path, e))?;
    Ok(dest)
}

pub fn make_dir(dir: &str, name: &str) -> Result<String, String> {
    valid_name(name)?;
    let p = format!("{}/{}", dir.trim_end_matches('/'), name);
    if exists(&p) {
        return Err(format!("{} already exists", name));
    }
    fs::create_dir(&p).map_err(|e| format!("{}: {}", p, e))?;
    Ok(p)
}

pub fn make_file(dir: &str, name: &str) -> Result<String, String> {
    valid_name(name)?;
    let p = format!("{}/{}", dir.trim_end_matches('/'), name);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&p)
        .map_err(|e| format!("{}: {}", p, e))?;
    Ok(p)
}

// ------------------------------------------------------------
// Trash
// ------------------------------------------------------------

pub fn trash_files_dir(data_home: &str) -> String {
    format!("{}/Trash/files", data_home.trim_end_matches('/'))
}

fn trash_info_dir(data_home: &str) -> String {
    format!("{}/Trash/info", data_home.trim_end_matches('/'))
}

fn pct_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{:02X}", b));
        }
    }
    o
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut o: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = h {
                o.push(v);
                i += 3;
                continue;
            }
        }
        o.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&o).into_owned()
}

/// "YYYY-MM-DDThh:mm:ss" (UTC) of a Unix time.
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // civil from days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Move a file or folder to the trash of `data_home` (usually ~/.local/share).
/// Returns the new path inside the trash.
pub fn trash(path: &str, data_home: &str) -> Result<String, String> {
    if !path.starts_with('/') {
        return Err("the path must be absolute".to_string());
    }
    if !exists(path) {
        return Err(format!("{} does not exist", path));
    }
    let files = trash_files_dir(data_home);
    let info = trash_info_dir(data_home);
    fs::create_dir_all(&files).map_err(|e| format!("{}: {}", files, e))?;
    fs::create_dir_all(&info).map_err(|e| format!("{}: {}", info, e))?;
    let name = file_name(path);
    let mut n = 1;
    let mut cand = name.clone();
    while exists(&format!("{}/{}", files, cand)) || exists(&format!("{}/{}.trashinfo", info, cand)) {
        n += 1;
        cand = format!("{}.{}", name, n);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let info_path = format!("{}/{}.trashinfo", info, cand);
    fs::write(
        &info_path,
        format!(
            "[Trash Info]\nPath={}\nDeletionDate={}\n",
            pct_encode(path),
            iso_utc(now)
        ),
    )
    .map_err(|e| format!("{}: {}", info_path, e))?;
    let dest = format!("{}/{}", files, cand);
    if fs::rename(path, &dest).is_err() {
        let r = copy_recursive(Path::new(path), Path::new(&dest)).and_then(|_| remove_all(path));
        if let Err(e) = r {
            let _ = fs::remove_file(&info_path);
            return Err(format!("{}: {}", path, e));
        }
    }
    Ok(dest)
}

/// Put a trashed item back where it came from (or next to it when that name
/// is taken). Returns the restored path.
pub fn restore(trashed: &str, data_home: &str) -> Result<String, String> {
    let files = trash_files_dir(data_home);
    if parent(trashed) != files {
        return Err("not an item of the trash".to_string());
    }
    let name = file_name(trashed);
    let info_path = format!("{}/{}.trashinfo", trash_info_dir(data_home), name);
    let content = fs::read_to_string(&info_path).map_err(|_| "no restore information".to_string())?;
    let orig = content
        .lines()
        .find_map(|l| l.strip_prefix("Path="))
        .map(pct_decode)
        .ok_or("no original path in the restore information")?;
    let dir = parent(&orig);
    fs::create_dir_all(&dir).map_err(|e| format!("{}: {}", dir, e))?;
    let dest = unique_dest(&dir, &file_name(&orig));
    fs::rename(trashed, &dest).map_err(|e| format!("{}: {}", trashed, e))?;
    let _ = fs::remove_file(&info_path);
    Ok(dest)
}

/// Delete one item of the trash for good (and its restore information).
pub fn delete_forever(trashed: &str, data_home: &str) -> Result<(), String> {
    let files = trash_files_dir(data_home);
    if parent(trashed) != files {
        return Err("not an item of the trash".to_string());
    }
    let name = file_name(trashed);
    remove_all(trashed).map_err(|e| format!("{}: {}", trashed, e))?;
    let _ = fs::remove_file(format!("{}/{}.trashinfo", trash_info_dir(data_home), name));
    Ok(())
}

pub fn empty_trash(data_home: &str) -> Result<(), String> {
    for dir in [trash_files_dir(data_home), trash_info_dir(data_home)] {
        if let Ok(rd) = fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path().to_string_lossy().into_owned();
                remove_all(&p).map_err(|e| format!("{}: {}", p, e))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> String {
        let d = format!("{}/kyaops-test-{}-{}", std::env::temp_dir().display(), tag, std::process::id());
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names() {
        assert!(valid_name("a b.txt").is_ok());
        assert!(valid_name("").is_err());
        assert!(valid_name("..").is_err());
        assert!(valid_name("a/b").is_err());
        assert_eq!(file_name("/a/b/c.txt"), "c.txt");
        assert_eq!(parent("/a/b/c.txt"), "/a/b");
        assert_eq!(parent("/c"), "/");
    }

    #[test]
    fn dates() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00");
        assert_eq!(iso_utc(1_700_000_000), "2023-11-14T22:13:20");
        assert_eq!(iso_utc(951_782_400), "2000-02-29T00:00:00");
    }

    #[test]
    fn percent() {
        let s = "/home/u/My file ñ#1.txt";
        let e = pct_encode(s);
        assert_eq!(e, "/home/u/My%20file%20%C3%B1%231.txt");
        assert_eq!(pct_decode(&e), s);
        assert_eq!(pct_decode("100%"), "100%");
        assert_eq!(pct_decode("a%2"), "a%2");
    }

    #[test]
    fn unique_and_paste_copy() {
        let d = tmp("paste");
        fs::write(format!("{}/a.txt", d), "hello").unwrap();
        fs::create_dir(format!("{}/sub", d)).unwrap();
        fs::write(format!("{}/sub/in.txt", d), "x").unwrap();
        let p1 = paste(&format!("{}/a.txt", d), &d, false).unwrap();
        assert_eq!(p1, format!("{}/a (copy).txt", d));
        let p2 = paste(&format!("{}/a.txt", d), &d, false).unwrap();
        assert_eq!(p2, format!("{}/a (copy 2).txt", d));
        assert_eq!(fs::read_to_string(&p1).unwrap(), "hello");
        // folders are copied with their contents
        let other = format!("{}/other", d);
        fs::create_dir(&other).unwrap();
        let p3 = paste(&format!("{}/sub", d), &other, false).unwrap();
        assert_eq!(fs::read_to_string(format!("{}/in.txt", p3)).unwrap(), "x");
        // not into itself
        assert!(paste(&format!("{}/sub", d), &format!("{}/sub", d), false).is_err());
        assert!(paste(&other, &format!("{}/deeper", other), false).is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn paste_move() {
        let d = tmp("move");
        let dst = format!("{}/dst", d);
        fs::create_dir(&dst).unwrap();
        fs::write(format!("{}/f.txt", d), "1").unwrap();
        let p = paste(&format!("{}/f.txt", d), &dst, true).unwrap();
        assert_eq!(p, format!("{}/f.txt", dst));
        assert!(!Path::new(&format!("{}/f.txt", d)).exists());
        // cut + paste in the same folder does nothing
        let same = paste(&p, &dst, true).unwrap();
        assert_eq!(same, p);
        assert!(Path::new(&p).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn rename_and_create() {
        let d = tmp("ren");
        let f = make_file(&d, "a.txt").unwrap();
        assert!(make_file(&d, "a.txt").is_err());
        make_dir(&d, "New Folder").unwrap();
        assert!(make_dir(&d, "New Folder").is_err());
        assert!(rename(&f, "New Folder").is_err());
        assert!(rename(&f, "x/y").is_err());
        let r = rename(&f, "b.txt").unwrap();
        assert_eq!(r, format!("{}/b.txt", d));
        assert!(Path::new(&r).exists() && !Path::new(&f).exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn trash_restore_empty() {
        let d = tmp("trash");
        let data = format!("{}/data", d);
        let f = format!("{}/doc one.txt", d);
        fs::write(&f, "keep me").unwrap();
        let t = trash(&f, &data).unwrap();
        assert_eq!(t, format!("{}/Trash/files/doc one.txt", data));
        assert!(!Path::new(&f).exists());
        let info = fs::read_to_string(format!("{}/Trash/info/doc one.txt.trashinfo", data)).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="));
        assert!(info.contains("doc%20one.txt"));
        // same name again: the second one gets another name in the trash
        fs::write(&f, "second").unwrap();
        let t2 = trash(&f, &data).unwrap();
        assert_eq!(t2, format!("{}/Trash/files/doc one.txt.2", data));
        // restore the first one; the second file name is taken after restoring it too
        let r = restore(&t, &data).unwrap();
        assert_eq!(r, f);
        assert_eq!(fs::read_to_string(&r).unwrap(), "keep me");
        let r2 = restore(&t2, &data).unwrap();
        assert_eq!(r2, format!("{}/doc one (copy).txt", d));
        assert!(restore("/etc/passwd", &data).is_err());
        // delete for good / empty
        fs::write(&f, "x").unwrap();
        let t3 = trash(&f, &data).unwrap();
        delete_forever(&t3, &data).unwrap();
        assert!(!Path::new(&t3).exists());
        let g = format!("{}/g.txt", d);
        fs::write(&g, "g").unwrap();
        trash(&g, &data).unwrap();
        empty_trash(&data).unwrap();
        assert_eq!(fs::read_dir(format!("{}/Trash/files", data)).unwrap().count(), 0);
        assert_eq!(fs::read_dir(format!("{}/Trash/info", data)).unwrap().count(), 0);
        assert!(trash("relative.txt", &data).is_err());
        let _ = fs::remove_dir_all(&d);
    }
}
