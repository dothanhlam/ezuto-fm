use std::io::Stdout;
use std::ops::ControlFlow;
use std::path::PathBuf;

use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::{
    execute,
    terminal::{disable_raw_mode, LeaveAlternateScreen},
};
use ez_core::theme::{cycle_theme, theme_name};
use ez_fs::LocalFs;
use ez_plugins::TextViewer;
use ez_tui::{draw, load_config_theme, save_config_theme, setup_terminal, App, Modal};
use ratatui::{backend::CrosstermBackend, Terminal};
use std::sync::Arc;

const PAGE_STEP: usize = 10;

// ── RAII terminal guard ───────────────────────────────────────────────────────

struct TerminalGuard(Terminal<CrosstermBackend<Stdout>>);

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(self.0.backend_mut(), LeaveAlternateScreen);
        let _ = self.0.show_cursor();
    }
}

// ── Entry point ───────────────────────────────────────────────────────────────

fn main() -> Result<()> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
    let mut args = std::env::args_os().skip(1);
    let left_dir = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| cwd.clone());
    let right_dir = args
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| cwd.clone());

    load_config_theme();

    let mut app = App::new(left_dir, right_dir, Arc::new(LocalFs), Arc::new(LocalFs))?;
    app.register_viewer(Box::new(TextViewer));

    install_panic_hook();

    let mut term = TerminalGuard(setup_terminal()?);
    run_event_loop(&mut app, &mut term.0)
    // term.drop() restores the terminal on return or panic-unwind
}

fn install_panic_hook() {
    let original = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Restore terminal before the panic message is printed
        let _ = disable_raw_mode();
        let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
        original(info);
    }));
}

// ── Event loop ────────────────────────────────────────────────────────────────

fn run_event_loop(app: &mut App, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    loop {
        // Poll background operations (non-blocking)
        app.poll_terminal_output();
        app.poll_active_op()?;

        terminal.draw(|frame| draw(frame, app))?;

        if !event::poll(std::time::Duration::from_millis(100))? {
            continue;
        }

        if let Event::Key(key) = event::read()? {
            if handle_key(app, key)?.is_break() {
                break;
            }
        }
    }
    Ok(())
}

// ── Action enum ───────────────────────────────────────────────────────────────

#[derive(Debug)]
enum Action {
    Quit,
    MoveUp,
    MoveDown,
    MoveToTop,
    MoveToBottom,
    PageUp,
    PageDown,
    Enter,
    GoUp,
    SwitchPane,
    Select,
    ToggleHidden,
    SelectAll,
    PatternSelect,
    PatternDeselect,
    Filter,
    CycleSort,
    CycleTheme,
    OpenRename,
    OpenMkdir,
    OpenDelete,
    OpenCopy,
    OpenMove,
    ToggleTerminal,
    ToggleTree,
    ConnectSsh,
    Help,
    GotoDir,
    CopyPath,
    FileInfo,
    TrashDelete,
    AddBookmark,
    ShowBookmarks,
    Search,
    ExtractArchive,
    CreateArchive,
    Chmod,
    SysInfo,
}

fn action_for(key: KeyEvent) -> Option<Action> {
    use KeyCode::*;
    use KeyModifiers as KM;
    match (key.code, key.modifiers) {
        (Char('q'), KM::NONE) | (Char('c'), KM::CONTROL) => Some(Action::Quit),
        (Up, _) | (Char('k'), KM::NONE) => Some(Action::MoveUp),
        (Down, _) | (Char('j'), KM::NONE) => Some(Action::MoveDown),
        (Home, _) => Some(Action::MoveToTop),
        (End, _) => Some(Action::MoveToBottom),
        (PageUp, _) => Some(Action::PageUp),
        (PageDown, _) => Some(Action::PageDown),
        (Enter, _) => Some(Action::Enter),
        (Backspace, _) => Some(Action::GoUp),
        (Tab, _) => Some(Action::SwitchPane),
        (Char(' '), _) => Some(Action::Select),
        (Char('.'), KM::NONE) => Some(Action::ToggleHidden),
        (Char('*'), KM::NONE) | (Char('a'), KM::CONTROL) => Some(Action::SelectAll),
        (Char('+'), KM::NONE) => Some(Action::PatternSelect),
        (Char('-'), KM::NONE) => Some(Action::PatternDeselect),
        (Char('/'), KM::NONE) => Some(Action::Filter),
        (Char('s'), KM::NONE) => Some(Action::CycleSort),
        (Char('t'), KM::NONE) => Some(Action::CycleTheme),
        (Char('r'), KM::NONE) => Some(Action::OpenRename),
        (Char('n'), KM::NONE) => Some(Action::OpenMkdir),
        (Char('d'), KM::NONE) => Some(Action::OpenDelete),
        (Char('c'), KM::NONE) => Some(Action::OpenCopy),
        (Char('m'), KM::NONE) => Some(Action::OpenMove),
        (Char('@'), KM::NONE) => Some(Action::ConnectSsh),
        (Char('\\'), KM::NONE) => Some(Action::ToggleTree),
        (Char('?'), KM::NONE) => Some(Action::Help),
        (Char('g'), KM::NONE) => Some(Action::GotoDir),
        (Char('y'), KM::NONE) => Some(Action::CopyPath),
        (Char('i'), KM::NONE) => Some(Action::FileInfo),
        (Char('D'), KM::SHIFT) | (Char('D'), KM::NONE) => Some(Action::TrashDelete),
        (Char('b'), KM::NONE) => Some(Action::AddBookmark),
        (Char('B'), KM::SHIFT) | (Char('B'), KM::NONE) => Some(Action::ShowBookmarks),
        (Char('f'), KM::CONTROL) => Some(Action::Search),
        (Char('x'), KM::NONE) => Some(Action::ExtractArchive),
        (Char('z'), KM::NONE) => Some(Action::CreateArchive),
        (Char('p'), KM::NONE) => Some(Action::Chmod),
        (F(2), _) => Some(Action::SysInfo),
        (Esc, _) => Some(Action::ToggleTerminal),
        _ => None,
    }
}

