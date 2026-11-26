use std::sync::atomic::{AtomicUsize, Ordering};

// ── Color vocabulary ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EzColor {
    Reset, // terminal default (transparent)
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    DarkGray,
    LightRed,
    LightGreen,
    LightYellow,
    LightBlue,
    LightMagenta,
    LightCyan,
}

// ── Theme struct ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    // Borders
    pub border_active: EzColor,
    pub border_inactive: EzColor,
    // Path header in pane
    pub path_active: EzColor,
    pub path_inactive: EzColor,
    // Column header row
    pub col_header: EzColor,
    // File-type colors
    pub file_dir: EzColor,
    pub file_normal: EzColor,
    pub file_symlink: EzColor,
    pub file_broken: EzColor,
    pub file_ext: EzColor,
    pub file_icon: EzColor,
    // Size column
    pub size_dir: EzColor,
    pub size_file: EzColor,
    // Date and attributes columns
    pub date: EzColor,
    pub attrs: EzColor,
    // Cursor row
    pub cursor_bg: EzColor,
    pub cursor_fg: EzColor,
    // F-key bar
    pub fkey_num: EzColor,
    pub fkey_name: EzColor,
    // Title bar
    pub title: EzColor,
    // Pane background (EzColor::Reset = use terminal default)
    pub bg_pane: EzColor,
}

// ── Built-in themes ───────────────────────────────────────────────────────────

pub const SYNTHWAVE: Theme = Theme {
    name: "synthwave",
    border_active: EzColor::Magenta,
    border_inactive: EzColor::DarkGray,
    path_active: EzColor::LightMagenta,
    path_inactive: EzColor::DarkGray,
    col_header: EzColor::Cyan,
    file_dir: EzColor::LightMagenta,
    file_normal: EzColor::White,
    file_symlink: EzColor::LightCyan,
    file_broken: EzColor::Red,
    file_ext: EzColor::Cyan,
    file_icon: EzColor::DarkGray,
    size_dir: EzColor::Green,
    size_file: EzColor::White,
    date: EzColor::White,
    attrs: EzColor::Green,
    cursor_bg: EzColor::Magenta,
    cursor_fg: EzColor::Black,
    fkey_num: EzColor::Yellow,
    fkey_name: EzColor::DarkGray,
    title: EzColor::LightMagenta,
    bg_pane: EzColor::Reset,
};

pub const DRACULA: Theme = Theme {
    name: "dracula",
    border_active: EzColor::LightMagenta,
    border_inactive: EzColor::DarkGray,
    path_active: EzColor::LightMagenta,
    path_inactive: EzColor::DarkGray,
    col_header: EzColor::Cyan,
    file_dir: EzColor::LightCyan,
    file_normal: EzColor::White,
    file_symlink: EzColor::LightGreen,
    file_broken: EzColor::Red,
    file_ext: EzColor::LightMagenta,
    file_icon: EzColor::DarkGray,
    size_dir: EzColor::Cyan,
    size_file: EzColor::White,
    date: EzColor::White,
    attrs: EzColor::LightGreen,
    cursor_bg: EzColor::Blue,
    cursor_fg: EzColor::White,
    fkey_num: EzColor::Yellow,
    fkey_name: EzColor::DarkGray,
    title: EzColor::LightMagenta,
    bg_pane: EzColor::Reset,
};

pub const NORD: Theme = Theme {
    name: "nord",
    border_active: EzColor::Cyan,
    border_inactive: EzColor::DarkGray,
    path_active: EzColor::LightCyan,
    path_inactive: EzColor::DarkGray,
    col_header: EzColor::LightBlue,
    file_dir: EzColor::LightBlue,
    file_normal: EzColor::White,
    file_symlink: EzColor::LightCyan,
    file_broken: EzColor::Red,
    file_ext: EzColor::Cyan,
    file_icon: EzColor::DarkGray,
    size_dir: EzColor::Cyan,
    size_file: EzColor::White,
    date: EzColor::White,
    attrs: EzColor::LightCyan,
    cursor_bg: EzColor::Blue,
    cursor_fg: EzColor::White,
    fkey_num: EzColor::LightBlue,
    fkey_name: EzColor::DarkGray,
    title: EzColor::LightCyan,
    bg_pane: EzColor::Reset,
};

