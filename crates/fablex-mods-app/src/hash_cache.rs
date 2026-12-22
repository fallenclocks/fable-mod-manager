//! Remembers SHA-256 digests between library scans so unchanged files are not read again.
//!
//! A digest is reused only while the file's path, size and last-write time (100 ns steps on NTFS)
//! are all the same as when it was hashed.
//!
//! # Limits
//!
//! This is a speed-up for the repeating background scan, not a tamper check. A program that
//! rewrites a file with the same length and then puts the old last-write time back is not noticed
//! by a cached lookup. Everything the player asks for explicitly therefore reads the files again:
//! **Refresh** and **Run Security Audit** use [`HashMode::Rehash`], and recording or verifying the
//! integrity baseline and acknowledging a game update never use the cache at all.
//!
//! Digests are not remembered for files written within the last few seconds, because a second
//! write could then land on the same timestamp (FAT and exFAT only store two-second steps), nor
//! for files that changed while they were being read.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use crate::updater::sha256_file_hex_until;

/// A file written this recently may change again without its last-write time moving.
const SETTLE_TIME: Duration = Duration::from_secs(3);

/// Asks a running scan to stop early. Clones share the same flag.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    /// Asks the scan holding this flag to stop.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the scan should stop.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Whether a scan may reuse remembered digests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HashMode {
    /// Reuse the digest of a file whose size and last-write time did not change.
    #[default]
    Cached,
    /// Read every file again and remember the new digests.
    Rehash,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
}

impl Stamp {
    fn of(path: &Path) -> io::Result<Self> {
        let meta = fs::metadata(path)?;
        Ok(Self {
            size: meta.len(),
            modified: meta.modified()?,
        })
    }

    fn is_settled(&self) -> bool {
        let now = SystemTime::now();
        let distance = now
            .duration_since(self.modified)
            .unwrap_or_else(|future| future.duration());
        distance >= SETTLE_TIME
    }
}

/// Digests shared by every scan of the running app.
#[derive(Debug, Default)]
pub struct HashCache {
    entries: Mutex<HashMap<PathBuf, (Stamp, String)>>,
}

impl HashCache {
    /// Starts one scan's use of the cache.
    #[must_use]
    pub fn session<'a>(&'a self, mode: HashMode, cancel: &'a CancelFlag) -> HashSession<'a> {
        HashSession {
            cache: self,
            mode,
            cancel,
            seen: HashSet::new(),
            files_read: 0,
        }
    }

    /// Number of remembered digests.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Whether no digest is remembered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    // A panicking scan cannot leave a half-written entry behind, so a poisoned lock is still good.
    fn lock(&self) -> MutexGuard<'_, HashMap<PathBuf, (Stamp, String)>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// One scan's view of a [`HashCache`].
#[derive(Debug)]
pub struct HashSession<'a> {
    cache: &'a HashCache,
    mode: HashMode,
    cancel: &'a CancelFlag,
    seen: HashSet<PathBuf>,
    files_read: usize,
}

