//! Decides which files are customizations and which are only caches.

use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::{BackupItem, BackupPart, Content, InstalledPackages};
use crate::command;
use crate::environment::Environment;
use crate::packages::{self, PackageManagerKind};
use crate::services;

/// Files directly in the home folder.
const HOME_SETTINGS: [&str; 34] = [
    ".Xresources",
    ".bash_aliases",
    ".bash_logout",
    ".bash_profile",
    ".bashrc",
    ".condarc",
    ".editorconfig",
    ".face",
    ".face.icon",
    ".fonts",
    ".gitconfig",
    ".gitignore_global",
    ".gtkrc-2.0",
    ".icons",
    ".inputrc",
    ".mozilla/native-messaging-hosts",
    ".nanorc",
    ".oh-my-zsh/custom",
    ".p10k.zsh",
    ".profile",
    ".themes",
    ".tmux.conf",
    ".vim",
    ".vimrc",
    ".wezterm.lua",
    ".xinitrc",
    ".xprofile",
    ".zlogin",
    ".zprofile",
    ".zshenv",
    ".zshrc",
    ".local/bin",
    "Pictures/Wallpapers",
    "Resimler/Duvar Kağıtları",
];

/// Folders of `~/.local/share` that hold customizations. The others hold data.
const SHARED_SETTINGS: [&str; 29] = [
    "applications",
    "aurorae",
    "backgrounds",
    "cinnamon",
    "color-schemes",
    "desktop-directories",
    "fcitx5",
    "fish",
    "flatpak/overrides",
    "fonts",
    "gnome-shell",
    "gtksourceview-4",
    "gtksourceview-5",
    "icons",
    "kio",
    "konsole",
    "kwin",
    "kxmlgui5",
    "mime",
    "nautilus",
    "nemo",
    "nvim",
    "plasma",
    "rofi",
    "sounds",
    "templates",
    "themes",
    "user-places.xbel",
    "wallpapers",
];

const KEYS: [&str; 6] =
    [".ssh", ".gnupg", ".git-credentials", ".pki", ".local/share/keyrings", ".local/share/kwalletd"];

/// Settings in `/etc` that make sense on another computer as well. The list of disks, the
/// users and everything about starting the computer is left out on purpose: restoring those
/// elsewhere would keep it from starting.
const SYSTEM_SETTINGS: [&str; 40] = [
    "NetworkManager/conf.d",
    "X11/xorg.conf.d",
    "bluetooth/main.conf",
    "conf.d",
    "docker/daemon.json",
    "environment",
    "environment.d",
    "fonts/local.conf",
    "hosts",
    "keyd",
    "lact",
    "locale.conf",
    "locale.gen",
    "makepkg.conf",
    "makepkg.conf.d",
    "modprobe.d",
    "modules-load.d",
    "pacman.conf",
    "paru.conf",
    "pipewire",
    "plymouth/plymouthd.conf",
    "profile.d",
    "samba/smb.conf",
    "sddm.conf",
    "sddm.conf.d",
    "security/limits.conf",
    "security/limits.d",
    "sysctl.d",
    "systemd/journald.conf",
    "systemd/journald.conf.d",
    "systemd/logind.conf",
    "systemd/logind.conf.d",
    "systemd/system",
    "systemd/system.conf",
    "systemd/system.conf.d",
    "systemd/zram-generator.conf",
    "tmpfiles.d",
    "udev/hwdb.d",
    "udev/rules.d",
    "vconsole.conf",
];

/// Which files of an item belong to its part.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Everything,
    /// The settings a user edits inside the profile of a browser-based program.
    ProfileSettings,
    /// Everything else there.
    ProfileData,
    /// Own scripts, without the large programs next to them.
    Scripts,
}

impl Filter {
    fn of(home: &Path, item: &Path, part: BackupPart) -> Self {
        match part {
            BackupPart::Settings if item == Path::new(".local/bin") => Self::Scripts,
            BackupPart::Settings if is_profile(&home.join(item)) => Self::ProfileSettings,
            BackupPart::ApplicationData if is_profile(&home.join(item)) => Self::ProfileData,
            _ => Self::Everything,
        }
    }

    /// `relative` starts below the item and is empty for the item itself.
    fn includes(self, relative: &Path, metadata: &Metadata) -> bool {
        const LARGEST_SCRIPT: u64 = 2 * 1024 * 1024;
        match self {
            Self::Everything => true,
            Self::Scripts => metadata.len() <= LARGEST_SCRIPT,
            Self::ProfileSettings => is_profile_setting(relative, metadata.len()),
            Self::ProfileData => !is_profile_setting(relative, metadata.len()),
        }
    }
}

/// Programs built on Chromium or Firefox keep megabytes of web data next to their settings.
fn is_profile(directory: &Path) -> bool {
    const MARKS: [&str; 7] =
        ["Local State", "Local Storage", "Code Cache", "GPUCache", "Partitions", "Cookies", "profiles.ini"];
    let has_mark = |directory: &Path| MARKS.iter().any(|mark| directory.join(mark).exists());
    // Browsers sit in a folder of their maker.
    has_mark(directory)
        || fs::read_dir(directory)
            .is_ok_and(|children| children.flatten().any(|child| has_mark(&child.path())))
}

