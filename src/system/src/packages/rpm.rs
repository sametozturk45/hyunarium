//! Fedora (dnf) and openSUSE (zypper). Both store packages in the rpm database.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{
    AvailablePackage, Package, PackageCache, PackageManager, PackageManagerKind, PackageUpdate, with_names,
};
use crate::command::{self, Invocation};
use crate::disk_usage::DiskUsage;
use crate::environment::Environment;
use crate::error::Result;

const QUERY_FORMAT: &str = "%{NAME}\\t%{VERSION}-%{RELEASE}\\t%{SIZE}\\t%{INSTALLTIME}\\t%{SUMMARY}\\n";
const OWNER_FORMAT: &str = "[%{=NAME}\\t%{FILENAMES}\\n]";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frontend {
    Dnf,
    Zypper,
}

#[derive(Debug, Clone, Copy)]
pub struct Rpm {
    frontend: Frontend,
}

impl Rpm {
    /// `None` when the rpm tool exists but no supported package manager does.
    pub fn from_host() -> Option<Self> {
        let frontend = if command::is_installed("dnf") {
            Frontend::Dnf
        } else if command::is_installed("zypper") {
            Frontend::Zypper
        } else {
            return None;
        };
        Some(Self { frontend })
    }

    fn cache_directories(self) -> &'static [&'static str] {
        match self.frontend {
            Frontend::Dnf => &["/var/cache/libdnf5", "/var/cache/dnf"],
            Frontend::Zypper => &["/var/cache/zypp/packages"],
        }
    }
}

impl PackageManager for Rpm {
    fn kind(&self) -> PackageManagerKind {
        PackageManagerKind::Rpm
    }

    fn installed(&self) -> Result<Vec<Package>> {
        let output = command::run("rpm", &["-qa", "--qf", QUERY_FORMAT])?;
        let requested = match self.frontend {
            Frontend::Dnf => {
                command::run("dnf", &["-C", "-q", "repoquery", "--userinstalled", "--qf", "%{name}\\n"]).ok()
            }
            Frontend::Zypper => None,
        };
        Ok(parse_rpm_packages(&output, requested.as_deref()))
    }

    fn desktop_file_owners(&self, _packages: &[Package]) -> Result<HashMap<PathBuf, String>> {
        let output = command::run("rpm", &["-qa", "--qf", OWNER_FORMAT])?;
        Ok(output
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(_, path)| path.starts_with("/usr/share/applications/") && path.ends_with(".desktop"))
            .map(|(name, path)| (PathBuf::from(path), name.to_owned()))
            .collect())
    }

    fn orphans(&self) -> Result<Vec<String>> {
        match self.frontend {
            Frontend::Dnf => command::run(
                "dnf",
                &["-C", "-q", "repoquery", "--unneeded", "--qf", "%{name}\\n"],
            )
            .map(|output| {
                output.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect()
            }),
            Frontend::Zypper => command::run("zypper", &["--non-interactive", "packages", "--unneeded"])
                .map(|output| parse_zypper_unneeded(&output)),
        }
    }

    /// `rpm --test` fails and names the dependents when another package still needs this
    /// one. When it passes, exactly this package is removed (see [`Self::removal`]).
    fn removal_plan(&self, package_names: &[String]) -> Result<Vec<String>> {
        command::run("rpm", &with_names(&["-e", "--test"], package_names))?;
        Ok(package_names.to_vec())
    }

    /// Unused dependencies are left alone so the plan above stays exact; they show up on
    /// the cleanup page afterwards.
    fn removal(&self, package_names: &[String]) -> Invocation {
        let (program, options): (&str, &[&str]) = match self.frontend {
            Frontend::Dnf => ("dnf", &["remove", "-y", "--setopt=clean_requirements_on_remove=False"]),
            Frontend::Zypper => ("zypper", &["--non-interactive", "remove"]),
        };
        Invocation::new(
            program,
            options.iter().map(|option| (*option).to_owned()).chain(package_names.iter().cloned()),
        )
    }

    fn updates(&self, _environment: &Environment) -> Result<Vec<PackageUpdate>> {
        /// Exit code for "there are updates".
        const UPDATES_FOUND: i32 = 100;
        match self.frontend {
            Frontend::Dnf => command::run_accepting("dnf", &["-q", "check-update"], &[UPDATES_FOUND])
                .map(|output| parse_dnf_updates(&output)),
            Frontend::Zypper => command::run("zypper", &["--non-interactive", "list-updates"])
                .map(|output| parse_zypper_updates(&output)),
        }
    }

    fn update_everything(&self) -> Vec<Invocation> {
        vec![match self.frontend {
            Frontend::Dnf => Invocation::new("dnf", ["upgrade", "--refresh", "-y"]),
            // Leap only knows `update`, Tumbleweed also accepts it.
            Frontend::Zypper => Invocation::new("zypper", ["--non-interactive", "update"]),
        }]
    }

    fn search(&self, words: &str) -> Result<Vec<AvailablePackage>> {
        const NOTHING_FOUND: [i32; 2] = [1, 104];
        let words: Vec<&str> = words.split_whitespace().collect();
        let output = match self.frontend {
            Frontend::Dnf => {
                let patterns: Vec<String> = words.iter().map(|word| format!("*{word}*")).collect();
                let options =
                    ["-q", "repoquery", "--latest-limit=1", "--qf", "%{name}|%{version}|%{summary}\\n"];
                let arguments: Vec<&str> =
                    options.into_iter().chain(patterns.iter().map(String::as_str)).collect();
                command::run_accepting("dnf", &arguments, &NOTHING_FOUND)?
            }
            Frontend::Zypper => {
                let arguments: Vec<&str> =
                    ["--non-interactive", "search", "--"].into_iter().chain(words).collect();
                let table = command::run_accepting("zypper", &arguments, &NOTHING_FOUND)?;
                // `S | Name | Summary | Type`
                let rows = table.lines().map(|line| line.split('|').map(str::trim).collect::<Vec<_>>());
                rows.filter(|cells| cells.len() == 4 && cells[1] != "Name")
                    .map(|cells| format!("{}||{}\n", cells[1], cells[2]))
                    .collect()
            }
        };
        Ok(output
            .lines()
            .filter_map(|line| {
                let mut fields = line.splitn(3, '|');
                Some(AvailablePackage {
                    name: fields.next().filter(|name| !name.is_empty())?.to_owned(),
                    version: fields.next()?.to_owned(),
                    description: fields.next()?.to_owned(),
                    ..AvailablePackage::default()
                })
            })
            .collect())
    }

    fn installation(&self, package_names: &[String]) -> Invocation {
        let (program, options): (&str, &[&str]) = match self.frontend {
            Frontend::Dnf => ("dnf", &["install", "-y"]),
            Frontend::Zypper => ("zypper", &["--non-interactive", "install"]),
        };
        Invocation::new(
            program,
            options.iter().map(|option| (*option).to_owned()).chain(package_names.iter().cloned()),
        )
    }

    fn cache(&self) -> Option<PackageCache> {
        let directories = self.cache_directories();
        Some(PackageCache {
            directory: PathBuf::from(directories[0]),
            reclaimable_bytes: directories.iter().map(|path| DiskUsage::of(Path::new(path)).bytes).sum(),
        })
    }

    fn cache_cleanup(&self) -> Option<Invocation> {
        Some(match self.frontend {
            Frontend::Dnf => Invocation::new("dnf", ["clean", "packages"]),
            Frontend::Zypper => Invocation::new("zypper", ["--non-interactive", "clean"]),
        })
    }
}

