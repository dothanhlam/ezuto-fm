mod config;
pub use config::{load_config_theme, save_config_theme};

mod tree;
pub use tree::{build_tree_nodes, TreeState};

use std::io::{self, Stdout};
use std::path::Path;
use std::sync::{mpsc, Arc};

use anyhow::Result;
use crossterm::{
    event::{KeyCode, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ez_core::{
    theme::{EzColor, Theme},
    FileEntry, FileSource, FileViewer, PaneState, SortKey,
};
use ez_fs::{LocalFs, SshFs};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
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
    Tree,
}

struct RunningCmd {
    child: std::process::Child,
    rx: mpsc::Receiver<String>,
    pgid: u32,
}

pub struct TerminalPanel {
    pub cwd: std::path::PathBuf,
    pub lines: Vec<String>,
    pub input: String,
    pub scroll: usize,
    pub is_running: bool,
    running: Option<RunningCmd>,
}

impl TerminalPanel {
    pub fn new(cwd: std::path::PathBuf) -> Self {
        Self {
            cwd,
            lines: Vec::new(),
            input: String::new(),
            scroll: 0,
            is_running: false,
            running: None,
        }
    }

    /// Drain any pending output lines from the running process.
    /// Call on every event-loop tick for live streaming.
    pub fn poll_output(&mut self) {
        let Some(running) = &mut self.running else {
            return;
        };
        let mut got = false;
        loop {
            match running.rx.try_recv() {
                Ok(line) => {
                    self.lines.push(line);
                    got = true;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    // Both reader threads finished — process has exited
                    let code = running
                        .child
                        .wait()
                        .ok()
                        .and_then(|s| s.code())
                        .unwrap_or(-1);
                    if code != 0 {
                        self.lines.push(format!("[exit {code}]"));
                    }
                    self.running = None;
                    self.is_running = false;
                    got = true;
                    break;
                }
            }
        }
        if got {
            self.scroll_to_bottom();
        }
    }

    /// Send SIGINT to the running process group (Ctrl+C behaviour).
    /// Uses `kill -INT -<pgid>` so the signal reaches the entire group
    /// (e.g. sh + node, sh + npm, etc.).
    pub fn kill_running(&mut self) {
        if let Some(running) = &self.running {
            #[cfg(unix)]
            {
                let pgid = running.pgid;
                // Send SIGINT to the whole process group
                let _ = std::process::Command::new("kill")
                    .args(["-INT", &format!("-{pgid}")])
                    .status();
            }
            #[cfg(not(unix))]
            {
                let _ = running.child.kill();
            }
        }
        // poll_output will reap and clean up on the next event-loop tick
    }

    /// Force-kill the running process group with SIGKILL (no-questions-asked).
    #[allow(dead_code)]
    pub fn force_kill_running(&mut self) {
        if let Some(running) = &mut self.running {
            let _ = running.child.kill();
        }
    }

    /// Returns `Some(new_cwd)` when a `cd` command succeeded, `None` otherwise.
    pub fn run_command(&mut self) -> Option<std::path::PathBuf> {
        if self.is_running {
            return None;
        }
        let cmd = self.input.trim().to_string();
        self.input.clear();
        if cmd.is_empty() {
            return None;
        }

        let dir_name = self
            .cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.lines.push(format!("{dir_name}$ {cmd}"));

        // `cd` is handled inline — no subprocess needed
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
                self.cwd = new_dir.clone();
                self.scroll_to_bottom();
                return Some(new_dir);
            }
            self.lines.push(format!("cd: {path}: No such directory"));
            self.scroll_to_bottom();
            return None;
        }

        // Spawn process; stream stdout+stderr via background threads
        use std::io::BufRead;
        use std::process::Stdio;
        #[cfg(unix)]
        use std::os::unix::process::CommandExt;

        let mut command = std::process::Command::new("sh");
        command
            .arg("-c")
            .arg(&cmd)
            .current_dir(&self.cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        // Put the child in its own process group so Ctrl+C (SIGINT) reaches
        // the whole group (sh + any child it spawns, e.g. node, npm).
        #[cfg(unix)]
        command.process_group(0);

        let spawn_result = command.spawn();

        match spawn_result {
            Ok(mut child) => {
                let (tx, rx) = mpsc::channel::<String>();

                if let Some(stdout) = child.stdout.take() {
                    let tx1 = tx.clone();
                    std::thread::spawn(move || {
                        for line in std::io::BufReader::new(stdout).lines() {
                            match line {
                                Ok(l) => {
                                    if tx1.send(l).is_err() {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                    });
                }

                if let Some(stderr) = child.stderr.take() {
                    let tx2 = tx.clone();
                    std::thread::spawn(move || {
                        for line in std::io::BufReader::new(stderr).lines() {
                            match line {
                                Ok(l) => {
                                    if tx2.send(l).is_err() {
                                        break;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                    });
                }
                // drop tx so channel closes when both reader threads finish
                drop(tx);

                // pgid == child.id() because we used process_group(0)
                let pgid = child.id();
                self.running = Some(RunningCmd { child, rx, pgid });
                self.is_running = true;
            }
            Err(e) => {
                self.lines.push(format!("[error] {e}"));
            }
        }
        self.scroll_to_bottom();
        None
    }

    fn scroll_to_bottom(&mut self) {
        self.scroll = self.lines.len();
    }
}

// ── Modal dialog system ───────────────────────────────────────────────────────

pub enum InputAction {
    Mkdir,
    Rename {
        original_path: std::path::PathBuf,
    },
    Filter,
    PatternSelect,
    PatternDeselect,
    ConnectSsh,
    GotoDir,
    ArchiveName {
        sources: Vec<std::path::PathBuf>,
        dest_dir: std::path::PathBuf,
    },
    Chmod {
        targets: Vec<std::path::PathBuf>,
    },
    SearchQuery,
}

pub enum ConfirmAction {
    Delete {
        paths: Vec<std::path::PathBuf>,
    },
    Copy {
        ops: Vec<(std::path::PathBuf, std::path::PathBuf)>,
    },
    Move {
        ops: Vec<(std::path::PathBuf, std::path::PathBuf)>,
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
    Help,
    // Selectable list (bookmarks, search results)
    SelectList {
        title: String,
        items: Vec<(String, std::path::PathBuf)>, // (label, path)
        cursor: usize,
        scroll: usize,
    },
    // System information panel
    SysInfo {
        rows: Vec<SysRow>,
    },
}

#[derive(Clone)]
pub enum SysRow {
    Header(String),
    Blank,
    Text { label: String, value: String },
    Bar { label: String, used: u64, total: u64, unit: String },
}

// ── App ───────────────────────────────────────────────────────────────────────

// ── Background operation progress ────────────────────────────────────────────

pub enum OpMsg {
    Progress {
        file_name: String,
        done: usize,
        total: usize,
    },
    Done {
        count: usize,
    },
    Error(String),
}

pub struct ActiveOp {
    pub rx: mpsc::Receiver<OpMsg>,
    pub label: String,
    pub file_name: String,
    pub done: usize,
    pub total: usize,
    pub reload_sides: Vec<Side>,
    pub is_move: bool,
}

// ── App ───────────────────────────────────────────────────────────────────────

pub struct App {
    pub left_pane: PaneState,
    pub right_pane: PaneState,
    pub active_side: Side,
    pub left_source: Arc<dyn FileSource>,
    pub right_source: Arc<dyn FileSource>,
    pub status_msg: Option<String>,
    pub modal: Modal,
    pub viewers: Vec<Box<dyn FileViewer>>,
    pub left_mode: SideMode,
    pub right_mode: SideMode,
    pub left_term: TerminalPanel,
    pub right_term: TerminalPanel,
    pub left_tree: TreeState,
    pub right_tree: TreeState,
    pub active_op: Option<ActiveOp>,
    pub bookmarks: Vec<std::path::PathBuf>,
}

impl App {
    pub fn new(
        left_dir: std::path::PathBuf,
        right_dir: std::path::PathBuf,
        left_source: Arc<dyn FileSource>,
        right_source: Arc<dyn FileSource>,
    ) -> Result<Self> {
        let left_term = TerminalPanel::new(left_dir.clone());
        let right_term = TerminalPanel::new(right_dir.clone());
        let mut app = Self {
            left_pane: PaneState::new(left_dir),
            right_pane: PaneState::new(right_dir),
            active_side: Side::Left,
            left_source,
            right_source,
            status_msg: None,
            modal: Modal::None,
            viewers: Vec::new(),
            left_mode: SideMode::Files,
            right_mode: SideMode::Files,
            left_term,
            right_term,
            left_tree: TreeState::new(std::path::PathBuf::from("/")),
            right_tree: TreeState::new(std::path::PathBuf::from("/")),
            active_op: None,
            bookmarks: load_bookmarks(),
        };
        app.reload_pane(Side::Left)?;
        app.reload_pane(Side::Right)?;
        Ok(app)
    }

    pub fn toggle_side_mode(&mut self, side: Side) {
        match side {
            Side::Left => match self.left_mode {
                SideMode::Files => {
                    self.left_term.cwd = self.left_pane.current_dir.clone();
                    self.left_mode = SideMode::Terminal;
                }
                SideMode::Terminal | SideMode::Tree => {
                    self.left_mode = SideMode::Files;
                }
            },
            Side::Right => match self.right_mode {
                SideMode::Files => {
                    self.right_term.cwd = self.right_pane.current_dir.clone();
                    self.right_mode = SideMode::Terminal;
                }
                SideMode::Terminal | SideMode::Tree => {
                    self.right_mode = SideMode::Files;
                }
            },
        }
    }

    pub fn active_is_terminal(&self) -> bool {
        match self.active_side {
            Side::Left => matches!(self.left_mode, SideMode::Terminal),
            Side::Right => matches!(self.right_mode, SideMode::Terminal),
        }
    }

    /// Drain output from both terminal panels. Call on every event-loop tick.
    pub fn poll_terminal_output(&mut self) {
        self.left_term.poll_output();
        self.right_term.poll_output();
    }

    pub fn active_is_tree(&self) -> bool {
        match self.active_side {
            Side::Left => matches!(self.left_mode, SideMode::Tree),
            Side::Right => matches!(self.right_mode, SideMode::Tree),
        }
    }

    pub fn has_active_op(&self) -> bool {
        self.active_op.is_some()
    }

    /// Poll the background operation channel; update progress or complete the op.
    pub fn poll_active_op(&mut self) -> Result<()> {
        let mut reload_sides: Vec<Side> = Vec::new();
        let mut is_move = false;
        let mut should_clear = false;

        if let Some(op) = &mut self.active_op {
            loop {
                match op.rx.try_recv() {
                    Ok(OpMsg::Progress {
                        file_name,
                        done,
                        total,
                    }) => {
                        op.file_name = file_name;
                        op.done = done;
                        op.total = total;
                    }
                    Ok(OpMsg::Done { count }) => {
                        self.status_msg = Some(format!(
                            "{} {} complete",
                            op.label,
                            if count == 1 {
                                "1 file".to_string()
                            } else {
                                format!("{count} files")
                            }
                        ));
                        reload_sides = op.reload_sides.clone();
                        is_move = op.is_move;
                        should_clear = true;
                        break;
                    }
                    Ok(OpMsg::Error(e)) => {
                        self.status_msg = Some(format!("[Error] {e}"));
                        reload_sides = op.reload_sides.clone();
                        should_clear = true;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        // Thread exited without sending Done — treat as silent success
                        reload_sides = op.reload_sides.clone();
                        is_move = op.is_move;
                        should_clear = true;
                        break;
                    }
                }
            }
        }

        if should_clear {
            self.active_op = None;
            if is_move {
                self.left_pane.selected.clear();
                self.right_pane.selected.clear();
            }
            for side in reload_sides {
                self.reload_pane(side)?;
            }
        }

        Ok(())
    }

    pub fn enter_tree_mode(&mut self) {
        let side = self.active_side;
        let current_dir = match side {
            Side::Left => self.left_pane.current_dir.clone(),
            Side::Right => self.right_pane.current_dir.clone(),
        };

        // Reset tree and pre-expand path to current dir
        {
            let tree = match side {
                Side::Left => &mut self.left_tree,
                Side::Right => &mut self.right_tree,
            };
            tree.root = std::path::PathBuf::from("/");
            tree.expanded.clear();
            tree.scroll = 0;
            tree.expand_to(&current_dir);
        }

        // Build nodes (all borrows from different fields — OK for borrow checker)
        let (nodes, cursor) = match side {
            Side::Left => {
                let nodes = build_tree_nodes(
                    &self.left_tree.root,
                    &self.left_tree.expanded,
                    self.left_source.as_ref(),
                );
                let cursor = nodes
                    .iter()
                    .position(|n| n.path == current_dir)
                    .unwrap_or(0);
                (nodes, cursor)
            }
            Side::Right => {
                let nodes = build_tree_nodes(
                    &self.right_tree.root,
                    &self.right_tree.expanded,
                    self.right_source.as_ref(),
                );
                let cursor = nodes
                    .iter()
                    .position(|n| n.path == current_dir)
                    .unwrap_or(0);
                (nodes, cursor)
            }
        };

        match side {
            Side::Left => {
                self.left_tree.nodes = nodes;
                self.left_tree.cursor = cursor;
                self.left_mode = SideMode::Tree;
            }
            Side::Right => {
                self.right_tree.nodes = nodes;
                self.right_tree.cursor = cursor;
                self.right_mode = SideMode::Tree;
            }
        }
    }

    pub fn exit_tree_mode(&mut self) {
        let side = self.active_side;
        let selected_path = {
            let tree = match side {
                Side::Left => &self.left_tree,
                Side::Right => &self.right_tree,
            };
            tree.nodes.get(tree.cursor).map(|n| n.path.clone())
        };
        if let Some(path) = selected_path {
            match side {
                Side::Left => {
                    self.left_pane.current_dir = path;
                    self.left_pane.cursor = 0;
                    self.left_pane.scroll_offset = 0;
                }
                Side::Right => {
                    self.right_pane.current_dir = path;
                    self.right_pane.cursor = 0;
                    self.right_pane.scroll_offset = 0;
                }
            }
        }
        match side {
            Side::Left => self.left_mode = SideMode::Files,
            Side::Right => self.right_mode = SideMode::Files,
        }
        let _ = self.reload_pane(side);
    }

    pub fn handle_tree_key(&mut self, code: KeyCode) {
        let side = self.active_side;
        match code {
            KeyCode::Up | KeyCode::Char('k') => {
                let new_path = {
                    let tree = match side {
                        Side::Left => &mut self.left_tree,
                        Side::Right => &mut self.right_tree,
                    };
                    if tree.cursor > 0 {
                        tree.cursor -= 1;
                    }
                    tree.nodes.get(tree.cursor).map(|n| n.path.clone())
                };
                if let Some(path) = new_path {
                    match side {
                        Side::Left => self.left_pane.current_dir = path,
                        Side::Right => self.right_pane.current_dir = path,
                    }
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                let new_path = {
                    let tree = match side {
                        Side::Left => &mut self.left_tree,
                        Side::Right => &mut self.right_tree,
                    };
                    let max = tree.nodes.len().saturating_sub(1);
                    if tree.cursor < max {
                        tree.cursor += 1;
                    }
                    tree.nodes.get(tree.cursor).map(|n| n.path.clone())
                };
                if let Some(path) = new_path {
                    match side {
                        Side::Left => self.left_pane.current_dir = path,
                        Side::Right => self.right_pane.current_dir = path,
                    }
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Right | KeyCode::Char('l') => {
                self.tree_toggle_expand(side);
            }
            KeyCode::Left | KeyCode::Char('h') => {
                // Collapse if expanded, else jump to parent
                self.tree_collapse_or_parent(side);
            }
            _ => {}
        }
    }

    fn tree_toggle_expand(&mut self, side: Side) {
        let (cursor_path, is_expanded) = {
            let tree = match side {
                Side::Left => &self.left_tree,
                Side::Right => &self.right_tree,
            };
            match tree.nodes.get(tree.cursor) {
                Some(n) => (n.path.clone(), n.is_expanded),
                None => return,
            }
        };

        {
            let tree = match side {
                Side::Left => &mut self.left_tree,
                Side::Right => &mut self.right_tree,
            };
            if is_expanded {
                tree.expanded.remove(&cursor_path);
            } else {
                tree.expanded.insert(cursor_path.clone());
            }
        }

        let (nodes, cursor) = match side {
            Side::Left => {
                let nodes = build_tree_nodes(
                    &self.left_tree.root,
                    &self.left_tree.expanded,
                    self.left_source.as_ref(),
                );
                let cursor = nodes
                    .iter()
                    .position(|n| n.path == cursor_path)
                    .unwrap_or(0);
                (nodes, cursor)
            }
            Side::Right => {
                let nodes = build_tree_nodes(
                    &self.right_tree.root,
                    &self.right_tree.expanded,
                    self.right_source.as_ref(),
                );
                let cursor = nodes
                    .iter()
                    .position(|n| n.path == cursor_path)
                    .unwrap_or(0);
                (nodes, cursor)
            }
        };

        match side {
            Side::Left => {
                self.left_tree.nodes = nodes;
                self.left_tree.cursor = cursor;
            }
            Side::Right => {
                self.right_tree.nodes = nodes;
                self.right_tree.cursor = cursor;
            }
        }
    }

    fn tree_collapse_or_parent(&mut self, side: Side) {
        let (cursor_path, is_expanded) = {
            let tree = match side {
                Side::Left => &self.left_tree,
                Side::Right => &self.right_tree,
            };
            match tree.nodes.get(tree.cursor) {
                Some(n) => (n.path.clone(), n.is_expanded),
                None => return,
            }
        };

        if is_expanded {
            // Collapse current node
            {
                let tree = match side {
                    Side::Left => &mut self.left_tree,
                    Side::Right => &mut self.right_tree,
                };
                tree.expanded.remove(&cursor_path);
            }
        } else {
            // Jump cursor to parent
            let parent = match cursor_path.parent() {
                Some(p) => p.to_path_buf(),
                None => return,
            };
            let parent_idx = {
                let tree = match side {
                    Side::Left => &self.left_tree,
                    Side::Right => &self.right_tree,
                };
                tree.nodes.iter().position(|n| n.path == parent)
            };
            if let Some(idx) = parent_idx {
                let tree = match side {
                    Side::Left => &mut self.left_tree,
                    Side::Right => &mut self.right_tree,
                };
                tree.cursor = idx;
            }
            return; // no rebuild needed — just moved cursor
        }

        // Rebuild after collapse
        let (nodes, new_cursor) = match side {
            Side::Left => {
                let nodes = build_tree_nodes(
                    &self.left_tree.root,
                    &self.left_tree.expanded,
                    self.left_source.as_ref(),
                );
                let c = nodes
                    .iter()
                    .position(|n| n.path == cursor_path)
                    .unwrap_or(0);
                (nodes, c)
            }
            Side::Right => {
                let nodes = build_tree_nodes(
                    &self.right_tree.root,
                    &self.right_tree.expanded,
                    self.right_source.as_ref(),
                );
                let c = nodes
                    .iter()
                    .position(|n| n.path == cursor_path)
                    .unwrap_or(0);
                (nodes, c)
            }
        };

        match side {
            Side::Left => {
                self.left_tree.nodes = nodes;
                self.left_tree.cursor = new_cursor;
            }
            Side::Right => {
                self.right_tree.nodes = nodes;
                self.right_tree.cursor = new_cursor;
            }
        }
    }

    pub fn handle_terminal_key(&mut self, code: KeyCode, modifiers: KeyModifiers) {
        match code {
            KeyCode::Enter => {
                // Scope the borrow of term so we can access pane fields after
                let new_cwd = {
                    let term = match self.active_side {
                        Side::Left => &mut self.left_term,
                        Side::Right => &mut self.right_term,
                    };
                    term.run_command()
                };
                if let Some(new_dir) = new_cwd {
                    let side = self.active_side;
                    {
                        let pane = match side {
                            Side::Left => &mut self.left_pane,
                            Side::Right => &mut self.right_pane,
                        };
                        pane.current_dir = new_dir;
                        pane.cursor = 0;
                        pane.scroll_offset = 0;
                        pane.selected.clear();
                        pane.filter.clear();
                    }
                    let _ = self.reload_pane(side);
                }
            }
            KeyCode::Backspace => {
                let term = match self.active_side {
                    Side::Left => &mut self.left_term,
                    Side::Right => &mut self.right_term,
                };
                term.input.pop();
            }
            KeyCode::Char('c') if modifiers.contains(KeyModifiers::CONTROL) => {
                let term = match self.active_side {
                    Side::Left => &mut self.left_term,
                    Side::Right => &mut self.right_term,
                };
                if term.is_running {
                    // Send SIGINT to the running process group
                    term.kill_running();
                    term.lines.push("[^C]".to_string());
                    term.scroll_to_bottom();
                } else {
                    // No process running — cancel the current input line (shell-like)
                    if !term.input.is_empty() {
                        let dir = term.cwd.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        term.lines.push(format!("{dir}$ {}^C", term.input));
                        term.input.clear();
                        term.scroll_to_bottom();
                    }
                }
            }
            KeyCode::Char(c) => {
                if !modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT)
                {
                    let term = match self.active_side {
                        Side::Left => &mut self.left_term,
                        Side::Right => &mut self.right_term,
                    };
                    term.input.push(c);
                }
            }
            KeyCode::Up => {
                let term = match self.active_side {
                    Side::Left => &mut self.left_term,
                    Side::Right => &mut self.right_term,
                };
                term.scroll = term.scroll.saturating_sub(1);
            }
            KeyCode::Down => {
                let term = match self.active_side {
                    Side::Left => &mut self.left_term,
                    Side::Right => &mut self.right_term,
                };
                // no upper bound here — render clamps via .min(lines.len() - viewport)
                term.scroll = term.scroll.saturating_add(1);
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
        let filter = match side {
            Side::Left => self.left_pane.filter.clone(),
            Side::Right => self.right_pane.filter.clone(),
        };
        let sort_key = match side {
            Side::Left => self.left_pane.sort,
            Side::Right => self.right_pane.sort,
        };

        let mut all = match side {
            Side::Left => self.left_source.list_dir(&dir),
            Side::Right => self.right_source.list_dir(&dir),
        }?;

        // Hidden files
        if !show_hidden {
            all.retain(|e| e.name == ".." || !e.is_hidden);
        }

        // Name filter (keeps ".." always)
        if !filter.is_empty() {
            let f = filter.to_lowercase();
            all.retain(|e| e.name == ".." || e.name.to_lowercase().contains(&f));
        }

        // Sort: ".." stays at index 0, then dirs before files, then by sort_key
        if all.len() > 1 {
            all[1..].sort_by(|a, b| {
                match (a.is_dir, b.is_dir) {
                    (true, false) => return std::cmp::Ordering::Less,
                    (false, true) => return std::cmp::Ordering::Greater,
                    _ => {}
                }
                match sort_key {
                    SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    SortKey::Ext => {
                        let ea = a
                            .path
                            .extension()
                            .map(|e| e.to_string_lossy().to_lowercase())
                            .unwrap_or_default();
                        let eb = b
                            .path
                            .extension()
                            .map(|e| e.to_string_lossy().to_lowercase())
                            .unwrap_or_default();
                        ea.cmp(&eb)
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    }
                    SortKey::Size => a.size.cmp(&b.size),
                    SortKey::Date => a.modified.cmp(&b.modified),
                }
            });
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
        self.active_pane_mut().filter.clear();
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
        self.active_pane_mut().filter.clear();
        let side = self.active_side;
        self.reload_pane(side)
    }

    /// Navigate a specific side to an arbitrary path and reload.
    pub fn navigate_to(&mut self, side: Side, path: std::path::PathBuf) -> Result<()> {
        let pane = match side {
            Side::Left => &mut self.left_pane,
            Side::Right => &mut self.right_pane,
        };
        pane.current_dir = path;
        pane.cursor = 0;
        pane.scroll_offset = 0;
        pane.selected.clear();
        pane.filter.clear();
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
        let paths: Vec<std::path::PathBuf> = if !self.active_pane().selected.is_empty() {
            self.active_pane()
                .selected_entries()
                .into_iter()
                .filter(|e| e.name != "..")
                .map(|e| e.path.clone())
                .collect()
        } else if let Some(e) = self.active_pane().current_entry() {
            if e.name != ".." {
                vec![e.path.clone()]
            } else {
                vec![]
            }
        } else {
            vec![]
        };
        if paths.is_empty() {
            return;
        }
        let message = if paths.len() == 1 {
            format!(
                "Delete \"{}\"?",
                paths[0].file_name().unwrap_or_default().to_string_lossy()
            )
        } else {
            format!("Delete {} items?", paths.len())
        };
        self.modal = Modal::Confirm {
            title: "Delete".to_string(),
            message,
            action: ConfirmAction::Delete { paths },
        };
    }

    fn selected_or_cursor_paths(&self) -> Vec<std::path::PathBuf> {
        if !self.active_pane().selected.is_empty() {
            self.active_pane()
                .selected_entries()
                .into_iter()
                .filter(|e| e.name != "..")
                .map(|e| e.path.clone())
                .collect()
        } else if let Some(e) = self.active_pane().current_entry() {
            if e.name != ".." {
                vec![e.path.clone()]
            } else {
                vec![]
            }
        } else {
            vec![]
        }
    }

    pub fn open_copy_confirm(&mut self) {
        if self.active_op.is_some() {
            self.status_msg = Some("Operation in progress…".to_string());
            return;
        }
        let dest_dir = self.inactive_pane().current_dir.clone();
        let ops: Vec<(std::path::PathBuf, std::path::PathBuf)> =
            if !self.active_pane().selected.is_empty() {
                self.active_pane()
                    .selected_entries()
                    .into_iter()
                    .filter(|e| e.name != "..")
                    .map(|e| (e.path.clone(), dest_dir.join(&e.name)))
                    .collect()
            } else if let Some(e) = self.active_pane().current_entry() {
                if e.name != ".." {
                    vec![(e.path.clone(), dest_dir.join(&e.name))]
                } else {
                    vec![]
                }
            } else {
                vec![]
            };
        if ops.is_empty() {
            return;
        }
        let dest_short = short_path(&dest_dir);
        let message = if ops.len() == 1 {
            format!(
                "Copy \"{}\" → {}?",
                ops[0].0.file_name().unwrap_or_default().to_string_lossy(),
                dest_short
            )
        } else {
            format!("Copy {} items → {}?", ops.len(), dest_short)
        };
        self.modal = Modal::Confirm {
            title: "Copy".to_string(),
            message,
            action: ConfirmAction::Copy { ops },
        };
    }

    pub fn open_move_confirm(&mut self) {
        if self.active_op.is_some() {
            self.status_msg = Some("Operation in progress…".to_string());
            return;
        }
        let dest_dir = self.inactive_pane().current_dir.clone();
        let ops: Vec<(std::path::PathBuf, std::path::PathBuf)> =
            if !self.active_pane().selected.is_empty() {
                self.active_pane()
                    .selected_entries()
                    .into_iter()
                    .filter(|e| e.name != "..")
                    .map(|e| (e.path.clone(), dest_dir.join(&e.name)))
                    .collect()
            } else if let Some(e) = self.active_pane().current_entry() {
                if e.name != ".." {
                    vec![(e.path.clone(), dest_dir.join(&e.name))]
                } else {
                    vec![]
                }
            } else {
                vec![]
            };
        if ops.is_empty() {
            return;
        }
        let dest_short = short_path(&dest_dir);
        let message = if ops.len() == 1 {
            format!(
                "Move \"{}\" → {}?",
                ops[0].0.file_name().unwrap_or_default().to_string_lossy(),
                dest_short
            )
        } else {
            format!("Move {} items → {}?", ops.len(), dest_short)
        };
        self.modal = Modal::Confirm {
            title: "Move".to_string(),
            message,
            action: ConfirmAction::Move { ops },
        };
    }

    pub fn select_all(&mut self) {
        self.active_pane_mut().select_all();
    }

    pub fn open_connect_ssh_dialog(&mut self) {
        self.modal = Modal::Input {
            title: "Connect SSH  (user@host or user@host:port)".to_string(),
            value: String::new(),
            action: InputAction::ConnectSsh,
        };
    }

    // ── Go to directory ───────────────────────────────────────────────────────

    pub fn open_goto_dialog(&mut self) {
        let cur = self
            .active_pane()
            .current_dir
            .to_string_lossy()
            .into_owned();
        self.modal = Modal::Input {
            title: "Go to directory".to_string(),
            value: cur,
            action: InputAction::GotoDir,
        };
    }

    // ── Copy path to clipboard ────────────────────────────────────────────────

    /// Returns the path string so the caller can write it to the clipboard.
    pub fn active_path_string(&self) -> Option<String> {
        self.active_pane()
            .current_entry()
            .map(|e| e.path.to_string_lossy().into_owned())
    }

    // ── File info ─────────────────────────────────────────────────────────────

    pub fn open_file_info(&mut self) -> Result<()> {
        let entry = match self.active_pane().current_entry().cloned() {
            Some(e) => e,
            None => return Ok(()),
        };
        let mut lines: Vec<String> = Vec::new();
        lines.push(format!("  Name        {}", entry.name));
        lines.push(format!("  Path        {}", entry.path.display()));
        lines.push(format!(
            "  Size        {}",
            if entry.is_dir {
                "(directory)".to_string()
            } else {
                format!("{} ({} bytes)", human_size(entry.size), entry.size)
            }
        ));
        if let Some(m) = entry.modified {
            lines.push(format!("  Modified    {}", m.format("%Y-%m-%d  %H:%M:%S")));
        }
        lines.push(format!("  Type        {}", entry_type_str(&entry)));
        lines.push(format!(
            "  Permissions {}  ({:o})",
            format_permissions(entry.permissions),
            entry.permissions & 0o777
        ));
        self.modal = Modal::Viewer {
            title: format!(" Info: {} ", entry.name),
            lines,
            scroll: 0,
        };
        Ok(())
    }

    // ── Trash ─────────────────────────────────────────────────────────────────

    pub fn trash_selected(&mut self) -> Result<()> {
        if self.active_op.is_some() {
            self.status_msg = Some("Operation in progress…".to_string());
            return Ok(());
        }
        let paths = self.selected_or_cursor_paths();
        if paths.is_empty() {
            return Ok(());
        }
        // Only supported for local files
        let is_ssh = match self.active_side {
            Side::Left => self.left_source.source_label().is_some(),
            Side::Right => self.right_source.source_label().is_some(),
        };
        if is_ssh {
            self.status_msg =
                Some("Trash not supported for SSH panes — use d to delete".to_string());
            return Ok(());
        }
        for path in &paths {
            trash::delete(path).map_err(|e| anyhow::anyhow!("trash {}: {e}", path.display()))?;
        }
        let n = paths.len();
        self.status_msg = Some(format!("Moved {n} item(s) to Trash"));
        self.active_pane_mut().selected.clear();
        let side = self.active_side;
        self.reload_pane(side)?;
        Ok(())
    }

    // ── Bookmarks ─────────────────────────────────────────────────────────────

    pub fn add_bookmark(&mut self) {
        let dir = self.active_pane().current_dir.clone();
        if !self.bookmarks.contains(&dir) {
            self.bookmarks.push(dir.clone());
            if let Err(e) = save_bookmarks(&self.bookmarks) {
                self.status_msg = Some(format!("[Error] saving bookmark: {e}"));
                return;
            }
        }
        let label = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| dir.to_string_lossy().into_owned());
        self.status_msg = Some(format!("Bookmarked: {label}"));
    }

    pub fn open_bookmarks_modal(&mut self) {
        if self.bookmarks.is_empty() {
            self.status_msg =
                Some("No bookmarks yet — press b to add current directory".to_string());
            return;
        }
        let items: Vec<(String, std::path::PathBuf)> = self
            .bookmarks
            .iter()
            .map(|p| {
                let label = p.to_string_lossy().into_owned();
                (label, p.clone())
            })
            .collect();
        self.modal = Modal::SelectList {
            title: " Bookmarks ".to_string(),
            items,
            cursor: 0,
            scroll: 0,
        };
    }

    // ── Search ────────────────────────────────────────────────────────────────

    pub fn open_search_dialog(&mut self) {
        self.modal = Modal::Input {
            title: "Search files (name contains)".to_string(),
            value: String::new(),
            action: InputAction::SearchQuery,
        };
    }

    pub fn run_search(&mut self, query: &str) -> Result<()> {
        if query.trim().is_empty() {
            return Ok(());
        }
        let root = self.active_pane().current_dir.clone();
        let q = query.to_lowercase();
        let mut results: Vec<(String, std::path::PathBuf)> = Vec::new();

        for entry in walkdir::WalkDir::new(&root)
            .max_depth(8)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.depth() > 0)
        {
            if results.len() >= 500 {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if name.contains(&q) {
                let display = entry
                    .path()
                    .strip_prefix(&root)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .into_owned();
                results.push((display, entry.path().to_path_buf()));
            }
        }

        if results.is_empty() {
            self.status_msg = Some(format!("No results for '{query}'"));
            return Ok(());
        }

        let n = results.len();
        self.modal = Modal::SelectList {
            title: format!(" Search: {query} ({n} results) "),
            items: results,
            cursor: 0,
            scroll: 0,
        };
        Ok(())
    }

    // ── Archive ───────────────────────────────────────────────────────────────

    pub fn extract_archive(&mut self) {
        if self.active_op.is_some() {
            self.status_msg = Some("Operation in progress…".to_string());
            return;
        }
        let entry = match self.active_pane().current_entry().cloned() {
            Some(e) if !e.is_dir => e,
            _ => {
                self.status_msg = Some("Select an archive file to extract".to_string());
                return;
            }
        };
        let dest = self.active_pane().current_dir.clone();
        let name = entry.name.to_lowercase();
        let supported = name.ends_with(".zip")
            || name.ends_with(".tar.gz")
            || name.ends_with(".tgz")
            || name.ends_with(".tar.bz2")
            || name.ends_with(".tbz2")
            || name.ends_with(".tar.xz")
            || name.ends_with(".tar");
        if !supported {
            self.status_msg = Some(
                "Unsupported format — supports: .zip .tar.gz .tgz .tar.bz2 .tar.xz .tar"
                    .to_string(),
            );
            return;
        }
        let fname = entry.name.clone();
        let (tx, rx) = mpsc::channel::<OpMsg>();
        let side = self.active_side;
        std::thread::spawn(move || {
            let _ = tx.send(OpMsg::Progress {
                file_name: fname.clone(),
                done: 0,
                total: 1,
            });
            let result = extract_archive_cmd(&entry.path, &dest);
            match result {
                Ok(_) => {
                    let _ = tx.send(OpMsg::Done { count: 1 });
                }
                Err(e) => {
                    let _ = tx.send(OpMsg::Error(e.to_string()));
                }
            }
        });
        self.active_op = Some(ActiveOp {
            rx,
            label: "Extracting".to_string(),
            file_name: String::new(),
            done: 0,
            total: 1,
            reload_sides: vec![side],
            is_move: false,
        });
    }

    pub fn open_create_archive_dialog(&mut self) {
        let sources = self.selected_or_cursor_paths();
        if sources.is_empty() {
            self.status_msg = Some("Nothing selected".to_string());
            return;
        }
        let dest_dir = self.active_pane().current_dir.clone();
        let default_name = if sources.len() == 1 {
            sources[0]
                .file_name()
                .map(|n| format!("{}.zip", n.to_string_lossy()))
                .unwrap_or_else(|| "archive.zip".to_string())
        } else {
            "archive.zip".to_string()
        };
        self.modal = Modal::Input {
            title: "Archive name  (.zip / .tar.gz / .tgz / .tar.bz2)".to_string(),
            value: default_name,
            action: InputAction::ArchiveName { sources, dest_dir },
        };
    }

    // ── Chmod ─────────────────────────────────────────────────────────────────

    pub fn open_chmod_dialog(&mut self) {
        let is_ssh = match self.active_side {
            Side::Left => self.left_source.source_label().is_some(),
            Side::Right => self.right_source.source_label().is_some(),
        };
        if is_ssh {
            self.status_msg = Some("chmod not supported for SSH panes".to_string());
            return;
        }
        let targets = self.selected_or_cursor_paths();
        if targets.is_empty() {
            self.status_msg = Some("Nothing selected".to_string());
            return;
        }
        let cur_perms = targets
            .first()
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    format!("{:o}", m.mode() & 0o777)
                }
                #[cfg(not(unix))]
                {
                    "644".to_string()
                }
            })
            .unwrap_or_else(|| "644".to_string());
        self.modal = Modal::Input {
            title: format!(
                "Permissions (octal, e.g. 755)  —  {} file(s)",
                targets.len()
            ),
            value: cur_perms,
            action: InputAction::Chmod { targets },
        };
    }

    // ── System info modal ─────────────────────────────────────────────────────

    pub fn open_sysinfo(&mut self) {
        use sysinfo::{Disks, System};
        let mut sys = System::new_all();
        sys.refresh_all();

        let mut rows: Vec<SysRow> = Vec::new();

        // ── Host / OS ──────────────────────────────────────────────────────────
        rows.push(SysRow::Header("System".to_string()));
        rows.push(SysRow::Text {
            label: "Host".to_string(),
            value: System::host_name().unwrap_or_else(|| "unknown".to_string()),
        });
        let arch = System::cpu_arch().unwrap_or_else(|| "?".to_string());
        let os = format!(
            "{} {} ({})",
            System::name().unwrap_or_else(|| "?".to_string()),
            System::os_version().unwrap_or_else(|| "?".to_string()),
            arch,
        );
        rows.push(SysRow::Text { label: "OS".to_string(), value: os });
        let uptime_secs = System::uptime();
        let days = uptime_secs / 86400;
        let hrs = (uptime_secs % 86400) / 3600;
        let mins = (uptime_secs % 3600) / 60;
        let uptime = if days > 0 {
            format!("{}d {}h {}m", days, hrs, mins)
        } else if hrs > 0 {
            format!("{}h {}m", hrs, mins)
        } else {
            format!("{}m", mins)
        };
        rows.push(SysRow::Text { label: "Uptime".to_string(), value: uptime });
        rows.push(SysRow::Blank);

        // ── CPU ────────────────────────────────────────────────────────────────
        rows.push(SysRow::Header("CPU".to_string()));
        let n_cpu = sys.cpus().len();
        let cpu_usage = sys.global_cpu_usage();
        rows.push(SysRow::Bar {
            label: format!("CPU ({} cores)", n_cpu),
            used: cpu_usage as u64,
            total: 100,
            unit: "%".to_string(),
        });
        rows.push(SysRow::Blank);

        // ── Memory ────────────────────────────────────────────────────────────
        rows.push(SysRow::Header("Memory".to_string()));
        rows.push(SysRow::Bar {
            label: "RAM".to_string(),
            used: sys.used_memory(),
            total: sys.total_memory(),
            unit: "B".to_string(),
        });
        if sys.total_swap() > 0 {
            rows.push(SysRow::Bar {
                label: "Swap".to_string(),
                used: sys.used_swap(),
                total: sys.total_swap(),
                unit: "B".to_string(),
            });
        }
        rows.push(SysRow::Blank);

        // ── Disks ─────────────────────────────────────────────────────────────
        let disks = Disks::new_with_refreshed_list();
        if !disks.is_empty() {
            rows.push(SysRow::Header("Disks".to_string()));
            for disk in disks.list() {
                let name = disk.mount_point().to_string_lossy().to_string();
                let total = disk.total_space();
                let avail = disk.available_space();
                let used = total.saturating_sub(avail);
                if total > 0 {
                    rows.push(SysRow::Bar {
                        label: name,
                        used,
                        total,
                        unit: "B".to_string(),
                    });
                }
            }
        }

        self.modal = Modal::SysInfo { rows };
    }

    // ── Handle SelectList modal navigation ────────────────────────────────────

    pub fn handle_select_list_key(&mut self, code: crossterm::event::KeyCode) -> Result<()> {
        if let Modal::SelectList {
            cursor,
            items,
            scroll,
            ..
        } = &mut self.modal
        {
            let n = items.len();
            match code {
                crossterm::event::KeyCode::Char('j') | crossterm::event::KeyCode::Down => {
                    if *cursor + 1 < n {
                        *cursor += 1;
                        // scroll
                        let c = *cursor;
                        let s = scroll;
                        if c >= *s + 20 {
                            *s = c.saturating_sub(19);
                        }
                    }
                }
                crossterm::event::KeyCode::Char('k') | crossterm::event::KeyCode::Up => {
                    if *cursor > 0 {
                        *cursor -= 1;
                        let c = *cursor;
                        let s = scroll;
                        if c < *s {
                            *s = c;
                        }
                    }
                }
                crossterm::event::KeyCode::Delete | crossterm::event::KeyCode::Char('d') => {
                    // Remove bookmark at cursor
                    let c = *cursor;
                    let path = items[c].1.clone();
                    self.modal = Modal::None;
                    self.bookmarks.retain(|b| b != &path);
                    let _ = save_bookmarks(&self.bookmarks);
                    self.status_msg = Some("Bookmark removed".to_string());
                    return Ok(());
                }
                crossterm::event::KeyCode::Esc | crossterm::event::KeyCode::Char('q') => {
                    self.modal = Modal::None;
                }
                crossterm::event::KeyCode::Enter => {
                    let path = {
                        let Modal::SelectList { cursor, items, .. } = &self.modal else {
                            return Ok(());
                        };
                        items[*cursor].1.clone()
                    };
                    self.modal = Modal::None;
                    // Navigate: if file, go to parent; if dir, go into it
                    let target = if path.is_dir() {
                        path
                    } else {
                        path.parent().map(|p| p.to_path_buf()).unwrap_or(path)
                    };
                    let side = self.active_side;
                    let pane = match side {
                        Side::Left => &mut self.left_pane,
                        Side::Right => &mut self.right_pane,
                    };
                    pane.current_dir = target;
                    pane.cursor = 0;
                    pane.scroll_offset = 0;
                    pane.filter.clear();
                    self.reload_pane(side)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn connect_ssh_pane(&mut self, spec: &str) -> Result<()> {
        let (fs, remote_home) = SshFs::connect(spec)?;
        let label = fs.source_label().unwrap_or_else(|| spec.to_string());
        let side = self.active_side;
        match side {
            Side::Left => {
                self.left_source = Arc::new(fs);
                self.left_pane.current_dir = remote_home;
                self.left_pane.cursor = 0;
                self.left_pane.scroll_offset = 0;
                self.left_pane.selected.clear();
                self.left_pane.filter.clear();
            }
            Side::Right => {
                self.right_source = Arc::new(fs);
                self.right_pane.current_dir = remote_home;
                self.right_pane.cursor = 0;
                self.right_pane.scroll_offset = 0;
                self.right_pane.selected.clear();
                self.right_pane.filter.clear();
            }
        }
        self.reload_pane(side)?;
        self.status_msg = Some(format!("Connected: {label}"));
        Ok(())
    }

    pub fn disconnect_ssh_pane(&mut self) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("/"));
        let side = self.active_side;
        match side {
            Side::Left => {
                self.left_source = Arc::new(LocalFs);
                self.left_pane.current_dir = cwd;
                self.left_pane.cursor = 0;
                self.left_pane.scroll_offset = 0;
                self.left_pane.selected.clear();
                self.left_pane.filter.clear();
            }
            Side::Right => {
                self.right_source = Arc::new(LocalFs);
                self.right_pane.current_dir = cwd;
                self.right_pane.cursor = 0;
                self.right_pane.scroll_offset = 0;
                self.right_pane.selected.clear();
                self.right_pane.filter.clear();
            }
        }
        if let Err(e) = self.reload_pane(side) {
            self.status_msg = Some(format!("[Error] {e}"));
        } else {
            self.status_msg = Some("Disconnected (back to local)".to_string());
        }
    }

    pub fn open_filter_dialog(&mut self) {
        let current = self.active_pane().filter.clone();
        self.modal = Modal::Input {
            title: "Filter  (empty = clear)".to_string(),
            value: current,
            action: InputAction::Filter,
        };
    }

    pub fn open_pattern_select_dialog(&mut self) {
        self.modal = Modal::Input {
            title: "Select pattern  (* = any chars)".to_string(),
            value: String::new(),
            action: InputAction::PatternSelect,
        };
    }

    pub fn open_pattern_deselect_dialog(&mut self) {
        self.modal = Modal::Input {
            title: "Deselect pattern".to_string(),
            value: String::new(),
            action: InputAction::PatternDeselect,
        };
    }

    pub fn cycle_sort(&mut self) -> Result<()> {
        let new_sort = match self.active_pane().sort {
            SortKey::Name => SortKey::Size,
            SortKey::Size => SortKey::Date,
            SortKey::Date => SortKey::Ext,
            SortKey::Ext => SortKey::Name,
        };
        self.active_pane_mut().sort = new_sort;
        let sort_label = match new_sort {
            SortKey::Name => "Name",
            SortKey::Size => "Size",
            SortKey::Date => "Date",
            SortKey::Ext => "Ext",
        };
        let side = self.active_side;
        self.reload_pane(side)?;
        self.status_msg = Some(format!("Sort: {sort_label}"));
        Ok(())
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
            let data = match self.active_side {
                Side::Left => self.left_source.read_file(&entry.path),
                Side::Right => self.right_source.read_file(&entry.path),
            }?;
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
        if matches!(self.modal, Modal::SelectList { .. }) {
            self.handle_select_list_key(code)?;
            return Ok(true);
        }
        // Help modal: any key closes it
        if matches!(self.modal, Modal::Help) {
            self.modal = Modal::None;
            return Ok(true);
        }
        // SysInfo modal: any key closes it
        if matches!(self.modal, Modal::SysInfo { .. }) {
            self.modal = Modal::None;
            return Ok(true);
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
                        // Filter allows empty value (clears the filter)
                        let allow_empty = matches!(action, InputAction::Filter);
                        if !val.is_empty() || allow_empty {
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
                    Modal::None | Modal::Viewer { .. } | Modal::Help | Modal::SelectList { .. } | Modal::SysInfo { .. } => {
                    }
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
                let side = self.active_side;
                match side {
                    Side::Left => self.left_source.create_dir(&dir),
                    Side::Right => self.right_source.create_dir(&dir),
                }?;
                self.reload_pane(side)?;
            }
            InputAction::Rename { original_path } => {
                let new_path = original_path
                    .parent()
                    .ok_or_else(|| anyhow::anyhow!("no parent directory"))?
                    .join(value);
                let side = self.active_side;
                match side {
                    Side::Left => self.left_source.rename(&original_path, &new_path),
                    Side::Right => self.right_source.rename(&original_path, &new_path),
                }?;
                self.reload_pane(side)?;
            }
            InputAction::ConnectSsh => {
                if let Err(e) = self.connect_ssh_pane(value) {
                    self.status_msg = Some(format!("[Error] {e}"));
                }
            }
            InputAction::Filter => {
                let side = self.active_side;
                self.active_pane_mut().filter = value.to_string();
                self.reload_pane(side)?;
                if value.is_empty() {
                    self.status_msg = Some("Filter cleared".to_string());
                }
            }
            InputAction::PatternSelect => {
                let matches: Vec<usize> = {
                    let pane = self.active_pane();
                    pane.entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| e.name != ".." && pattern_matches(value, &e.name))
                        .map(|(i, _)| i)
                        .collect()
                };
                let n = matches.len();
                for i in matches {
                    self.active_pane_mut().selected.insert(i);
                }
                self.status_msg = Some(format!("{n} items selected"));
            }
            InputAction::PatternDeselect => {
                let to_remove: Vec<usize> = {
                    let pane = self.active_pane();
                    pane.selected
                        .iter()
                        .copied()
                        .filter(|&i| {
                            pane.entries
                                .get(i)
                                .is_some_and(|e| pattern_matches(value, &e.name))
                        })
                        .collect()
                };
                let n = to_remove.len();
                for i in to_remove {
                    self.active_pane_mut().selected.remove(&i);
                }
                self.status_msg = Some(format!("{n} items deselected"));
            }
            InputAction::GotoDir => {
                let expanded = expand_tilde(value);
                let path = std::path::PathBuf::from(&expanded);
                if !path.exists() {
                    return Err(anyhow::anyhow!("Path does not exist: {expanded}"));
                }
                let side = self.active_side;
                let pane = match side {
                    Side::Left => &mut self.left_pane,
                    Side::Right => &mut self.right_pane,
                };
                pane.current_dir = path;
                pane.cursor = 0;
                pane.scroll_offset = 0;
                pane.filter.clear();
                self.reload_pane(side)?;
            }
            InputAction::Chmod { targets } => {
                let mode = u32::from_str_radix(value.trim(), 8)
                    .map_err(|_| anyhow::anyhow!("Invalid octal permissions: {}", value))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let n = targets.len();
                    for path in &targets {
                        let perms = std::fs::Permissions::from_mode(mode);
                        std::fs::set_permissions(path, perms)
                            .map_err(|e| anyhow::anyhow!("chmod {}: {e}", path.display()))?;
                    }
                    self.status_msg =
                        Some(format!("Changed permissions to {value} on {n} file(s)"));
                    let side = self.active_side;
                    self.reload_pane(side)?;
                }
                #[cfg(not(unix))]
                {
                    let _ = (mode, targets);
                    self.status_msg = Some("chmod not supported on this platform".to_string());
                }
            }
            InputAction::ArchiveName { sources, dest_dir } => {
                let archive_name = value.trim().to_string();
                if archive_name.is_empty() {
                    return Err(anyhow::anyhow!("Archive name cannot be empty"));
                }
                let archive_path = dest_dir.join(&archive_name);
                let n = sources.len();
                let (tx, rx) = mpsc::channel::<OpMsg>();
                std::thread::spawn(move || {
                    let _ = tx.send(OpMsg::Progress {
                        file_name: archive_name.clone(),
                        done: 0,
                        total: 1,
                    });
                    let result = create_archive_cmd(&archive_path, &sources);
                    match result {
                        Ok(_) => {
                            let _ = tx.send(OpMsg::Done { count: n });
                        }
                        Err(e) => {
                            let _ = tx.send(OpMsg::Error(e.to_string()));
                        }
                    }
                });
                self.active_op = Some(ActiveOp {
                    rx,
                    label: "Creating archive".to_string(),
                    file_name: String::new(),
                    done: 0,
                    total: 1,
                    reload_sides: vec![self.active_side],
                    is_move: false,
                });
            }
            InputAction::SearchQuery => {
                self.run_search(value)?;
            }
        }
        Ok(())
    }

    fn execute_confirm_action(&mut self, action: ConfirmAction) -> Result<()> {
        match action {
            ConfirmAction::Delete { paths } => {
                let side = self.active_side;
                for path in &paths {
                    match side {
                        Side::Left => self.left_source.delete(path),
                        Side::Right => self.right_source.delete(path),
                    }?;
                }
                self.active_pane_mut().selected.clear();
                self.reload_pane(side)?;
            }
            ConfirmAction::Copy { ops } => {
                let active = self.active_side;
                let inactive = match active {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                let cross = self.left_source.source_label() != self.right_source.source_label();
                let (src, dst) = match active {
                    Side::Left => (
                        Arc::clone(&self.left_source),
                        Arc::clone(&self.right_source),
                    ),
                    Side::Right => (
                        Arc::clone(&self.right_source),
                        Arc::clone(&self.left_source),
                    ),
                };
                let n = ops.len();
                let (tx, rx) = mpsc::channel::<OpMsg>();
                std::thread::spawn(move || {
                    for (i, (from, to)) in ops.iter().enumerate() {
                        let fname = from
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let _ = tx.send(OpMsg::Progress {
                            file_name: fname,
                            done: i,
                            total: n,
                        });
                        let result = if cross {
                            src.read_file(from).and_then(|d| dst.write_file(to, &d))
                        } else {
                            src.copy_file(from, to)
                        };
                        if let Err(e) = result {
                            let _ = tx.send(OpMsg::Error(e.to_string()));
                            return;
                        }
                    }
                    let _ = tx.send(OpMsg::Done { count: n });
                });
                self.active_op = Some(ActiveOp {
                    rx,
                    label: "Copying".to_string(),
                    file_name: String::new(),
                    done: 0,
                    total: n,
                    reload_sides: vec![inactive],
                    is_move: false,
                });
            }
            ConfirmAction::Move { ops } => {
                let active = self.active_side;
                let inactive = match active {
                    Side::Left => Side::Right,
                    Side::Right => Side::Left,
                };
                let cross = self.left_source.source_label() != self.right_source.source_label();
                let (src, dst) = match active {
                    Side::Left => (
                        Arc::clone(&self.left_source),
                        Arc::clone(&self.right_source),
                    ),
                    Side::Right => (
                        Arc::clone(&self.right_source),
                        Arc::clone(&self.left_source),
                    ),
                };
                let n = ops.len();
                let (tx, rx) = mpsc::channel::<OpMsg>();
                std::thread::spawn(move || {
                    for (i, (from, to)) in ops.iter().enumerate() {
                        let fname = from
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let _ = tx.send(OpMsg::Progress {
                            file_name: fname,
                            done: i,
                            total: n,
                        });
                        let result = if cross {
                            src.read_file(from)
                                .and_then(|d| dst.write_file(to, &d))
                                .and_then(|_| src.delete(from))
                        } else {
                            src.rename(from, to)
                        };
                        if let Err(e) = result {
                            let _ = tx.send(OpMsg::Error(e.to_string()));
                            return;
                        }
                    }
                    let _ = tx.send(OpMsg::Done { count: n });
                });
                self.active_op = Some(ActiveOp {
                    rx,
                    label: "Moving".to_string(),
                    file_name: String::new(),
                    done: 0,
                    total: n,
                    reload_sides: vec![active, inactive],
                    is_move: true,
                });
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
            "─── dual-pane file manager ───",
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
    let tree_viewport = pane_cols[0].height.saturating_sub(2) as usize;
    app.adjust_scroll(viewport_height);
    // Adjust tree scroll for whichever pane(s) are in tree mode
    if matches!(app.left_mode, SideMode::Tree) {
        app.left_tree.adjust_scroll(tree_viewport);
    }
    if matches!(app.right_mode, SideMode::Tree) {
        app.right_tree.adjust_scroll(tree_viewport);
    }

    let left_active = app.active_side == Side::Left;
    let left_pane_snapshot = app.left_pane.clone();
    let right_pane_snapshot = app.right_pane.clone();
    let left_mode = app.left_mode;
    let right_mode = app.right_mode;
    let left_ssh_label = app.left_source.source_label();
    let right_ssh_label = app.right_source.source_label();

    match left_mode {
        SideMode::Files => render_pane(
            frame,
            pane_cols[0],
            &left_pane_snapshot,
            left_active,
            t,
            left_ssh_label.as_deref(),
        ),
        SideMode::Terminal => {
            render_terminal_panel(frame, pane_cols[0], &app.left_term, left_active, t);
        }
        SideMode::Tree => {
            render_tree_pane(frame, pane_cols[0], &app.left_tree, left_active, t);
        }
    }
    match right_mode {
        SideMode::Files => render_pane(
            frame,
            pane_cols[1],
            &right_pane_snapshot,
            !left_active,
            t,
            right_ssh_label.as_deref(),
        ),
        SideMode::Terminal => {
            render_terminal_panel(frame, pane_cols[1], &app.right_term, !left_active, t);
        }
        SideMode::Tree => {
            render_tree_pane(frame, pane_cols[1], &app.right_tree, !left_active, t);
        }
    }

    // ── Status bar ───────────────────────────────────────────────────────────
    let status_text = match &app.status_msg {
        Some(msg) => {
            let is_error = msg.starts_with("[Error]") || msg.starts_with("[err]");
            Line::from(Span::styled(
                format!(" {msg}"),
                Style::default().fg(if is_error {
                    Color::LightRed
                } else {
                    ec(t.title)
                }),
            ))
        }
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
        ("d", "Del"),
        ("c", "Copy"),
        ("m", "Move"),
        ("Spc", "Sel"),
        ("*", "SelAll"),
        ("+", "SelPat"),
        ("/", "Filter"),
        ("s", "Sort"),
        ("@", "SSH"),
        ("\\", "Tree"),
        ("g", "GoTo"),
        ("y", "CpPath"),
        ("i", "Info"),
        ("b", "Bkmrk"),
        ("B", "Bkmrks"),
        ("Ctrl+F", "Search"),
        ("x", "Extract"),
        ("z", "Archive"),
        ("p", "Chmod"),
        ("D", "Trash"),
        ("Esc", "Term"),
        ("t", "Theme"),
        ("?", "Help"),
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

    // Progress overlay (shown above modal if both somehow active)
    if let Some(ref op) = app.active_op {
        render_progress_overlay(frame, area, op, t);
    }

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
        Modal::Help => {
            render_help_modal(frame, area, t);
        }
        Modal::SelectList {
            title,
            items,
            cursor,
            scroll,
        } => {
            render_select_list_modal(frame, area, title, items, *cursor, *scroll, t);
        }
        Modal::SysInfo { rows } => {
            render_sysinfo_modal(frame, area, rows, t);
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

    // Input line — show spinner when running, prompt when idle
    let input_line = if panel.is_running {
        Line::from(vec![Span::styled(
            " running…  ^C to cancel",
            Style::default().bg(ec(t.bg_pane)).fg(ec(t.date)),
        )])
    } else {
        let dir_name = panel
            .cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Line::from(vec![
            Span::styled(
                format!("{dir_name} $ "),
                Style::default().bg(ec(t.bg_pane)).fg(ec(t.path_active)),
            ),
            Span::styled(
                panel.input.clone(),
                Style::default().bg(ec(t.bg_pane)).fg(ec(t.file_normal)),
            ),
            Span::styled("█", Style::default().fg(ec(t.cursor_bg))),
        ])
    };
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

// ── SelectList modal ──────────────────────────────────────────────────────────

fn render_select_list_modal(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    items: &[(String, std::path::PathBuf)],
    cursor: usize,
    scroll: usize,
    t: Theme,
) {
    let popup = centered_rect(70, 24, area);
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(title.to_owned())
        .title_alignment(Alignment::Center)
        .style(Style::default().bg(ec(t.bg_pane)))
        .border_style(Style::default().fg(ec(t.border_active)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    if inner.height < 2 {
        return;
    }

    let list_height = (inner.height as usize).saturating_sub(1);
    let visible = items.iter().skip(scroll).take(list_height);

    for (i, (label, _)) in visible.enumerate() {
        let row = Rect {
            x: inner.x + 1,
            y: inner.y + i as u16,
            width: inner.width.saturating_sub(2),
            height: 1,
        };
        let abs = scroll + i;
        let style = if abs == cursor {
            Style::default().fg(ec(t.cursor_fg)).bg(ec(t.cursor_bg))
        } else {
            Style::default().fg(ec(t.file_normal))
        };
        let text = if abs == cursor {
            format!(" ▶ {label}")
        } else {
            format!("   {label}")
        };
        frame.render_widget(Paragraph::new(Span::styled(text, style)), row);
    }

    // Hint bar at bottom
    let hint_row = Rect {
        x: inner.x,
        y: inner.y + inner.height.saturating_sub(1),
        width: inner.width,
        height: 1,
    };
    let hint = Line::from(vec![
        Span::styled(" Enter", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Open  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("d", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Remove  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("j/k", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Navigate  ", Style::default().fg(ec(t.fkey_name))),
        Span::styled("Esc", Style::default().fg(ec(t.fkey_num))),
        Span::styled(" Close", Style::default().fg(ec(t.fkey_name))),
    ]);
    frame.render_widget(Paragraph::new(hint), hint_row);
}

// ── Help modal ───────────────────────────────────────────────────────────────

fn render_help_modal(frame: &mut Frame, area: Rect, t: Theme) {
    let popup = centered_rect(72, 28, area);
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(" ezuto-fm — Help ")
        .title_alignment(Alignment::Center)
        .style(Style::default().bg(ec(t.bg_pane)))
        .border_style(Style::default().fg(ec(t.border_active)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    // Split into 2 columns
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(inner);

    fn key(k: &'static str, t: Theme) -> Span<'static> {
        Span::styled(
            format!("{k:<8}"),
            Style::default().fg(ec(t.fkey_num)).bold(),
        )
    }
    fn desc(d: &'static str, t: Theme) -> Span<'static> {
        Span::styled(d, Style::default().fg(ec(t.file_normal)))
    }
    fn head(h: &'static str, t: Theme) -> Line<'static> {
        Line::from(Span::styled(
            format!(" {h}"),
            Style::default().fg(ec(t.path_active)).bold(),
        ))
    }
    fn blank() -> Line<'static> {
        Line::from("")
    }
    fn row(k: &'static str, d: &'static str, t: Theme) -> Line<'static> {
        Line::from(vec![Span::raw("  "), key(k, t), desc(d, t)])
    }

    let left: Vec<Line> = vec![
        head("Navigation", t),
        row("j / ↓", "Move cursor down", t),
        row("k / ↑", "Move cursor up", t),
        row("Home", "Jump to top", t),
        row("End", "Jump to bottom", t),
        row("PgUp/Dn", "Page scroll", t),
        row("Enter", "Open / enter dir", t),
        row("⌫", "Go up one level", t),
        row("Tab", "Switch active pane", t),
        blank(),
        head("View & Filter", t),
        row(".", "Toggle hidden files", t),
        row("/", "Filter entries", t),
        row("s", "Cycle sort order", t),
        blank(),
        head("SSH & Tree", t),
        row("@", "Connect / disconnect SSH", t),
        row("\\", "Toggle tree view", t),
        blank(),
        head("System", t),
        row("F2", "System info (CPU/RAM/Disk)", t),
        row("t", "Cycle theme", t),
        row("q / Ctrl+C", "Quit", t),
        row("?", "Show this help", t),
        blank(),
        Line::from(Span::styled(
            "  Press any key to close",
            Style::default().fg(Color::DarkGray),
        )),
    ];

    let right: Vec<Line> = vec![
        head("File Operations", t),
        row("c", "Copy → other pane", t),
        row("m", "Move → other pane", t),
        row("r", "Rename", t),
        row("n", "New folder", t),
        row("d", "Delete", t),
        blank(),
        head("Selection", t),
        row("Space", "Select / deselect", t),
        row("*", "Select all", t),
        row("Ctrl+A", "Select all", t),
        row("+", "Select by pattern", t),
        row("-", "Deselect by pattern", t),
        blank(),
        head("Terminal Pane", t),
        row("Esc", "Toggle file ↔ terminal", t),
        row("Tab", "Switch pane", t),
        row("↑ / ↓", "Scroll terminal output", t),
        blank(),
        head("Viewer", t),
        row("Enter", "Open built-in viewer", t),
        row("j / k", "Scroll viewer", t),
        row("PgUp/Dn", "Page in viewer", t),
        row("q / Esc", "Close viewer", t),
    ];

    frame.render_widget(Paragraph::new(left), cols[0]);
    frame.render_widget(Paragraph::new(right), cols[1]);
}

// ── Progress overlay ─────────────────────────────────────────────────────────

fn render_progress_overlay(frame: &mut Frame, area: Rect, op: &ActiveOp, t: Theme) {
    let popup = centered_rect(58, 7, area);
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {} ", op.label))
        .style(Style::default().bg(ec(t.bg_pane)))
        .border_style(Style::default().fg(ec(t.border_active)));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    if inner.height < 3 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // file name
            Constraint::Length(1), // bar
            Constraint::Min(0),
            Constraint::Length(1), // count / hint
        ])
        .split(inner);

    // File name line
    let fname_text = if op.file_name.is_empty() {
        " Preparing…".to_string()
    } else {
        format!(" {}", op.file_name)
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            fname_text,
            Style::default().fg(ec(t.file_normal)),
        )),
        chunks[0],
    );

    // Progress bar
    let bar_width = inner.width.saturating_sub(4) as usize;
    let filled = op
        .done
        .saturating_mul(bar_width)
        .checked_div(op.total)
        .unwrap_or(0);
    let bar_str = format!(
        " [{}{}]",
        "█".repeat(filled),
        "░".repeat(bar_width.saturating_sub(filled))
    );
    frame.render_widget(
        Paragraph::new(Span::styled(
            bar_str,
            Style::default().fg(ec(t.path_active)),
        )),
        chunks[1],
    );

    // Count
    let count_text = if op.total > 1 {
        format!(" {} of {} files", op.done + 1, op.total)
    } else {
        " Working…".to_string()
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            count_text,
            Style::default().fg(Color::DarkGray),
        )),
        chunks[3],
    );
}

// ── Tree pane rendering ───────────────────────────────────────────────────────

fn render_tree_pane(frame: &mut Frame, area: Rect, tree: &TreeState, active: bool, t: Theme) {
    let border_color = ec(if active {
        t.border_active
    } else {
        t.border_inactive
    });
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" Directory Tree ")
        .style(Style::default().bg(ec(t.bg_pane)))
        .border_style(Style::default().fg(border_color));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height < 2 || tree.nodes.is_empty() {
        return;
    }

    let viewport = inner.height as usize;
    let visible_start = tree.scroll;
    let visible_end = (tree.scroll + viewport).min(tree.nodes.len());

    let items: Vec<ListItem> = tree.nodes[visible_start..visible_end]
        .iter()
        .enumerate()
        .map(|(vi, node)| {
            let actual_i = vi + visible_start;
            let is_cursor = actual_i == tree.cursor;

            let prefix = node.draw_prefix();
            let icon = if node.depth == 0 {
                "/ "
            } else if node.is_expanded {
                "▾ "
            } else {
                "▸ "
            };
            let text = format!("{prefix}{icon}{}", node.name);

            let style = if is_cursor {
                Style::default()
                    .fg(ec(t.cursor_fg))
                    .bg(ec(t.cursor_bg))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ec(t.file_dir))
            };
            ListItem::new(Span::styled(text, style))
        })
        .collect();

    let mut list_state = ListState::default();
    if tree.cursor >= visible_start && tree.cursor < visible_end {
        list_state.select(Some(tree.cursor - visible_start));
    }
    frame.render_stateful_widget(List::new(items), inner, &mut list_state);
}

// ── Pane rendering ────────────────────────────────────────────────────────────

fn render_pane(
    frame: &mut Frame,
    area: Rect,
    pane: &PaneState,
    active: bool,
    t: Theme,
    ssh_label: Option<&str>,
) {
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

    // Path (with optional SSH prefix and filter indicator)
    let base_path = if let Some(label) = ssh_label {
        format!("{}:{}", label, pane.current_dir.display())
    } else {
        short_path(&pane.current_dir)
    };
    let path_str = if pane.filter.is_empty() {
        base_path
    } else {
        format!("{}  [~{}]", base_path, pane.filter)
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            path_str,
            Style::default().fg(path_color).add_modifier(Modifier::BOLD),
        )),
        chunks[0],
    );

    // Column headers
    let col_widths = col_layout(chunks[2].width as usize);
    let header_line = build_header_line(&col_widths, t, pane.sort);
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

fn build_header_line(w: &ColWidths, t: Theme, sort: SortKey) -> Line<'static> {
    let mark = |key: SortKey, label: &str| -> String {
        if sort == key {
            format!("{label}▲")
        } else {
            label.to_string()
        }
    };
    Line::from(vec![
        Span::raw(" "),
        Span::styled(
            pad_right(&mark(SortKey::Name, "Name"), w.name),
            Style::default()
                .fg(ec(t.col_header))
                .add_modifier(if sort == SortKey::Name {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        ),
        Span::raw(" "),
        Span::styled(
            pad_right(&mark(SortKey::Ext, "Ext"), w.ext),
            Style::default().fg(ec(t.col_header)),
        ),
        Span::raw(" "),
        Span::styled(
            pad_left(&mark(SortKey::Size, "Size"), w.size),
            Style::default().fg(ec(t.col_header)),
        ),
        Span::raw(" "),
        Span::styled(
            pad_right(&mark(SortKey::Date, "Modified"), w.date),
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

// ── Glob pattern matching ─────────────────────────────────────────────────────

/// Simple glob: `*` matches any sequence of characters.
/// Case-insensitive. No other special characters.
fn pattern_matches(pattern: &str, name: &str) -> bool {
    let p = pattern.to_lowercase();
    let n = name.to_lowercase();
    if p == "*" {
        return true;
    }
    let segments: Vec<&str> = p.split('*').collect();
    if segments.len() == 1 {
        return n == p;
    }
    let mut pos = 0_usize;
    for (i, seg) in segments.iter().enumerate() {
        if seg.is_empty() {
            continue;
        }
        if i == 0 {
            // No leading `*`: segment must match at the start
            if !n.starts_with(seg) {
                return false;
            }
            pos = seg.len();
        } else if i == segments.len() - 1 && !p.ends_with('*') {
            // No trailing `*`: segment must match at the end
            if !n[pos..].ends_with(seg) {
                return false;
            }
        } else if let Some(found) = n[pos..].find(seg) {
            pos += found + seg.len();
        } else {
            return false;
        }
    }
    true
}

// ── Bookmark persistence ──────────────────────────────────────────────────────

fn bookmarks_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::PathBuf::from(home)
        .join(".config")
        .join("ez")
        .join("bookmarks.txt")
}

pub fn load_bookmarks() -> Vec<std::path::PathBuf> {
    std::fs::read_to_string(bookmarks_path())
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(std::path::PathBuf::from)
        .collect()
}

pub fn save_bookmarks(bookmarks: &[std::path::PathBuf]) -> Result<()> {
    let p = bookmarks_path();
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let content = bookmarks
        .iter()
        .map(|b| b.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(p, content).map_err(|e| anyhow::anyhow!("save bookmarks: {e}"))
}

// ── Archive helpers ────────────────────────────────────────────────────────────

fn extract_archive_cmd(archive: &std::path::Path, dest: &std::path::Path) -> Result<()> {
    let name = archive
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let status = if name.ends_with(".zip") {
        std::process::Command::new("unzip")
            .args([
                "-o",
                &archive.to_string_lossy(),
                "-d",
                &dest.to_string_lossy(),
            ])
            .output()
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        std::process::Command::new("tar")
            .args([
                "-xzf",
                &archive.to_string_lossy(),
                "-C",
                &dest.to_string_lossy(),
            ])
            .output()
    } else if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        std::process::Command::new("tar")
            .args([
                "-xjf",
                &archive.to_string_lossy(),
                "-C",
                &dest.to_string_lossy(),
            ])
            .output()
    } else if name.ends_with(".tar.xz") {
        std::process::Command::new("tar")
            .args([
                "-xJf",
                &archive.to_string_lossy(),
                "-C",
                &dest.to_string_lossy(),
            ])
            .output()
    } else {
        std::process::Command::new("tar")
            .args([
                "-xf",
                &archive.to_string_lossy(),
                "-C",
                &dest.to_string_lossy(),
            ])
            .output()
    }
    .map_err(|e| anyhow::anyhow!("extract command failed: {e}"))?;

    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        return Err(anyhow::anyhow!("Extract failed: {stderr}"));
    }
    Ok(())
}

fn create_archive_cmd(archive: &std::path::Path, sources: &[std::path::PathBuf]) -> Result<()> {
    let name = archive
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let mut cmd = if name.ends_with(".zip") {
        let mut c = std::process::Command::new("zip");
        c.arg("-r").arg(archive);
        for s in sources {
            c.arg(s);
        }
        c
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        let mut c = std::process::Command::new("tar");
        c.arg("-czf").arg(archive);
        for s in sources {
            c.arg(s);
        }
        c
    } else if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") {
        let mut c = std::process::Command::new("tar");
        c.arg("-cjf").arg(archive);
        for s in sources {
            c.arg(s);
        }
        c
    } else {
        let mut c = std::process::Command::new("tar");
        c.arg("-cf").arg(archive);
        for s in sources {
            c.arg(s);
        }
        c
    };

    let out = cmd
        .output()
        .map_err(|e| anyhow::anyhow!("create archive: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow::anyhow!("Archive failed: {stderr}"));
    }
    Ok(())
}

// ── Formatting helpers ────────────────────────────────────────────────────────

fn human_size(bytes: u64) -> String {
    const K: u64 = 1024;
    if bytes < K {
        format!("{bytes} B")
    } else if bytes < K * K {
        format!("{:.1} KB", bytes as f64 / K as f64)
    } else if bytes < K * K * K {
        format!("{:.1} MB", bytes as f64 / (K * K) as f64)
    } else {
        format!("{:.1} GB", bytes as f64 / (K * K * K) as f64)
    }
}

fn entry_type_str(entry: &FileEntry) -> &'static str {
    if entry.is_dir {
        "Directory"
    } else if entry.is_symlink {
        "Symbolic link"
    } else {
        "Regular file"
    }
}

fn format_permissions(mode: u32) -> String {
    let m = mode & 0o777;
    let bits = [
        (m & 0o400 != 0, 'r'),
        (m & 0o200 != 0, 'w'),
        (m & 0o100 != 0, 'x'),
        (m & 0o040 != 0, 'r'),
        (m & 0o020 != 0, 'w'),
        (m & 0o010 != 0, 'x'),
        (m & 0o004 != 0, 'r'),
        (m & 0o002 != 0, 'w'),
        (m & 0o001 != 0, 'x'),
    ];
    let s: String = bits
        .iter()
        .map(|&(set, c)| if set { c } else { '-' })
        .collect();
    format!("-{s}")
}

fn expand_tilde(s: &str) -> String {
    if s == "~" {
        return std::env::var("HOME").unwrap_or_else(|_| s.to_string());
    }
    if let Some(rest) = s.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return format!("{home}/{rest}");
    }
    s.to_string()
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

// ── System info modal renderer ────────────────────────────────────────────────

fn render_sysinfo_modal(frame: &mut Frame, area: Rect, rows: &[SysRow], t: Theme) {
    let w = area.width.min(64);
    let h = (rows.len() as u16 + 4).min(area.height - 2);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    let modal_area = Rect::new(x, y, w, h);

    frame.render_widget(Clear, modal_area);
    let block = Block::default()
        .title(" System Info ")
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(ec(t.border_active)));
    frame.render_widget(block, modal_area);

    let inner = Rect::new(modal_area.x + 1, modal_area.y + 1, modal_area.width - 2, modal_area.height - 2);
    let bar_width = (inner.width as usize).saturating_sub(22).max(10);

    let mut lines: Vec<Line> = Vec::new();
    for row in rows {
        match row {
            SysRow::Header(title) => {
                lines.push(Line::from(Span::styled(
                    format!(" {title} "),
                    Style::default().fg(ec(t.cursor_bg)).add_modifier(Modifier::BOLD),
                )));
            }
            SysRow::Blank => {
                lines.push(Line::from(""));
            }
            SysRow::Text { label, value } => {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("  {label:<12}"),
                        Style::default().fg(ec(t.col_header)),
                    ),
                    Span::styled(value.as_str(), Style::default().fg(ec(t.file_normal))),
                ]));
            }
            SysRow::Bar { label, used, total, unit } => {
                let pct = if *total > 0 {
                    (*used as f64 / *total as f64 * 100.0) as u64
                } else {
                    0
                };
                let filled = (bar_width * pct as usize / 100).min(bar_width);
                let empty = bar_width - filled;
                let bar: String = "█".repeat(filled) + &"░".repeat(empty);

                let bar_color = if pct >= 90 {
                    Color::LightRed
                } else if pct >= 70 {
                    Color::LightYellow
                } else {
                    ec(t.cursor_bg)
                };

                let value_str = if unit == "B" {
                    format!("  {} / {}", human_size(*used), human_size(*total))
                } else {
                    format!("  {}%", pct)
                };

                lines.push(Line::from(vec![
                    Span::styled(
                        format!("  {label:<12}"),
                        Style::default().fg(ec(t.col_header)),
                    ),
                    Span::styled(bar, Style::default().fg(bar_color)),
                    Span::styled(value_str, Style::default().fg(ec(t.file_normal))),
                ]));
            }
        }
    }

    // hint bar
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "  Any key to close",
        Style::default().fg(ec(t.col_header)),
    )));

    let para = Paragraph::new(lines);
    frame.render_widget(para, inner);
}
