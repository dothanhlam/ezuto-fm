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

# Navigate around
Down
Down
Down
Sleep 300ms
Down
Down
Sleep 300ms
Enter
Sleep 500ms
Backspace
Sleep 500ms

# Select some files with Space
Space
Sleep 200ms
Down
Space
Sleep 200ms
Down
Space
Sleep 400ms

# Select All (Ctrl+A)
Ctrl+a
Sleep 800ms

# Deselect
Ctrl+a
Sleep 300ms

# Switch to other pane
Tab
Sleep 500ms
Down
Down
Down
Sleep 300ms
Tab
Sleep 300ms

# Cycle themes
Type "t"
Sleep 600ms
Type "t"
Sleep 600ms
Type "t"
Sleep 600ms
Type "t"
Sleep 600ms

# Open terminal panel
Escape
Sleep 500ms
Type "ls -la"
Enter
Sleep 800ms
Down
Down
Down
Escape
Sleep 500ms

# Quit
Type "q"
Sleep 500ms
