use anyhow::Result;
use ez_core::{FileEntry, FileViewer, ViewContent};

/// Built-in plain-text viewer — handles source code, config files, logs, etc.
/// Register additional viewers by implementing `FileViewer` and calling
/// `app.register_viewer(Box::new(MyViewer))` before the event loop.
pub struct TextViewer;

impl FileViewer for TextViewer {
    fn name(&self) -> &str {
        "text"
    }

    fn can_view(&self, entry: &FileEntry) -> bool {
        if entry.is_dir || entry.is_broken_symlink {
            return false;
        }
        if matches!(
            entry.name.as_str(),
            "Makefile"
                | "Dockerfile"
                | "README"
                | ".gitignore"
                | ".gitattributes"
                | ".env"
                | "Cargo.lock"
        ) {
            return true;
        }
        let Some(ext) = entry.path.extension() else {
            return false;
        };
        matches!(
            ext.to_string_lossy().to_lowercase().as_str(),
            "txt"
                | "md"
                | "csv"
                | "json"
                | "toml"
                | "yaml"
                | "yml"
                | "rs"
                | "py"
                | "js"
                | "ts"
                | "go"
                | "c"
                | "h"
                | "cpp"
                | "hpp"
                | "java"
                | "sh"
                | "bash"
                | "zsh"
                | "fish"
                | "log"
                | "conf"
                | "ini"
                | "env"
                | "xml"
                | "html"
                | "htm"
                | "css"
                | "lock"
                | "diff"
                | "patch"
        )
    }

    fn prepare(&self, data: &[u8]) -> Result<ViewContent> {
        let content = String::from_utf8_lossy(data).into_owned();
        let lines = content.lines().map(|l| l.to_string()).collect();
        Ok(ViewContent { lines })
    }
}
