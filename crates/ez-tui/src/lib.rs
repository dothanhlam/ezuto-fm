mod config;
pub use config::load_config_theme;

use std::io::{self, Stdout};
use std::path::Path;

use anyhow::Result;
use crossterm::{
    event::{KeyCode, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ez_core::{
    theme::{EzColor, Theme},
    FileEntry, FileSource, FileViewer, PaneState,
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
    Frame, Terminal,
};

// ── EzColor → ratatui::Color ──────────────────────────────────────────────────

fn ec(c: EzColor) -> Color {
    match c {
        EzColor::Reset => Color::Reset,
        EzColor::Black => Color::Black,
        EzColor::Red => Color::Red,
        EzColor::Green => Color::Green,
        EzColor::Yellow => Color::Yellow,
        EzColor::Blue => Color::Blue,
        EzColor::Magenta => Color::Magenta,
        EzColor::Cyan => Color::Cyan,
        EzColor::White => Color::White,
        EzColor::DarkGray => Color::DarkGray,
        EzColor::LightRed => Color::LightRed,
        EzColor::LightGreen => Color::LightGreen,
        EzColor::LightYellow => Color::LightYellow,
        EzColor::LightBlue => Color::LightBlue,
        EzColor::LightMagenta => Color::LightMagenta,
        EzColor::LightCyan => Color::LightCyan,
    }
}

// ── Side ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

// ── Panel mode ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SideMode {
    Files,
    Terminal,
}

pub struct TerminalPanel {
    pub cwd: std::path::PathBuf,
    pub lines: Vec<String>,
    pub input: String,
    pub scroll: usize,
}

impl TerminalPanel {
    pub fn new(cwd: std::path::PathBuf) -> Self {
        Self {
            cwd,
            lines: Vec::new(),
            input: String::new(),
            scroll: 0,
        }
    }

    pub fn run_command(&mut self) {
        let cmd = self.input.trim().to_string();
        self.input.clear();
        if cmd.is_empty() {
            return;
        }

        // Prompt line
        let prompt = format!(
            "{}$ {}",
            self.cwd
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            cmd
        );
        self.lines.push(prompt);

        // Handle `cd` without spawning a shell
        if let Some(path) = cmd.strip_prefix("cd").map(str::trim) {
            let new_dir = if path.is_empty() {
                std::env::var("HOME")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| self.cwd.clone())
            } else if path.starts_with('/') {
                std::path::PathBuf::from(path)
            } else if path.starts_with("~/") {
                std::env::var("HOME")
                    .ok()
                    .map(|h| std::path::PathBuf::from(h).join(&path[2..]))
                    .unwrap_or_else(|| self.cwd.join(path))
            } else {
                self.cwd.join(path)
            };
            if new_dir.is_dir() {
                self.cwd = new_dir;
            } else {
                self.lines.push(format!("cd: {path}: No such directory"));
            }
            self.scroll_to_bottom();
            return;
        }

        // Execute command synchronously (note: long-running cmds will block TUI)
        let result = std::process::Command::new("sh")
            .arg("-c")
            .arg(&cmd)
            .current_dir(&self.cwd)
            .output();

        match result {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                let stderr = String::from_utf8_lossy(&out.stderr);
                for line in stdout.lines() {
                    self.lines.push(line.to_string());
                }
                for line in stderr.lines() {
                    self.lines.push(format!("[err] {line}"));
                }
            }
            Err(e) => {
                self.lines.push(format!("[error] {e}"));
            }
        }
        self.scroll_to_bottom();
    }

    fn scroll_to_bottom(&mut self) {
        self.scroll = self.lines.len().saturating_sub(1);
    }
}

// ── Modal dialog system ───────────────────────────────────────────────────────

pub enum InputAction {
    Mkdir,
    Rename { original_path: std::path::PathBuf },
}

pub enum ConfirmAction {
    Delete {
        path: std::path::PathBuf,
    },
    Copy {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    },
    Move {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    },
}

pub enum Modal {
    None,
    Input {
        title: String,
        value: String,
        action: InputAction,
    },
    Confirm {
        title: String,
        message: String,
        action: ConfirmAction,
    },
    // Built-in text viewer. Future: FileViewer plugin trait checked first.
    Viewer {
        title: String,
        lines: Vec<String>,
        scroll: usize,
    },
}

// ── App ───────────────────────────────────────────────────────────────────────

