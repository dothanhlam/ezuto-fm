use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use chrono::NaiveDateTime;
use ez_core::{FileEntry, FileSource};
use serde::Deserialize;

/// Name of the rclone remote ezuto creates/manages.
const REMOTE: &str = "ez-gdrive";

/// TTL for directory listing cache entries.
const CACHE_TTL: Duration = Duration::from_secs(60);

// ── JSON types returned by `rclone lsjson` ───────────────────────────────────

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RcloneEntry {
    path: String,
    name: String,
    size: i64,
    #[serde(rename = "ModTime")]
    mod_time: Option<String>,
    #[serde(rename = "IsDir")]
    is_dir: bool,
}

// ── RcloneFs ─────────────────────────────────────────────────────────────────

pub struct RcloneFs {
    remote: String,
    cache: Mutex<HashMap<PathBuf, (Vec<FileEntry>, Instant)>>,
}

impl RcloneFs {
    /// Create a connected instance using the managed `ez-gdrive` remote.
    pub fn new() -> Result<Self> {
        ensure_rclone()?;
        if !remote_exists(REMOTE) {
            return Err(anyhow!("not_authenticated"));
        }
        Ok(Self {
            remote: REMOTE.to_string(),
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// Create a connected instance for an arbitrary existing remote name.
    pub fn with_remote(remote: &str) -> Result<Self> {
        ensure_rclone()?;
        if !remote_exists(remote) {
            return Err(anyhow!("remote '{}' not found in rclone config", remote));
        }
        Ok(Self {
            remote: remote.to_string(),
            cache: Mutex::new(HashMap::new()),
        })
    }

    fn rclone_path(&self, path: &Path) -> String {
        // path is a virtual path like /My Drive/Photos
        // strip leading / and prepend remote:
        let rel = path
            .to_string_lossy()
            .trim_start_matches('/')
            .to_owned();
        format!("{}:{}", self.remote, rel)
    }

    fn fetch_entries(&self, path: &Path) -> Result<Vec<FileEntry>> {
        let rpath = self.rclone_path(path);
        let out = Command::new("rclone")
            .args(["lsjson", "--no-modtime", &rpath])
            .output()
            .context("rclone not found — install it with: brew install rclone")?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(anyhow!("rclone error: {}", stderr.trim()));
        }

        let items: Vec<RcloneEntry> = serde_json::from_slice(&out.stdout)
            .context("failed to parse rclone lsjson output")?;

        let mut entries = Vec::with_capacity(items.len() + 1);

        // ".." entry — parent of virtual path
        if path != Path::new("/") && path != Path::new("") {
            let parent = path.parent().unwrap_or(Path::new("/"));
            entries.push(FileEntry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                size: 0,
                modified: None,
                is_dir: true,
                is_symlink: false,
                is_broken_symlink: false,
                is_hidden: false,
                permissions: 0o755,
            });
        }

        for item in items {
            let entry_path = path.join(&item.name);
            let modified = item.mod_time.as_deref().and_then(parse_rclone_time);
            entries.push(FileEntry {
                name: item.name,
                path: entry_path,
                size: item.size.max(0) as u64,
                modified,
                is_dir: item.is_dir,
                is_symlink: false,
                is_broken_symlink: false,
                is_hidden: false,
                permissions: if item.is_dir { 0o755 } else { 0o644 },
            });
            let _ = item.path; // suppress unused warning
        }

        // Dirs before files, then alphabetical
        entries[1..].sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });

        Ok(entries)
    }

    /// Force-clear the cache (called after write operations).
    pub fn invalidate_cache(&self, path: &Path) {
        if let Ok(mut c) = self.cache.lock() {
            c.remove(path);
        }
    }
}

impl FileSource for RcloneFs {
    fn list_dir(&self, path: &Path) -> Result<Vec<FileEntry>> {
        // Check cache first
        if let Ok(mut cache) = self.cache.lock() {
            if let Some((entries, fetched_at)) = cache.get(path) {
                if fetched_at.elapsed() < CACHE_TTL {
                    return Ok(entries.clone());
                }
            }
            // Cache miss or stale — fetch and store
            let entries = self.fetch_entries(path)?;
            cache.insert(path.to_path_buf(), (entries.clone(), Instant::now()));
            return Ok(entries);
        }
        self.fetch_entries(path)
    }

    fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        let rpath = self.rclone_path(path);
        let out = Command::new("rclone")
            .args(["cat", &rpath])
            .output()
            .context("rclone not found")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(anyhow!("rclone error: {}", stderr.trim()));
        }
        Ok(out.stdout)
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        // Write to a temp file then upload via `rclone rcat`
        let tmp = std::env::temp_dir().join(
            path.file_name()
                .unwrap_or(std::ffi::OsStr::new("upload")),
        );
        std::fs::write(&tmp, data).context("failed to write temp file")?;

        let rpath = self.rclone_path(path);
        let status = Command::new("rclone")
            .args(["copyto", &tmp.to_string_lossy(), &rpath])
            .status()
            .context("rclone not found")?;

        let _ = std::fs::remove_file(&tmp);
        if !status.success() {
            return Err(anyhow!("rclone upload failed"));
        }
        self.invalidate_cache(path.parent().unwrap_or(path));
        Ok(())
    }

    fn delete(&self, path: &Path) -> Result<()> {
        let rpath = self.rclone_path(path);
        let out = Command::new("rclone")
            .args(["delete", "--rmdirs", &rpath])
            .output()
            .context("rclone not found")?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(anyhow!("rclone error: {}", stderr.trim()));
        }
        self.invalidate_cache(path.parent().unwrap_or(path));
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        let rfrom = self.rclone_path(from);
        let rto = self.rclone_path(to);
        let status = Command::new("rclone")
            .args(["moveto", &rfrom, &rto])
            .status()
            .context("rclone not found")?;
        if !status.success() {
            return Err(anyhow!("rclone rename failed"));
        }
        self.invalidate_cache(from.parent().unwrap_or(from));
        self.invalidate_cache(to.parent().unwrap_or(to));
        Ok(())
    }

    fn create_dir(&self, path: &Path) -> Result<()> {
        let rpath = self.rclone_path(path);
        let status = Command::new("rclone")
            .args(["mkdir", &rpath])
            .status()
            .context("rclone not found")?;
        if !status.success() {
            return Err(anyhow!("rclone mkdir failed"));
        }
        self.invalidate_cache(path.parent().unwrap_or(path));
        Ok(())
    }

    fn copy_file(&self, from: &Path, to: &Path) -> Result<()> {
        // Both paths may be on the same remote or cross-source (handled upstream)
        let rfrom = self.rclone_path(from);
        let rto = self.rclone_path(to);
        let status = Command::new("rclone")
            .args(["copyto", &rfrom, &rto])
            .status()
            .context("rclone not found")?;
        if !status.success() {
            return Err(anyhow!("rclone copy failed"));
        }
        self.invalidate_cache(to.parent().unwrap_or(to));
        Ok(())
    }

    fn source_label(&self) -> Option<String> {
        Some(format!("{}:", self.remote))
    }
}

// ── Auth helpers (called from main.rs / ez-tui before connecting) ─────────────

/// Check rclone binary exists, return Err with install hint if not.
pub fn ensure_rclone() -> Result<()> {
    let out = Command::new("rclone").arg("version").output();
    match out {
        Ok(o) if o.status.success() => Ok(()),
        _ => Err(anyhow!(
            "rclone not found — install it: brew install rclone  (or  sudo apt install rclone)"
        )),
    }
}

/// True if the given remote name exists in rclone config.
pub fn remote_exists(remote: &str) -> bool {
    let out = Command::new("rclone")
        .args(["listremotes"])
        .output()
        .unwrap_or_else(|_| std::process::Output {
            status: std::process::ExitStatus::default(),
            stdout: vec![],
            stderr: vec![],
        });
    let list = String::from_utf8_lossy(&out.stdout);
    list.lines().any(|l| l.trim_end_matches(':') == remote)
}

/// Run the full OAuth2 browser auth flow for Google Drive.
/// **Must be called with the TUI suspended** (raw mode off, alternate screen off).
/// Prints progress to stdout, blocks until the user completes browser auth.
/// On success, creates the `ez-gdrive` remote in rclone config.
pub fn authenticate_gdrive() -> Result<()> {
    println!();
    println!("  Connecting Google Drive");
    println!("  ─────────────────────────────────────────");
    println!("  Your browser will open for Google sign-in.");
    println!("  Authorize access, then return to this window.");
    println!();

    // `rclone authorize "drive"` opens the browser and prints the token JSON
    // when the user completes auth.
    let out = Command::new("rclone")
        .args(["authorize", "drive"])
        .output()
        .context("rclone not found")?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("rclone authorize failed: {}", stderr.trim()));
    }

    // rclone prints some lines, then the JSON token between markers.
    // Extract everything that looks like JSON.
    let stdout = String::from_utf8_lossy(&out.stdout);
    let token = extract_token_json(&stdout)
        .ok_or_else(|| anyhow!("could not find token in rclone output"))?;

    // Create the managed remote non-interactively
    let status = Command::new("rclone")
        .args([
            "config",
            "create",
            REMOTE,
            "drive",
            &format!("token={token}"),
            "scope=drive",
        ])
        .status()
        .context("rclone config create failed")?;

    if !status.success() {
        return Err(anyhow!("failed to save rclone remote config"));
    }

    println!();
    println!("  Google Drive connected as \"{}:\"", REMOTE);
    println!();
    Ok(())
}

/// Remove the managed remote from rclone config.
pub fn disconnect_gdrive() -> Result<()> {
    if !remote_exists(REMOTE) {
        return Ok(());
    }
    let status = Command::new("rclone")
        .args(["config", "delete", REMOTE])
        .status()
        .context("rclone config delete failed")?;
    if !status.success() {
        return Err(anyhow!("failed to remove rclone remote config"));
    }
    Ok(())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Extract the JSON token block from `rclone authorize` output.
/// rclone outputs something like:
///   "Paste the following into your remote machine --->"
///   {"access_token":"..."}
///   "<---End paste"
fn extract_token_json(output: &str) -> Option<String> {
    let mut in_block = false;
    for line in output.lines() {
        if line.contains("--->") {
            in_block = true;
            continue;
        }
        if line.contains("<---") {
            break;
        }
        if in_block {
            let trimmed = line.trim();
            if trimmed.starts_with('{') {
                return Some(trimmed.to_string());
            }
        }
    }
    // Fallback: find any line that looks like a JSON object with access_token
    output.lines().find_map(|l| {
        let t = l.trim();
        if t.starts_with('{') && t.contains("access_token") {
            Some(t.to_string())
        } else {
            None
        }
    })
}

/// Parse rclone's ModTime format: "2024-01-15T10:30:00.000000000Z"
fn parse_rclone_time(s: &str) -> Option<NaiveDateTime> {
    // Try RFC3339-ish format with nanoseconds
    NaiveDateTime::parse_from_str(s.get(..19)?, "%Y-%m-%dT%H:%M:%S").ok()
}
