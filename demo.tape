Output images/demo.gif

Set Shell "bash"
Set FontSize 14
Set Width 1200
Set Height 700
Set Theme "Dracula"
Set TypingSpeed 80ms
Set PlaybackSpeed 1.0

# Launch the app
Type "./target/release/ez . ."
Enter
Sleep 1.5s

# ── Navigation ───────────────────────────────────────────────
Down
Down
Down
Sleep 200ms
Down
Down
Sleep 200ms
Enter
Sleep 500ms
Backspace
Sleep 400ms

# ── Selection ────────────────────────────────────────────────
Space
Sleep 150ms
Down
Space
Sleep 150ms
Down
Space
Sleep 300ms

# Select All
Ctrl+a
Sleep 600ms
Ctrl+a
Sleep 300ms

# ── Bookmarks (b add, B show) ────────────────────────────────
Type "b"
Sleep 600ms
Tab
Sleep 300ms
Type "b"
Sleep 400ms
Tab
Sleep 200ms
Type "B"
Sleep 1s
Escape
Sleep 300ms

# ── Go to directory (g) ──────────────────────────────────────
Type "g"
Sleep 400ms
Type "~"
Sleep 200ms
Enter
Sleep 700ms

# ── File info (i) ────────────────────────────────────────────
Down
Sleep 200ms
Type "i"
Sleep 1.2s
Escape
Sleep 300ms

# ── Copy path (y) ────────────────────────────────────────────
Type "y"
Sleep 600ms

# ── Search (Ctrl+F) ──────────────────────────────────────────
Ctrl+f
Sleep 400ms
Type "rs"
Sleep 300ms
Enter
Sleep 1s
Escape
Sleep 300ms

# ── Tree view (\) ────────────────────────────────────────────
Type "\\"
Sleep 600ms
Down
Down
Sleep 300ms
Enter
Sleep 400ms
Type "\\"
Sleep 300ms

# ── SSH connect (@) ──────────────────────────────────────────
# (skip actual connect — just show dialog then cancel)
Type "@"
Sleep 600ms
Escape
Sleep 300ms

# ── Theme cycling (t) ────────────────────────────────────────
Type "t"
Sleep 500ms
Type "t"
Sleep 500ms
Type "t"
Sleep 500ms
Type "t"
Sleep 500ms

# ── Help screen (?) ──────────────────────────────────────────
Type "?"
Sleep 1.5s
Escape
Sleep 400ms

# ── Quit ─────────────────────────────────────────────────────
Type "q"
Sleep 300ms
