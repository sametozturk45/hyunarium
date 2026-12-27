//! Settings, data and caches applications leave in the home directory.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::applications::{Catalog, Origin, Software};
use crate::disk_usage::DiskUsage;
use crate::environment::Environment;
use crate::identity::{is_protected_name, last_segment, normalize, without_package_suffix};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LeftoverKind {
    Configuration,
    Data,
    Cache,
    State,
    /// The private folder of a flatpak application.
    Sandbox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    pub kind: LeftoverKind,
    pub usage: DiskUsage,
}

/// Shorter names match too much by accident.
const MINIMUM_NAME_LENGTH: usize = 3;

/// Programs that run other programs; their name says nothing about the application.
const WRAPPER_PROGRAMS: [&str; 14] = [
    "bash", "electron", "env", "flatpak", "gjs", "java", "mono", "node", "perl", "python", "python3", "sh",
    "steam", "wine",
];

/// Names the data of an application may be stored under, normalized.
pub fn names_of(software: &Software) -> HashSet<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: &str| {
        names.push(normalize(name));
        names.extend(last_segment(name).map(normalize));
    };

    if let Some(entry_id) = &software.entry_id {
        add(entry_id.trim_end_matches(".desktop"));
    }
    if let Some(window_class) = software.entry.as_ref().and_then(|entry| entry.window_class.as_deref()) {
        add(window_class);
    }
    if let Origin::Package { name, .. } = &software.origin {
        add(name);
        add(without_package_suffix(name));
        // A shortcut without a package may run the program of another application (web
        // applications run the browser), so its command must not be used.
        let program = software.entry.as_ref().and_then(|entry| entry.command().into_iter().next());
        if let Some(program_name) = program.as_deref().and_then(|program| program.rsplit('/').next())
            && !WRAPPER_PROGRAMS.contains(&program_name)
        {
            add(program_name);
        }
    }
    if software.entry.is_some() {
        add(&software.name);
    }
    names.into_iter().filter(|name| name.chars().count() >= MINIMUM_NAME_LENGTH).collect()
}

/// Finds the data of one application. Only exact (normalized) names count.
pub fn find_for(environment: &Environment, software: &Software, known_names: &KnownNames) -> Vec<Leftover> {
    let names = names_of(software);
    let mut leftovers = Vec::new();
    for (path, kind) in candidates(environment) {
        if matches_names(&path, &names) {
            leftovers.push(measure(path, kind));
        } else if path.is_dir() && !path.is_symlink() && !known_names.contains(&file_name(&path)) {
            // Vendors group their applications: `BraveSoftware/Brave-Browser`. The folder of
            // another application is not a vendor folder, whatever it contains.
            let children = children(&path).into_iter().filter(|child| matches_names(child, &names));
            leftovers.extend(children.map(|child| measure(child, kind)));
        }
    }
    leftovers.sort_by_key(|leftover| std::cmp::Reverse(leftover.usage.bytes));
    leftovers
}

/// Names of everything installed, to recognize data without an owner.
#[derive(Debug, Clone, Default)]
pub struct KnownNames {
    names: HashSet<String>,
}

impl KnownNames {
    pub fn collect(environment: &Environment, catalog: &Catalog) -> Self {
        let mut names: HashSet<String> = catalog.software.iter().flat_map(names_of).collect();
        for directory in &environment.executable_directories {
            names.extend(children(directory).iter().map(|path| normalize(&file_name(path))));
        }
        names.retain(|name| name.chars().count() >= MINIMUM_NAME_LENGTH);
        Self { names }
    }

    pub fn from_names(names: impl IntoIterator<Item = String>) -> Self {
        Self { names: names.into_iter().map(|name| normalize(&name)).collect() }
    }

    /// Whether installed software has exactly this name.
    pub fn contains(&self, name: &str) -> bool {
        name_variants(name).iter().any(|variant| self.names.contains(variant))
    }

    /// Like [`Self::contains`], but similar names count too. Prefers a false `true`:
    /// data must not look abandoned while its application is installed.
    pub fn resembles(&self, name: &str) -> bool {
        const MINIMUM_PART_LENGTH: usize = 4;
        self.contains(name)
            || name_variants(name).iter().filter(|variant| variant.len() >= MINIMUM_PART_LENGTH).any(
                |variant| {
                    self.names.iter().any(|known| {
                        known.len() >= MINIMUM_PART_LENGTH
                            && (known.contains(variant.as_str()) || variant.contains(known.as_str()))
                    })
                },
            )
    }
}

/// Folders that belong to no installed software and were not touched for a while. This is
/// a guess, so the user has to confirm every single one.
pub fn find_abandoned(
    environment: &Environment,
    known_names: &KnownNames,
    minimum_age_in_days: u64,
) -> Vec<Leftover> {
    let mut leftovers: Vec<Leftover> = candidates(environment)
        .into_iter()
        // Caches have their own section on the cleanup page; dot files are too personal.
        .filter(|(path, kind)| *kind != LeftoverKind::Cache && path.parent() != Some(&environment.home))
        .filter(|(path, _)| path.is_dir() && !path.is_symlink())
        .filter(|(path, _)| !known_names.resembles(&file_name(path)))
        // A vendor folder is in use while one of its applications is installed.
        .filter(|(path, _)| !children(path).iter().any(|child| known_names.contains(&file_name(child))))
        .map(|(path, kind)| measure(path, kind))
        .filter(|leftover| leftover.usage.age_in_days() >= minimum_age_in_days)
        .collect();
    leftovers.sort_by_key(|leftover| std::cmp::Reverse(leftover.usage.bytes));
    leftovers
}

/// Everything an application may have created, without the protected names.
fn candidates(environment: &Environment) -> Vec<(PathBuf, LeftoverKind)> {
    let roots = [
        (environment.config_home.clone(), LeftoverKind::Configuration),
        (environment.data_home.clone(), LeftoverKind::Data),
        (environment.cache_home.clone(), LeftoverKind::Cache),
        (environment.state_home.clone(), LeftoverKind::State),
        (environment.home.join(".var/app"), LeftoverKind::Sandbox),
    ];
    let mut found: Vec<(PathBuf, LeftoverKind)> = Vec::new();
    for (root, kind) in &roots {
        found.extend(children(root).into_iter().map(|path| (path, *kind)));
    }
    let dot_files = children(&environment.home).into_iter().filter(|path| file_name(path).starts_with('.'));
    found.extend(dot_files.map(|path| (path, LeftoverKind::Data)));
    found.retain(|(path, _)| {
        !is_protected_name(&file_name(path)) && !roots.iter().any(|(root, _)| root.starts_with(path))
    });
    found
}

fn matches_names(path: &Path, names: &HashSet<String>) -> bool {
    name_variants(&file_name(path)).iter().any(|variant| names.contains(variant))
}

/// `com.vendor.App`, `appname.conf` and `apprc` all name one application.
fn name_variants(name: &str) -> Vec<String> {
    let mut variants = vec![normalize(name)];
    variants.extend(last_segment(name).map(normalize));
    for extension in [".conf", ".ini", ".json", ".toml", ".xml", "rc"] {
        variants.extend(name.strip_suffix(extension).map(normalize));
    }
    variants.retain(|variant| variant.chars().count() >= MINIMUM_NAME_LENGTH);
    variants
}

fn measure(path: PathBuf, kind: LeftoverKind) -> Leftover {
    Leftover { usage: DiskUsage::of(&path), path, kind }
}

fn children(directory: &Path) -> Vec<PathBuf> {
    fs::read_dir(directory)
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}
