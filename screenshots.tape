Set Shell "bash"
Set FontSize 14
Set Width 1200
Set Height 700
Set Theme "Dracula"

# ── Screenshot 1: Main dual-pane view ────────────────────────
Type "./target/release/ez . ."
Enter
Sleep 1.5s
Screenshot images/screen-main.png

# Navigate into a subdirectory
Down
Down
Down
Enter
Sleep 500ms
Screenshot images/screen-navigate.png

# ── Screenshot 2: Selection + multi-select ───────────────────
Space
Sleep 100ms
Down
Space
Sleep 100ms
Down
Space
Sleep 100ms
Ctrl+a
Sleep 400ms
Screenshot images/screen-select.png
Ctrl+a
Sleep 200ms

# ── Screenshot 3: File info (i) ──────────────────────────────
Type "i"
Sleep 500ms
Screenshot images/screen-fileinfo.png
Escape
Sleep 200ms

# ── Screenshot 4: Bookmarks (B) ──────────────────────────────
Backspace
Sleep 300ms
Type "b"
Sleep 300ms
Tab
Sleep 200ms
Type "b"
Sleep 200ms
Tab
Sleep 200ms
Type "B"
Sleep 500ms
Screenshot images/screen-bookmarks.png
Escape
Sleep 200ms

# ── Screenshot 5: Search (Ctrl+F) ────────────────────────────
Ctrl+f
Sleep 400ms
Type "rs"
Sleep 300ms
Screenshot images/screen-search.png
Escape
Sleep 200ms

# ── Screenshot 6: Help screen (?) ────────────────────────────
Type "?"
Sleep 500ms
Screenshot images/screen-help.png
Escape
Sleep 200ms

# ── Screenshot 7: Tree view ──────────────────────────────────
Type "\\"
Sleep 600ms
Down
Down
Screenshot images/screen-tree.png
Type "\\"
Sleep 200ms

# ── Screenshot 8: Theme Nord ─────────────────────────────────
Type "t"
Sleep 300ms
Type "t"
Sleep 300ms
Screenshot images/screen-nord.png

# ── Screenshot 9: Theme Synthwave ───────────────────────────
Type "t"
Sleep 300ms
Type "t"
Sleep 300ms
Type "t"
Sleep 300ms
Screenshot images/screen-synthwave.png

Type "q"
