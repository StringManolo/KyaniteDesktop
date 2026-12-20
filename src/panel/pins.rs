//! Launchers pinned to the top bar: loading, adding, removing and ordering.
//! The list is kept in `~/.config/kyanite/pinned` (one .desktop path per line).

use std::path::Path;

use super::{Panel, Pin};
use crate::apps;
use crate::pinned;

impl Panel {
    /// (Re)build the pins from the list on disk. Entries whose .desktop file
    /// is gone or unreadable are skipped (but kept in the file).
    pub(super) fn pins_load(&mut self) {
        self.pin_list = pinned::load(&self.pin_file);
        self.pins_rebuild();
    }

    fn pins_rebuild(&mut self) {
        let mut pins = Vec::new();
        for path in &self.pin_list {
            let app = match apps::parse(Path::new(path)) {
                Some(a) => a,
                None => continue,
            };
            let icon = self.pin_icons.app(&app.icon, &app.name, self.pin_px);
            pins.push(Pin {
                path: path.clone(),
                argv: app.command(&self.cfg.terminal),
                icon,
            });
        }
        self.pins = pins;
        self.dirty_top = true;
    }

    fn pins_save(&mut self) {
        pinned::save(&self.pin_file, &self.pin_list);
        self.pins_rebuild();
    }

    pub(super) fn pin_add(&mut self, path: &str) {
        if pinned::add(&mut self.pin_list, path) {
            klog!("[Panel] pinned {}", path);
            self.pins_save();
        }
    }

    pub(super) fn pin_remove(&mut self, path: &str) {
        if pinned::remove(&mut self.pin_list, path) {
            self.pins_save();
        }
    }

    pub(super) fn pin_move(&mut self, path: &str, delta: i32) {
        if pinned::move_by(&mut self.pin_list, path, delta) {
            self.pins_save();
        }
    }
}