// ── Key handler ───────────────────────────────────────────────────────────────

fn handle_key(app: &mut App, key: KeyEvent) -> Result<ControlFlow<()>> {
    // Ignore key-release and key-repeat events (avoids Windows double-events)
    if key.kind != KeyEventKind::Press {
        return Ok(ControlFlow::Continue(()));
    }

    app.status_msg = None;

    // Modal takes priority over everything
    if !matches!(app.modal, Modal::None) {
        app.handle_modal_key(key.code, key.modifiers)?;
        return Ok(ControlFlow::Continue(()));
    }

    // Terminal mode: route all keys except Tab (pane switch) and Esc (exit terminal)
    if app.active_is_terminal() && key.code != KeyCode::Tab && key.code != KeyCode::Esc {
        app.handle_terminal_key(key.code, key.modifiers);
        return Ok(ControlFlow::Continue(()));
    }

    // Tree mode: route navigation keys; \\ exits back to file mode
    if app.active_is_tree() && key.code != KeyCode::Tab && key.code != KeyCode::Char('\\') {
        app.handle_tree_key(key.code);
        return Ok(ControlFlow::Continue(()));
    }

    let Some(action) = action_for(key) else {
        return Ok(ControlFlow::Continue(()));
    };

    apply(app, action)
}

fn apply(app: &mut App, action: Action) -> Result<ControlFlow<()>> {
    match action {
        Action::Quit => return Ok(ControlFlow::Break(())),

        Action::MoveUp => {
            app.active_pane_mut().move_cursor_up();
        }
        Action::MoveDown => {
            app.active_pane_mut().move_cursor_down();
        }
        Action::MoveToTop => {
            app.active_pane_mut().cursor = 0;
            app.active_pane_mut().scroll_offset = 0;
        }
        Action::MoveToBottom => {
            let last = app.active_pane().entries.len().saturating_sub(1);
            app.active_pane_mut().cursor = last;
        }
        Action::PageUp => {
            let cur = app.active_pane().cursor;
            app.active_pane_mut().cursor = cur.saturating_sub(PAGE_STEP);
        }
        Action::PageDown => {
            let last = app.active_pane().entries.len().saturating_sub(1);
            let cur = app.active_pane().cursor;
            app.active_pane_mut().cursor = (cur + PAGE_STEP).min(last);
        }

        Action::Enter => {
            if let Some(entry) = app.active_pane().current_entry().cloned() {
                if entry.is_dir {
                    if let Err(e) = app.navigate_into() {
                        app.status_msg = Some(format!("[Error] {e}"));
                    }
                } else if app.can_view(&entry) {
                    if let Err(e) = app.open_viewer(&entry) {
                        app.status_msg = Some(format!("[Error] {e}"));
                    }
                } else if let Err(e) = open_external(&entry.path) {
                    app.status_msg = Some(format!("[Error] {e}"));
                }
            }
        }

        Action::GoUp => {
            if let Err(e) = app.navigate_up() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }
        Action::SwitchPane => {
            app.switch_pane();
        }
        Action::Select => {
            app.active_pane_mut().toggle_select();
            app.active_pane_mut().move_cursor_down();
        }
        Action::ToggleHidden => {
            if let Err(e) = app.toggle_hidden() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }
        Action::SelectAll => {
            app.select_all();
        }
        Action::PatternSelect => {
            app.open_pattern_select_dialog();
        }
        Action::PatternDeselect => {
            app.open_pattern_deselect_dialog();
        }
        Action::Filter => {
            app.open_filter_dialog();
        }
        Action::CycleSort => {
            if let Err(e) = app.cycle_sort() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }
        Action::CycleTheme => {
            cycle_theme();
            let name = theme_name();
            save_config_theme(name);
            app.status_msg = Some(format!("Theme: {name}"));
        }
        Action::OpenRename => {
            app.open_rename_dialog();
        }
        Action::OpenMkdir => {
            app.open_mkdir_dialog();
        }
        Action::OpenDelete => {
            app.open_delete_confirm();
        }
        Action::OpenCopy => {
            app.open_copy_confirm();
        }
        Action::OpenMove => {
            app.open_move_confirm();
        }
        Action::ToggleTerminal => {
            let side = app.active_side;
            app.toggle_side_mode(side);
        }
        Action::ToggleTree => {
            if app.active_is_tree() {
                app.exit_tree_mode();
            } else {
                app.enter_tree_mode();
            }
        }
        Action::Help => {
            app.modal = Modal::Help;
        }
        Action::GotoDir => {
            app.open_goto_dialog();
        }
        Action::CopyPath => {
            if let Some(path) = app.active_path_string() {
                match copy_to_clipboard(&path) {
                    Ok(()) => app.status_msg = Some(format!("Copied: {path}")),
                    Err(e) => app.status_msg = Some(format!("[Error] clipboard: {e}")),
                }
            }
        }
        Action::FileInfo => {
            if let Err(e) = app.open_file_info() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }
        Action::TrashDelete => {
            if let Err(e) = app.trash_selected() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }
        Action::AddBookmark => {
            app.add_bookmark();
        }
        Action::ShowBookmarks => {
            app.open_bookmarks_modal();
        }
        Action::Search => {
            app.open_search_dialog();
        }
        Action::ExtractArchive => {
            app.extract_archive();
        }
        Action::CreateArchive => {
            app.open_create_archive_dialog();
        }
        Action::Chmod => {
            app.open_chmod_dialog();
        }
        Action::SysInfo => {
            app.open_sysinfo();
        }
        Action::ConnectSsh => {
            let is_ssh = match app.active_side {
                ez_tui::Side::Left => app.left_source.source_label().is_some(),
                ez_tui::Side::Right => app.right_source.source_label().is_some(),
            };
            if is_ssh {
                app.disconnect_ssh_pane();
            } else {
                app.open_connect_ssh_dialog();
            }
        }
    }
    Ok(ControlFlow::Continue(()))
}

