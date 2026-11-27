use std::io::Stdout;
use std::path::PathBuf;

use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use ez_core::theme::{cycle_theme, theme_name};
use ez_fs::LocalFs;
use ez_plugins::TextViewer;
use ez_tui::{draw, load_config_theme, restore_terminal, setup_terminal, App, Modal};
use ratatui::{backend::CrosstermBackend, Terminal};

fn main() -> Result<()> {
    // Parse args
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));

    let left_dir = args
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| cwd.clone());
    let right_dir = args
        .get(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| cwd.clone());
    args.clear(); // avoid clippy::unused_variables

    load_config_theme();

    let source = Box::new(LocalFs);
    let mut app = App::new(left_dir, right_dir, source)?;
    app.register_viewer(Box::new(TextViewer));

    // Panic hook: restore terminal before printing panic
    let original_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = crossterm::terminal::disable_raw_mode();
        let _ = crossterm::execute!(std::io::stdout(), crossterm::terminal::LeaveAlternateScreen);
        original_hook(info);
    }));

    let mut terminal = setup_terminal()?;

    let result = run_event_loop(&mut app, &mut terminal);

    restore_terminal(&mut terminal)?;
    result
}

fn run_event_loop(app: &mut App, terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    loop {
        terminal.draw(|frame| draw(frame, app))?;

        if !event::poll(std::time::Duration::from_millis(100))? {
            continue;
        }

        if let Event::Key(key) = event::read()? {
            handle_key(app, key)?;
        }

        if app.should_quit {
            break;
        }
    }
    Ok(())
}

fn open_with_system(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(path).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .spawn();
}

fn handle_key(app: &mut App, key: KeyEvent) -> Result<()> {
    // Clear previous status message on any keypress
    app.status_msg = None;

    // If a modal is open, route all keypresses to it
    if !matches!(app.modal, Modal::None) {
        app.handle_modal_key(key.code, key.modifiers)?;
        return Ok(());
    }

    // Esc always toggles the active panel between Files and Terminal
    if key.code == KeyCode::Esc {
        let side = app.active_side;
        app.toggle_side_mode(side);
        return Ok(());
    }

    // If the active pane is a terminal, route all other keypresses there (except Tab)
    if app.active_is_terminal() && key.code != KeyCode::Tab {
        app.handle_terminal_key(key.code, key.modifiers);
        return Ok(());
    }

    match (key.code, key.modifiers) {
        // Quit
        (KeyCode::Char('q'), _) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
            app.should_quit = true;
        }

        // Navigation
        (KeyCode::Up, _) | (KeyCode::Char('k'), _) => {
            app.active_pane_mut().move_cursor_up();
        }
        (KeyCode::Down, _) | (KeyCode::Char('j'), _) => {
            app.active_pane_mut().move_cursor_down();
        }
        (KeyCode::Home, _) => {
            app.active_pane_mut().cursor = 0;
            app.active_pane_mut().scroll_offset = 0;
        }
        (KeyCode::End, _) => {
            let last = app.active_pane().entries.len().saturating_sub(1);
            app.active_pane_mut().cursor = last;
        }
        (KeyCode::PageUp, _) => {
            let step = 10_usize;
            let cur = app.active_pane().cursor;
            app.active_pane_mut().cursor = cur.saturating_sub(step);
        }
        (KeyCode::PageDown, _) => {
            let step = 10_usize;
            let last = app.active_pane().entries.len().saturating_sub(1);
            let cur = app.active_pane().cursor;
            app.active_pane_mut().cursor = (cur + step).min(last);
        }

        // Enter directory / open / view file
        (KeyCode::Enter, _) => {
            if let Some(entry) = app.active_pane().current_entry().cloned() {
                if entry.is_dir {
                    if let Err(e) = app.navigate_into() {
                        app.status_msg = Some(format!("[Error] {e}"));
                    }
                } else if app.can_view(&entry) {
                    if let Err(e) = app.open_viewer(&entry) {
                        app.status_msg = Some(format!("[Error] {e}"));
                    }
                } else {
                    open_with_system(&entry.path);
                }
            }
        }

        // Select / deselect
        (KeyCode::Char(' '), _) => {
            app.active_pane_mut().toggle_select();
            app.active_pane_mut().move_cursor_down();
        }

        // Go up
        (KeyCode::Backspace, _) => {
            if let Err(e) = app.navigate_up() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }

        // Switch pane
        (KeyCode::Tab, _) => {
            app.switch_pane();
        }

        // Toggle hidden files
        (KeyCode::Char('.'), _) => {
            if let Err(e) = app.toggle_hidden() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }

        // Select all
        (KeyCode::Char('*'), _) | (KeyCode::Char('a'), KeyModifiers::CONTROL) => {
            app.select_all();
        }

        // Pattern select / deselect
        (KeyCode::Char('+'), _) => {
            app.open_pattern_select_dialog();
        }
        (KeyCode::Char('-'), _) => {
            app.open_pattern_deselect_dialog();
        }

        // Filter
        (KeyCode::Char('/'), _) => {
            app.open_filter_dialog();
        }

        // Cycle sort
        (KeyCode::Char('s'), KeyModifiers::CONTROL) => {
            if let Err(e) = app.cycle_sort() {
                app.status_msg = Some(format!("[Error] {e}"));
            }
        }

        // Cycle theme
        (KeyCode::Char('t'), KeyModifiers::CONTROL) => {
            cycle_theme();
            app.status_msg = Some(format!("Theme: {}", theme_name()));
        }

        // File operations
        (KeyCode::Char('r'), _) => {
            app.open_rename_dialog();
        }
        (KeyCode::Char('n'), _) => {
            app.open_mkdir_dialog();
        }
        (KeyCode::Char('d'), _) => {
            app.open_delete_confirm();
        }
        (KeyCode::Char('c'), _) => {
            app.open_copy_confirm();
        }
        (KeyCode::Char('m'), _) => {
            app.open_move_confirm();
        }

        _ => {}
    }
    Ok(())
}
