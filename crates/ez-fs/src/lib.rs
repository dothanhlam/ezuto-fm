pub mod ssh;
pub use ssh::SshFs;

pub mod rclone;
pub use rclone::{authenticate_gdrive, disconnect_gdrive, ensure_rclone, remote_exists, RcloneFs};

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::SystemTime;

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use ez_core::{FileEntry, FileSource};

pub struct LocalFs;

impl FileSource for LocalFs {
    fn list_dir(&self, path: &Path) -> Result<Vec<FileEntry>> {
        let mut entries = Vec::new();

        // Add ".." unless we're at root
        if path.parent().is_some() {
            let parent = path.parent().unwrap_or(path);
            entries.push(FileEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                size: 0,
                modified: None,
                is_dir: true,
                is_symlink: false,
                is_broken_symlink: false,
                is_hidden: false,
                permissions: 0,
            });
        }

        let read = std::fs::read_dir(path)
            .with_context(|| format!("cannot read directory: {}", path.display()))?;

        for result in read {
            let dir_entry = result.with_context(|| "error reading directory entry")?;
            let file_name = dir_entry.file_name();
            let name = file_name.to_string_lossy().into_owned();

            // symlink_metadata never follows the link — tells us if entry IS a symlink
            let sym_meta = dir_entry
                .path()
                .symlink_metadata()
                .with_context(|| format!("cannot read symlink metadata for {name}"))?;

            let is_symlink = sym_meta.file_type().is_symlink();

            // For symlinks: follow the link to get target metadata.
            // If the target doesn't exist, the symlink is broken.
            let (meta, is_broken_symlink) = if is_symlink {
                match dir_entry.path().metadata() {
                    Ok(m) => (m, false),
                    Err(_) => (sym_meta.clone(), true),
                }
            } else {
                (sym_meta.clone(), false)
            };

            let is_hidden = name.starts_with('.');
            let is_dir = meta.is_dir();
            let size = meta.len();
            let permissions = meta.permissions().mode();

            let modified = meta.modified().ok().and_then(system_time_to_naive);

            entries.push(FileEntry {
                name,
                path: dir_entry.path(),
                size,
                modified,
                is_dir,
                is_symlink,
                is_broken_symlink,
                is_hidden,
                permissions,
            });
        }

        // Sort: dirs first, then files; each group sorted case-insensitively by name
        entries[1..].sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        Ok(entries)
    }

    fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        std::fs::read(path).with_context(|| format!("cannot read file: {}", path.display()))
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        std::fs::write(path, data).with_context(|| format!("cannot write file: {}", path.display()))
    }

    fn delete(&self, path: &Path) -> Result<()> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("cannot stat: {}", path.display()))?;
        if meta.is_dir() {
            std::fs::remove_dir_all(path)
        } else {
            std::fs::remove_file(path)
        }
        .with_context(|| format!("cannot delete: {}", path.display()))
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        std::fs::rename(from, to)
            .with_context(|| format!("cannot rename {} → {}", from.display(), to.display()))
    }

    fn create_dir(&self, path: &Path) -> Result<()> {
        std::fs::create_dir_all(path)
            .with_context(|| format!("cannot create directory: {}", path.display()))
    }

    fn copy_file(&self, from: &Path, to: &Path) -> Result<()> {
        if from.is_dir() {
            copy_dir_all(from, to)
        } else {
            std::fs::copy(from, to)
                .with_context(|| format!("cannot copy {} → {}", from.display(), to.display()))?;
            Ok(())
        }
    }
}

fn copy_dir_all(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)
        .with_context(|| format!("cannot create directory: {}", dst.display()))?;
    for entry in std::fs::read_dir(src)
        .with_context(|| format!("cannot read directory: {}", src.display()))?
    {
        let entry = entry.with_context(|| "error reading directory entry")?;
        let ty = entry.file_type().with_context(|| "cannot read file type")?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_all(&entry.path(), &dst_path)?;
        } else {
            std::fs::copy(entry.path(), &dst_path).with_context(|| {
                format!(
                    "cannot copy {} → {}",
                    entry.path().display(),
                    dst_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn system_time_to_naive(t: SystemTime) -> Option<chrono::NaiveDateTime> {
    let dt: DateTime<Local> = t.into();
    Some(dt.naive_local())
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn list_dir_sorts_dirs_before_files() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();

        fs::write(root.join("zebra.txt"), b"z")?;
        fs::write(root.join("apple.txt"), b"a")?;
        fs::create_dir(root.join("mango"))?;
        fs::create_dir(root.join("banana"))?;

        let source = LocalFs;
        let entries = source.list_dir(root)?;

        // entries[0] is ".."
        assert_eq!(entries[0].name, "..");

        // dirs come first (entries 1..3)
        assert!(entries[1].is_dir);
        assert!(entries[2].is_dir);
        // alphabetical within dirs
        assert_eq!(entries[1].name, "banana");
        assert_eq!(entries[2].name, "mango");

        // files come after (entries 3..5)
        assert!(!entries[3].is_dir);
        assert!(!entries[4].is_dir);
        assert_eq!(entries[3].name, "apple.txt");
        assert_eq!(entries[4].name, "zebra.txt");

        Ok(())
    }

    #[test]
    fn list_dir_count() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();

        for i in 0..5_u8 {
            fs::write(root.join(format!("file{i}.txt")), b"x")?;
        }

        let source = LocalFs;
        let entries = source.list_dir(root)?;
        // 5 files + ".."
        assert_eq!(entries.len(), 6);

        Ok(())
    }

    #[test]
    fn permission_denied_returns_error() {
        let non_existent = PathBuf::from("/nonexistent_dir_that_should_not_exist_12345");
        let source = LocalFs;
        assert!(source.list_dir(&non_existent).is_err());
    }
}
