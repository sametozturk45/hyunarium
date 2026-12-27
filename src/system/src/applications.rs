//! The list of installed software: application menu entries joined with the packages that
//! own them, plus packages without a menu entry.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::desktop_entry::DesktopEntry;
use crate::environment::Environment;
use crate::icons::IconFinder;
use crate::packages::{self, Package, PackageManager, PackageManagerKind};
use crate::steam::{self, SteamApplication};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Package {
        manager: PackageManagerKind,
        name: String,
    },
    /// A game installed through Steam, with its Steam number.
    Steam {
        application_id: String,
    },
    /// A menu entry no package owns: AppImages, web applications, own shortcuts.
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuState {
    Visible,
    /// There is an entry, but application menus skip it.
    Hidden,
    /// The software has no menu entry at all.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Software {
    /// Stays the same across reloads.
    pub key: String,
    pub name: String,
    pub summary: String,
    pub version: String,
    pub origin: Origin,
    pub menu_state: MenuState,
    /// The entry the desktop uses.
    pub entry: Option<DesktopEntry>,
    /// Id of the entry: its path below `applications`, with `-` instead of `/`.
    pub entry_id: Option<String>,
    /// The entry installed system wide, also when an entry of the user replaces it.
    pub system_entry_path: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub installed_bytes: Option<u64>,
    pub installed_at: Option<u64>,
    pub is_explicit: bool,
    pub repository: Option<String>,
}

impl Software {
    /// Whether the menu entry in use belongs to the user and not to a package.
    pub fn has_user_entry(&self) -> bool {
        self.entry.as_ref().is_some_and(|entry| Some(&entry.path) != self.system_entry_path.as_ref())
    }

