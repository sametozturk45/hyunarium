//! Finds the image file for the icon name of an application.

use std::fs;
use std::path::{Path, PathBuf};

use crate::command;
use crate::environment::Environment;

const FALLBACK_THEME: &str = "hicolor";
const WANTED_SIZE: u32 = 64;

/// Knows the folders of the icon theme, so a lookup only has to test a few paths.
#[derive(Debug, Clone)]
pub struct IconFinder {
    /// Folders with application icons, best match first.
    directories: Vec<PathBuf>,
}

impl IconFinder {
    pub fn from_host(environment: &Environment) -> Self {
        let theme_name = command::run("gsettings", &["get", "org.gnome.desktop.interface", "icon-theme"])
            .map(|output| output.trim().trim_matches('\'').to_owned())
            .unwrap_or_default();
        Self::new(environment, &theme_name)
    }

    pub fn new(environment: &Environment, theme_name: &str) -> Self {
        let mut base_directories = vec![environment.data_home.join("icons"), environment.home.join(".icons")];
        base_directories.extend(environment.data_directories.iter().map(|path| path.join("icons")));

        let mut directories = Vec::new();
        for theme in theme_with_parents(&base_directories, theme_name) {
            let mut theme_directories: Vec<(u32, PathBuf)> = Vec::new();
            for base_directory in &base_directories {
                collect_application_directories(&base_directory.join(&theme), &mut theme_directories);
            }
            theme_directories.sort_by_key(|(distance, _)| *distance);
            directories.extend(theme_directories.into_iter().map(|(_, path)| path));
        }
        directories.extend(environment.data_directories.iter().map(|path| path.join("pixmaps")));
        Self { directories }
    }

    /// `icon` is a name or an absolute path, as written in a `.desktop` file.
    pub fn find(&self, icon: &str) -> Option<PathBuf> {
        if icon.starts_with('/') {
            let path = PathBuf::from(icon);
            return (is_supported_image(&path) && path.is_file()).then_some(path);
        }
        if icon.is_empty() || icon.contains('/') {
            return None;
        }
        // Some entries wrongly include the extension.
        let name = icon.strip_suffix(".png").or_else(|| icon.strip_suffix(".svg")).unwrap_or(icon);
        self.directories
            .iter()
            .flat_map(|directory| {
                ["svg", "png"].map(|extension| directory.join(format!("{name}.{extension}")))
            })
            .find(|path| path.is_file())
    }
}

fn is_supported_image(path: &Path) -> bool {
    path.extension().and_then(|extension| extension.to_str()).is_some_and(|extension| {
        ["svg", "png", "jpg", "jpeg", "ico", "webp"].contains(&extension.to_lowercase().as_str())
    })
}

/// The theme, the themes it inherits from and finally the common fallback.
fn theme_with_parents(base_directories: &[PathBuf], theme_name: &str) -> Vec<String> {
    let mut themes: Vec<String> = Vec::new();
    let mut pending = vec![theme_name.to_owned()];
    while let Some(theme) = pending.pop() {
        if theme.is_empty() || theme == FALLBACK_THEME || theme.contains('/') || themes.contains(&theme) {
            continue;
        }
        let index = base_directories
            .iter()
            .find_map(|directory| fs::read_to_string(directory.join(&theme).join("index.theme")).ok());
        if let Some(index) = index {
            let parents = index.lines().find_map(|line| line.strip_prefix("Inherits=")).unwrap_or_default();
            pending.extend(parents.split(',').rev().map(|parent| parent.trim().to_owned()));
            themes.push(theme);
        }
    }
    themes.push(FALLBACK_THEME.to_owned());
    themes
}

/// Themes use `<size>/apps` or `apps/<size>`. The number is the distance to the wanted size.
fn collect_application_directories(theme_directory: &Path, found: &mut Vec<(u32, PathBuf)>) {
    let children = |directory: &Path| -> Vec<PathBuf> {
        fs::read_dir(directory)
            .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
            .unwrap_or_default()
    };
    for directory in children(theme_directory) {
        let name = directory.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name == "apps" {
            found.extend(children(&directory).into_iter().filter_map(|size_directory| {
                let size_name = size_directory.file_name()?.to_string_lossy().into_owned();
                Some((size_distance(&size_name)?, size_directory))
            }));
        } else if let Some(distance) = size_distance(&name) {
            let applications = directory.join("apps");
            if applications.is_dir() {
                found.push((distance, applications));
            }
        }
    }
}

/// `None` for names that are not a size. Too small icons rank behind too large ones.
fn size_distance(directory_name: &str) -> Option<u32> {
    if directory_name == "scalable" {
        return Some(1);
    }
    // `64x64`, `64x64@2x` or `64`.
    let size: u32 = directory_name.split(['x', '@']).next()?.parse().ok()?;
    Some(if size >= WANTED_SIZE { size - WANTED_SIZE } else { 10_000 + WANTED_SIZE - size })
}
