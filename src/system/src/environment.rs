//! XDG directories and session details. The only place that reads environment variables.

use std::env;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Environment {
    pub home: PathBuf,
    pub config_home: PathBuf,
    pub data_home: PathBuf,
    pub cache_home: PathBuf,
    pub state_home: PathBuf,
    /// System wide data directories, most important first.
    pub data_directories: Vec<PathBuf>,
    /// System wide configuration directories, most important first.
    pub config_directories: Vec<PathBuf>,
    /// Directories of `PATH`.
    pub executable_directories: Vec<PathBuf>,
    /// Private folder of the session for sockets.
    pub runtime_directory: Option<PathBuf>,
    /// Names in `XDG_CURRENT_DESKTOP`, e.g. `Hyprland`.
    pub desktops: Vec<String>,
}

impl Environment {
    pub fn from_host() -> Self {
        let home = env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let defaults = Self::for_home(&home);

        let mut data_directories = path_list("XDG_DATA_DIRS").unwrap_or(defaults.data_directories);
        // Flatpak exports are missing from the variable when the session started without them.
        for flatpak_directory in [
            defaults.data_home.join("flatpak/exports/share"),
            PathBuf::from("/var/lib/flatpak/exports/share"),
        ] {
            if !data_directories.contains(&flatpak_directory) {
                data_directories.push(flatpak_directory);
            }
        }

        Self {
            config_home: absolute_path("XDG_CONFIG_HOME").unwrap_or(defaults.config_home),
            data_home: absolute_path("XDG_DATA_HOME").unwrap_or(defaults.data_home),
            cache_home: absolute_path("XDG_CACHE_HOME").unwrap_or(defaults.cache_home),
            state_home: absolute_path("XDG_STATE_HOME").unwrap_or(defaults.state_home),
            data_directories,
            config_directories: path_list("XDG_CONFIG_DIRS").unwrap_or(defaults.config_directories),
            executable_directories: path_list("PATH").unwrap_or(defaults.executable_directories),
            runtime_directory: absolute_path("XDG_RUNTIME_DIR"),
            desktops: env::var("XDG_CURRENT_DESKTOP")
                .map(|names| names.split(':').filter(|name| !name.is_empty()).map(str::to_owned).collect())
                .unwrap_or_default(),
            home,
        }
    }

    /// The defaults of the XDG specification for a home directory.
    pub fn for_home(home: &Path) -> Self {
        Self {
            home: home.to_owned(),
            config_home: home.join(".config"),
            data_home: home.join(".local/share"),
            cache_home: home.join(".cache"),
            state_home: home.join(".local/state"),
            data_directories: vec!["/usr/local/share".into(), "/usr/share".into()],
            config_directories: vec!["/etc/xdg".into()],
            executable_directories: vec!["/usr/local/bin".into(), "/usr/bin".into()],
            runtime_directory: None,
            desktops: Vec::new(),
        }
    }

    pub fn user_applications_directory(&self) -> PathBuf {
        self.data_home.join("applications")
    }

    /// Finds an executable: absolute paths are checked directly, names are searched in `PATH`.
    pub fn find_executable(&self, program: &str) -> Option<PathBuf> {
        if program.contains('/') {
            let path = PathBuf::from(program);
            return (path.is_absolute() && is_executable(&path)).then_some(path);
        }
        self.executable_directories
            .iter()
            .map(|directory| directory.join(program))
            .find(|path| is_executable(path))
    }
}

pub fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata().is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

/// Relative values are invalid by the XDG specification and are ignored.
fn absolute_path(variable: &str) -> Option<PathBuf> {
    env::var_os(variable).map(PathBuf::from).filter(|path| path.is_absolute())
}

fn path_list(variable: &str) -> Option<Vec<PathBuf>> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for path in env::split_paths(&env::var_os(variable)?) {
        if path.is_absolute() && !paths.contains(&path) {
            paths.push(path);
        }
    }
    (!paths.is_empty()).then_some(paths)
}
