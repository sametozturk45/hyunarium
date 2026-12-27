//! Helpers shared by the tests.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use hyunarium_system::Environment;

/// A temporary home directory that is deleted at the end of the test.
pub struct TemporaryHome {
    pub path: PathBuf,
}

impl TemporaryHome {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        static NEXT_NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("hyunarium-test-{}-{number}", std::process::id()));
        fs::create_dir_all(&path).expect("temporary home");
        Self { path: path.canonicalize().expect("temporary home") }
    }

    /// An environment that only sees this folder (and `/usr/bin` for programs).
    pub fn environment(&self) -> Environment {
        Environment {
            data_directories: vec![self.path.join("system/share")],
            config_directories: vec![self.path.join("system/xdg")],
            executable_directories: vec!["/usr/bin".into()],
            ..Environment::for_home(&self.path)
        }
    }

    pub fn write(&self, relative_path: &str, content: &str) -> PathBuf {
        let path = self.path.join(relative_path);
        fs::create_dir_all(path.parent().expect("parent")).expect("folder");
        fs::write(&path, content).expect("file");
        path
    }
}

impl Drop for TemporaryHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).expect("readable file")
}
