//! Games and tools installed through Steam, read from the files Steam keeps.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::environment::Environment;
use crate::icons::IconFinder;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SteamApplication {
    pub id: String,
    pub name: String,
    /// Folder with the game files; `None` for programs the user only added to the library.
    pub install_directory: Option<PathBuf>,
    pub installed_bytes: u64,
    pub icon: Option<PathBuf>,
}

impl SteamApplication {
    /// Runtimes and Proton versions Steam installs by itself.
    /// Programs the user added to Steam; Steam can start but not uninstall them.
    pub fn is_shortcut(&self) -> bool {
        is_shortcut_number(&self.id)
    }

    pub fn is_tool(&self) -> bool {
        ["Proton ", "Steam Linux Runtime", "Steamworks Common"]
            .iter()
            .any(|prefix| self.name.starts_with(prefix))
    }
}

/// The folders Steam itself may be installed in: from a package or as flatpak.
pub fn installations(environment: &Environment) -> Vec<PathBuf> {
    [
        environment.data_home.join("Steam"),
        environment.home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
    .into_iter()
    .filter(|path| path.join("steamapps").is_dir())
    .collect()
}

/// The `steamapps` folders of all libraries, also those on other disks.
pub fn libraries(environment: &Environment) -> Vec<PathBuf> {
    let mut libraries: Vec<PathBuf> = Vec::new();
    for installation in installations(environment) {
        let own_library = installation.join("steamapps");
        let list = fs::read_to_string(own_library.join("libraryfolders.vdf")).unwrap_or_default();
        let others = parse_library_paths(&list).into_iter().map(|path| path.join("steamapps"));
        for library in std::iter::once(own_library).chain(others) {
            if library.is_dir() && !libraries.contains(&library) {
                libraries.push(library);
            }
        }
    }
    libraries
}

/// Everything in the library that is installed, plus programs the user added by hand.
pub fn applications(environment: &Environment, icons: &IconFinder) -> Vec<SteamApplication> {
    let installations = installations(environment);
    let mut applications: Vec<SteamApplication> = Vec::new();
    for library in libraries(environment) {
        for path in children(&library) {
            let is_manifest = path.extension().is_some_and(|extension| extension == "acf");
            let Some(manifest) = is_manifest.then(|| fs::read_to_string(&path).ok()).flatten() else {
                continue;
            };
            let Some(mut application) = parse_manifest(&manifest, &library) else { continue };
            application.icon = find_icon(&installations, icons, &application.id);
            applications.push(application);
        }
    }
    for installation in &installations {
        for user_directory in children(&installation.join("userdata")) {
            let shortcuts = fs::read(user_directory.join("config/shortcuts.vdf")).unwrap_or_default();
            applications.extend(parse_shortcuts(&shortcuts).into_iter().map(|(id, name)| SteamApplication {
                icon: find_icon(&installations, icons, &id),
                id,
                name,
                ..SteamApplication::default()
            }));
        }
    }
    applications.sort_by(|left, right| left.id.cmp(&right.id));
    applications.dedup_by(|left, right| left.id == right.id);
    applications
}

/// Folders of games Steam no longer knows; uninstalling leaves mods and settings behind.
pub fn abandoned_game_folders(environment: &Environment) -> Vec<PathBuf> {
    const SHARED: [&str; 2] = ["Steam Controller Configs", "Steamworks Shared"];
    let mut abandoned = Vec::new();
    for library in libraries(environment) {
        let known: Vec<PathBuf> = children(&library)
            .iter()
            .filter(|path| path.extension().is_some_and(|extension| extension == "acf"))
            .filter_map(|path| parse_manifest(&fs::read_to_string(path).ok()?, &library)?.install_directory)
            .collect();
        // Without a single manifest the library is being moved or was not read correctly.
        if known.is_empty() {
            continue;
        }
        abandoned.extend(
            children(&library.join("common"))
                .into_iter()
                .filter(|path| path.is_dir() && !path.is_symlink() && !known.contains(path))
                .filter(|path| !SHARED.contains(&&*path.file_name().unwrap_or_default().to_string_lossy())),
        );
    }
    abandoned
}

fn parse_library_paths(text: &str) -> Vec<PathBuf> {
    key_values(text).filter(|(key, _)| *key == "path").map(|(_, value)| PathBuf::from(value)).collect()
}

/// Reads an `appmanifest_<id>.acf`.
pub fn parse_manifest(text: &str, library: &Path) -> Option<SteamApplication> {
    // The first occurrence counts; nested blocks repeat some of the names.
    let mut values: HashMap<String, &str> = HashMap::new();
    for (key, value) in key_values(text) {
        values.entry(key.to_lowercase()).or_insert(value);
    }
    let directory_name = values.get("installdir").filter(|name| !name.is_empty())?;
    Some(SteamApplication {
        id: (*values.get("appid")?).to_owned(),
        name: (*values.get("name")?).to_owned(),
        install_directory: Some(library.join("common").join(directory_name)),
        installed_bytes: values.get("sizeondisk").and_then(|bytes| bytes.parse().ok()).unwrap_or(0),
        icon: None,
    })
}

/// Lines of the form `"key" "value"`.
fn key_values(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.lines().filter_map(|line| {
        let mut words = line.split('"').skip(1).step_by(2);
        Some((words.next()?, words.next()?))
    })
}

/// Steam gives its own applications numbers below this one.
const FIRST_SHORTCUT_NUMBER: u64 = 1 << 31;

pub fn is_shortcut_number(id: &str) -> bool {
    id.parse::<u64>().is_ok_and(|number| number >= FIRST_SHORTCUT_NUMBER)
}

/// The address that starts an application. Shortcuts need a longer number than the one of their folder.
pub fn start_address(id: &str) -> String {
    const SHORTCUT_KIND: u64 = 0x0200_0000;
    match id.parse::<u64>() {
        Ok(number) if is_shortcut_number(id) && number <= u64::from(u32::MAX) => {
            format!("steam://rungameid/{}", number << 32 | SHORTCUT_KIND)
        }
        _ => format!("steam://rungameid/{id}"),
    }
}

/// Number and name of the programs in the binary file `shortcuts.vdf`.
pub fn parse_shortcuts(bytes: &[u8]) -> Vec<(String, String)> {
    /// Marks a 32 bit number / a text, followed by the name of the field.
    const NUMBER: u8 = 2;
    const TEXT: u8 = 1;
    let position_after = |bytes: &[u8], kind: u8, name: &str| {
        let length = name.len() + 2;
        bytes
            .windows(length)
            .position(|window| {
                window[0] == kind
                    && window[length - 1] == 0
                    && window[1..length - 1].eq_ignore_ascii_case(name.as_bytes())
            })
            .map(|start| start + length)
    };
    let mut shortcuts = Vec::new();
    let mut rest = bytes;
    while let Some(start) = position_after(rest, NUMBER, "appid") {
        rest = &rest[start..];
        let Some((number, after_number)) = rest.split_first_chunk::<4>() else { break };
        let Some(start) = position_after(after_number, TEXT, "appname") else { break };
        rest = &after_number[start..];
        let name = rest.split(|byte| *byte == 0).next().unwrap_or_default();
        shortcuts.push((u32::from_le_bytes(*number).to_string(), String::from_utf8_lossy(name).into_owned()));
    }
    shortcuts
}

/// Steam installs icons for games with a menu entry; for others it keeps a small picture.
fn find_icon(installations: &[PathBuf], icons: &IconFinder, id: &str) -> Option<PathBuf> {
    /// The picture is named by its SHA-1 sum, unlike banners and logos next to it.
    const HASH_LENGTH: usize = 40;
    icons.find(&format!("steam_icon_{id}")).or_else(|| {
        installations.iter().flat_map(|path| children(&path.join("appcache/librarycache").join(id))).find(
            |path| {
                path.extension().is_some_and(|extension| extension == "jpg")
                    && path.file_stem().is_some_and(|stem| stem.len() == HASH_LENGTH)
            },
        )
    })
}

fn children(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}