fn is_profile_setting(relative: &Path, bytes: u64) -> bool {
    const FOLDERS: [&str; 4] = ["User", "themes", "settings", "snippets"];
    const DATA_FOLDERS: [&str; 4] = ["workspaceStorage", "globalStorage", "History", "sync"];
    const EXTENSIONS: [&str; 6] = ["json", "conf", "ini", "toml", "css", "xml"];
    const PRIVATE_WORDS: [&str; 6] = ["token", "credential", "auth", "cookie", "login", "account"];
    const LARGEST: u64 = 1024 * 1024;
    let names: Vec<&str> = relative.iter().filter_map(|name| name.to_str()).collect();
    if bytes > LARGEST || names.iter().any(|name| DATA_FOLDERS.contains(name)) {
        return false;
    }
    if names.iter().take(2).any(|name| FOLDERS.contains(name)) {
        return true;
    }
    let file_name = names.last().copied().unwrap_or_default().to_lowercase();
    let extension = Path::new(&file_name).extension().and_then(|extension| extension.to_str());
    names.len() <= 2
        && extension.is_some_and(|extension| EXTENSIONS.contains(&extension))
        && !PRIVATE_WORDS.iter().any(|word| file_name.contains(word))
}

/// Folders programs fill again by themselves.
fn is_disposable_folder(name: &str) -> bool {
    const NAMES: [&str; 13] = [
        "blob_storage",
        "crash reports",
        "crashdumps",
        "crashes",
        "crashpad",
        "log",
        "logs",
        "node_modules",
        "sentry",
        "service worker",
        "shared dictionary",
        "temp",
        "tmp",
    ];
    let name = name.to_lowercase();
    name.contains("cache") || NAMES.contains(&name.as_str())
}

/// Everything a backup of this computer could contain.
pub fn collect(environment: &Environment) -> Content {
    let home = &environment.home;
    std::thread::scope(|scope| {
        let items = scope.spawn(|| home_items(home));
        let system = scope.spawn(|| system_files(Path::new("/")));
        let services = scope.spawn(enabled_services);
        let (packages, user_repository_packages) = installed_packages(environment);
        let mut items = items.join().unwrap_or_default();
        items.extend(system.join().unwrap_or_default());
        Content { items, packages, user_repository_packages, services: services.join().unwrap_or_default() }
    })
}

/// Largest first within each part.
fn home_items(home: &Path) -> Vec<BackupItem> {
    let children = |folder: &str| -> Vec<PathBuf> {
        let entries = fs::read_dir(home.join(folder)).into_iter().flatten().flatten();
        entries.map(|entry| Path::new(folder).join(entry.file_name())).collect()
    };
    let mut candidates: Vec<(BackupPart, PathBuf)> = Vec::new();
    for path in children(".config") {
        // Some desktops keep the chosen theme and wallpaper as state instead.
        let state = Path::new(".local/state").join(path.file_name().unwrap_or_default());
        if home.join(&state).exists() {
            candidates.push((BackupPart::Settings, state));
        }
        if is_profile(&home.join(&path)) {
            candidates.push((BackupPart::ApplicationData, path.clone()));
        }
        candidates.push((BackupPart::Settings, path));
    }
    candidates.extend(HOME_SETTINGS.map(|path| (BackupPart::Settings, path.into())));
    let shared = Path::new(".local/share");
    candidates.extend(SHARED_SETTINGS.map(|name| (BackupPart::Settings, shared.join(name))));
    candidates.extend(children(".var/app").into_iter().map(|path| (BackupPart::ApplicationData, path)));
    candidates.extend(KEYS.map(|path| (BackupPart::Keys, path.into())));

    let mut items: Vec<BackupItem> = candidates
        .into_iter()
        .filter_map(|(part, path)| {
            let mut item = BackupItem { part, path, bytes: 0, file_count: 0 };
            let (mut bytes, mut file_count) = (0, 0);
            visit(home, &item, &mut |_, metadata| {
                if !metadata.is_dir() {
                    bytes += metadata.len();
                    file_count += 1;
                }
            });
            (item.bytes, item.file_count) = (bytes, file_count);
            (file_count > 0).then_some(item)
        })
        .collect();
    items.sort_by_key(|item| std::cmp::Reverse(item.bytes));
    items
}

/// Files and folders of an item, relative to the home folder.
pub(super) fn files_of(home: &Path, item: &BackupItem) -> Vec<PathBuf> {
    let mut files = Vec::new();
    visit(home, item, &mut |path, _| files.push(path.to_owned()));
    files
}

