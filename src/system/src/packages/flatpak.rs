//! Flatpak, available next to the package manager of any distribution.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use super::{AvailablePackage, Package, PackageManager, PackageManagerKind, PackageUpdate};
use crate::command::{self, Invocation};
use crate::environment::Environment;
use crate::error::Result;

#[derive(Debug, Clone)]
pub struct Flatpak {
    /// System wide and per user installation.
    installation_directories: Vec<PathBuf>,
}

impl Flatpak {
    pub fn new(environment: &Environment) -> Self {
        Self {
            installation_directories: vec![
                PathBuf::from("/var/lib/flatpak"),
                environment.data_home.join("flatpak"),
            ],
        }
    }
}

impl PackageManager for Flatpak {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Flatpak
    }

    fn installed(&self) -> Result<Vec<Package>> {
        let output = command::run(
            "flatpak",
            &["list", "--app", "--columns=application,name,version,size,origin,description"],
        )?;
        let mut packages = parse_flatpak_applications(&output);
        for package in &mut packages {
            package.installed_at = self
                .installation_directories
                .iter()
                .find_map(|directory| fs::metadata(directory.join("app").join(&package.name)).ok())
                .and_then(|metadata| metadata.modified().ok())
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_secs());
        }
        Ok(packages)
    }

    /// Exported files are named after the application id, sometimes with a suffix.
    fn desktop_file_owners(&self, packages: &[Package]) -> Result<HashMap<PathBuf, String>> {
        let mut owners = HashMap::new();
        for installation_directory in &self.installation_directories {
            let exports = installation_directory.join("exports/share/applications");
            let Ok(children) = fs::read_dir(exports) else { continue };
            for path in children.flatten().map(|child| child.path()) {
                let file_name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let owner = packages
                    .iter()
                    .filter(|package| {
                        file_name
                            .strip_prefix(&package.name)
                            .is_some_and(|rest| rest.starts_with('.') || rest.starts_with('-'))
                    })
                    .max_by_key(|package| package.name.len());
                if let Some(owner) = owner {
                    owners.insert(path, owner.name.clone());
                }
            }
        }
        Ok(owners)
    }

    fn orphans(&self) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn removal_plan(&self, package_names: &[String]) -> Result<Vec<String>> {
        for name in package_names {
            command::run("flatpak", &["info", name])?;
        }
        Ok(package_names.to_vec())
    }

    fn removal(&self, package_names: &[String]) -> Invocation {
        let options = ["uninstall", "--noninteractive", "--assumeyes"].map(str::to_owned);
        Invocation::new("flatpak", options.into_iter().chain(package_names.iter().cloned()))
    }

    fn updates(&self, _environment: &Environment) -> Result<Vec<PackageUpdate>> {
        let columns = "--columns=application,name,version,download-size";
        command::run("flatpak", &["remote-ls", "--updates", columns])
            .map(|output| parse_flatpak_updates(&output))
    }

    fn update_everything(&self) -> Vec<Invocation> {
        vec![Invocation::new("flatpak", ["update", "--noninteractive", "--assumeyes"])]
    }

    /// The store reads the catalog of Flathub instead, which knows more than this command.
    fn search(&self, _words: &str) -> Result<Vec<AvailablePackage>> {
        Ok(Vec::new())
    }

    fn installation(&self, package_names: &[String]) -> Invocation {
        let options = ["install", "--noninteractive", "--assumeyes", "flathub"].map(str::to_owned);
        Invocation::new("flatpak", options.into_iter().chain(package_names.iter().cloned()))
    }

    /// Flatpak asks polkit itself where that is necessary.
    fn needs_root(&self) -> bool {
        false
    }
}

pub fn parse_flatpak_applications(output: &str) -> Vec<Package> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split('\t').map(str::trim);
            let name = fields.next().filter(|name| name.contains('.'))?.to_owned();
            Some(Package {
                name,
                title: fields.next().filter(|title| !title.is_empty()).map(str::to_owned),
                version: fields.next().unwrap_or_default().to_owned(),
                installed_bytes: fields.next().map_or(0, parse_flatpak_size),
                repository: fields.next().map(str::to_owned),
                description: fields.next().unwrap_or_default().to_owned(),
                is_explicit: true,
                installed_at: None,
            })
        })
        .collect()
}

/// The same runtime appears once per branch; the sizes are added up.
pub fn parse_flatpak_updates(output: &str) -> Vec<PackageUpdate> {
    let mut updates: Vec<PackageUpdate> = Vec::new();
    for line in output.lines() {
        let mut fields = line.split('\t').map(str::trim);
        let Some(name) = fields.next().filter(|name| name.contains('.')) else { continue };
        let title = fields.next().filter(|title| !title.is_empty()).map(str::to_owned);
        let new_version = fields.next().unwrap_or_default().to_owned();
        let bytes = fields.next().map_or(0, parse_flatpak_size);
        match updates.iter_mut().find(|update| update.name == name) {
            Some(update) => update.download_bytes = update.download_bytes.map(|known| known + bytes),
            None => updates.push(PackageUpdate {
                name: name.to_owned(),
                title,
                new_version,
                download_bytes: Some(bytes),
                ..PackageUpdate::default()
            }),
        }
    }
    updates
}

/// Parses sizes such as `18.5 MB`; flatpak separates with a no-break space and counts in
/// powers of 1000.
pub fn parse_flatpak_size(text: &str) -> u64 {
    let number_end =
        text.find(|character: char| !(character.is_ascii_digit() || character == '.' || character == ','));
    let (number, unit) = text.split_at(number_end.unwrap_or(text.len()));
    let factor = match unit.trim() {
        "kB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        _ => 1.0,
    };
    (number.replace(',', ".").parse::<f64>().unwrap_or(0.0) * factor) as u64
}
