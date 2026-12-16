//! Disposable, validated thumbnails in engine-owned application state.
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

const MAGIC: &[u8; 8] = b"CEPV0001";
const HEADER: usize = 28;
const MAX_KEY: usize = 32 * 1024;
pub const DISK_BUDGET: u64 = 128 * 1024 * 1024;
const MAX_IMAGE: usize = 256 * 200 * 4;
const MAX_ENTRIES: usize = 4096;
static TEMP_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
fn expected(w: u32, h: u32, limit: (u32, u32)) -> Option<usize> {
    if w == 0 || h == 0 || w > limit.0 || h > limit.1 {
        return None;
    }
    let bytes = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    (bytes <= MAX_IMAGE).then_some(bytes)
}
// Stable versioned non-cryptographic hash. The full key is independently verified.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
    })
}
fn filename(key: &[u8]) -> String {
    format!("{:016x}.cep", hash(key))
}
fn owned(name: &str) -> bool {
    name.strip_suffix(".cep")
        .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
struct Entry {
    size: u64,
    used: u64,
}

pub struct DiskCache {
    dir: PathBuf,
    entries: BTreeMap<String, Entry>,
    bytes: u64,
    cap: u64,
    clock: u64,
}
impl DiskCache {
    pub fn open(dir: &Path, cap: u64) -> Option<Self> {
        fs::create_dir_all(dir).ok()?;
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).ok()?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !owned(&name) {
                continue;
            }
            if let Ok(meta) = fs::symlink_metadata(entry.path())
                && meta.is_file()
            {
                found.push((
                    meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    name,
                    meta.len(),
                ));
            }
        }
        found.sort_unstable();
        let mut cache = Self {
            dir: dir.to_owned(),
            entries: BTreeMap::new(),
            bytes: 0,
            cap,
            clock: 0,
        };
        for (_, name, size) in found {
            cache.clock += 1;
            cache.bytes = cache.bytes.saturating_add(size);
            cache.entries.insert(
                name,
                Entry {
                    size,
                    used: cache.clock,
                },
            );
        }
        cache.trim(0, None);
        Some(cache)
    }
    pub fn bytes(&self) -> u64 {
        self.bytes
    }
    fn forget(&mut self, name: &str) {
        if let Some(entry) = self.entries.remove(name) {
            self.bytes = self.bytes.saturating_sub(entry.size);
        }
    }
    fn remove(&mut self, name: &str) -> bool {
        match fs::remove_file(self.dir.join(name)) {
            Ok(()) => {
                self.forget(name);
                true
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.forget(name);
                true
            }
            Err(_) => false,
        }
    }
    fn trim(&mut self, extra: u64, except: Option<&str>) -> bool {
        let additional = usize::from(except.is_some_and(|name| !self.entries.contains_key(name)));
        while self.bytes.saturating_add(extra) > self.cap
            || self.entries.len() + additional > MAX_ENTRIES
        {
            let Some(old) = self
                .entries
                .iter()
                .filter(|(k, _)| Some(k.as_str()) != except)
                .min_by_key(|(_, v)| v.used)
                .map(|(k, _)| k.clone())
            else {
                return false;
            };
            if !self.remove(&old) {
                return false;
            }
        }
        true
    }
    pub fn get(&mut self, key: &[u8], limit: (u32, u32)) -> Option<Pixels> {
        if key.len() > MAX_KEY {
            return None;
        }
        let name = filename(key);
        let path = self.dir.join(&name);
        let result = (|| {
            let meta = fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > (HEADER + MAX_KEY + MAX_IMAGE) as u64 {
                return None;
            }
            let mut f = File::open(&path).ok()?;
            let mut header = [0; HEADER];
            f.read_exact(&mut header).ok()?;
            if &header[..8] != MAGIC {
                return None;
            }
            let u32at = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
            let k = u32at(8) as usize;
            let w = u32at(12);
            let h = u32at(16);
            let n = expected(w, h, limit)?;
            if k != key.len() || meta.len() != (HEADER + k + n) as u64 {
                return None;
            }
            let mut stored = vec![0; k];
            f.read_exact(&mut stored).ok()?;
            if stored != key {
                return None;
            }
            let mut rgba = vec![0; n];
            f.read_exact(&mut rgba).ok()?;
            if hash(&rgba) != u64::from_le_bytes(header[20..28].try_into().unwrap()) {
                return None;
            }
            Some(Pixels {
                width: w,
                height: h,
                rgba,
            })
        })();
        if result.is_some() {
            self.clock = self.clock.saturating_add(1);
            if let Some(entry) = self.entries.get_mut(&name) {
                entry.used = self.clock;
            }
        } else if self.entries.contains_key(&name) {
            let _ = self.remove(&name);
        }
        result
    }
    pub fn put(&mut self, key: &[u8], pixels: &Pixels, limit: (u32, u32)) {
        if key.len() > MAX_KEY
            || expected(pixels.width, pixels.height, limit) != Some(pixels.rgba.len())
        {
            return;
        }
        let name = filename(key);
        let size = (HEADER + key.len() + pixels.rgba.len()) as u64;
        let previous = self.entries.get(&name).map_or(0, |e| e.size);
        if size > self.cap || !self.trim(size.saturating_sub(previous), Some(&name)) {
            return;
        }
        let tmp = self.dir.join(format!(
            ".preview-{}-{}.tmp",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let path = self.dir.join(&name);
        let result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            file.write_all(MAGIC)?;
            file.write_all(&(key.len() as u32).to_le_bytes())?;
            file.write_all(&pixels.width.to_le_bytes())?;
            file.write_all(&pixels.height.to_le_bytes())?;
            file.write_all(&hash(&pixels.rgba).to_le_bytes())?;
            file.write_all(key)?;
            file.write_all(&pixels.rgba)?;
            file.flush()?;
            drop(file);
            fs::rename(&tmp, &path)
        })();
        if result.is_ok() {
            self.forget(&name);
            self.clock = self.clock.saturating_add(1);
            self.bytes = self.bytes.saturating_add(size);
            self.entries.insert(
                name,
                Entry {
                    size,
                    used: self.clock,
                },
            );
        } else {
            let _ = fs::remove_file(tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_budget_corruption_and_restart() {
        let path = std::env::temp_dir().join(format!(
            "ce-preview-test-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        let p = Pixels {
            width: 2,
            height: 1,
            rgba: vec![12; 8],
        };
        let mut cache = DiskCache::open(&path, 75).unwrap();
        cache.put(b"one", &p, (2, 2));
        assert_eq!(cache.get(b"one", (2, 2)), Some(p));
        let p = Pixels {
            width: 2,
            height: 1,
            rgba: vec![34; 8],
        };
        cache.put(b"two", &p, (2, 2));
        assert!(cache.bytes() <= 75);
        drop(cache);
        let mut cache = DiskCache::open(&path, 75).unwrap();
        assert_eq!(cache.get(b"two", (2, 2)), Some(p));
        fs::write(path.join(filename(b"two")), b"corrupt").unwrap();
        assert!(cache.get(b"two", (2, 2)).is_none());
        assert!(!path.join(filename(b"two")).exists());
        fs::write(path.join("unrelated.txt"), b"keep").unwrap();
        cache.put(
            b"three",
            &Pixels {
                width: 2,
                height: 1,
                rgba: vec![2; 8],
            },
            (2, 2),
        );
        assert!(path.join("unrelated.txt").exists());
        fs::remove_dir_all(path).unwrap();
    }
}