impl HashSession<'_> {
    /// Lowercase SHA-256 of `path`, read from disk only when the remembered digest cannot be used.
    ///
    /// # Errors
    ///
    /// Returns the read error, or [`io::ErrorKind::Interrupted`] when the scan was cancelled.
    pub fn sha256_hex(&mut self, path: &Path) -> io::Result<String> {
        let before = Stamp::of(path)?;
        self.seen.insert(path.to_path_buf());
        if self.mode == HashMode::Cached {
            if let Some((stamp, digest)) = self.cache.lock().get(path) {
                if *stamp == before {
                    return Ok(digest.clone());
                }
            }
        }
        self.files_read += 1;
        let digest = sha256_file_hex_until(path, &|| self.cancel.is_cancelled())?;
        let unchanged = Stamp::of(path).is_ok_and(|after| after == before);
        if unchanged && before.is_settled() {
            self.cache
                .lock()
                .insert(path.to_path_buf(), (before, digest.clone()));
        } else {
            self.cache.lock().remove(path);
        }
        Ok(digest)
    }

    /// Files this scan had to read in full.
    #[must_use]
    pub fn files_read(&self) -> usize {
        self.files_read
    }

    /// Ends a complete scan by forgetting every file it did not come across, so files that were
    /// deleted or belong to another library folder do not pile up. Drop the session instead when
    /// the scan stopped early.
    pub fn finish(self) {
        self.cache
            .lock()
            .retain(|path, _| self.seen.contains(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use tempfile::TempDir;

    fn write_dated(path: &Path, body: &[u8], modified: SystemTime) {
        fs::write(path, body).unwrap();
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    }

    fn hour_ago() -> SystemTime {
        SystemTime::now() - Duration::from_secs(3600)
    }

    /// Hashes `path` in a new session; returns the digest and how many files were read.
    fn hash(cache: &HashCache, mode: HashMode, path: &Path) -> (String, usize) {
        let cancel = CancelFlag::default();
        let mut session = cache.session(mode, &cancel);
        let digest = session.sha256_hex(path).unwrap();
        (digest, session.files_read())
    }

    #[test]
    fn unchanged_file_is_read_once_and_changes_are_noticed() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("a.dll");
        let date = hour_ago();
        let cache = HashCache::default();

        write_dated(&file, b"one", date);
        let (first, read) = hash(&cache, HashMode::Cached, &file);
        assert_eq!(read, 1);
        assert_eq!(hash(&cache, HashMode::Cached, &file), (first.clone(), 0));

        // Same length, new date.
        write_dated(&file, b"two", date + Duration::from_secs(1));
        let (second, read) = hash(&cache, HashMode::Cached, &file);
        assert_eq!(read, 1);
        assert_ne!(first, second);

        // Same date, new length.
        write_dated(&file, b"three", date + Duration::from_secs(1));
        let (third, read) = hash(&cache, HashMode::Cached, &file);
        assert_eq!(read, 1);
        assert_ne!(second, third);
    }

    #[test]
    fn rehash_sees_a_change_that_kept_size_and_date() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("a.dll");
        let date = hour_ago();
        let cache = HashCache::default();
        write_dated(&file, b"good", date);
        let (good, _) = hash(&cache, HashMode::Cached, &file);

        write_dated(&file, b"evil", date);
        // The documented limit of a cached lookup.
        assert_eq!(hash(&cache, HashMode::Cached, &file), (good.clone(), 0));

        let (evil, read) = hash(&cache, HashMode::Rehash, &file);
        assert_eq!(read, 1);
        assert_ne!(good, evil);
        assert_eq!(hash(&cache, HashMode::Cached, &file), (evil, 0));
    }

    #[test]
    fn recently_written_files_are_not_remembered() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("a.dll");
        let cache = HashCache::default();
        write_dated(&file, b"one", SystemTime::now());
        hash(&cache, HashMode::Cached, &file);
        assert!(cache.is_empty());
    }

    #[test]
    fn finishing_a_scan_forgets_files_it_did_not_see() {
        let tmp = TempDir::new().unwrap();
        let (a, b) = (tmp.path().join("a.dll"), tmp.path().join("b.dll"));
        write_dated(&a, b"a", hour_ago());
        write_dated(&b, b"b", hour_ago());
        let cache = HashCache::default();
        hash(&cache, HashMode::Cached, &a);
        hash(&cache, HashMode::Cached, &b);
        assert_eq!(cache.len(), 2);

        fs::remove_file(&b).unwrap();
        let cancel = CancelFlag::default();
        let mut session = cache.session(HashMode::Cached, &cancel);
        session.sha256_hex(&a).unwrap();
        assert!(session.sha256_hex(&b).is_err());
        session.finish();
        assert_eq!(cache.len(), 1);
        assert_eq!(hash(&cache, HashMode::Cached, &a).1, 0);
    }

    #[test]
    fn cancelled_hash_stops_and_is_not_remembered() {
        let tmp = TempDir::new().unwrap();
        let file = tmp.path().join("a.dll");
        write_dated(&file, b"one", hour_ago());
        let cache = HashCache::default();
        let cancel = CancelFlag::default();
        cancel.cancel();
        let err = cache
            .session(HashMode::Cached, &cancel)
            .sha256_hex(&file)
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Interrupted);
        assert!(cache.is_empty());
    }
}
