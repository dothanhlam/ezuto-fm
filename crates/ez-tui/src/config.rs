use serde::Deserialize;

#[derive(Deserialize)]
struct ThemeConfig {
    active: Option<String>,
}

fn config_path() -> Option<std::path::PathBuf> {
    std::env::var("HOME").ok().map(|home| {
        std::path::PathBuf::from(home)
            .join(".config")
            .join("ez")
            .join("theme.toml")
    })
}

fn read_active_theme() -> Option<String> {
    let path = config_path()?;
    let content = std::fs::read_to_string(&path).ok()?;
    let cfg: ThemeConfig = toml::from_str(&content).ok()?;
    cfg.active
}

/// Reads `~/.config/ez/theme.toml` and applies the `active` theme.
/// Silently does nothing if the file is absent or unreadable.
pub fn load_config_theme() {
    if let Some(name) = read_active_theme() {
        let _ = ez_core::theme::set_theme_by_name(&name);
    }
}

/// Writes the current theme name to `~/.config/ez/theme.toml`.
/// Silently does nothing on any I/O error.
pub fn save_config_theme(name: &str) {
    if let Some(path) = config_path() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let content = format!("active = \"{name}\"\n");
        let _ = std::fs::write(&path, content);
    }
}