fn visit(home: &Path, item: &BackupItem, handle: &mut dyn FnMut(&Path, &Metadata)) {
    let filter = Filter::of(home, &item.path, item.part);
    let mut waiting = vec![item.path.clone()];
    while let Some(path) = waiting.pop() {
        let Ok(metadata) = fs::symlink_metadata(home.join(&path)) else { continue };
        let relative = path.strip_prefix(&item.path).unwrap_or(&path);
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if metadata.is_dir() {
            let is_item = relative.as_os_str().is_empty();
            if !is_item && is_disposable_folder(&name) {
                continue;
            }
            // Selected files create their folders themselves.
            if filter == Filter::Everything {
                handle(&path, &metadata);
            }
            let children = fs::read_dir(home.join(&path)).into_iter().flatten().flatten();
            waiting.extend(children.map(|child| path.join(child.file_name())));
        } else if (metadata.is_file() || metadata.is_symlink())
            // Locks of running programs would keep them from starting elsewhere.
            && !name.starts_with("Singleton")
            && filter.includes(relative, &metadata)
        {
            handle(&path, &metadata);
        }
    }
}

/// Whether a path such as `etc/hosts` is one of the settings that may be restored.
pub fn is_portable_system_file(path: &Path) -> bool {
    path.components().all(|component| matches!(component, Component::Normal(_)))
        && path.strip_prefix("etc").is_ok_and(|path| {
            SYSTEM_SETTINGS.iter().any(|setting| path.starts_with(setting))
                // Belongs to the snapshots of this very disk.
                && path != Path::new("conf.d/snapper")
                // Links there only say which services are enabled, which is saved separately.
                && !path.iter().any(|name| {
                    [".wants", ".requires"].iter().any(|end| name.to_string_lossy().ends_with(end))
                })
        })
}

/// Settings of the system somebody changed or added. Files the user may not read are left out.
pub fn system_files(root: &Path) -> Vec<BackupItem> {
    let unchanged = unchanged_package_files();
    let mut items = Vec::new();
    let mut waiting: Vec<PathBuf> =
        SYSTEM_SETTINGS.iter().map(|setting| Path::new("etc").join(setting)).collect();
    while let Some(path) = waiting.pop() {
        let full_path = root.join(&path);
        let Ok(metadata) = fs::symlink_metadata(&full_path) else { continue };
        if metadata.is_dir() {
            let children = fs::read_dir(&full_path).into_iter().flatten().flatten();
            waiting.extend(children.map(|child| path.join(child.file_name())));
        } else if metadata.is_file()
            && is_portable_system_file(&path)
            && !unchanged.contains(&Path::new("/").join(&path))
            && fs::File::open(&full_path).is_ok()
        {
            items.push(BackupItem { part: BackupPart::System, path, bytes: metadata.len(), file_count: 1 });
        }
    }
    items.sort_by(|left, right| left.path.cmp(&right.path));
    items
}

/// Files in `/etc` that are exactly as their package installed them. Only pacman can say it
/// quickly; elsewhere all of the settings are saved.
fn unchanged_package_files() -> HashSet<PathBuf> {
    if !command::is_installed("pacman") {
        return HashSet::new();
    }
    let owned = command::run("pacman", &["-Qlq"]).unwrap_or_default();
    let details = command::run("pacman", &["-Qii"]).unwrap_or_default();
    let changed = parse_changed_files(&details);
    owned
        .lines()
        .filter(|path| path.starts_with("/etc/"))
        .map(PathBuf::from)
        .filter(|path| !changed.contains(path))
        .collect()
}

/// Lines such as `Backup Files    : /etc/hosts [modified]`.
fn parse_changed_files(details: &str) -> HashSet<PathBuf> {
    details
        .lines()
        .filter_map(|line| line.trim_end().strip_suffix(" [modified]"))
        .filter_map(|line| line.find("/etc/").map(|start| PathBuf::from(&line[start..])))
        .collect()
}

fn installed_packages(environment: &Environment) -> (Vec<InstalledPackages>, Vec<String>) {
    let mut foreign: Vec<String> = Vec::new();
    let mut all = Vec::new();
    for manager in packages::detect(environment) {
        let installed = manager.installed().unwrap_or_default();
        let mut names: Vec<String> =
            installed.into_iter().filter(|package| package.is_explicit).map(|package| package.name).collect();
        names.sort();
        if manager.kind() == PackageManagerKind::Pacman {
            // Fails when there are none.
            let output = command::run_lenient("pacman", &["-Qqem"]).unwrap_or_default();
            foreign = output.lines().map(str::to_owned).collect();
            names.retain(|name| !foreign.contains(name));
        }
        if !names.is_empty() {
            all.push(InstalledPackages { kind: manager.kind(), names });
        }
    }
    (all, foreign)
}

/// Units the computer starts. Those of the user are links in `~/.config` and saved with it.
pub(super) fn enabled_services() -> Vec<String> {
    let output = command::run(
        "systemctl",
        &["list-unit-files", "--type=service,timer,socket,path", "--state=enabled", "--output=json"],
    );
    let units: Vec<Value> = output.ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    units
        .iter()
        .filter_map(|unit| unit["unit_file"].as_str())
        // Templates need a name that is not part of the list.
        .filter(|name| !name.contains("@."))
        .filter(|name| !services::is_essential(name.trim_end_matches(".service")))
        .map(str::to_owned)
        .collect()
}