pub struct App {
    pub left_pane: PaneState,
    pub right_pane: PaneState,
    pub active_side: Side,
    pub file_source: Box<dyn FileSource>,
    pub should_quit: bool,
    pub status_msg: Option<String>,
    pub modal: Modal,
    pub viewers: Vec<Box<dyn FileViewer>>,
    pub left_mode: SideMode,
    pub right_mode: SideMode,
    pub left_term: TerminalPanel,
    pub right_term: TerminalPanel,
}

impl App {
    pub fn new(
        left_dir: std::path::PathBuf,
        right_dir: std::path::PathBuf,
        file_source: Box<dyn FileSource>,
    ) -> Result<Self> {
        let left_term = TerminalPanel::new(left_dir.clone());
        let right_term = TerminalPanel::new(right_dir.clone());
        let mut app = Self {
            left_pane: PaneState::new(left_dir),
            right_pane: PaneState::new(right_dir),
            active_side: Side::Left,
            file_source,
            should_quit: false,
            status_msg: None,
            modal: Modal::None,
            viewers: Vec::new(),
            left_mode: SideMode::Files,
            right_mode: SideMode::Files,
            left_term,
            right_term,
        };
        app.reload_pane(Side::Left)?;
        app.reload_pane(Side::Right)?;
        Ok(app)
    }

    pub fn toggle_side_mode(&mut self, side: Side) {
        let mode = match side {
            Side::Left => &mut self.left_mode,
            Side::Right => &mut self.right_mode,
        };
        *mode = match mode {
            SideMode::Files => SideMode::Terminal,
            SideMode::Terminal => SideMode::Files,
        };
    }

    pub fn active_is_terminal(&self) -> bool {
        match self.active_side {
            Side::Left => matches!(self.left_mode, SideMode::Terminal),
            Side::Right => matches!(self.right_mode, SideMode::Terminal),
        }
    }

