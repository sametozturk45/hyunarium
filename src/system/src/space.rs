//! Where the space on a disk went: a tree of folders with their sizes.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::identity::is_protected_name;
use crate::trash;

/// Smaller files are only counted, which keeps the tree of a whole disk small.
const LISTED_FILE_BYTES: u64 = 1024 * 1024;
/// `st_blocks` is always counted in units of 512 bytes.
const BLOCK_BYTES: u64 = 512;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    pub name: String,
    /// Space on disk of everything inside.
    pub bytes: u64,
    pub file_count: u64,
    /// Largest first.
    pub folders: Vec<Folder>,
    /// Files worth mentioning, largest first.
    pub files: Vec<File>,
    /// Something inside belongs to another user, so the size is too small.
    pub is_incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub bytes: u64,
}

impl Folder {
    /// The folder below this one that `names` lead to.
    pub fn descend<'a>(&'a self, names: &[String]) -> Option<&'a Folder> {
        names.iter().try_fold(self, |folder, name| folder.folders.iter().find(|child| child.name == *name))
    }

    /// The largest files of the whole tree, with their paths relative to this folder.
    pub fn largest_files(&self, count: usize) -> Vec<(PathBuf, u64)> {
        let mut found = Vec::new();
        let mut pending = vec![(PathBuf::new(), self)];
        while let Some((path, folder)) = pending.pop() {
            found.extend(folder.files.iter().map(|file| (path.join(&file.name), file.bytes)));
            pending.extend(folder.folders.iter().map(|child| (path.join(&child.name), child)));
        }
        found.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
        found.truncate(count);
        found
    }

    /// Takes something out of the tree after it was deleted, without measuring again.
    pub fn remove(&mut self, relative_path: &Path) -> Option<u64> {
        let mut names = relative_path.components();
        let name = names.next()?.as_os_str().to_string_lossy().into_owned();
        let rest = names.as_path();
        let bytes = if rest.as_os_str().is_empty() {
            if let Some(index) = self.folders.iter().position(|folder| folder.name == name) {
                self.folders.remove(index).bytes
            } else {
                let index = self.files.iter().position(|file| file.name == name)?;
                self.files.remove(index).bytes
            }
        } else {
            self.folders.iter_mut().find(|folder| folder.name == name)?.remove(rest)?
        };
        self.bytes = self.bytes.saturating_sub(bytes);
        self.folders.sort_by_key(|folder| std::cmp::Reverse(folder.bytes));
        Some(bytes)
    }
}

/// Lets the interface follow and stop a measurement.
#[derive(Debug, Default)]
pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub is_cancelled: AtomicBool,
}

struct Scanner<'a> {
    device: u64,
    progress: &'a Progress,
    /// Files with several names count once.
    known_links: Mutex<HashSet<u64>>,
    free_threads: AtomicUsize,
}

/// Measures a folder. Other file systems below it are not entered, links are not followed.
pub fn scan(root: &Path, progress: &Progress) -> Result<Folder> {
    const MAXIMUM_THREADS: usize = 8;
    let metadata = fs::symlink_metadata(root).map_err(|error| Error::io(root, &error))?;
    let available = std::thread::available_parallelism().map_or(4, usize::from);
    let scanner = Scanner {
        device: metadata.dev(),
        progress,
        known_links: Mutex::default(),
        free_threads: AtomicUsize::new(available.min(MAXIMUM_THREADS)),
    };
    Ok(scanner.folder(root, root.to_string_lossy().into_owned()))
}

