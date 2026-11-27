```
╔══════════════════════════════════════════════════════════════╗
║                                                              ║
║    ███████╗███████╗██╗   ██╗████████╗ ██████╗                ║
║    ██╔════╝╚══███╔╝██║   ██║╚══██╔══╝██╔═══██╗               ║
║    █████╗    ███╔╝ ██║   ██║   ██║   ██║   ██║               ║
║    ██╔══╝   ███╔╝  ██║   ██║   ██║   ██║   ██║               ║
║    ███████╗███████╗╚██████╔╝   ██║   ╚██████╔╝               ║
║    ╚══════╝╚══════╝ ╚═════╝    ╚═╝    ╚═════╝                ║
║                                                              ║
║    Dual-pane TUI file manager · Built with Rust              ║
║    v0.1.0  ·  MIT License  ·  Norton Commander style         ║
║                                                              ║
╚══════════════════════════════════════════════════════════════╝
```

## Features

- Dual-pane navigation with Tab to switch
- `j`/`k` or arrow keys to move, `Enter` to open, `Backspace` to go up
- `Space` to select files (highlighted in yellow)
- File operations: `r` Rename · `n` Mkdir · `d` Delete · `c` Copy · `m` Move
- Built-in text viewer (`Enter` on `.rs`, `.md`, `.json`, `.toml`, `.csv`, etc.)
- Viewer controls: `j`/`k` scroll · `PgUp`/`PgDn` page · `q`/`Esc` close
- 6 built-in themes (Synthwave, Dracula, Nord, Gruvbox, Light, **Norton**) · `^T` to cycle
- Embedded terminal per pane — `Esc` to toggle, `cd` changes directory
- Theme persistence via `~/.config/ez/theme.toml`
- Toggle hidden files with `.`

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

Viewers are queried in registration order — the first match wins.

## Keybindings

| Key | Action |
|-----|--------|
| `j` / `↓` | Move cursor down |
| `k` / `↑` | Move cursor up |
| `Enter` | Enter directory / open viewer / OS open |
| `Backspace` | Go up one directory |
| `Tab` | Switch active pane |
| `Space` | Select / deselect file |
| `.` | Toggle hidden files |
| `r` | Rename |
| `n` | New directory |
| `d` | Delete (confirm) |
| `c` | Copy to other pane (confirm) |
| `m` | Move to other pane (confirm) |
| `Esc` | Toggle active pane ↔ terminal |
| `^T` | Cycle theme |
| `q` / `^C` | Quit |

**Terminal pane**: type any shell command and press `Enter`. `cd <path>` changes the terminal's working directory. `Tab` switches focus back to the file pane.

## Build & run

```sh
make run              # run from current directory
make run DIR=/tmp     # run from a specific path
make build            # debug build
make release          # optimised build → target/release/ez
make ci               # fmt + clippy + tests
```

## Config

```toml
# ~/.config/ez/theme.toml
active = "norton"    # synthwave | dracula | nord | gruvbox | light | norton
```

## Project structure

```
ezuto-fm/
├── src/main.rs          # entry point, event loop, key handling
├── crates/
│   ├── ez-core/         # data models, FileSource trait, FileViewer trait, themes
│   ├── ez-fs/           # LocalFs: filesystem implementation
│   ├── ez-tui/          # ratatui UI, App state, modal dialogs, terminal panel
│   └── ez-plugins/      # TextViewer and future viewer plugins
└── xtask/               # CI runner (fmt + clippy + test)
```
