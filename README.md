```
 ____    ________   __  __  ______  _____      
/\  _`\ /\_____  \ /\ \/\ \/\__  _\/\  __`\    
\ \ \L\_\/____//'/'\ \ \ \ \/_/\ \/\ \ \/\ \   
 \ \  _\L    //'/'  \ \ \ \ \ \ \ \ \ \ \ \ \  
  \ \ \L\ \ //'/'___ \ \ \_\ \ \ \ \ \ \ \_\ \ 
   \ \____/ /\_______\\ \_____\ \ \_\ \ \_____\
    \/___/  \/_______/ \/_____/  \/_/  \/_____/
                                               
                                               
 Dual-pane TUI file manager · Built with Rust
v0.1.0  ·  MIT License  ·  Norton Commander style
```                                               

> **⚠️ Alpha software.** Features may change. Always keep backups before running file operations.

---

## Demo

![ezuto-fm demo](images/demo.gif)

---

## The Vibe

**ezuto-fm** is a dual-pane terminal file manager built in Rust with [ratatui](https://ratatui.rs) and [crossterm](https://github.com/crossterm-rs/crossterm).  
Inspired by Norton Commander and Midnight Commander — keyboard-driven, fast, and themeable.

---

## Features

**Navigation**

- Dual-pane layout — `Tab` to switch
- `j`/`k` or arrow keys to move, `Enter` to open, `Backspace` to go up
- `Home`/`End` jump to top/bottom, `PgUp`/`PgDn` page scroll
- Toggle hidden files with `.`

**Selection**

- `Space` to select/deselect individual files (highlighted)
- `*` or `Ctrl+A` to select all
- `+` pattern select, `-` pattern deselect (`*` wildcard supported)

**File operations**

- `r` Rename · `n` New directory · `d` Delete (confirm)
- `c` Copy to other pane · `m` Move to other pane (confirm)
- Multi-file: operations apply to entire selection when files are selected
- Recursive directory copy/move

**Search & filter**

- `/` filter entries by name (substring, case-insensitive)
- `+` / `-` select or deselect by glob pattern (`*.rs`, `doc_*`, etc.)
- `Ctrl+S` cycle sort order: Name → Size → Date → Ext
- Active filter shown in path bar as `[~pattern]`

**Terminal pane**

- `Esc` toggle the active pane between file browser and terminal
- Full shell — run any command, `cd` syncs the file pane automatically
- Scroll terminal output with arrow keys

**Viewer**

- Built-in text viewer for `.rs`, `.md`, `.json`, `.toml`, `.csv`, `.txt`, etc.
- Plugin system: implement `FileViewer` to add your own viewer types

**Themes**

- 6 built-in themes: **Synthwave**, **Dracula**, **Nord**, **Gruvbox**, **Light**, **Norton**
- `t` to cycle, persists via `~/.config/ez/theme.toml`

---

## Screenshots


| Synthwave   | Nord      |
| ----------- | --------- |
| *(default)* | *(t × 2)* |


---

## Keybindings


| Key             | Action                                  |
| --------------- | --------------------------------------- |
| `j` / `↓`       | Move cursor down                        |
| `k` / `↑`       | Move cursor up                          |
| `Home` / `End`  | Jump to top / bottom                    |
| `PgUp` / `PgDn` | Page up / down                          |
| `Enter`         | Enter directory / open viewer / OS open |
| `Backspace`     | Go up one directory                     |
| `Tab`           | Switch active pane                      |
| `Space`         | Select / deselect file                  |
| `.`             | Toggle hidden files                     |
| `*` / `Ctrl+A`  | Select all                              |
| `+`             | Select by pattern                       |
| `-`             | Deselect by pattern                     |
| `/`             | Filter entries                          |
| `s`             | Cycle sort (Name → Size → Date → Ext)   |
| `@`             | Connect SSH pane (user@host or user@host:port) |
| `r`             | Rename                                  |
| `n`             | New directory                           |
| `d`             | Delete (confirm)                        |
| `c`             | Copy to other pane (confirm)            |
| `m`             | Move to other pane (confirm)            |
| `Esc`           | Toggle file pane ↔ terminal             |
| `t`             | Cycle theme                             |
| `q` / `Ctrl+C`  | Quit                                    |


**Terminal pane keys:** `Enter` run command · `↑`/`↓` scroll output · `Esc` exit terminal · `Tab` switch pane

---

## Build & run

```sh
# Clone and run
git clone https://github.com/dothanhlam/ezuto-fm
cd ezuto-fm
cargo run --release -- [left-dir] [right-dir]

# Install to PATH
cargo install --path .

# CI: fmt + clippy + tests
make ci
```

Requires **Rust 1.78+**.

---

## Plugin system

Implement `FileViewer` from `ez-core` to add new viewer types:

```rust
use ez_core::{FileEntry, FileViewer, ViewContent};
use anyhow::Result;

struct HexViewer;

impl FileViewer for HexViewer {
    fn name(&self) -> &str { "hex" }
    fn can_view(&self, entry: &FileEntry) -> bool { !entry.is_dir }
    fn prepare(&self, data: &[u8]) -> Result<ViewContent> {
        let lines = data.chunks(16)
            .enumerate()
            .map(|(i, chunk)| {
                let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                format!("{:08x}  {}", i * 16, hex.join(" "))
            })
            .collect();
        Ok(ViewContent { lines })
    }
}

// Register before the event loop:
app.register_viewer(Box::new(HexViewer));
```

Viewers are queried in registration order — first match wins.

---

## Config

```toml
# ~/.config/ez/theme.toml
active = "synthwave"   # synthwave | dracula | nord | gruvbox | light | norton
```

---

## Project structure

```
ezuto-fm/
├── src/main.rs          # entry point, event loop, Action enum, key dispatch
├── crates/
│   ├── ez-core/         # data models, FileSource trait, FileViewer trait, themes
│   ├── ez-fs/           # LocalFs: filesystem implementation
│   ├── ez-tui/          # ratatui UI, App state, modal dialogs, terminal panel
│   └── ez-plugins/      # TextViewer and future viewer plugins
└── xtask/               # CI runner (fmt + clippy + test)
```

---

## License

MIT