    pub fn handle_terminal_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        let term = match self.active_side {
            Side::Left => &mut self.left_term,
            Side::Right => &mut self.right_term,
        };
        match code {
            KeyCode::Enter => {
                term.run_command();
            }
            KeyCode::Backspace => {
                term.input.pop();
            }
            KeyCode::Char(c) => {
                if !modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT)
                {
                    term.input.push(c);
                }
            }
            KeyCode::Up => {
                term.scroll = term.scroll.saturating_sub(1);
            }
            KeyCode::Down => {
                term.scroll = (term.scroll + 1).min(term.lines.len().saturating_sub(1));
            }
            _ => {}
        }
    }

    pub fn active_pane(&self) -> &PaneState {
        match self.active_side {
            Side::Left => &self.left_pane,
            Side::Right => &self.right_pane,
        }
    }

    pub fn active_pane_mut(&mut self) -> &mut PaneState {
        match self.active_side {
            Side::Left => &mut self.left_pane,
            Side::Right => &mut self.right_pane,
        }
    }

    pub fn inactive_pane(&self) -> &PaneState {
        match self.active_side {
            Side::Left => &self.right_pane,
            Side::Right => &self.left_pane,
        }
    }

    pub fn switch_pane(&mut self) {
        self.active_side = match self.active_side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
    }

    pub fn reload_pane(&mut self, side: Side) -> Result<()> {
        let dir = match side {
            Side::Left => self.left_pane.current_dir.clone(),
            Side::Right => self.right_pane.current_dir.clone(),
        };
        let show_hidden = match side {
            Side::Left => self.left_pane.show_hidden,
            Side::Right => self.right_pane.show_hidden,
        };

        let mut all = self.file_source.list_dir(&dir)?;
        if !show_hidden {
            let mut visible = Vec::new();
            for entry in all.drain(..) {
                if entry.name == ".." || !entry.is_hidden {
                    visible.push(entry);
                }
            }
            all = visible;
        }

        let pane = match side {
            Side::Left => &mut self.left_pane,
            Side::Right => &mut self.right_pane,
        };
        let old_cursor = pane.cursor;
        pane.entries = all;
        pane.cursor = old_cursor.min(pane.entries.len().saturating_sub(1));
        Ok(())
    }

    pub fn navigate_into(&mut self) -> Result<()> {
        let entry = match self.active_pane().current_entry() {
            Some(e) => e.clone(),
            None => return Ok(()),
        };
        if !entry.is_dir {
            return Ok(());
        }
        let new_dir = entry.path.clone();
        self.active_pane_mut().current_dir = new_dir;
        self.active_pane_mut().cursor = 0;
        self.active_pane_mut().scroll_offset = 0;
        self.active_pane_mut().selected.clear();
        let side = self.active_side;
        self.reload_pane(side)
    }

    pub fn navigate_up(&mut self) -> Result<()> {
        let cur = self.active_pane().current_dir.clone();
        let parent = match cur.parent() {
            Some(p) => p.to_path_buf(),
            None => return Ok(()),
        };
        self.active_pane_mut().current_dir = parent;
        self.active_pane_mut().cursor = 0;
        self.active_pane_mut().scroll_offset = 0;
        self.active_pane_mut().selected.clear();
        let side = self.active_side;
        self.reload_pane(side)
    }

    pub fn toggle_hidden(&mut self) -> Result<()> {
        let side = self.active_side;
        match side {
            Side::Left => self.left_pane.show_hidden = !self.left_pane.show_hidden,
            Side::Right => self.right_pane.show_hidden = !self.right_pane.show_hidden,
        }
        self.reload_pane(side)
    }

    pub fn adjust_scroll(&mut self, viewport_height: usize) {
        let pane = self.active_pane_mut();
        if pane.cursor < pane.scroll_offset {
            pane.scroll_offset = pane.cursor;
        } else if pane.cursor >= pane.scroll_offset + viewport_height {
            pane.scroll_offset = pane.cursor - viewport_height + 1;
        }
    }

    pub fn open_mkdir_dialog(&mut self) {
        self.modal = Modal::Input {
            title: "Create Directory".to_string(),
            value: String::new(),
            action: InputAction::Mkdir,
        };
    }

    pub fn open_rename_dialog(&mut self) {
        if let Some(entry) = self.active_pane().current_entry() {
            if entry.name != ".." {
                self.modal = Modal::Input {
                    title: "Rename".to_string(),
                    value: entry.name.clone(),
                    action: InputAction::Rename {
                        original_path: entry.path.clone(),
                    },
                };
            }
        }
    }

    pub fn open_delete_confirm(&mut self) {
        if let Some(entry) = self.active_pane().current_entry() {
            if entry.name != ".." {
                let name = entry.name.clone();
                self.modal = Modal::Confirm {
                    title: "Delete".to_string(),
                    message: format!("Delete \"{}\"?", name),
                    action: ConfirmAction::Delete {
                        path: entry.path.clone(),
                    },
                };
            }
        }
    }

    pub fn open_copy_confirm(&mut self) {
        if let Some(entry) = self.active_pane().current_entry() {
            if entry.name != ".." {
                let from = entry.path.clone();
                let name = entry.name.clone();
                let dest_dir = self.inactive_pane().current_dir.clone();
                let to = dest_dir.join(&name);
                let dest_short = short_path(&dest_dir);
                self.modal = Modal::Confirm {
                    title: "Copy".to_string(),
                    message: format!("Copy \"{}\" → {}?", name, dest_short),
                    action: ConfirmAction::Copy { from, to },
                };
            }
        }
    }

    pub fn open_move_confirm(&mut self) {
        if let Some(entry) = self.active_pane().current_entry() {
            if entry.name != ".." {
                let from = entry.path.clone();
                let name = entry.name.clone();
                let dest_dir = self.inactive_pane().current_dir.clone();
                let to = dest_dir.join(&name);
                let dest_short = short_path(&dest_dir);
                self.modal = Modal::Confirm {
                    title: "Move".to_string(),
                    message: format!("Move \"{}\" → {}?", name, dest_short),
                    action: ConfirmAction::Move { from, to },
                };
            }
        }
    }

    pub fn register_viewer(&mut self, viewer: Box<dyn FileViewer>) {
        self.viewers.push(viewer);
    }

    pub fn can_view(&self, entry: &FileEntry) -> bool {
        self.viewers.iter().any(|v| v.can_view(entry))
    }

    pub fn open_viewer(&mut self, entry: &FileEntry) -> Result<()> {
        let idx = self.viewers.iter().position(|v| v.can_view(entry));
        if let Some(i) = idx {
            let data = self.file_source.read_file(&entry.path)?;
            let content = self.viewers[i].prepare(&data)?;
            self.modal = Modal::Viewer {
                title: entry.name.clone(),
                lines: content.lines,
                scroll: 0,
            };
        }
        Ok(())
    }

    fn handle_viewer_key(&mut self, code: KeyCode) -> Result<bool> {
        const PAGE: usize = 20;
        match code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.modal = Modal::None;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Modal::Viewer {
                    ref mut scroll,
                    ref lines,
                    ..
                } = self.modal
                {
                    *scroll = (*scroll + 1).min(lines.len().saturating_sub(1));
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Modal::Viewer { ref mut scroll, .. } = self.modal {
                    *scroll = scroll.saturating_sub(1);
                }
            }
            KeyCode::PageDown => {
                if let Modal::Viewer {
                    ref mut scroll,
                    ref lines,
                    ..
                } = self.modal
                {
                    *scroll = (*scroll + PAGE).min(lines.len().saturating_sub(1));
                }
            }
            KeyCode::PageUp => {
                if let Modal::Viewer { ref mut scroll, .. } = self.modal {
                    *scroll = scroll.saturating_sub(PAGE);
                }
            }
            KeyCode::Home => {
                if let Modal::Viewer { ref mut scroll, .. } = self.modal {
                    *scroll = 0;
                }
            }
            KeyCode::End => {
                if let Modal::Viewer {
                    ref mut scroll,
                    ref lines,
                    ..
                } = self.modal
                {
                    *scroll = lines.len().saturating_sub(1);
                }
            }
            _ => {}
        }
        Ok(true)
    }

    /// Routes a keypress to the active modal. Returns true if the key was consumed.
    pub fn handle_modal_key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> Result<bool> {
        if matches!(self.modal, Modal::None) {
            return Ok(false);
        }
        if matches!(self.modal, Modal::Viewer { .. }) {
            return self.handle_viewer_key(code);
        }
        match code {
            KeyCode::Esc => {
                self.modal = Modal::None;
            }
            KeyCode::Enter => {
                let modal = std::mem::replace(&mut self.modal, Modal::None);
                match modal {
                    Modal::Input { value, action, .. } => {
                        let val = value.trim().to_string();
                        if !val.is_empty() {
                            if let Err(e) = self.execute_input_action(&val, action) {
                                self.status_msg = Some(format!("[Error] {e}"));
                            }
                        }
                    }
                    Modal::Confirm { action, .. } => {
                        if let Err(e) = self.execute_confirm_action(action) {
                            self.status_msg = Some(format!("[Error] {e}"));
                        }
                    }
                    Modal::None | Modal::Viewer { .. } => {}
                }
            }
            KeyCode::Char('y') | KeyCode::Char('Y')
                if matches!(self.modal, Modal::Confirm { .. }) =>
            {
                let modal = std::mem::replace(&mut self.modal, Modal::None);
                if let Modal::Confirm { action, .. } = modal {
                    if let Err(e) = self.execute_confirm_action(action) {
                        self.status_msg = Some(format!("[Error] {e}"));
                    }
                }
            }
            KeyCode::Char('n') | KeyCode::Char('N')
                if matches!(self.modal, Modal::Confirm { .. }) =>
            {
                self.modal = Modal::None;
            }
            KeyCode::Backspace => {
                if let Modal::Input { ref mut value, .. } = self.modal {
                    value.pop();
                }
            }
            KeyCode::Char(c) => {
                let ctrl = modifiers.contains(KeyModifiers::CONTROL);
                let alt = modifiers.contains(KeyModifiers::ALT);
                if !ctrl && !alt {
                    if let Modal::Input { ref mut value, .. } = self.modal {
                        value.push(c);
                    }
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn execute_input_action(&mut self, value: &str, action: InputAction) -> Result<()> {
        match action {
            InputAction::Mkdir => {
                let dir = self.active_pane().current_dir.join(value);
                self.file_source.create_dir(&dir)?;
                let side = self.active_side;
                self.reload_pane(side)?;
            }
            InputAction::Rename { original_path } => {
                let new_path = original_path
                    .parent()
                    .ok_or_else(|| anyhow::anyhow!("no parent directory"))?
                    .join(value);
                self.file_source.rename(&original_path, &new_path)?;
                let side = self.active_side;
                self.reload_pane(side)?;
            }
        }
        Ok(())
    }

    fn execute_confirm_action(&mut self, action: ConfirmAction) -> Result<()> {
        match action {
            ConfirmAction::Delete { path } => {
                self.file_source.delete(&path)?;
                let side = self.active_side;
                self.reload_pane(side)?;
            }
            ConfirmAction::Copy { from, to } => {
                self.file_source.copy_file(&from, &to)?;
                let inactive = match self.active_side {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                self.reload_pane(inactive)?;
            }
            ConfirmAction::Move { from, to } => {
                self.file_source.rename(&from, &to)?;
                let active = self.active_side;
                let inactive = match active {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                self.reload_pane(active)?;
                self.reload_pane(inactive)?;
            }
        }
        Ok(())
    }
}

// ── Terminal lifecycle ────────────────────────────────────────────────────────

pub fn setup_terminal() -> Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    Ok(Terminal::new(backend)?)
}

pub fn restore_terminal(terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    Ok(())
}

// ── Draw ──────────────────────────────────────────────────────────────────────

pub fn draw(frame: &mut Frame, app: &mut App) {
    let t = ez_core::theme::current_theme();
    let area = frame.area();

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // title bar
            Constraint::Min(3),    // panes
            Constraint::Length(1), // status bar
            Constraint::Length(1), // F-key bar
        ])
        .split(area);

    // ── Title bar ────────────────────────────────────────────────────────────
    let time_str = chrono::Local::now().format("%H:%M:%S").to_string();
    let title_line = Line::from(vec![
        Span::styled(
            " ezuto ",
            Style::default()
                .fg(ec(t.title))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "─── File Manager '84 (Rust) ───",
            Style::default().fg(Color::DarkGray),
        ),
        Span::styled(format!(" {time_str} "), Style::default().fg(ec(t.title))),
    ]);
    frame.render_widget(Paragraph::new(title_line), rows[0]);

    // ── Panes ────────────────────────────────────────────────────────────────
    let pane_cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(rows[1]);

    let viewport_height = pane_cols[0].height.saturating_sub(4) as usize;
    app.adjust_scroll(viewport_height);

    let left_active = app.active_side == Side::Left;
    let left_pane_snapshot = app.left_pane.clone();
    let right_pane_snapshot = app.right_pane.clone();
    let left_mode = app.left_mode;
    let right_mode = app.right_mode;

    match left_mode {
        SideMode::Files => render_pane(frame, pane_cols[0], &left_pane_snapshot, left_active, t),
        SideMode::Terminal => {
            render_terminal_panel(frame, pane_cols[0], &app.left_term, left_active, t);
        }
    }
    match right_mode {
        SideMode::Files => {
            render_pane(frame, pane_cols[1], &right_pane_snapshot, !left_active, t);
        }
        SideMode::Terminal => {
            render_terminal_panel(frame, pane_cols[1], &app.right_term, !left_active, t);
        }
    }

    // ── Status bar ───────────────────────────────────────────────────────────
    let status_text = match &app.status_msg {
        Some(msg) => Line::from(Span::styled(
            format!(" {msg}"),
            Style::default().fg(Color::LightRed),
        )),
        None => {
            let pane = app.active_pane();
            let n = pane.entries.len();
            let sel = pane.selected.len();
            if sel > 0 {
                Line::from(Span::styled(
                    format!(" {}/{n}  ({sel} selected)", pane.cursor + 1),
                    Style::default().fg(Color::DarkGray),
                ))
            } else if let Some(e) = pane.current_entry() {
                let info = entry_status_info(e);
                Line::from(Span::styled(
                    format!(" {info}"),
                    Style::default().fg(Color::DarkGray),
                ))
            } else {
                Line::from(Span::styled(
                    format!(" {n} items"),
                    Style::default().fg(Color::DarkGray),
                ))
            }
        }
    };
    frame.render_widget(Paragraph::new(status_text), rows[2]);

    // ── F-key bar ────────────────────────────────────────────────────────────
    let fkeys = [
        ("r", "Rename"),
        ("n", "Mkdir"),
        ("d", "Delete"),
        ("c", "Copy"),
        ("m", "Move"),
        ("Spc", "Sel"),
        ("Esc", "Term"),
        ("^T", "Theme"),
        ("q", "Quit"),
    ];
    let mut fkey_spans: Vec<Span> = vec![Span::raw(" ")];
    for (key, label) in &fkeys {
        fkey_spans.push(Span::styled(*key, Style::default().fg(ec(t.fkey_num))));
        fkey_spans.push(Span::styled(
            format!(" {label}  "),
            Style::default().fg(ec(t.fkey_name)),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(fkey_spans)), rows[3]);

    // Modal overlay — rendered on top of everything
    match &app.modal {
        Modal::None => {}
        Modal::Input { title, value, .. } => {
            render_input_modal(frame, area, title, value, t);
        }
        Modal::Confirm { title, message, .. } => {
            render_confirm_modal(frame, area, title, message, t);
        }
        Modal::Viewer {
            title,
            lines,
            scroll,
        } => {
            render_viewer_modal(frame, area, title, lines, *scroll, t);
        }
    }
}

// ── Modal rendering ───────────────────────────────────────────────────────────

fn render_terminal_panel(
    frame: &mut Frame,
    area: Rect,
    panel: &TerminalPanel,
    active: bool,
    t: Theme,
) {
    let border_color = if active {
        ec(t.border_active)
    } else {
        ec(t.border_inactive)
    };
    let cwd_label = panel
        .cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| panel.cwd.to_string_lossy().into_owned());

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" Terminal: {cwd_label} "))
        .style(Style::default().bg(ec(t.bg_pane)))
        .border_style(Style::default().fg(border_color));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height < 2 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    // Output area
    let viewport = chunks[0].height as usize;
    let start = if panel.lines.len() > viewport {
        panel.scroll.min(panel.lines.len() - viewport)
    } else {
        0
    };
    let visible: Vec<Line> = panel
        .lines
        .iter()
        .skip(start)
        .take(viewport)
        .map(|l| {
            Line::from(Span::styled(
                l.clone(),
                Style::default().bg(ec(t.bg_pane)).fg(ec(t.file_normal)),
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(visible), chunks[0]);

    // Input line
    let prompt = format!(
        "{} $ ",
        panel
            .cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    );
    let input_line = Line::from(vec![
        Span::styled(
            prompt,
            Style::default().bg(ec(t.bg_pane)).fg(ec(t.path_active)),
        ),
        Span::styled(
            panel.input.clone(),
            Style::default().bg(ec(t.bg_pane)).fg(ec(t.file_normal)),
        ),
        Span::styled("█", Style::default().fg(ec(t.cursor_bg))),
    ]);
    frame.render_widget(Paragraph::new(input_line), chunks[1]);
}

fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect {
        x,
        y,
        width: width.min(area.width),
        height: height.min(area.height),
    }
}

fn render_input_modal(frame: &mut Frame, area: Rect, title: &str, value: &str, t: Theme) {
    let popup = centered_rect(52, 7, area);
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {title} "))
        .border_style(Style::default().fg(ec(t.border_active)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // spacer
            Constraint::Length(1), // input line
            Constraint::Min(0),    // spacer
            Constraint::Length(1), // hint
        ])
        .split(inner);

    let input_line = Line::from(vec![
        Span::raw(" "),
        Span::raw(value),
        Span::styled("█", Style::default().fg(ec(t.cursor_bg))),
    ]);
    frame.render_widget(Paragraph::new(input_line), chunks[1]);

    let hint = Line::from(vec![
        Span::raw(" "),
        Span::styled("Enter", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Confirm  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("Esc", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Cancel", Style::default().fg(ec(t.fkey_name))),
    ]);
    frame.render_widget(Paragraph::new(hint), chunks[3]);
}

fn render_confirm_modal(frame: &mut Frame, area: Rect, title: &str, message: &str, t: Theme) {
    let popup = centered_rect(54, 7, area);
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {title} "))
        .border_style(Style::default().fg(ec(t.file_broken)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1), // message
            Constraint::Min(0),
            Constraint::Length(1), // hint
        ])
        .split(inner);

    frame.render_widget(
        Paragraph::new(Line::from(vec![Span::raw(format!(" {message}"))])),
        chunks[1],
    );

    let hint = Line::from(vec![
        Span::raw(" "),
        Span::styled("y / Enter", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Yes  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("n / Esc", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" No", Style::default().fg(ec(t.fkey_name))),
    ]);
    frame.render_widget(Paragraph::new(hint), chunks[3]);
}

fn render_viewer_modal(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    lines: &[String],
    scroll: usize,
    t: Theme,
) {
    frame.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {title} "))
        .border_style(Style::default().fg(ec(t.border_active)));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let viewport_height = chunks[0].height as usize;
    let visible: Vec<Line> = lines
        .iter()
        .skip(scroll)
        .take(viewport_height)
        .map(|l| Line::from(Span::raw(l.clone())))
        .collect();
    frame.render_widget(Paragraph::new(visible), chunks[0]);

    let total = lines.len();
    let cur = (scroll + 1).min(total.max(1));
    let hint = Line::from(vec![
        Span::raw(" "),
        Span::styled("j/k", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Scroll  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("PgUp/Dn", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Page  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("q/Esc", Style::default().fg(ec(t.fkey_num))),
        Span::styled(
            format!(" Close   {cur}/{total}"),
            Style::default().fg(ec(t.fkey_name)),
        ),
    ]);
    frame.render_widget(Paragraph::new(hint), chunks[1]);
}

// ── Pane rendering ────────────────────────────────────────────────────────────

fn render_pane(frame: &mut Frame, area: Rect, pane: &PaneState, active: bool, t: Theme) {
    let border_color = ec(if active {
        t.border_active
    } else {
        t.border_inactive
    });
    let path_color = ec(if active {
        t.path_active
    } else {
        t.path_inactive
    });

    let block = Block::default()
        .borders(Borders::ALL)
        .style(Style::default().bg(ec(t.bg_pane)))
        .border_style(Style::default().fg(border_color));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height < 3 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);

    // Path
    let path_str = short_path(&pane.current_dir);
    frame.render_widget(
        Paragraph::new(Span::styled(
            path_str,
            Style::default().fg(path_color).add_modifier(Modifier::BOLD),
        )),
        chunks[0],
    );

    // Column headers
    let col_widths = col_layout(chunks[2].width as usize);
    let header_line = build_header_line(&col_widths, t);
    frame.render_widget(Paragraph::new(header_line), chunks[1]);

    // File list
    if pane.entries.is_empty() {
        frame.render_widget(
            Paragraph::new(" (empty)").style(Style::default().fg(Color::DarkGray)),
            chunks[2],
        );
        return;
    }

    let viewport_height = chunks[2].height as usize;
    let items: Vec<ListItem> = pane
        .entries
        .iter()
        .enumerate()
        .skip(pane.scroll_offset)
        .take(viewport_height)
        .map(|(i, e)| {
            let is_cursor = i == pane.cursor;
            let is_selected = pane.selected.contains(&i);
            build_list_item(e, is_cursor, is_selected, &col_widths, t)
        })
        .collect();

    let mut list_state = ListState::default();
    if pane.cursor >= pane.scroll_offset {
        let visual = pane.cursor - pane.scroll_offset;
        if visual < viewport_height {
            list_state.select(Some(visual));
        }
    }

    frame.render_stateful_widget(List::new(items), chunks[2], &mut list_state);
}

// ── Column layout ─────────────────────────────────────────────────────────────

#[derive(Clone)]
struct ColWidths {
    name: usize,
    ext: usize,
    size: usize,
    date: usize,
    attrs: usize,
}

fn col_layout(available: usize) -> ColWidths {
    let ext = 4_usize;
    let size = 8_usize;
    let date = 14_usize;
    let attrs = 10_usize;
    // icon(1) + space + name + space + ext + space + size + space + date + space + attrs
    let fixed = 1 + 1 + 1 + ext + 1 + size + 1 + date + 1 + attrs;
    let name = available.saturating_sub(fixed).max(8);
    ColWidths {
        name,
        ext,
        size,
        date,
        attrs,
    }
}

fn build_header_line(w: &ColWidths, t: Theme) -> Line<'static> {
    Line::from(vec![
        Span::raw(" "),
        Span::styled(
            pad_right("Name", w.name),
            Style::default()
                .fg(ec(t.col_header))
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            pad_right("Ext", w.ext),
            Style::default().fg(ec(t.col_header)),
        ),
        Span::raw(" "),
        Span::styled(
            pad_left("Size", w.size),
            Style::default().fg(ec(t.col_header)),
        ),
        Span::raw(" "),
        Span::styled(
            pad_right("Modified", w.date),
            Style::default().fg(ec(t.col_header)),
        ),
        Span::raw(" "),
        Span::styled(
            "Attributes".to_string(),
            Style::default().fg(ec(t.col_header)),
        ),
    ])
}

// ── List item ─────────────────────────────────────────────────────────────────

fn build_list_item<'a>(
    entry: &FileEntry,
    is_cursor: bool,
    is_selected: bool,
    w: &ColWidths,
    t: Theme,
) -> ListItem<'a> {
    let (stem, ext_str) = split_name_ext(&entry.name, entry.is_dir);

    let icon_char = if entry.is_broken_symlink {
        "✗"
    } else if entry.is_symlink {
        "→"
    } else {
        "□"
    };

    let icon_color = ec(if entry.is_broken_symlink {
        t.file_broken
    } else if entry.is_dir {
        t.file_dir
    } else {
        t.file_icon
    });

    let display_name = if entry.is_dir {
        format!("[{}]", truncate_str(&stem, w.name.saturating_sub(2)))
    } else {
        truncate_str(&stem, w.name)
    };

    let name_color = ec(if entry.is_broken_symlink {
        t.file_broken
    } else if entry.is_dir {
        t.file_dir
    } else if entry.is_symlink {
        t.file_symlink
    } else {
        t.file_normal
    });

    let name_modifier = if entry.is_dir {
        Modifier::BOLD
    } else if entry.is_broken_symlink {
        Modifier::CROSSED_OUT
    } else {
        Modifier::empty()
    };

    let size_str = if entry.name == ".." {
        String::new()
    } else if entry.is_dir {
        "<DIR>".to_string()
    } else {
        entry.human_size()
    };

    let size_color = ec(if entry.is_dir {
        t.size_dir
    } else {
        t.size_file
    });

    let date_str = if entry.name == ".." {
        String::new()
    } else {
        entry.formatted_date_fm84()
    };

    let attrs_str = if entry.name == ".." {
        String::new()
    } else {
        format_attrs(entry.permissions, entry.is_dir, entry.is_symlink)
    };

    let bg = ec(t.bg_pane);
    let row_style = if is_cursor {
        Style::default().bg(ec(t.cursor_bg)).fg(ec(t.cursor_fg))
    } else if is_selected {
        Style::default()
            .bg(bg)
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().bg(bg)
    };

    let spans = if is_cursor {
        vec![
            Span::styled(format!("{icon_char} "), row_style),
            Span::styled(pad_right(&display_name, w.name), row_style),
            Span::styled(" ", row_style),
            Span::styled(pad_right(&ext_str, w.ext), row_style),
            Span::styled(" ", row_style),
            Span::styled(pad_left(&size_str, w.size), row_style),
            Span::styled(" ", row_style),
            Span::styled(pad_right(&date_str, w.date), row_style),
            Span::styled(" ", row_style),
            Span::styled(pad_right(&attrs_str, w.attrs), row_style),
        ]
    } else {
        vec![
            Span::styled(
                format!("{icon_char} "),
                Style::default().bg(bg).fg(icon_color),
            ),
            Span::styled(
                pad_right(&display_name, w.name),
                Style::default()
                    .bg(bg)
                    .fg(name_color)
                    .add_modifier(name_modifier),
            ),
            Span::styled(" ", Style::default().bg(bg)),
            Span::styled(
                pad_right(&ext_str, w.ext),
                Style::default().bg(bg).fg(ec(t.file_ext)),
            ),
            Span::styled(" ", Style::default().bg(bg)),
            Span::styled(
                pad_left(&size_str, w.size),
                Style::default().bg(bg).fg(size_color),
            ),
            Span::styled(" ", Style::default().bg(bg)),
            Span::styled(
                pad_right(&date_str, w.date),
                Style::default().bg(bg).fg(ec(t.date)),
            ),
            Span::styled(" ", Style::default().bg(bg)),
            Span::styled(
                pad_right(&attrs_str, w.attrs),
                Style::default().bg(bg).fg(ec(t.attrs)),
            ),
        ]
    };

    ListItem::new(Line::from(spans))
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn split_name_ext(name: &str, is_dir: bool) -> (String, String) {
    if is_dir || name == ".." {
        return (name.to_string(), String::new());
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (name[..i].to_string(), name[i + 1..].to_string()),
        _ => (name.to_string(), String::new()),
    }
}

fn format_attrs(mode: u32, is_dir: bool, is_symlink: bool) -> String {
    let type_char = if is_dir {
        'd'
    } else if is_symlink {
        'l'
    } else {
        '-'
    };
    let bit_chars = ['r', 'w', 'x', 'r', 'w', 'x', 'r', 'w', 'x'];
    let perms: String = (0..9_u32)
        .map(|i| {
            if (mode >> (8 - i)) & 1 == 1 {
                bit_chars[i as usize]
            } else {
                '-'
            }
        })
        .collect();
    format!("{type_char}{perms}")
}

fn entry_status_info(e: &FileEntry) -> String {
    let size = if e.is_dir {
        "<DIR>".to_string()
    } else {
        format!("{} bytes", e.size)
    };
    let date = e.formatted_date_fm84();
    format!("{}  {}  {}", e.name, size, date)
}

fn short_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Ok(home) = std::env::var("HOME") {
        if let Some(rel) = s.strip_prefix(&home) {
            return format!("~{rel}");
        }
    }
    s.to_string()
}

fn truncate_str(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.to_string()
    } else {
        let truncated: String = chars[..max.saturating_sub(1)].iter().collect();
        format!("{truncated}…")
    }
}

fn pad_right(s: &str, width: usize) -> String {
    let chars_count = s.chars().count();
    if chars_count >= width {
        truncate_str(s, width)
    } else {
        format!("{s}{}", " ".repeat(width - chars_count))
    }
}

fn pad_left(s: &str, width: usize) -> String {
    let chars_count = s.chars().count();
    if chars_count >= width {
        truncate_str(s, width)
    } else {
        format!("{}{s}", " ".repeat(width - chars_count))
    }
}

// ── Extension trait for FileEntry date format ─────────────────────────────────

pub trait FileEntryExt {
    fn formatted_date_fm84(&self) -> String;
}

impl FileEntryExt for FileEntry {
    fn formatted_date_fm84(&self) -> String {
        match self.modified {
            None => String::new(),
            Some(dt) => dt.format("%d/%m/%y %H:%M").to_string(),
        }
    }
}
