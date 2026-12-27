//! Arch Linux and its relatives. The package database is read directly, which is faster than
//! asking `pacman` and independent of the language of the system.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    AvailablePackage, Package, PackageCache, PackageManager, PackageManagerKind, PackageUpdate, with_names,
};
use crate::command::{self, Invocation};
use crate::disk_usage::DiskUsage;
use crate::environment::Environment;
use crate::error::{Error, Result};

#[derive(Debug, Clone)]
pub struct Pacman {
    database_directory: PathBuf,
    cache_directory: PathBuf,
}

impl Pacman {
    pub fn from_host() -> Self {
        Self::new("/var/lib/pacman/local", "/var/cache/pacman/pkg")
    }

    pub fn new(database_directory: impl Into<PathBuf>, cache_directory: impl Into<PathBuf>) -> Self {
        Self { database_directory: database_directory.into(), cache_directory: cache_directory.into() }
    }

    fn package_directories(&self) -> Result<Vec<PathBuf>> {
        let children = fs::read_dir(&self.database_directory)
            .map_err(|error| Error::io(&self.database_directory, &error))?;
        Ok(children.flatten().map(|child| child.path()).filter(|path| path.is_dir()).collect())
    }
}

impl PackageManager for Pacman {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Pacman
    }

    fn installed(&self) -> Result<Vec<Package>> {
        Ok(self
            .package_directories()?
            .iter()
            .filter_map(|directory| fs::read_to_string(directory.join("desc")).ok())
            .filter_map(|description| parse_pacman_description(&description))
            .collect())
    }

    fn desktop_file_owners(&self, _packages: &[Package]) -> Result<HashMap<PathBuf, String>> {
        let mut owners = HashMap::new();
        for directory in self.package_directories()? {
            let Ok(file_list) = fs::read_to_string(directory.join("files")) else { continue };
            let desktop_files = file_list
                .lines()
                .filter(|line| line.starts_with("usr/share/applications/") && line.ends_with(".desktop"));
            for desktop_file in desktop_files {
                // Folder names are `<name>-<version>-<release>`.
                let folder_name = directory.file_name().unwrap_or_default().to_string_lossy();
                if let Some(package_name) = folder_name.rsplitn(3, '-').nth(2) {
                    owners.insert(Path::new("/").join(desktop_file), package_name.to_owned());
                }
            }
        }
        Ok(owners)
    }

    fn orphans(&self) -> Result<Vec<String>> {
        // Exits with an error when there are none.
        command::run_lenient("pacman", &["-Qdtq"]).map(|output| lines(&output))
    }

    fn removal_plan(&self, package_names: &[String]) -> Result<Vec<String>> {
        command::run("pacman", &with_names(&["-Rs", "--print", "--print-format", "%n"], package_names))
            .map(|output| lines(&output))
    }

    fn removal(&self, package_names: &[String]) -> Invocation {
        let options = ["-Rns", "--noconfirm"].map(str::to_owned);
        Invocation::new("pacman", options.into_iter().chain(package_names.iter().cloned()))
    }

    /// `checkupdates` refreshes a copy of the database. Refreshing the real one without
    /// updating would leave the system in a state Arch does not support.
    fn updates(&self, _environment: &Environment) -> Result<Vec<PackageUpdate>> {
        /// Exit code for "there are no updates".
        const NOTHING_FOUND: i32 = 2;
        /// Other programs, such as a panel of the desktop, use the same copy and lock it meanwhile.
        const ATTEMPTS: usize = 3;
        const PAUSE: Duration = Duration::from_secs(2);
        let check = || command::run_accepting("checkupdates", &["--nocolor"], &[NOTHING_FOUND]);
        let mut output = check();
        for _ in 1..ATTEMPTS {
            if output.is_ok() {
                break;
            }
            std::thread::sleep(PAUSE);
            output = check();
        }
        let mut updates = parse_pacman_updates(&output?);
        if updates.is_empty() {
            return Ok(updates);
        }
        let database = std::env::temp_dir()
            .join(format!("checkup-db-{}", rustix::process::getuid().as_raw()))
            .to_string_lossy()
            .into_owned();
        // Sizes are a bonus; the list is useful without them.
        let sizes = command::run("pacman", &["-Sup", "--dbpath", &database, "--print-format", "%n %s"])
            .unwrap_or_default();
        let sizes: HashMap<&str, u64> = sizes
            .lines()
            .filter_map(|line| line.split_once(' '))
            .filter_map(|(name, size)| Some((name, size.trim().parse().ok()?)))
            .collect();
        for update in &mut updates {
            update.download_bytes = sizes.get(update.name.as_str()).copied();
        }
        Ok(updates)
    }

    fn update_everything(&self) -> Vec<Invocation> {
        vec![Invocation::new("pacman", ["-Syu", "--noconfirm", "--noprogressbar"])]
    }

    fn search(&self, words: &str) -> Result<Vec<AvailablePackage>> {
        const NOTHING_FOUND: i32 = 1;
        let words = words.split_whitespace();
        let arguments: Vec<&str> = ["-Ss", "--color", "never", "--"].into_iter().chain(words).collect();
        command::run_accepting("pacman", &arguments, &[NOTHING_FOUND])
            .map(|output| parse_pacman_search(&output))
    }

    fn installation(&self, package_names: &[String]) -> Invocation {
        let options = ["-S", "--needed", "--noconfirm", "--noprogressbar"].map(str::to_owned);
        Invocation::new("pacman", options.into_iter().chain(package_names.iter().cloned()))
    }

    /// Everything except the newest version of each package, or all without `paccache`.
    fn cache(&self) -> Option<PackageCache> {
        let reclaimable_bytes = if command::is_installed("paccache") {
            let candidates = command::run_lenient("paccache", &["-dvk1", "--nocolor"]).ok()?;
            candidates
                .lines()
                .map(str::trim)
                .filter(|line| line.contains(".pkg.tar"))
                .map(|line| self.cache_directory.join(line.rsplit('/').next().unwrap_or(line)))
                .map(|path| DiskUsage::of(&path).bytes)
                .sum()
        } else {
            DiskUsage::of(&self.cache_directory).bytes
        };
        Some(PackageCache { directory: self.cache_directory.clone(), reclaimable_bytes })
    }

    fn cache_cleanup(&self) -> Option<Invocation> {
        Some(if command::is_installed("paccache") {
            Invocation::new("paccache", ["-rk1"])
        } else {
            Invocation::new("pacman", ["-Scc", "--noconfirm"])
        })
    }
}

