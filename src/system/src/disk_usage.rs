//! Sizes of files and folders on disk.

use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// `st_blocks` is always counted in units of 512 bytes.
const BLOCK_BYTES: u64 = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiskUsage {
    /// Space actually used on disk.
    pub bytes: u64,
    /// Newest modification inside the tree, in seconds since the epoch.
    pub newest_change: u64,
}

impl DiskUsage {
    /// Measures a file or a whole folder. Symbolic links are never followed, other file
    /// systems are not entered and unreadable folders are skipped.
    pub fn of(path: &Path) -> Self {
        let mut usage = Self::default();
        let Ok(root_metadata) = fs::symlink_metadata(path) else { return usage };
        usage.add(&root_metadata);
        if !root_metadata.is_dir() {
            return usage;
        }

        let mut pending = vec![path.to_owned()];
        while let Some(directory) = pending.pop() {
            let Ok(children) = fs::read_dir(&directory) else { continue };
            for child in children.flatten() {
                // `DirEntry::metadata` does not follow symbolic links.
                let Ok(metadata) = child.metadata() else { continue };
                if metadata.dev() != root_metadata.dev() {
                    continue;
                }
                usage.add(&metadata);
                if metadata.is_dir() {
                    pending.push(child.path());
                }
            }
        }
        usage
    }

    /// Measures many folders at once and answers in the same order. They easily hold
    /// hundreds of thousands of files.
    pub fn of_all(paths: &[PathBuf]) -> Vec<Self> {
        const MAXIMUM_THREADS: usize = 8;
        let next_index = AtomicUsize::new(0);
        let measured = Mutex::new(vec![Self::default(); paths.len()]);
        let available = std::thread::available_parallelism().map_or(4, usize::from);
        std::thread::scope(|scope| {
            for _ in 0..available.min(MAXIMUM_THREADS).min(paths.len()) {
                scope.spawn(|| {
                    loop {
                        let index = next_index.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(index) else { break };
                        let usage = Self::of(path);
                        measured.lock().unwrap_or_else(PoisonError::into_inner)[index] = usage;
                    }
                });
            }
        });
        measured.into_inner().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn age_in_days(&self) -> u64 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
        now.saturating_sub(self.newest_change) / (24 * 60 * 60)
    }

    fn add(&mut self, metadata: &Metadata) {
        self.bytes += metadata.blocks() * BLOCK_BYTES;
        self.newest_change = self.newest_change.max(u64::try_from(metadata.mtime()).unwrap_or(0));
    }
}