/// `requested` lists the packages the user asked for; without it all count as requested.
pub fn parse_rpm_packages(query_output: &str, requested: Option<&str>) -> Vec<Package> {
    let requested: Option<HashSet<&str>> =
        requested.map(|names| names.lines().map(str::trim).filter(|name| !name.is_empty()).collect());
    query_output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\t');
            let name = fields.next()?.to_owned();
            // Imported signing keys are listed like packages.
            if name == "gpg-pubkey" {
                return None;
            }
            Some(Package {
                version: fields.next()?.to_owned(),
                installed_bytes: fields.next()?.parse().unwrap_or(0),
                installed_at: fields.next()?.parse().ok(),
                description: fields.next()?.to_owned(),
                is_explicit: requested.as_ref().is_none_or(|names| names.contains(name.as_str())),
                name,
                ..Package::default()
            })
        })
        .collect()
}

/// Lines such as `vim.x86_64  2:9.1-1.fc41  updates`. Replaced packages follow under a heading.
pub fn parse_dnf_updates(output: &str) -> Vec<PackageUpdate> {
    output
        .lines()
        .take_while(|line| !line.starts_with("Obsoleting"))
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let [package, version, _repository] = words[..] else { return None };
            let (name, _architecture) = package.rsplit_once('.')?;
            Some(PackageUpdate {
                name: name.to_owned(),
                new_version: version.to_owned(),
                ..PackageUpdate::default()
            })
        })
        .collect()
}

/// The table `S | Repository | Name | Current Version | Available Version | Arch`.
pub fn parse_zypper_updates(output: &str) -> Vec<PackageUpdate> {
    output
        .lines()
        .filter(|line| line.starts_with('v'))
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            Some(PackageUpdate {
                name: (*cells.get(2)?).to_owned(),
                installed_version: (*cells.get(3)?).to_owned(),
                new_version: (*cells.get(4)?).to_owned(),
                ..PackageUpdate::default()
            })
        })
        .collect()
}

/// The third column of the table `zypper packages` prints.
pub fn parse_zypper_unneeded(output: &str) -> Vec<String> {
    output
        .lines()
        .filter(|line| line.starts_with('i'))
        .filter_map(|line| line.split('|').nth(2))
        .map(|name| name.trim().to_owned())
        .collect()
}
