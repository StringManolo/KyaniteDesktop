//! Estimated disk space an app still needs: the installed size of the packages
//! that are missing (from the package index of this device, with their
//! dependencies) plus what the store unpacks itself.

use std::collections::{HashMap, HashSet};

use super::catalog::{Backend, Entry, Step};

/// Unpacked size in MB of the direct downloads. Cutter, Ghidra, ZAP and the
/// browser were measured; VS Code, Burp and GitKraken are rough figures.
fn extra_mb(id: &str) -> u64 {
    match id {
        "vscode" => 400,
        "burpsuite" => 700,
        "gitkraken" => 600,
        "ghidra" => 1175,
        "cutter" => 200,
        "zap" => 130,
        "kyanite-browser" => 31,
        "kvncs" => 10,
        _ => 0,
    }
}

#[derive(Default)]
pub struct Index {
    /// name -> (installed size in KiB, dependencies)
    pkgs: HashMap<String, (u64, String)>,
    provides: HashMap<String, String>,
    installed: HashSet<String>,
}

/// Names in "a (>= 1), b:any | c".
fn names(list: &str) -> impl Iterator<Item = Vec<&str>> {
    list.split(',').filter(|g| !g.trim().is_empty()).map(|g| {
        g.split('|')
            .filter_map(|a| a.trim().split([' ', '(', ':']).next())
            .collect()
    })
}

impl Index {
    fn add(&mut self, name: &str, kib: u64, depends: String, provides: &str) {
        for p in names(provides).flatten() {
            self.provides.entry(p.to_string()).or_insert_with(|| name.to_string());
        }
        self.pkgs.entry(name.to_string()).or_insert((kib, depends));
    }

    /// kpkg's index.tsv: name, version, arch, depends, pre-depends, provides,
    /// ..., installed size (field 12).
    pub fn parse_kpkg(&mut self, text: &str) {
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() >= 12 {
                let deps = format!("{},{}", f[4], f[3]);
                self.add(f[0], f[11].parse().unwrap_or(0), deps, f[5]);
            }
        }
    }

    /// Debian "Packages" lists.
    pub fn parse_apt(&mut self, text: &str) {
        for block in text.split("\n\n") {
            let field = |k: &str| {
                block
                    .lines()
                    .find_map(|l| l.strip_prefix(k)?.strip_prefix(':'))
                    .map_or("", str::trim)
            };
            let name = field("Package");
            if !name.is_empty() {
                let deps = format!("{},{}", field("Pre-Depends"), field("Depends"));
                self.add(name, field("Installed-Size").parse().unwrap_or(0), deps, field("Provides"));
            }
        }
    }

    fn mark_installed(&mut self, name: &str) {
        self.installed.insert(name.to_string());
    }

    /// KiB of everything `roots` would add to the system.
    fn missing_kib(&self, roots: &[&str]) -> u64 {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut queue: Vec<&str> = roots.to_vec();
        let mut total = 0;
        while let Some(want) = queue.pop() {
            let name = if self.pkgs.contains_key(want) {
                want
            } else {
                self.provides.get(want).map_or(want, |s| s.as_str())
            };
            if self.installed.contains(want) || self.installed.contains(name) || !seen.insert(name) {
                continue;
            }
            if let Some((kib, deps)) = self.pkgs.get(name) {
                total += kib;
                for group in names(deps) {
                    let ok = |n: &&str| {
                        self.installed.contains(*n)
                            || self.provides.get(*n).map_or(false, |p| self.installed.contains(p))
                    };
                    if !group.iter().any(ok) {
                        queue.extend(group.first());
                    }
                }
            }
        }
        total
    }

    /// The estimate in MB, or `None` when it cannot be told.
    pub fn estimate(&self, e: &Entry, backend: Backend) -> Option<u64> {
        let mut roots: Vec<&str> = Vec::new();
        for step in e.steps {
            let step = match step {
                Step::On(b, inner) if *b == backend => *inner,
                s => s,
            };
            match step {
                Step::Install(p) => roots.extend_from_slice(p),
                Step::GtkFixup => roots.extend_from_slice(super::installer::GTK_PKGS),
                _ => {}
            }
        }
        if self.pkgs.is_empty() {
            return None;
        }
        let mb = self.missing_kib(&roots) / 1024 + extra_mb(e.id);
        Some(mb).filter(|&m| m > 0)
    }

    /// Read the lists and the installed packages of the rootfs.
    pub fn load(root: &str, backend: Backend) -> Index {
        let mut ix = Index::default();
        match backend {
            Backend::Kpkg => {
                if let Ok(t) = std::fs::read_to_string(format!("{}/var/lib/kpkg/index.tsv", root)) {
                    ix.parse_kpkg(&t);
                }
                for d in std::fs::read_dir(format!("{}/var/lib/kpkg/pkgs", root)).into_iter().flatten().flatten() {
                    ix.mark_installed(&d.file_name().to_string_lossy());
                }
                let assumed = std::fs::read_to_string(format!("{}/etc/kpkg/assume-installed", root));
                for l in assumed.unwrap_or_default().lines() {
                    ix.mark_installed(l.split('=').next().unwrap_or("").trim());
                }
            }
            Backend::Apt => {
                let lists = std::fs::read_dir(format!("{}/var/lib/apt/lists", root));
                for f in lists.into_iter().flatten().flatten() {
                    if f.file_name().to_string_lossy().ends_with("_Packages") {
                        if let Ok(t) = std::fs::read_to_string(f.path()) {
                            ix.parse_apt(&t);
                        }
                    }
                }
                // some systems keep the lists compressed: ask apt for the text
                if ix.pkgs.is_empty() && root.is_empty() {
                    if let Ok(o) = std::process::Command::new("apt-cache").arg("dumpavail").output() {
                        ix.parse_apt(&String::from_utf8_lossy(&o.stdout));
                    }
                }
                let status = std::fs::read_to_string(format!("{}/var/lib/dpkg/status", root));
                for block in status.unwrap_or_default().split("\n\n") {
                    if block.contains("Status: install ok installed") {
                        if let Some(n) = block.lines().find_map(|l| l.strip_prefix("Package: ")) {
                            ix.mark_installed(n.trim());
                        }
                    }
                }
            }
        }
        ix
    }
}

pub fn label(mb: u64) -> String {
    if mb >= 1000 {
        format!("~{:.1} GB", mb as f64 / 1000.0)
    } else {
        format!("~{} MB", mb)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_missing_dependencies() {
        let mut ix = Index::default();
        ix.parse_kpkg(
            "scite\t1\ta\tliba (>= 2), libc | libd\t\t\t\t\tf\ts\t1\t2048\n\
             liba\t1\ta\t\t\t\t\t\tf\ts\t1\t1024\n\
             libc\t1\ta\t\t\t\t\t\tf\ts\t1\t4096\n",
        );
        assert_eq!(ix.missing_kib(&["scite"]), 2048 + 1024 + 4096);
        ix.mark_installed("liba");
        ix.mark_installed("libd");
        assert_eq!(ix.missing_kib(&["scite"]), 2048);
        assert_eq!(label(1175), "~1.2 GB");
    }
}