// ── OS open ───────────────────────────────────────────────────────────────────

fn copy_to_clipboard(text: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        let mut child = std::process::Command::new("pbcopy")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .context("pbcopy not found")?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(text.as_bytes())?;
        }
        child.wait()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        use std::io::Write;
        // Try xclip first, then xsel
        for cmd in &["xclip", "xsel"] {
            let args: &[&str] = if *cmd == "xclip" {
                &["-selection", "clipboard"]
            } else {
                &["--clipboard", "--input"]
            };
            if let Ok(mut child) = std::process::Command::new(cmd)
                .args(args)
                .stdin(std::process::Stdio::piped())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                let _ = child.wait();
                return Ok(());
            }
        }
        return Err(anyhow::anyhow!("xclip or xsel not found"));
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = text;
        Err(anyhow::anyhow!("clipboard not supported on this platform"))
    }
}

fn open_external(path: &std::path::Path) -> Result<()> {
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());

    #[cfg(target_os = "macos")]
    {
        // Use .output() to capture stderr so macOS error noise doesn't reach the
        // terminal. Check exit code and surface a short message via our status bar.
        let out = std::process::Command::new("open")
            .arg(path)
            .output()
            .with_context(|| format!("open: {}", path.display()))?;
        if !out.status.success() {
            return Err(anyhow::anyhow!("No application found for '{fname}'"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let out = std::process::Command::new("xdg-open")
            .arg(path)
            .output()
            .with_context(|| format!("xdg-open: {}", path.display()))?;
        if !out.status.success() {
            return Err(anyhow::anyhow!("No application found for '{fname}'"));
        }
    }
    #[cfg(target_os = "windows")]
    std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn()
        .with_context(|| format!("start: {}", path.display()))?;
    Ok(())
}
