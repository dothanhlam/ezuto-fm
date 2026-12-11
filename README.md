```
 ____    ________   __  __  ______  _____      
/\  _`\ /\_____  \ /\ \/\ \/\__  _\/\  __`\    
\ \ \L\_\/____//'/'\ \ \ \ \/_/\ \/\ \ \/\ \   
 \ \  _\L    //'/'  \ \ \ \ \ \ \ \ \ \ \ \ \  
  \ \ \L\ \ //'/'___ \ \ \_\ \ \ \ \ \ \ \_\ \ 
   \ \____/ /\_______\\ \_____\ \ \_\ \ \_____\
    \/___/  \/_______/ \/_____/  \/_/  \/_____/
                                               
 Dual-pane TUI file manager · Built with Rust
v0.2.1  ·  MIT License  ·  Norton Commander style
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

## Screenshots

| Main view | File selection |
| --------- | -------------- |
| ![Main](images/screen-main.png) | ![Select](images/screen-select.png) |

| File info (`i`) | Bookmarks (`B`) |
| --------------- | --------------- |
| ![File info](images/screen-fileinfo.png) | ![Bookmarks](images/screen-bookmarks.png) |

| Search (`Ctrl+F`) | Tree view (`\`) |
| ----------------- | --------------- |
| ![Search](images/screen-search.png) | ![Tree](images/screen-tree.png) |

| Help (`?`) | Nord theme |
| ---------- | ---------- |
| ![Help](images/screen-help.png) | ![Nord](images/screen-nord.png) |

---

## Features

**Navigation**

- Dual-pane layout — `Tab` to switch
- `j`/`k` or arrow keys to move, `Enter` to open, `Backspace` to go up
- `Home`/`End` jump to top/bottom, `PgUp`/`PgDn` page scroll
- `g` go to any directory (supports `~` expansion)
- Toggle hidden files with `.`
- `\` toggle directory tree view

**Selection**

- `Space` to select/deselect individual files (highlighted)
- `*` or `Ctrl+A` to select all
- `+` pattern select, `-` pattern deselect (`*` wildcard supported)

**File operations**

- `r` Rename · `n` New directory · `d` Delete (confirm) · `D` Trash
- `c` Copy to other pane · `m` Move to other pane (confirm)
- `x` Extract archive (`.zip`, `.tar.gz`, `.tgz`, `.tar.bz2`, `.tar.xz`)
- `z` Create archive from selection
- `p` Change permissions (chmod, octal)
- Multi-file: operations apply to entire selection when files are selected
- Recursive directory copy/move with progress bar

**Search & filter**

- `Ctrl+F` recursive file search (up to 8 levels, 500 results)
- `/` filter entries by name (substring, case-insensitive)
- `+` / `-` select or deselect by glob pattern (`*.rs`, `doc_*`, etc.)
- `s` cycle sort order: Name → Size → Date → Ext
- Active filter shown in path bar as `[~pattern]`

**Bookmarks**

- `b` bookmark current directory
- `B` open bookmark list — `Enter` to jump, `d` to remove
- Persists to `~/.config/ez/bookmarks.txt`

**Clipboard & info**

- `y` copy focused file's full path to clipboard
- `i` file info panel (size, permissions, modified time, type)

**Remote / SSH**

- `@` connect a pane to any SSH server (`user@host` or `user@host:port`)
- Full file browsing and operations over SFTP
- Press `@` again on a connected pane to disconnect

**Google Drive**

- `Ctrl+D` connect the active pane to Google Drive
- First use opens a browser for Google sign-in (powered by [rclone](https://rclone.org))
- Subsequent launches reconnect instantly — no re-login needed
- Browse, copy, move, rename, delete files just like local
- Press `Ctrl+D` again on a Drive pane to disconnect
- Requires rclone: `brew install rclone`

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

## Keybindings

| Key             | Action                                        |
| --------------- | --------------------------------------------- |
| `j` / `↓`       | Move cursor down                              |
| `k` / `↑`       | Move cursor up                                |
| `Home` / `End`  | Jump to top / bottom                          |
| `PgUp` / `PgDn` | Page up / down                                |
| `Enter`         | Enter directory / open viewer / OS open       |
| `Backspace`     | Go up one directory                           |
| `Tab`           | Switch active pane                            |
| `Space`         | Select / deselect file                        |
| `.`             | Toggle hidden files                           |
| `*` / `Ctrl+A`  | Select all                                    |
| `+`             | Select by pattern                             |
| `-`             | Deselect by pattern                           |
| `/`             | Filter entries                                |
| `s`             | Cycle sort (Name → Size → Date → Ext)         |
| `g`             | Go to directory                               |
| `y`             | Copy path to clipboard                        |
| `i`             | File info / properties                        |
| `b`             | Add bookmark                                  |
| `B`             | Show bookmarks                                |
| `Ctrl+F`        | Search files recursively                      |
| `r`             | Rename                                        |
| `n`             | New directory                                 |
| `d`             | Delete (confirm)                              |
| `D`             | Move to Trash                                 |
| `c`             | Copy to other pane (confirm)                  |
| `m`             | Move to other pane (confirm)                  |
| `x`             | Extract archive                               |
| `z`             | Create archive from selection                 |
| `p`             | Change permissions (chmod)                    |
| `\`             | Toggle tree view                              |
| `@`             | Connect / disconnect SSH pane                 |
| `Ctrl+D`        | Connect / disconnect Google Drive pane        |
| `Esc`           | Toggle file pane ↔ terminal                   |
| `t`             | Cycle theme                                   |
| `?`             | Help screen                                   |
| `q` / `Ctrl+C`  | Quit                                          |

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

```
# ~/.config/ez/bookmarks.txt
/Users/you/Projects
/Users/you/Downloads
```

---

## Project structure

```
ezuto-fm/
├── src/main.rs          # entry point, event loop, Action enum, key dispatch
├── crates/
│   ├── ez-core/         # FileSource/FileViewer traits, FileEntry, themes
│   ├── ez-fs/           # LocalFs + SshFs (SFTP) + RcloneFs (Google Drive)
│   ├── ez-tui/          # App, Modal, draw(), tree view, terminal panel
│   └── ez-plugins/      # TextViewer and future viewer plugins
└── xtask/               # CI runner (fmt + clippy + test)
```

---

## License

MIT
