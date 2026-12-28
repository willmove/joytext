//! Best-effort HTTP cache for public image bytes. All disk access runs on image workers.
use super::{MAX_FILE_BYTES, read_bounded};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use ureq::http::HeaderMap;

const CAPACITY: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 128;
const DAY: u64 = 86_400;

pub(super) fn path(url: &str) -> Option<PathBuf> {
    let root = std::env::var_os("JOYTEXT_CONFIG_DIR")
        .filter(|p| !p.is_empty())
        .map(|dir| PathBuf::from(dir).join("cache"))
        .or_else(|| dirs::cache_dir().map(|dir| dir.join("joytext")))?;
    let name = blake3::hash(url.as_bytes()).to_hex();
    Some(root.join("markdown-images").join(format!("{name}.img")))
}

/// Cache only responses explicitly marked public with unexpired freshness.
/// No credentials, response headers, document paths or plain URLs are stored.
pub(super) fn lifetime(headers: &HeaderMap) -> Option<u64> {
    if headers.contains_key("set-cookie") || headers.contains_key("vary") {
        return None;
    }
    let mut public = false;
    let mut max_age = None;
    for value in headers.get_all("cache-control") {
        for directive in value.to_str().ok()?.split(',') {
            let (key, arg) = directive
                .trim()
                .split_once('=')
                .unwrap_or((directive.trim(), ""));
            match key.trim().to_ascii_lowercase().as_str() {
                "public" => public = true,
                "no-cache" | "no-store" | "private" => return None,
                "max-age" if max_age.is_none() => {
                    max_age = Some(arg.trim().trim_matches('"').parse::<u64>().ok()?)
                }
                "max-age" => return None,
                _ => {}
            }
        }
    }
    let age = match headers.get("age") {
        Some(value) => value.to_str().ok()?.parse::<u64>().ok()?,
        None => 0,
    };
    let remaining = max_age?.saturating_sub(age).min(DAY);
    (public && remaining > 0).then_some(remaining)
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn read(path: &Path) -> Option<Vec<u8>> {
    let info = fs::symlink_metadata(path).ok()?;
    if !info.is_file() || info.len() > MAX_FILE_BYTES + 8 {
        return None;
    }
    let mut file = fs::File::open(path).ok()?;
    let mut header = [0; 8];
    file.read_exact(&mut header).ok()?;
    let remaining = u64::from_le_bytes(header).saturating_sub(now());
    if !(1..=DAY).contains(&remaining) {
        return None;
    }
    read_bounded(file)
}

pub(super) fn store(path: &Path, lifetime: u64, bytes: &[u8]) -> io::Result<()> {
    static WRITER: Mutex<()> = Mutex::new(());
    let _guard = WRITER.lock().unwrap_or_else(|err| err.into_inner());
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&(now() + lifetime).to_le_bytes())?;
    file.write_all(bytes)?;
    file.persist(path)?;

    // Trim oldest downloads. Only remove this cache's own hash-shaped files.
    let mut entries = Vec::new();
    let mut total = 0;
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name();
        let Some(key) = name.to_str().and_then(|s| s.strip_suffix(".img")) else {
            continue;
        };
        if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let info = entry.metadata()?;
        if info.is_file() {
            total += info.len();
            entries.push((info.modified()?, entry.path(), info.len()));
        }
    }
    entries.sort_unstable_by_key(|e| e.0);
    let count = entries.len();
    for (i, (created, file, len)) in entries.into_iter().enumerate() {
        if total <= CAPACITY
            && count - i <= MAX_ENTRIES
            && created.elapsed().unwrap_or_default().as_secs() < DAY
        {
            break;
        }
        fs::remove_file(file)?;
        total -= len;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_only_fresh_public_responses() {
        let mut headers = HeaderMap::new();
        for value in [
            "max-age=100",
            "public",
            "private, max-age=1",
            "public, max-age=1, NO-store",
            "no-cache, max-age=8, public",
        ] {
            headers.insert("cache-control", value.parse().unwrap());
            assert_eq!(lifetime(&headers), None);
        }
        headers.insert("cache-control", "public, max-age=604800".parse().unwrap());
        assert_eq!(lifetime(&headers), Some(DAY));
        headers.insert("age", "604798".parse().unwrap());
        assert_eq!(lifetime(&headers), Some(2));
        headers.insert("age", "604800".parse().unwrap());
        assert_eq!(lifetime(&headers), None);
        headers.remove("age");
        headers.insert("set-cookie", "session=x".parse().unwrap());
        assert_eq!(lifetime(&headers), None);
    }

    #[test]
    fn disk_cache_is_bounded_and_expired_data_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let key = |n| dir.path().join(format!("{n:064x}.img"));
        fs::write(dir.path().join("unrelated.img"), b"keep").unwrap();
        store(&key(0), 60, b"image bytes").unwrap();
        assert_eq!(read(&key(0)).unwrap(), b"image bytes");
        store(&key(0), 0, b"expired").unwrap();
        assert!(read(&key(0)).is_none());
        for index in 1..=MAX_ENTRIES {
            fs::write(key(index), [0; 8]).unwrap();
        }
        store(&key(MAX_ENTRIES + 1), 60, b"new").unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), MAX_ENTRIES + 1);
        assert!(dir.path().join("unrelated.img").is_file());
    }
}
