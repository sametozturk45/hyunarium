//! Wine installations: every prefix (a private Windows folder structure) and the Wine and
//! Proton versions that run them, wherever Steam, Lutris, Bottles or a script put them.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::applications::{Catalog, Software};
use crate::disk_usage::DiskUsage;
use crate::environment::{Environment, is_executable};
use crate::error::{Error, Refusal, Result};
use crate::identity::normalize;
use crate::steam::{self, SteamApplication};
use crate::trash;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrefixOwner {
    Steam {
        application_id: String,
        /// `false` when the game was uninstalled and only its prefix is left.
        is_installed: bool,
    },
    Lutris,
    Bottles,
    Heroic,
    /// `~/.wine`, which every Windows program without an own prefix shares.
    Default,
    /// Made by a script or another launcher.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinePrefix {
    /// The folder that is opened and deleted.
    pub path: PathBuf,
    pub name: String,
    pub owner: PrefixOwner,
    pub icon: Option<PathBuf>,
    /// Wine or Proton version that last used it.
    pub runner: Option<String>,
    /// Folder of that version, when the prefix names it.
    pub runner_path: Option<PathBuf>,
    /// Script in the game folder that starts the game.
    pub launch_script: Option<PathBuf>,
    /// Windows programs installed inside, without runtimes and parts of Wine.
    pub programs: Vec<String>,
    pub bytes: u64,
    /// Game files outside of the prefix that belong to it.
    pub game_folder: Option<GameFolder>,
    /// Wine writes its registry when the last program ends.
    pub last_used: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameFolder {
    pub path: PathBuf,
    /// Without the prefix, when that is inside.
    pub bytes: u64,
}

impl WineInstallations {
    /// Space of all prefixes with their games, and of all versions. Prefixes may share a
    /// game folder.
    pub fn total_bytes(&self) -> u64 {
        let mut folders = HashSet::new();
        let games = self.prefixes.iter().filter_map(|prefix| prefix.game_folder.as_ref());
        let games: u64 = games.filter(|folder| folders.insert(&folder.path)).map(|folder| folder.bytes).sum();
        let prefixes: u64 = self.prefixes.iter().map(|prefix| prefix.bytes).sum();
        games + prefixes + self.runners.iter().map(|runner| runner.bytes).sum::<u64>()
    }
}

impl WinePrefix {
    /// A program the user added to Steam.
    pub fn is_steam_shortcut(&self) -> bool {
        match &self.owner {
            PrefixOwner::Steam { application_id, .. } => steam::is_shortcut_number(application_id),
            _ => false,
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.bytes + self.game_folder.as_ref().map_or(0, |folder| folder.bytes)
    }
}

/// A version of Wine or Proton.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WineRunner {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Names of the prefixes that last ran with it.
    pub used_by: Vec<String>,
    /// Installed and removed by Steam, not by deleting its folder.
    pub is_managed_by_steam: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WineInstallations {
    /// Largest first.
    pub prefixes: Vec<WinePrefix>,
    pub runners: Vec<WineRunner>,
}

/// Folder names that say nothing about the program.
const GENERIC_FOLDER_NAMES: [&str; 9] =
    ["pfx", "pfx2", "prefix", "prefixes", "wineprefix", "wine", ".wine", "compatdata", "default"];

/// Less than this beside a prefix are log files, not a game.
const MINIMUM_GAME_BYTES: u64 = 1024 * 1024;

/// Finds and measures everything. Takes seconds with many large prefixes.
pub fn scan(environment: &Environment, catalog: &Catalog) -> WineInstallations {
    let mut prefixes: Vec<WinePrefix> = find_prefix_directories(environment)
        .iter()
        .map(|directory| describe_prefix(environment, catalog, directory))
        .collect();
    distinguish_equal_names(&mut prefixes);
    let mut runners = find_runners(environment, &catalog.steam);
    for runner in &mut runners {
        runner.used_by = prefixes
            .iter()
            .filter(|prefix| uses_runner(prefix, runner))
            .map(|prefix| prefix.name.clone())
            .collect();
    }

    let mut paths: Vec<PathBuf> = prefixes.iter().map(|prefix| prefix.path.clone()).collect();
    paths.extend(runners.iter().map(|runner| runner.path.clone()));
    paths.extend(prefixes.iter().filter_map(|prefix| Some(prefix.game_folder.as_ref()?.path.clone())));
    let sizes = DiskUsage::of_all(&paths);
    let size_of = |path: &Path| {
        paths.iter().position(|measured| measured == path).map_or(0, |index| sizes[index].bytes)
    };
    let nested_sizes: Vec<(PathBuf, u64)> =
        prefixes.iter().map(|prefix| (prefix.path.clone(), size_of(&prefix.path))).collect();
    for prefix in &mut prefixes {
        prefix.bytes = size_of(&prefix.path);
        if let Some(folder) = &mut prefix.game_folder {
            // Two prefixes may share one game folder.
            let nested: u64 = nested_sizes
                .iter()
                .filter(|(path, _)| path.starts_with(&folder.path))
                .map(|(_, bytes)| bytes)
                .sum();
            folder.bytes = size_of(&folder.path).saturating_sub(nested);
        }
        prefix.game_folder.take_if(|folder| folder.bytes < MINIMUM_GAME_BYTES);
    }
    for runner in &mut runners {
        runner.bytes = size_of(&runner.path);
    }
    prefixes.sort_by_key(|prefix| std::cmp::Reverse(prefix.total_bytes()));
    runners.sort_by_key(|runner| std::cmp::Reverse(runner.bytes));
    WineInstallations { prefixes, runners }
}

/// Folders with a Windows registry and a C: drive below the home directory and the Steam
/// libraries.
pub fn find_prefix_directories(environment: &Environment) -> Vec<PathBuf> {
    const MAXIMUM_DEPTH: usize = 9;
    /// Never contain prefixes, but many folders. `default_pfx` is the template of Proton.
    const SKIPPED: [&str; 9] = [
        ".cache",
        ".cargo",
        ".git",
        ".rustup",
        "Trash",
        "default_pfx",
        "node_modules",
        "shadercache",
        "target",
    ];
    let mut found = Vec::new();
    let mut pending: Vec<(PathBuf, usize)> = vec![(environment.home.clone(), 0)];
    pending.extend(
        steam::libraries(environment)
            .into_iter()
            .filter(|library| !library.starts_with(&environment.home))
            .map(|library| (library.join("compatdata"), 0)),
    );
    while let Some((directory, depth)) = pending.pop() {
        if is_prefix(&directory) {
            found.push(directory);
            continue;
        }
        if depth == MAXIMUM_DEPTH {
            continue;
        }
        let Ok(entries) = fs::read_dir(&directory) else { continue };
        for entry in entries.flatten() {
            // Symbolic links are not followed: they lead to prefixes that are found anyway.
            let is_directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if is_directory && !SKIPPED.contains(&&*entry.file_name().to_string_lossy()) {
                pending.push((entry.path(), depth + 1));
            }
        }
    }
    found.sort();
    found
}

fn is_prefix(directory: &Path) -> bool {
    directory.join("system.reg").is_file() && directory.join("drive_c").is_dir()
}

fn describe_prefix(environment: &Environment, catalog: &Catalog, directory: &Path) -> WinePrefix {
    let identity = identify_prefix(environment, catalog, directory);
    let programs = ["system.reg", "user.reg"]
        .iter()
        .filter_map(|name| fs::read(directory.join(name)).ok())
        .flat_map(|bytes| parse_installed_programs(&String::from_utf8_lossy(&bytes)))
        .chain(program_folders(directory));
    let mut known = HashSet::new();
    let programs = programs.filter(|name| known.insert(normalize(name))).collect();

    let places = [Some(identity.path.as_path()), Some(directory), directory.parent()];
    let runner_path = places.into_iter().flatten().find_map(prefix_runner_path);
    let runner = match &runner_path {
        Some(path) => Some(file_name(path)),
        None => places.into_iter().flatten().find_map(prefix_runner_name),
    };
    WinePrefix {
        game_folder: identity.game_folder.clone().map(|path| GameFolder { path, bytes: 0 }),
        runner,
        runner_path,
        launch_script: identity.game_folder.as_deref().and_then(find_launch_script),
        programs,
        bytes: 0,
        last_used: modification_time(&directory.join("user.reg")),
        path: identity.path,
        name: identity.name,
        owner: identity.owner,
        icon: identity.icon,
    }
}

/// What a prefix is for. Cheap, so running programs are named with it too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixIdentity {
    pub path: PathBuf,
    pub name: String,
    pub owner: PrefixOwner,
    pub icon: Option<PathBuf>,
    pub game_folder: Option<PathBuf>,
}

/// `directory` is the value of `WINEPREFIX`: the folder with `drive_c`.
pub fn identify_prefix(environment: &Environment, catalog: &Catalog, directory: &Path) -> PrefixIdentity {
    let parent = directory.parent().unwrap_or(directory);
    // `compatdata/<number or name>/pfx`: the folder in the middle holds everything.
    let is_compatibility_data =
        parent.parent().and_then(Path::file_name).is_some_and(|name| name == "compatdata");
    if is_compatibility_data {
        let id = file_name(parent);
        let game = catalog.steam.iter().find(|game| game.id == id);
        let is_steam = id.chars().all(|character| character.is_ascii_digit());
        return PrefixIdentity {
            path: parent.to_owned(),
            name: game.map_or_else(|| id.clone(), |game| game.name.clone()),
            owner: if is_steam {
                PrefixOwner::Steam { application_id: id, is_installed: game.is_some() }
            } else {
                PrefixOwner::Other
            },
            icon: game.and_then(|game| game.icon.clone()),
            // The prefix of a tool like Proton does not make the tool a game.
            game_folder: game.filter(|game| !game.is_tool()).and_then(|game| game.install_directory.clone()),
        };
    }

    let owner = if directory == environment.home.join(".wine") {
        PrefixOwner::Default
    } else if directory.join("lutris.json").is_file() {
        PrefixOwner::Lutris
    } else if directory.join("bottle.yml").is_file() {
        PrefixOwner::Bottles
    } else if directory.iter().any(|name| name == "Heroic") {
        PrefixOwner::Heroic
    } else {
        PrefixOwner::Other
    };
    // `~/Games/Aspar2/pfx` is named after the folder around it.
    let is_named =
        |folder: &&Path| !GENERIC_FOLDER_NAMES.contains(&file_name(folder).to_lowercase().as_str());
    let named_folder = directory.ancestors().find(is_named).unwrap_or(directory);
    let shared_roots = [
        &environment.home,
        &environment.data_home,
        &environment.config_home,
        &environment.home.join("Games"),
    ];
    let has_own_folder = named_folder != directory
        && named_folder.starts_with(&environment.home)
        && !shared_roots.contains(&&named_folder.to_owned());
    let software = (owner != PrefixOwner::Default)
        .then(|| {
            let name = normalize(&file_name(named_folder));
            let own_entries = || catalog.software.iter().filter(|software| software.package().is_none());
            own_entries()
                .find(|software| starts_program_in(software, named_folder))
                .or_else(|| own_entries().find(|software| normalize(&software.name) == name))
        })
        .flatten()
        .filter(|_| has_own_folder || named_folder == directory);
    PrefixIdentity {
        path: directory.to_owned(),
        name: match software {
            Some(software) => software.name.clone(),
            None if owner == PrefixOwner::Default => "Wine".to_owned(),
            None => readable_name(&file_name(named_folder)),
        },
        owner,
        icon: software
            .and_then(|software| software.icon.clone())
            .or_else(|| find_picture(named_folder).filter(|_| has_own_folder)),
        game_folder: has_own_folder.then(|| named_folder.to_owned()),
    }
}

/// Windows games often come with an icon file next to them.
fn find_picture(folder: &Path) -> Option<PathBuf> {
    children(folder).into_iter().find(|path| file_name(path).to_lowercase().ends_with(".ico"))
}

/// Whether a menu entry runs something inside a folder.
fn starts_program_in(software: &Software, folder: &Path) -> bool {
    software
        .entry
        .as_ref()
        .is_some_and(|entry| entry.command().iter().any(|word| Path::new(word).starts_with(folder)))
}

/// `need-for-speed-underground-2` is how Lutris writes a title.
fn readable_name(folder_name: &str) -> String {
    if !folder_name.contains('-') || folder_name.contains(char::is_uppercase) {
        return folder_name.trim_start_matches('.').to_owned();
    }
    let capitalized = folder_name.split('-').filter(|word| !word.is_empty()).map(|word| {
        let (first, rest) = word.split_at(word.chars().next().map_or(0, char::len_utf8));
        first.to_uppercase() + rest
    });
    capitalized.collect::<Vec<_>>().join(" ")
}

/// Adds the folder name where one program has several prefixes.
fn distinguish_equal_names(prefixes: &mut [WinePrefix]) {
    let names: Vec<String> = prefixes.iter().map(|prefix| prefix.name.clone()).collect();
    for prefix in prefixes {
        if names.iter().filter(|name| **name == prefix.name).count() > 1 {
            let folder_name = file_name(&prefix.path);
            if folder_name == prefix.name {
                continue;
            }
            prefix.name = format!("{} ({})", prefix.name, folder_name);
        }
    }
}

/// Proton notes the folder it ran from in `config_info`, for example
/// `…/compatibilitytools.d/GE-Proton11-12-x86_64/files/lib/`. The version in the same file is
/// no help: all versions from Valve write the same one.
fn prefix_runner_path(directory: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(directory.join("config_info")).ok()?;
    text.lines().find_map(|line| {
        let (runner, _) = line.split_once("/files/").or_else(|| line.split_once("/dist/"))?;
        runner.starts_with('/').then(|| PathBuf::from(runner))
    })
}

/// Bottles writes the version into its settings.
fn prefix_runner_name(directory: &Path) -> Option<String> {
    let first_line = |name: &str| {
        let text = fs::read_to_string(directory.join(name)).ok()?;
        text.lines().next().map(|line| line.trim().to_owned()).filter(|line| !line.is_empty())
    };
    first_line("version").or_else(|| first_line("config_info")).or_else(|| {
        let settings = fs::read_to_string(directory.join("bottle.yml")).ok()?;
        settings.lines().find_map(|line| line.strip_prefix("Runner:")).map(|name| name.trim().to_owned())
    })
}

/// `DisplayName` of the entries Windows shows under "installed programs".
pub fn parse_installed_programs(registry: &str) -> Vec<String> {
    let mut programs = Vec::new();
    let mut is_program = false;
    for line in registry.lines() {
        if line.starts_with('[') {
            is_program = line.contains(r"\\CurrentVersion\\Uninstall\\");
        } else if is_program
            && let Some(value) = line.strip_prefix(r#""DisplayName"=""#)
            && let Some(name) = value.strip_suffix('"')
            && !is_runtime(name)
        {
            programs.push(unescape_registry(name));
        }
    }
    programs
}

/// Parts every other program needs; they are no reason to keep a prefix.
fn is_runtime(name: &str) -> bool {
    [
        "Microsoft Visual C++",
        "Microsoft .NET",
        "Microsoft Windows Desktop Runtime",
        "Microsoft Edge",
        "Wine ",
        "DirectX",
        "Vulkan Run Time",
        "NVIDIA PhysX",
        "OpenAL",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// Characters outside ASCII are written as `\x00fc`.
fn unescape_registry(text: &str) -> String {
    let mut parts = text.split(r"\x");
    let mut result = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let length = part.chars().take(4).take_while(char::is_ascii_hexdigit).count();
        let (digits, rest) = part.split_at(length);
        result.extend(u32::from_str_radix(digits, 16).ok().and_then(char::from_u32));
        result.push_str(rest);
    }
    result.replace(r"\\", r"\")
}

/// Many games are only copied, so the registry does not know them.
fn program_folders(prefix: &Path) -> Vec<String> {
    const PART_OF_WINDOWS: [&str; 9] = [
        "Common Files",
        "Internet Explorer",
        "Microsoft",
        "Microsoft.NET",
        "ModifiableWindowsApps",
        "Steam",
        "Windows Media Player",
        "Windows NT",
        "dotnet",
    ];
    let mut names: Vec<String> = ["Program Files", "Program Files (x86)"]
        .iter()
        .flat_map(|name| children(&prefix.join("drive_c").join(name)))
        .filter(|path| path.is_dir() && !path.is_symlink())
        .map(|path| file_name(&path))
        .filter(|name| !PART_OF_WINDOWS.contains(&name.as_str()))
        .collect();
    names.sort();
    names
}

/// Folders in which launchers keep one folder per Wine or Proton version.
fn runner_directories(environment: &Environment) -> Vec<PathBuf> {
    let data = &environment.data_home;
    let mut directories: Vec<PathBuf> =
        steam::installations(environment).iter().map(|path| path.join("compatibilitytools.d")).collect();
    directories.extend([
        data.join("lutris/runners/wine"),
        data.join("lutris/runners/proton"),
        data.join("bottles/runners"),
        environment.home.join(".var/app/com.usebottles.bottles/data/bottles/runners"),
        environment.config_home.join("heroic/tools/wine"),
        environment.config_home.join("heroic/tools/proton"),
    ]);
    directories
}

fn find_runners(environment: &Environment, steam: &[SteamApplication]) -> Vec<WineRunner> {
    let new = |path: PathBuf, name: String, is_managed_by_steam| WineRunner {
        name,
        path,
        bytes: 0,
        used_by: Vec::new(),
        is_managed_by_steam,
    };
    let directories = runner_directories(environment);
    let own = directories
        .iter()
        .flat_map(|directory| children(directory))
        .filter(|path| path.is_dir() && !path.is_symlink())
        .map(|path| {
            let name = file_name(&path);
            new(path, name, false)
        });
    let from_steam =
        steam.iter().filter(|application| application.name.starts_with("Proton")).filter_map(|application| {
            Some(new(application.install_directory.clone()?, application.name.clone(), true))
        });
    own.chain(from_steam).collect()
}

fn uses_runner(prefix: &WinePrefix, runner: &WineRunner) -> bool {
    match (&prefix.runner_path, &prefix.runner) {
        (Some(path), _) => *path == runner.path,
        (None, Some(name)) => is_same_runner(name, &runner.name),
        (None, None) => false,
    }
}

/// A prefix may remember `GE-Proton11-11` while the folder is `GE-Proton11-11-x86_64`.
pub fn is_same_runner(used: &str, name: &str) -> bool {
    let clean = |text: &str| text.to_lowercase().trim_end_matches("-x86_64").to_owned();
    clean(used) == clean(name)
}

/// Only when there is exactly one, otherwise its purpose would be a guess.
fn find_launch_script(folder: &Path) -> Option<PathBuf> {
    let mut scripts = children(folder)
        .into_iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "sh") && is_executable(path));
    scripts.next().filter(|_| scripts.next().is_none())
}

/// Moves a prefix or a runner to the trash.
pub fn move_to_trash(environment: &Environment, path: &Path) -> Result<()> {
    ensure_removable(environment, path)?;
    if is_in_use(path) {
        return Err(Error::Refused(Refusal::InUse(path.to_owned())));
    }
    trash::move_checked_path_to_trash(environment, path)
}

/// Prefixes may be anywhere in the home directory, so what is inside decides.
pub fn ensure_removable(environment: &Environment, path: &Path) -> Result<()> {
    let is_known_kind = is_prefix(path)
        || is_prefix(&path.join("pfx"))
            && path.parent().and_then(Path::file_name).is_some_and(|name| name == "compatdata")
        || runner_directories(environment).iter().any(|directory| path.parent() == Some(directory));
    let is_own_folder = path.is_dir()
        && !path.is_symlink()
        && path != environment.home
        && path.starts_with(&environment.home)
        // Neither `..` nor a link on the way that leads somewhere else.
        && fs::canonicalize(path).ok().zip(fs::canonicalize(&environment.home).ok()).is_some_and(
            |(real_path, real_home)| {
                real_path.strip_prefix(real_home).ok() == path.strip_prefix(&environment.home).ok()
            },
        );
    let contains_shared_folder =
        [&environment.config_home, &environment.data_home, &environment.cache_home, &environment.state_home]
            .iter()
            .any(|root| root.starts_with(path));
    if is_known_kind && is_own_folder && !contains_shared_folder {
        Ok(())
    } else {
        Err(Error::Refused(Refusal::ProtectedPath(path.to_owned())))
    }
}

/// Whether a running program of the user lives in a prefix or runs with a runner.
pub fn is_in_use(path: &Path) -> bool {
    let needle = path.to_string_lossy().into_owned();
    children(Path::new("/proc"))
        .iter()
        .filter(|process| file_name(process).chars().all(|character| character.is_ascii_digit()))
        .any(|process| {
            let uses_program =
                fs::read_link(process.join("exe")).is_ok_and(|program| program.starts_with(path));
            uses_program
                || fs::read(process.join("environ")).is_ok_and(|bytes| {
                    String::from_utf8_lossy(&bytes).split('\0').any(|variable| {
                        ["WINEPREFIX=", "STEAM_COMPAT_DATA_PATH="].iter().any(|name| {
                            variable
                                .strip_prefix(name)
                                .is_some_and(|value| Path::new(value).starts_with(Path::new(&needle)))
                        })
                    })
                })
        })
}

fn modification_time(path: &Path) -> Option<u64> {
    let modified = path.metadata().ok()?.modified().ok()?;
    modified.duration_since(UNIX_EPOCH).ok().map(|elapsed| elapsed.as_secs())
}

fn children(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