/// Parses the `desc` file of an installed package.
pub fn parse_pacman_description(text: &str) -> Option<Package> {
    // Packages without `%REASON%` were installed explicitly.
    let mut package = Package { is_explicit: true, ..Package::default() };
    let mut all_lines = text.lines();
    while let Some(line) = all_lines.next() {
        if !(line.starts_with('%') && line.ends_with('%')) {
            continue;
        }
        let value = all_lines.next().unwrap_or_default().trim();
        match line {
            "%NAME%" => package.name = value.to_owned(),
            "%VERSION%" => package.version = value.to_owned(),
            "%DESC%" => package.description = value.to_owned(),
            "%SIZE%" => package.installed_bytes = value.parse().unwrap_or(0),
            "%INSTALLDATE%" => package.installed_at = value.parse().ok(),
            "%REASON%" => package.is_explicit = value == "0",
            "%INSTALLED_DB%" => package.repository = Some(value.to_owned()),
            _ => {}
        }
    }
    (!package.name.is_empty()).then_some(package)
}

/// Lines such as `zstd 1.6.0-2 -> 1.6.0-3`, as `checkupdates`, `yay` and `paru` print them.
pub fn parse_pacman_updates(output: &str) -> Vec<PackageUpdate> {
    output
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (name, installed_version, arrow, new_version) =
                (words.next()?, words.next()?, words.next()?, words.next()?);
            (arrow == "->").then(|| PackageUpdate {
                name: name.to_owned(),
                installed_version: installed_version.to_owned(),
                new_version: new_version.to_owned(),
                ..PackageUpdate::default()
            })
        })
        .collect()
}

/// The two lines per package of `pacman -Ss`, `yay -Ss` and `paru -Ss`. A package that is in
/// several repositories is only listed once, for the one that wins.
pub fn parse_pacman_search(output: &str) -> Vec<AvailablePackage> {
    let mut packages: Vec<AvailablePackage> = Vec::new();
    let mut is_repeated = false;
    for line in output.lines() {
        if line.starts_with(char::is_whitespace) {
            if let Some(package) = packages.last_mut().filter(|_| !is_repeated) {
                package.description = line.trim().to_owned();
            }
            continue;
        }
        let mut words = line.split_whitespace();
        let Some((repository, name)) = words.next().and_then(|word| word.split_once('/')) else { continue };
        is_repeated = packages.iter().any(|package| package.name == name);
        if !is_repeated {
            packages.push(AvailablePackage {
                name: name.to_owned(),
                version: words.next().unwrap_or_default().to_owned(),
                description: String::new(),
                repository: repository.to_owned(),
                is_installed: line.to_lowercase().contains("[installed") || line.contains("(Installed"),
            });
        }
    }
    packages
}

fn lines(output: &str) -> Vec<String> {
    output.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
}
