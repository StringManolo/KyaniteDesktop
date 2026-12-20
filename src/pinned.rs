//! The launchers pinned to the top bar: an ordered list of .desktop paths,
//! one per line in ~/.config/kyanite/pinned. Only `std`, easy to test.

use std::fs;
use std::path::Path;

pub fn load(path: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    if let Ok(s) = fs::read_to_string(path) {
        for line in s.lines() {
            let l = line.trim();
            if !l.is_empty() && !l.starts_with('#') && !v.iter().any(|x| x == l) {
                v.push(l.to_string());
            }
        }
    }
    v
}

pub fn save(path: &str, list: &[String]) {
    if let Some(parent) = Path::new(path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut s = String::new();
    for p in list {
        s.push_str(p);
        s.push('\n');
    }
    let _ = fs::write(path, s);
}

/// Pin at the end. False when it was already pinned.
pub fn add(list: &mut Vec<String>, p: &str) -> bool {
    if list.iter().any(|x| x == p) {
        return false;
    }
    list.push(p.to_string());
    true
}

pub fn remove(list: &mut Vec<String>, p: &str) -> bool {
    match list.iter().position(|x| x == p) {
        Some(i) => {
            list.remove(i);
            true
        }
        None => false,
    }
}

/// Move one entry `delta` places (negative: towards the left), stopping at the ends.
pub fn move_by(list: &mut Vec<String>, p: &str, delta: i32) -> bool {
    let i = match list.iter().position(|x| x == p) {
        Some(i) => i,
        None => return false,
    };
    let j = (i as i32 + delta).clamp(0, list.len() as i32 - 1) as usize;
    if i == j {
        return false;
    }
    let item = list.remove(i);
    list.insert(j, item);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn add_remove_move() {
        let mut v = l(&["a", "b", "c"]);
        assert!(!add(&mut v, "b"));
        assert!(add(&mut v, "d"));
        assert_eq!(v, l(&["a", "b", "c", "d"]));
        assert!(move_by(&mut v, "d", -2));
        assert_eq!(v, l(&["a", "d", "b", "c"]));
        assert!(move_by(&mut v, "a", 1));
        assert_eq!(v, l(&["d", "a", "b", "c"]));
        assert!(!move_by(&mut v, "d", -1)); // already first
        assert!(!move_by(&mut v, "c", 1)); // already last
        assert!(!move_by(&mut v, "zzz", 1));
        assert!(move_by(&mut v, "d", 99)); // stops at the end
        assert_eq!(v, l(&["a", "b", "c", "d"]));
        assert!(remove(&mut v, "b"));
        assert!(!remove(&mut v, "b"));
        assert_eq!(v, l(&["a", "c", "d"]));
    }

    #[test]
    fn save_and_load() {
        let d = format!("{}/kyapin-test-{}", std::env::temp_dir().display(), std::process::id());
        let _ = fs::remove_dir_all(&d);
        let f = format!("{}/sub/pinned", d);
        save(&f, &l(&["/usr/share/applications/x.desktop", "/home/u/Desktop/y.desktop"]));
        assert_eq!(
            load(&f),
            l(&["/usr/share/applications/x.desktop", "/home/u/Desktop/y.desktop"])
        );
        fs::write(&f, "# comment\n\n/a.desktop\n/a.desktop\n  /b.desktop  \n").unwrap();
        assert_eq!(load(&f), l(&["/a.desktop", "/b.desktop"]));
        assert!(load("/nonexistent/pinned").is_empty());
        let _ = fs::remove_dir_all(&d);
    }
}
