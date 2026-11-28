use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use ez_core::{FileEntry, FileSource};
use ssh2::Session;

// ── SshFs ─────────────────────────────────────────────────────────────────────

pub struct SshFs {
    session: Mutex<Session>,
    pub host: String,
    pub username: String,
}

impl SshFs {
    /// Parse `user@host` or `user@host:port` (default port 22), establish an
    /// SSH session, authenticate via agent → `~/.ssh/{id_ed25519,id_rsa,id_ecdsa}`,
    /// and return the connected `SshFs` together with the remote home directory.
    pub fn connect(spec: &str) -> Result<(Self, PathBuf)> {
        // Split optional port suffix
        let (user_host, port): (&str, u16) = if let Some(pos) = spec.rfind(':') {
            let maybe_port = &spec[pos + 1..];
            if let Ok(p) = maybe_port.parse::<u16>() {
                (&spec[..pos], p)
            } else {
                (spec, 22)
            }
        } else {
            (spec, 22)
        };

        let (username, host) = user_host
            .split_once('@')
            .ok_or_else(|| anyhow::anyhow!("expected user@host, got: {spec}"))?;

        let addr = format!("{host}:{port}");
        let tcp =
            TcpStream::connect(&addr).with_context(|| format!("TCP connect to {addr}"))?;

        let mut sess = Session::new().context("create SSH session")?;
        sess.set_tcp_stream(tcp);
        sess.handshake().context("SSH handshake")?;

        // Auth: ssh-agent first, then common key files
        let mut authed = sess.userauth_agent(username).is_ok() && sess.authenticated();
        if !authed {
            let home = std::env::var("HOME").unwrap_or_default();
            for key_name in &["id_ed25519", "id_rsa", "id_ecdsa"] {
                let key = PathBuf::from(&home).join(".ssh").join(key_name);
                if key.exists()
                    && sess
                        .userauth_pubkey_file(username, None, &key, None)
                        .is_ok()
                    && sess.authenticated()
                {
                    authed = true;
                    break;
                }
            }
        }

        if !authed {
            return Err(anyhow::anyhow!(
                "SSH auth failed for {username}@{host} \
                 (tried agent + ~/.ssh/id_{{ed25519,rsa,ecdsa}})"
            ));
        }

        // Discover remote home via `echo $HOME`
        let remote_home = {
            let mut ch = sess.channel_session().context("open exec channel")?;
            ch.exec("echo $HOME").context("exec echo $HOME")?;
            let mut s = String::new();
            ch.read_to_string(&mut s)?;
            ch.wait_close()?;
            let path = s.trim().to_string();
            if path.is_empty() {
                PathBuf::from("/")
            } else {
                PathBuf::from(path)
            }
        };

        let fs = Self {
            session: Mutex::new(sess),
            host: host.to_string(),
            username: username.to_string(),
        };
        Ok((fs, remote_home))
    }

    /// Run a closure that receives a live `&Sftp` channel.
    /// The Mutex is held for the duration of the closure.
    fn with_sftp<T, F: FnOnce(&ssh2::Sftp) -> Result<T>>(&self, f: F) -> Result<T> {
        let sess = self
            .session
            .lock()
            .map_err(|_| anyhow::anyhow!("SSH session mutex was poisoned"))?;
        let sftp = sess.sftp().context("open SFTP channel")?;
        f(&sftp)
    }

    // Convert an SFTP (path, FileStat) pair to a FileEntry.
    fn to_entry(path: PathBuf, stat: &ssh2::FileStat) -> FileEntry {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mode = stat.perm.unwrap_or(0);
        let is_dir = (mode & 0o170000) == 0o040000;
        let is_symlink = (mode & 0o170000) == 0o120000;
        let is_hidden = name.starts_with('.') && name != "..";
        let size = stat.size.unwrap_or(0);
        let modified = stat
            .mtime
            .and_then(|t| chrono::DateTime::from_timestamp(t as i64, 0))
            .map(|dt| dt.naive_utc());
        FileEntry {
            name,
            path,
            size,
            modified,
            is_dir,
            is_symlink,
            is_broken_symlink: false,
            is_hidden,
            permissions: mode,
        }
    }
}

// Recursive SFTP delete (file → unlink; dir → recurse then rmdir)
fn sftp_delete_recursive(sftp: &ssh2::Sftp, path: &Path) -> Result<()> {
    if sftp.unlink(path).is_ok() {
        return Ok(());
    }
    // Must be a directory — recurse into it
    let entries = sftp
        .readdir(path)
        .with_context(|| format!("readdir {}", path.display()))?;
    for (child, _) in entries {
        let name = child
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == "." || name == ".." {
            continue;
        }
        sftp_delete_recursive(sftp, &child)?;
    }
    sftp.rmdir(path)
        .with_context(|| format!("rmdir {}", path.display()))
}

// ── FileSource impl ───────────────────────────────────────────────────────────

impl FileSource for SshFs {
    fn list_dir(&self, path: &Path) -> Result<Vec<FileEntry>> {
        self.with_sftp(|sftp| {
            let raw = sftp
                .readdir(path)
                .with_context(|| format!("readdir {}", path.display()))?;

            let mut entries: Vec<FileEntry> = raw
                .into_iter()
                .filter(|(p, _)| {
                    p.file_name()
                        .map(|n| n != ".")
                        .unwrap_or(true)
                })
                .map(|(p, stat)| Self::to_entry(p, &stat))
                .collect();

            // Ensure ".." is first if present, or synthesise it
            if let Some(i) = entries.iter().position(|e| e.name == "..") {
                let dotdot = entries.remove(i);
                entries.insert(0, dotdot);
            } else if path.parent().is_some() {
                let parent = path.parent().unwrap_or(path).to_path_buf();
                entries.insert(
                    0,
                    FileEntry {
                        name: "..".to_string(),
                        path: parent,
                        size: 0,
                        modified: None,
                        is_dir: true,
                        is_symlink: false,
                        is_broken_symlink: false,
                        is_hidden: false,
                        permissions: 0o755,
                    },
                );
            }

            Ok(entries)
        })
    }

    fn read_file(&self, path: &Path) -> Result<Vec<u8>> {
        self.with_sftp(|sftp| {
            let mut file = sftp
                .open(path)
                .with_context(|| format!("sftp open {}", path.display()))?;
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            Ok(data)
        })
    }

    fn write_file(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.with_sftp(|sftp| {
            let mut file = sftp
                .create(path)
                .with_context(|| format!("sftp create {}", path.display()))?;
            file.write_all(data)?;
            Ok(())
        })
    }

    fn delete(&self, path: &Path) -> Result<()> {
        self.with_sftp(|sftp| sftp_delete_recursive(sftp, path))
    }

    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        self.with_sftp(|sftp| {
            sftp.rename(from, to, None).with_context(|| {
                format!("sftp rename {} → {}", from.display(), to.display())
            })
        })
    }

    fn create_dir(&self, path: &Path) -> Result<()> {
        self.with_sftp(|sftp| {
            sftp.mkdir(path, 0o755)
                .with_context(|| format!("sftp mkdir {}", path.display()))
        })
    }

    fn copy_file(&self, from: &Path, to: &Path) -> Result<()> {
        // Same-server copy: download then re-upload (no server-side copy in SFTP)
        let data = self.read_file(from)?;
        self.write_file(to, &data)
    }

    fn source_label(&self) -> Option<String> {
        Some(format!("{}@{}", self.username, self.host))
    }
}
