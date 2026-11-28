pub mod theme;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Date,
    Ext,
}

use anyhow::Result;
use chrono::{Datelike, NaiveDateTime};
use crossterm::event::KeyEvent;

// ── Data models ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<NaiveDateTime>,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub is_broken_symlink: bool,
    pub is_hidden: bool,
    pub permissions: u32,
}

impl FileEntry {
    pub fn human_size(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        const KB: u64 = 1_024;
        const MB: u64 = 1_024 * KB;
        const GB: u64 = 1_024 * MB;
        match self.size {
            s if s >= GB => format!("{:.1}G", s as f64 / GB as f64),
            s if s >= MB => format!("{:.1}M", s as f64 / MB as f64),
            s if s >= KB => format!("{:.1}K", s as f64 / KB as f64),
            s => format!("{s}B"),
        }
    }

    pub fn formatted_date(&self) -> String {
        match self.modified {
            None => String::new(),
            Some(dt) => {
                let now = chrono::Local::now().naive_local();
                if dt.year() == now.year() {
                    dt.format("%b %d %H:%M").to_string()
                } else {
                    dt.format("%Y-%m-%d").to_string()
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct PaneState {
    pub current_dir: PathBuf,
    pub entries: Vec<FileEntry>,
    pub cursor: usize,
    pub scroll_offset: usize,
    pub selected: HashSet<usize>,
    pub show_hidden: bool,
    pub filter: String,
    pub sort: SortKey,
}

impl PaneState {
    pub fn new(current_dir: PathBuf) -> Self {
        Self {
            current_dir,
            entries: Vec::new(),
            cursor: 0,
            scroll_offset: 0,
            selected: HashSet::new(),
            show_hidden: false,
            filter: String::new(),
            sort: SortKey::Name,
        }
    }

    pub fn current_entry(&self) -> Option<&FileEntry> {
        self.entries.get(self.cursor)
    }

    pub fn move_cursor_up(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
        }
    }

    pub fn move_cursor_down(&mut self) {
        if !self.entries.is_empty() && self.cursor < self.entries.len() - 1 {
            self.cursor += 1;
        }
    }

    pub fn toggle_select(&mut self) {
        if self.entries.is_empty() {
            return;
        }
        if self.selected.contains(&self.cursor) {
            self.selected.remove(&self.cursor);
        } else {
            self.selected.insert(self.cursor);
        }
    }

    pub fn select_all(&mut self) {
        self.selected = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.name != "..")
            .map(|(i, _)| i)
            .collect();
    }

    pub fn selected_entries(&self) -> Vec<&FileEntry> {
        let mut entries: Vec<&FileEntry> = self
            .selected
            .iter()
            .filter_map(|&i| self.entries.get(i))
            .collect();
        entries.sort_by_key(|e| &e.path);
        entries
    }
}

// ── Plugin context ────────────────────────────────────────────────────────────

pub struct PluginContext<'a> {
    pub active_pane: &'a PaneState,
    pub inactive_pane: &'a PaneState,
}

// ── Viewer plugin API ─────────────────────────────────────────────────────────

pub struct ViewContent {
    pub lines: Vec<String>,
}

/// Implement this trait in ez-plugins to add new file viewer types.
/// The app queries registered viewers in order; the first match wins.
pub trait FileViewer: Send + Sync {
    fn name(&self) -> &str;
    fn can_view(&self, entry: &FileEntry) -> bool;
    fn prepare(&self, data: &[u8]) -> Result<ViewContent>;
}

// ── Traits ───────────────────────────────────────────────────────────────────

pub trait FileSource: Send + Sync {
    fn list_dir(&self, path: &Path) -> Result<Vec<FileEntry>>;
    fn read_file(&self, path: &Path) -> Result<Vec<u8>>;
    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()>;
    fn delete(&self, path: &Path) -> Result<()>;
    fn rename(&self, from: &Path, to: &Path) -> Result<()>;
    fn create_dir(&self, path: &Path) -> Result<()>;
    fn copy_file(&self, from: &Path, to: &Path) -> Result<()>;
    /// Human-readable label for display (e.g. `"user@host"` for SFTP). `None` = local.
    fn source_label(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventResult {
    Handled,
    Ignored,
}

pub trait Hook: Send {
    fn name(&self) -> &str;

    fn on_navigate(&mut self, _ctx: &PluginContext<'_>, _dir: &Path) {}

    fn on_key(&mut self, _ctx: &PluginContext<'_>, _key: &KeyEvent) -> EventResult {
        EventResult::Ignored
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(name: &str, size: u64, is_dir: bool) -> FileEntry {
        FileEntry {
            name: name.to_string(),
            path: PathBuf::from(name),
            size,
            modified: None,
            is_dir,
            is_symlink: false,
            is_broken_symlink: false,
            is_hidden: false,
            permissions: 0o644,
        }
    }

    #[test]
    fn human_size_bytes() {
        assert_eq!(make_entry("f", 500, false).human_size(), "500B");
    }

    #[test]
    fn human_size_kilobytes() {
        assert_eq!(make_entry("f", 1_536, false).human_size(), "1.5K");
    }

    #[test]
    fn human_size_megabytes() {
        assert_eq!(
            make_entry("f", 2 * 1_024 * 1_024, false).human_size(),
            "2.0M"
        );
    }

    #[test]
    fn human_size_gigabytes() {
        assert_eq!(
            make_entry("f", 3 * 1_024 * 1_024 * 1_024, false).human_size(),
            "3.0G"
        );
    }

    #[test]
    fn human_size_dir_is_empty() {
        assert_eq!(make_entry("d", 0, true).human_size(), "");
    }

    #[test]
    fn pane_cursor_up_at_zero_stays() {
        let mut pane = PaneState::new(PathBuf::from("/"));
        pane.entries = vec![make_entry("a", 0, false)];
        pane.move_cursor_up();
        assert_eq!(pane.cursor, 0);
    }

    #[test]
    fn pane_cursor_down_and_up() {
        let mut pane = PaneState::new(PathBuf::from("/"));
        pane.entries = vec![
            make_entry("a", 0, false),
            make_entry("b", 0, false),
            make_entry("c", 0, false),
        ];
        pane.move_cursor_down();
        pane.move_cursor_down();
        assert_eq!(pane.cursor, 2);
        pane.move_cursor_up();
        assert_eq!(pane.cursor, 1);
    }

    #[test]
    fn pane_cursor_down_clamps() {
        let mut pane = PaneState::new(PathBuf::from("/"));
        pane.entries = vec![make_entry("a", 0, false)];
        pane.move_cursor_down();
        pane.move_cursor_down();
        assert_eq!(pane.cursor, 0);
    }

    #[test]
    fn pane_toggle_select() {
        let mut pane = PaneState::new(PathBuf::from("/"));
        pane.entries = vec![make_entry("a", 0, false)];
        assert!(pane.selected.is_empty());
        pane.toggle_select();
        assert!(pane.selected.contains(&0));
        pane.toggle_select();
        assert!(pane.selected.is_empty());
    }
}