impl Scanner<'_> {
    fn folder(&self, path: &Path, name: String) -> Folder {
        let mut folder = Folder { name, ..Folder::default() };
        if self.progress.is_cancelled.load(Ordering::Relaxed) {
            return folder;
        }
        let Ok(children) = fs::read_dir(path) else {
            folder.is_incomplete = true;
            return folder;
        };
        let mut directories = Vec::new();
        for child in children.flatten() {
            // Does not follow links.
            let Ok(metadata) = child.metadata() else { continue };
            let name = child.file_name().to_string_lossy().into_owned();
            let bytes = metadata.blocks() * BLOCK_BYTES;
            if metadata.is_dir() {
                if metadata.dev() == self.device {
                    folder.bytes += bytes;
                    directories.push((child.path(), name));
                }
                continue;
            }
            let is_known = metadata.nlink() > 1
                && !self.known_links.lock().unwrap_or_else(PoisonError::into_inner).insert(metadata.ino());
            if is_known {
                continue;
            }
            folder.bytes += bytes;
            folder.file_count += 1;
            self.progress.files.fetch_add(1, Ordering::Relaxed);
            self.progress.bytes.fetch_add(bytes, Ordering::Relaxed);
            if bytes >= LISTED_FILE_BYTES {
                folder.files.push(File { name, bytes });
            }
        }

        folder.folders = std::thread::scope(|scope| {
            let tasks: Vec<_> = directories
                .into_iter()
                .map(|(path, name)| {
                    if self.take_thread() {
                        Err(scope.spawn(move || {
                            let folder = self.folder(&path, name);
                            self.free_threads.fetch_add(1, Ordering::Relaxed);
                            folder
                        }))
                    } else {
                        Ok(self.folder(&path, name))
                    }
                })
                .collect();
            tasks
                .into_iter()
                .map(|task| task.unwrap_or_else(|thread| thread.join().unwrap_or_default()))
                .collect()
        });
        folder.bytes += folder.folders.iter().map(|child| child.bytes).sum::<u64>();
        folder.file_count += folder.folders.iter().map(|child| child.file_count).sum::<u64>();
        folder.is_incomplete = folder.folders.iter().any(|child| child.is_incomplete);
        folder.folders.sort_by_key(|child| std::cmp::Reverse(child.bytes));
        folder.files.sort_by_key(|file| std::cmp::Reverse(file.bytes));
        folder
    }

    fn take_thread(&self) -> bool {
        let mut free = self.free_threads.load(Ordering::Relaxed);
        while free > 0 {
            let taken =
                self.free_threads.compare_exchange_weak(free, free - 1, Ordering::Relaxed, Ordering::Relaxed);
            match taken {
                Ok(_) => return true,
                Err(current) => free = current,
            }
        }
        false
    }
}

/// Moves a file or folder the user picked to the trash.
pub fn move_to_trash(environment: &Environment, path: &Path) -> Result<()> {
    ensure_removable(environment, path)?;
    trash::move_checked_path_to_trash(environment, path)
}

/// Unlike the automatic cleanup the user has seen this very path, so own files anywhere in
/// the home directory qualify. Settings of the system and the folders themselves do not.
pub fn ensure_removable(environment: &Environment, path: &Path) -> Result<()> {
    let refuse = || Err(Error::Refused(Refusal::ProtectedPath(path.to_owned())));
    let is_normalized =
        path.components().all(|component| matches!(component, Component::RootDir | Component::Normal(_)));
    let Ok(relative) = path.strip_prefix(&environment.home) else { return refuse() };
    let names: Vec<String> =
        relative.components().map(|name| name.as_os_str().to_string_lossy().into_owned()).collect();
    if !is_normalized || names.is_empty() {
        return refuse();
    }
    if names[0].starts_with('.') {
        return trash::ensure_deletable(environment, path);
    }
    // `~/Documents` itself stays, what is inside may go.
    if names.len() == 1 && (path.is_dir() || is_protected_name(&names[0])) {
        return refuse();
    }
    let real_parent = path.parent().and_then(|parent| fs::canonicalize(parent).ok());
    let real_home = fs::canonicalize(&environment.home).ok();
    let expected = real_home.map(|home| match relative.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => home.join(parent),
        _ => home,
    });
    // A link on the way would lead somewhere else.
    if real_parent.is_none() || real_parent != expected { refuse() } else { Ok(()) }
}
