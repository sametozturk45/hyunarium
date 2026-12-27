//! Debian, Ubuntu and their relatives.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::{fs, time::UNIX_EPOCH};

use super::{
    AvailablePackage, Package, PackageCache, PackageManager, PackageManagerKind, PackageUpdate, with_names,
};
use crate::command::{self, Invocation};
use crate::disk_usage::DiskUsage;
use crate::environment::Environment;
use crate::error::Result;

const INFORMATION_DIRECTORY: &str = "/var/lib/dpkg/info";
const CACHE_DIRECTORY: &str = "/var/cache/apt/archives";
const QUERY_FORMAT: &str =
    "${db:Status-Abbrev}\t${Package}\t${Version}\t${Installed-Size}\t${binary:Summary}\n";

#[derive(Debug, Clone, Copy)]
pub struct Dpkg;

impl PackageManager for Dpkg {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Dpkg
    }

    fn installed(&self) -> Result<Vec<Package>> {
        let output = command::run("dpkg-query", &["-W", "-f", QUERY_FORMAT])?;
        let manual_packages = command::run_lenient("apt-mark", &["showmanual"])?;
        let mut packages = parse_dpkg_packages(&output, &manual_packages);
        for package in &mut packages {
            // dpkg keeps no date; the file list is written when the package is installed.
            package.installed_at = fs::metadata(format!("{INFORMATION_DIRECTORY}/{}.list", package.name))
                .and_then(|metadata| metadata.modified())
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|elapsed| elapsed.as_secs());
        }
        Ok(packages)
    }

    fn desktop_file_owners(&self, _packages: &[Package]) -> Result<HashMap<PathBuf, String>> {
        // Prints `package: path` lines; exits with an error when nothing matches.
        let output = command::run_lenient("dpkg-query", &["-S", "/usr/share/applications/*.desktop"])?;
        Ok(output
            .lines()
            .filter_map(|line| line.split_once(": "))
            .filter_map(|(owners, path)| {
                let owner = owners.split(',').next()?.split(':').next()?;
                Some((PathBuf::from(path), owner.to_owned()))
            })
            .collect())
    }

    fn orphans(&self) -> Result<Vec<String>> {
        command::run("apt-get", &["--simulate", "autoremove"]).map(|output| parse_simulated_removals(&output))
    }

    fn removal_plan(&self, package_names: &[String]) -> Result<Vec<String>> {
        command::run("apt-get", &with_names(&["--simulate", "purge", "--auto-remove"], package_names))
            .map(|output| parse_simulated_removals(&output))
    }

    fn removal(&self, package_names: &[String]) -> Invocation {
        let options = ["purge", "--auto-remove", "--yes"].map(str::to_owned);
        Invocation::new("apt-get", options.into_iter().chain(package_names.iter().cloned()))
    }

    /// From the package lists on disk, which the system refreshes about once a day.
    fn updates(&self, _environment: &Environment) -> Result<Vec<PackageUpdate>> {
        command::run("apt", &["list", "--upgradable"]).map(|output| parse_apt_updates(&output))
    }

    fn update_everything(&self) -> Vec<Invocation> {
        vec![
            Invocation::new("apt-get", ["update"]),
            Invocation::new("apt-get", ["upgrade", "--with-new-pkgs", "--yes"]),
        ]
    }

    fn search(&self, words: &str) -> Result<Vec<AvailablePackage>> {
        let arguments: Vec<&str> = ["search", "--"].into_iter().chain(words.split_whitespace()).collect();
        command::run("apt-cache", &arguments).map(|output| parse_apt_search(&output))
    }

    fn installation(&self, package_names: &[String]) -> Invocation {
        let options = ["install", "--yes"].map(str::to_owned);
        Invocation::new("apt-get", options.into_iter().chain(package_names.iter().cloned()))
    }

    fn cache(&self) -> Option<PackageCache> {
        let directory = Path::new(CACHE_DIRECTORY);
        Some(PackageCache {
            directory: directory.to_owned(),
            reclaimable_bytes: DiskUsage::of(directory).bytes,
        })
    }

    fn cache_cleanup(&self) -> Option<Invocation> {
        Some(Invocation::new("apt-get", ["clean"]))
    }
}

pub fn parse_dpkg_packages(query_output: &str, manual_packages: &str) -> Vec<Package> {
    let manual_packages: HashSet<&str> =
        manual_packages.lines().filter_map(|line| line.trim().split(':').next()).collect();
    query_output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\t');
            // `ii` = should be installed and is installed.
            if !fields.next()?.starts_with("ii") {
                return None;
            }
            let name = fields.next()?.to_owned();
            Some(Package {
                version: fields.next()?.to_owned(),
                // Counted in KiB.
                installed_bytes: fields.next()?.trim().parse::<u64>().unwrap_or(0) * 1024,
                description: fields.next()?.to_owned(),
                is_explicit: manual_packages.contains(name.as_str()),
                name,
                ..Package::default()
            })
        })
        .collect()
}

/// Lines such as `vim/jammy-updates 2:8.2-2 amd64 [upgradable from: 2:8.2-1]`.
pub fn parse_apt_updates(output: &str) -> Vec<PackageUpdate> {
    output
        .lines()
        .filter_map(|line| {
            let (package, old) = line.split_once(" [upgradable from: ")?;
            let mut words = package.split_whitespace();
            Some(PackageUpdate {
                name: words.next()?.split('/').next()?.to_owned(),
                new_version: words.next()?.to_owned(),
                installed_version: old.trim_end_matches(']').to_owned(),
                ..PackageUpdate::default()
            })
        })
        .collect()
}

/// Lines such as `vlc - multimedia player and streamer`.
pub fn parse_apt_search(output: &str) -> Vec<AvailablePackage> {
    output
        .lines()
        .filter_map(|line| line.split_once(" - "))
        .map(|(name, description)| AvailablePackage {
            name: name.to_owned(),
            description: description.to_owned(),
            ..AvailablePackage::default()
        })
        .collect()
}

/// Package names of the `Remv` / `Purg` lines of a simulated `apt-get` run.
pub fn parse_simulated_removals(output: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in output.lines() {
        let mut words = line.split_whitespace();
        if !matches!(words.next(), Some("Remv" | "Purg")) {
            continue;
        }
        if let Some(name) = words.next().and_then(|word| word.split(':').next())
            && !names.iter().any(|known_name| known_name == name)
        {
            names.push(name.to_owned());
        }
    }
    names
}
