//! Pictures sent to this machine's Agents from elsewhere: a phone (`fibo remote`'s `image`)
//! or another computer's window ([`fibo_core::protocol::Request::SaveImage`]). Each is kept
//! beside the host's socket and its path pasted; Claude Code, Codex and OpenCode turn a
//! pasted path that is nothing but an image file into an attachment. Ordinary desktop
//! drops have their own directory and never enter the phone's image namespace.
use fibo_core::protocol::{Reply, MAX_DROP_BYTES};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Checks the files of a new operation, after checking any existing send receipt.
pub fn check_files(images: &[String]) -> io::Result<()> {
    if images.iter().any(|image| !Path::new(image).is_file()) {
        return Err(io::Error::other(t!("图片已经不在电脑上了，重新选一次")));
    }
    Ok(())
}

/// Kept this long, then removed by the next upload: an Agent reads it when the message goes
/// in, and a conversation picked up later may look again.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Total size cap for the pictures directory so repeated uploads cannot fill the disk.
const MAX_DIR_BYTES: u64 = 100 << 20;

/// The folder kept pictures go in. Named for phones, which used it first; paths in it that
/// phones were given still have to be found there.
pub fn folder(socket: &Path) -> PathBuf {
    socket.with_file_name("phone-images")
}

/// The file type its first bytes say, whatever the sender called it.
pub fn kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

/// Keeps a PNG, JPEG, GIF or WebP and answers its path. Enforces both age retention and
/// a total directory byte cap so repeated uploads cannot fill the disk.
pub fn save(socket: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let ext =
        kind(bytes).ok_or_else(|| io::Error::other(t!("只收 PNG、JPEG、GIF 或 WebP 图片")))?;
    keep(folder(socket), &format!(".{ext}"), bytes)
}

pub fn receive_drop(socket: &Path, name: Option<String>, data: String) -> io::Result<Reply> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(io::Error::other)?;
    let path = match name {
        None => save(socket, &bytes)?,
        Some(name) => {
            if bytes.len() > MAX_DROP_BYTES {
                return Err(io::Error::other(t!("文件超过 11 MiB，传不到另一台电脑")));
            }
            // One filename on every supported host. Neither path separators,
            // Windows streams nor terminal control characters may cross.
            if matches!(name.as_str(), "" | "." | "..")
                || name.contains(['/', '\\', ':'])
                || name.chars().any(char::is_control)
            {
                return Err(io::Error::other(t!("文件名无效，请改名后再拖入")));
            }
            keep(
                socket.with_file_name("dropped-files"),
                &format!("-{name}"),
                &bytes,
            )?
        }
    };
    Ok(Reply::Text(path.to_string_lossy().into_owned()))
}

fn keep(dir: PathBuf, suffix: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    // Its own, or refused: a link or a folder others may enter is not a destination.
    fibo_platform::fs::create_private_dir(&dir)?;
    fibo_platform::fs::secure_dir(&dir)?;
    let now = SystemTime::now();
    prune(&dir, now, bytes.len() as u64, MAX_DIR_BYTES);
    let path = dir.join(format!("{}{suffix}", uuid::Uuid::new_v4().simple()));
    fibo_platform::fs::write_private(&path, bytes)?;
    Ok(path)
}

fn prune(dir: &Path, now: SystemTime, incoming: u64, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut kept: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let old = now.duration_since(modified).is_ok_and(|age| age > KEEP);
        if old {
            let _ = fs::remove_file(entry.path());
        } else {
            let size = meta.len();
            total = total.saturating_add(size);
            kept.push((entry.path(), modified, size));
        }
    }
    if total.saturating_add(incoming) > max_bytes {
        kept.sort_by_key(|(_, modified, _)| *modified);
        for (path, _, size) in kept {
            if total.saturating_add(incoming) <= max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_bytes_name_the_type_not_the_sender() {
        assert_eq!(kind(b"\x89PNG\r\n\x1a\n"), Some("png"));
        assert_eq!(kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(kind(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(kind(b"#!/bin/sh\n"), None);
        assert_eq!(kind(b""), None);
    }

    #[test]
    fn a_week_old_picture_goes_with_the_next_upload() {
        let root = std::env::temp_dir().join(format!("kl-images-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let file = root.join("a.png");
        fs::write(&file, b"x").unwrap();
        prune(
            &root,
            SystemTime::now() + Duration::from_secs(3600),
            0,
            MAX_DIR_BYTES,
        );
        assert!(file.exists());
        prune(
            &root,
            SystemTime::now() + KEEP + Duration::from_secs(60),
            0,
            MAX_DIR_BYTES,
        );
        assert!(!file.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn directory_size_cap_evicts_oldest_pictures_first() {
        let root = std::env::temp_dir().join(format!("kl-images-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let old = root.join("old.png");
        let newer = root.join("new.png");
        fs::write(&old, [0u8; 64]).unwrap();
        let t0 = SystemTime::now() - Duration::from_secs(120);
        fs::OpenOptions::new()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(t0)
            .unwrap();
        fs::write(&newer, [1u8; 64]).unwrap();
        let t1 = SystemTime::now() - Duration::from_secs(10);
        fs::OpenOptions::new()
            .write(true)
            .open(&newer)
            .unwrap()
            .set_modified(t1)
            .unwrap();
        prune(&root, SystemTime::now(), 64, 128);
        assert!(!old.exists(), "oldest file should be evicted first");
        assert!(newer.exists(), "newer file should remain within cap");
        let _ = fs::remove_dir_all(root);
    }
}