    pub fn package(&self) -> Option<(PackageManagerKind, &str)> {
        match &self.origin {
            Origin::Package { manager, name } => Some((*manager, name)),
            Origin::Steam { .. } | Origin::Local => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Catalog {
    pub software: Vec<Software>,
    /// Everything in the Steam library, including Proton and other tools.
    pub steam: Vec<SteamApplication>,
    /// Package managers that could not be read, with the reason.
    pub warnings: Vec<String>,
}

/// All entries that share an id. Only the first one counts for the desktop.
#[derive(Debug, Clone, Default)]
struct EntryChain {
    paths: Vec<PathBuf>,
}

struct OwnedPackages {
    manager: PackageManagerKind,
    packages: HashMap<String, Package>,
    owners: HashMap<PathBuf, String>,
}

impl Catalog {
    pub fn load(environment: &Environment, language: &str) -> Self {
        let managers = packages::detect(environment);
        let icons = IconFinder::from_host(environment);
        Self::load_with(environment, language, &managers, &icons)
    }

    pub fn load_with(
        environment: &Environment,
        language: &str,
        managers: &[Box<dyn PackageManager>],
        icons: &IconFinder,
    ) -> Self {
        let mut catalog = Self::default();
        let sources: Vec<OwnedPackages> = managers
            .iter()
            .filter_map(|manager| match read_packages(manager.as_ref()) {
                Ok(source) => Some(source),
                Err(error) => {
                    catalog.warnings.push(error.to_string());
                    None
                }
            })
            .collect();
        catalog.steam = steam::applications(environment, icons);

        let mut packages_with_entry: HashSet<(PackageManagerKind, String)> = HashSet::new();
        for (entry_id, chain) in entry_chains(environment) {
            let Some(software) = software_from_entry(
                environment,
                language,
                &entry_id,
                &chain,
                &sources,
                &catalog.steam,
                icons,
            ) else {
                continue;
            };
            if let Origin::Package { manager, name } = &software.origin {
                packages_with_entry.insert((*manager, name.clone()));
            }
            catalog.software.push(software);
        }

        for source in sources {
            for (name, package) in source.packages {
                if !packages_with_entry.contains(&(source.manager, name.clone())) {
                    catalog.software.push(software_from_package(source.manager, package, icons));
                }
            }
        }
        let games_with_entry: HashSet<String> = catalog
            .software
            .iter()
            .filter_map(|software| match &software.origin {
                Origin::Steam { application_id } => Some(application_id.clone()),
                _ => None,
            })
            .collect();
        catalog.software.extend(
            catalog
                .steam
                .iter()
                .filter(|game| !game.is_tool() && !game.is_shortcut() && !games_with_entry.contains(&game.id))
                .map(software_from_steam),
        );
        catalog.software.sort_by_cached_key(|software| (software.name.to_lowercase(), software.key.clone()));
        catalog
    }
}

fn read_packages(manager: &dyn PackageManager) -> crate::Result<OwnedPackages> {
    let packages = manager.installed()?;
    let owners = manager.desktop_file_owners(&packages)?;
    Ok(OwnedPackages {
        manager: manager.kind(),
        packages: packages.into_iter().map(|package| (package.name.clone(), package)).collect(),
        owners,
    })
}

/// Collects the entries of every data directory; directories of the user come first.
fn entry_chains(environment: &Environment) -> BTreeMap<String, EntryChain> {
    let mut chains: BTreeMap<String, EntryChain> = BTreeMap::new();
    let directories = std::iter::once(&environment.data_home).chain(&environment.data_directories);
    for applications_directory in directories.map(|directory| directory.join("applications")) {
        let mut pending = vec![applications_directory.clone()];
        while let Some(directory) = pending.pop() {
            let Ok(children) = fs::read_dir(&directory) else { continue };
            for path in children.flatten().map(|child| child.path()) {
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|extension| extension == "desktop")
                    && let Ok(relative_path) = path.strip_prefix(&applications_directory)
                {
                    let entry_id = relative_path.to_string_lossy().replace('/', "-");
                    chains.entry(entry_id).or_default().paths.push(path);
                }
            }
        }
    }
    chains
}

fn software_from_entry(
    environment: &Environment,
    language: &str,
    entry_id: &str,
    chain: &EntryChain,
    sources: &[OwnedPackages],
    steam: &[SteamApplication],
    icons: &IconFinder,
) -> Option<Software> {
    let entry = DesktopEntry::read(chain.paths.first()?, language).ok()?;
    if entry.entry_type != "Application" && !entry.entry_type.is_empty() {
        return None;
    }
    // Entries of uninstalled programs stay behind; `TryExec` says so explicitly.
    if entry.try_exec.as_deref().is_some_and(|program| environment.find_executable(program).is_none()) {
        return None;
    }

    let user_directory = environment.user_applications_directory();
    let system_entry_path = chain.paths.iter().find(|path| !path.starts_with(&user_directory)).cloned();
    let owner = chain.paths.iter().find_map(|path| {
        sources.iter().find_map(|source| {
            let package = source.packages.get(source.owners.get(path)?)?;
            Some((source.manager, package))
        })
    });
    let steam_id = steam_application_id(&entry.exec);

    let is_visible = !entry.hidden && !entry.no_display && entry.is_for_desktop(&environment.desktops);
    let mut software = Software {
        key: format!("entry:{entry_id}"),
        name: if entry.name.is_empty() {
            entry_id.trim_end_matches(".desktop").to_owned()
        } else {
            entry.name.clone()
        },
        summary: entry.comment.clone(),
        version: String::new(),
        origin: Origin::Local,
        menu_state: if is_visible { MenuState::Visible } else { MenuState::Hidden },
        entry_id: Some(entry_id.to_owned()),
        system_entry_path,
        icon: entry.icon.as_deref().and_then(|icon| icons.find(icon)),
        installed_bytes: None,
        installed_at: modification_time(&entry.path),
        is_explicit: true,
        repository: None,
        entry: Some(entry),
    };

    if let Some((manager, package)) = owner {
        software.origin = Origin::Package { manager, name: package.name.clone() };
        software.version.clone_from(&package.version);
        software.installed_bytes = Some(package.installed_bytes);
        software.installed_at = package.installed_at;
        software.is_explicit = package.is_explicit;
        software.repository.clone_from(&package.repository);
        if software.summary.is_empty() {
            software.summary.clone_from(&package.description);
        }
    } else if let Some(application_id) = steam_id {
        // The entry of an uninstalled game stays behind; it is only a shortcut then.
        if let Some(game) = steam.iter().find(|game| game.id == application_id) {
            software.installed_bytes = (game.installed_bytes > 0).then_some(game.installed_bytes);
            software.icon = software.icon.or_else(|| game.icon.clone());
            software.origin = Origin::Steam { application_id };
        }
    }
    Some(software)
}

fn software_from_package(manager: PackageManagerKind, package: Package, icons: &IconFinder) -> Software {
    Software {
        key: format!("package:{manager:?}:{}", package.name),
        icon: icons.find(crate::identity::without_package_suffix(&package.name)),
        name: package.title.unwrap_or_else(|| package.name.clone()),
        summary: package.description,
        version: package.version,
        origin: Origin::Package { manager, name: package.name },
        menu_state: MenuState::Missing,
        entry: None,
        entry_id: None,
        system_entry_path: None,
        installed_bytes: Some(package.installed_bytes),
        installed_at: package.installed_at,
        is_explicit: package.is_explicit,
        repository: package.repository,
    }
}

/// Steam only makes menu entries when asked to; the game is installed either way.
fn software_from_steam(game: &SteamApplication) -> Software {
    Software {
        key: format!("steam:{}", game.id),
        name: game.name.clone(),
        summary: String::new(),
        version: String::new(),
        origin: Origin::Steam { application_id: game.id.clone() },
        menu_state: MenuState::Missing,
        entry: None,
        entry_id: None,
        system_entry_path: None,
        icon: game.icon.clone(),
        installed_bytes: (game.installed_bytes > 0).then_some(game.installed_bytes),
        installed_at: game.install_directory.as_deref().and_then(modification_time),
        is_explicit: true,
        repository: None,
    }
}

fn modification_time(path: &Path) -> Option<u64> {
    let modified = path.metadata().ok()?.modified().ok()?;
    modified.duration_since(UNIX_EPOCH).ok().map(|elapsed| elapsed.as_secs())
}

/// The number in commands like `steam steam://rungameid/3527290`.
pub fn steam_application_id(command: &str) -> Option<String> {
    let (_, rest) = command.split_once("steam://rungameid/")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}