pub const GRUVBOX: Theme = Theme {
    name: "gruvbox",
    border_active: EzColor::Yellow,
    border_inactive: EzColor::DarkGray,
    path_active: EzColor::LightYellow,
    path_inactive: EzColor::DarkGray,
    col_header: EzColor::Green,
    file_dir: EzColor::LightGreen,
    file_normal: EzColor::White,
    file_symlink: EzColor::LightCyan,
    file_broken: EzColor::Red,
    file_ext: EzColor::Yellow,
    file_icon: EzColor::DarkGray,
    size_dir: EzColor::Yellow,
    size_file: EzColor::White,
    date: EzColor::White,
    attrs: EzColor::Green,
    cursor_bg: EzColor::Yellow,
    cursor_fg: EzColor::Black,
    fkey_num: EzColor::LightYellow,
    fkey_name: EzColor::DarkGray,
    title: EzColor::LightYellow,
    bg_pane: EzColor::Reset,
};

pub const LIGHT: Theme = Theme {
    name: "light",
    border_active: EzColor::Blue,
    border_inactive: EzColor::DarkGray,
    path_active: EzColor::Blue,
    path_inactive: EzColor::DarkGray,
    col_header: EzColor::Cyan,
    file_dir: EzColor::Blue,
    file_normal: EzColor::Black,
    file_symlink: EzColor::Magenta,
    file_broken: EzColor::Red,
    file_ext: EzColor::Cyan,
    file_icon: EzColor::DarkGray,
    size_dir: EzColor::Green,
    size_file: EzColor::Black,
    date: EzColor::Black,
    attrs: EzColor::Green,
    cursor_bg: EzColor::Blue,
    cursor_fg: EzColor::White,
    fkey_num: EzColor::Blue,
    fkey_name: EzColor::DarkGray,
    title: EzColor::Blue,
    bg_pane: EzColor::Reset,
};

// Classic Norton Commander: white/yellow on blue
pub const NORTON: Theme = Theme {
    name: "norton",
    border_active: EzColor::Cyan,
    border_inactive: EzColor::Blue,
    path_active: EzColor::Yellow,
    path_inactive: EzColor::White,
    col_header: EzColor::Yellow,
    file_dir: EzColor::Yellow,
    file_normal: EzColor::White,
    file_symlink: EzColor::LightCyan,
    file_broken: EzColor::Red,
    file_ext: EzColor::White,
    file_icon: EzColor::White,
    size_dir: EzColor::Yellow,
    size_file: EzColor::White,
    date: EzColor::Cyan,
    attrs: EzColor::White,
    cursor_bg: EzColor::Cyan,
    cursor_fg: EzColor::Black,
    fkey_num: EzColor::Yellow,
    fkey_name: EzColor::White,
    title: EzColor::Yellow,
    bg_pane: EzColor::Blue,
};

pub const ALL_THEMES: &[Theme] = &[SYNTHWAVE, DRACULA, NORD, GRUVBOX, LIGHT, NORTON];

// ── Runtime state (AtomicUsize index into ALL_THEMES) ─────────────────────────

static ACTIVE_IDX: AtomicUsize = AtomicUsize::new(0);

pub fn current_theme() -> Theme {
    let idx = ACTIVE_IDX.load(Ordering::Relaxed);
    ALL_THEMES.get(idx).copied().unwrap_or(SYNTHWAVE)
}

pub fn cycle_theme() {
    let len = ALL_THEMES.len();
    if len == 0 {
        return;
    }
    let idx = ACTIVE_IDX.load(Ordering::Relaxed);
    ACTIVE_IDX.store((idx + 1) % len, Ordering::Relaxed);
}

pub fn set_theme_by_name(name: &str) -> bool {
    for (i, t) in ALL_THEMES.iter().enumerate() {
        if t.name.eq_ignore_ascii_case(name) {
            ACTIVE_IDX.store(i, Ordering::Relaxed);
            return true;
        }
    }
    false
}

pub fn theme_name() -> &'static str {
    current_theme().name
}
