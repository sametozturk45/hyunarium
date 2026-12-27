//! Package managers behind one interface (strategy pattern): one implementation per tool,
//! chosen at run time by looking at what is installed.

mod dpkg;
mod flatpak;
mod pacman;
mod rpm;

use std::collections::HashMap;
use std::path::PathBuf;

use crate::command::{self, Invocation};
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};

pub use dpkg::{Dpkg, parse_apt_search, parse_apt_updates, parse_dpkg_packages, parse_simulated_removals};
pub use flatpak::{Flatpak, parse_flatpak_applications, parse_flatpak_size, parse_flatpak_updates};
pub use pacman::{Pacman, parse_pacman_description, parse_pacman_search, parse_pacman_updates};
pub use rpm::{Rpm, parse_dnf_updates, parse_rpm_packages, parse_zypper_unneeded, parse_zypper_updates};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PackageManagerKind {
    Pacman,
    Dpkg,
    Rpm,
    Flatpak,
}

impl PackageManagerKind {
    pub const ALL: [Self; 4] = [Self::Pacman, Self::Dpkg, Self::Rpm, Self::Flatpak];
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Package {
    /// The name the package manager uses; the application id for flatpak.
    pub name: String,
    /// Display name, when it differs from `name`.
    pub title: Option<String>,
    pub version: String,
    pub description: String,
    pub installed_bytes: u64,
    /// Seconds since the epoch.
    pub installed_at: Option<u64>,
    /// Installed on request of the user, not as a dependency.
    pub is_explicit: bool,
    /// Repository the package came from.
    pub repository: Option<String>,
}

/// A newer version of an installed package.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackageUpdate {
    pub name: String,
    pub title: Option<String>,
    /// Empty when the tool does not say it.
    pub installed_version: String,
    pub new_version: String,
    pub download_bytes: Option<u64>,
}

/// A package from a repository that may or may not be installed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AvailablePackage {
    pub name: String,
    pub version: String,
    pub description: String,
    pub repository: String,
    pub is_installed: bool,
}

/// The package cache a manager keeps after installing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageCache {
    pub directory: PathBuf,
    /// Bytes [`PackageManager::cache_cleanup`] would free.
    pub reclaimable_bytes: u64,
}

pub trait PackageManager: Send + Sync {
    fn kind(&self) -> PackageManagerKind;

    fn installed(&self) -> Result<Vec<Package>>;

    /// Which package installed which `.desktop` file.
    fn desktop_file_owners(&self, packages: &[Package]) -> Result<HashMap<PathBuf, String>>;

    /// Dependencies nothing needs any more.
    fn orphans(&self) -> Result<Vec<String>>;

    /// All packages that would go when the given ones are removed. Changes nothing.
    fn removal_plan(&self, package_names: &[String]) -> Result<Vec<String>>;

    /// The command that removes the packages.
    fn removal(&self, package_names: &[String]) -> Invocation;

    /// Whether [`PackageManager::removal`] has to run as root.
    fn needs_root(&self) -> bool {
        true
    }

    /// Newer versions in the repositories. May use the network.
    fn updates(&self, environment: &Environment) -> Result<Vec<PackageUpdate>>;

    /// The commands that bring everything up to date, in this order. Updating only some
    /// packages of a distribution is not supported by most of them and breaks programs.
    fn update_everything(&self) -> Vec<Invocation>;

    /// Packages whose name or description contains the words.
    fn search(&self, words: &str) -> Result<Vec<AvailablePackage>>;

    fn installation(&self, package_names: &[String]) -> Invocation;

    fn cache(&self) -> Option<PackageCache> {
        None
    }

    /// The command that cleans the package cache.
    fn cache_cleanup(&self) -> Option<Invocation> {
        None
    }
}

/// All package managers of this computer.
pub fn detect(environment: &Environment) -> Vec<Box<dyn PackageManager>> {
    let mut managers: Vec<Box<dyn PackageManager>> = Vec::new();
    if command::is_installed("pacman") {
        managers.push(Box::new(Pacman::from_host()));
    } else if command::is_installed("dpkg-query") && command::is_installed("apt-get") {
        managers.push(Box::new(Dpkg));
    } else if command::is_installed("rpm")
        && let Some(rpm) = Rpm::from_host()
    {
        managers.push(Box::new(rpm));
    }
    if command::is_installed("flatpak") {
        managers.push(Box::new(Flatpak::new(environment)));
    }
    managers
}

pub fn find(environment: &Environment, kind: PackageManagerKind) -> Result<Box<dyn PackageManager>> {
    detect(environment)
        .into_iter()
        .find(|manager| manager.kind() == kind)
        .ok_or_else(|| Error::MissingProgram(format!("{kind:?}").to_lowercase()))
}

/// What removing packages would take away. Fails when that includes an essential package.
pub fn plan_removal(
    environment: &Environment,
    kind: PackageManagerKind,
    names: &[String],
) -> Result<Vec<String>> {
    names.iter().try_for_each(|name| command::validate_name(name))?;
    let plan = find(environment, kind)?.removal_plan(names)?;
    ensure_not_essential(&plan)?;
    Ok(plan)
}

/// Removes packages; the plan is checked again because the system may have changed.
pub fn remove(environment: &Environment, kind: PackageManagerKind, names: &[String]) -> Result<()> {
    plan_removal(environment, kind, names)?;
    let manager = find(environment, kind)?;
    let invocation = manager.removal(names);
    if manager.needs_root() {
        command::run_as_root(&invocation)?;
    } else {
        let arguments: Vec<&str> = invocation.arguments.iter().map(String::as_str).collect();
        command::run(&invocation.program, &arguments)?;
    }
    Ok(())
}

/// Installs packages and reports every line of the output.
pub fn install(
    environment: &Environment,
    kind: PackageManagerKind,
    names: &[String],
    report: &mut dyn FnMut(&str),
) -> Result<()> {
    names.iter().try_for_each(|name| command::validate_name(name))?;
    let manager = find(environment, kind)?;
    let invocation = manager.installation(names);
    if manager.needs_root() {
        command::run_steps_as_root(&[invocation], report)
    } else {
        command::run_reporting(&invocation, report)
    }
}

fn with_names<'a>(options: &[&'a str], names: &'a [String]) -> Vec<&'a str> {
    options.iter().copied().chain(names.iter().map(String::as_str)).collect()
}

pub fn ensure_not_essential(package_names: &[String]) -> Result<()> {
    match package_names.iter().find(|name| is_essential(name)) {
        Some(name) => Err(Error::Refused(Refusal::EssentialPackage(name.clone()))),
        None => Ok(()),
    }
}

/// Packages whose removal leaves a computer that does not boot or cannot repair itself.
pub fn is_essential(package_name: &str) -> bool {
    const ESSENTIAL: &[&str] = &[
        "apt",
        "base",
        "base-files",
        "bash",
        "coreutils",
        "dbus",
        "dnf",
        "dnf5",
        "dpkg",
        "filesystem",
        "glibc",
        "grub",
        "init",
        "kernel",
        "kernel-core",
        "kernel-default",
        "libc6",
        "limine",
        "linux-firmware",
        "login",
        "mkinitcpio",
        "pacman",
        "pam",
        "polkit",
        "rpm",
        "shadow",
        "sudo",
        "systemd",
        "systemd-libs",
        "udev",
        "util-linux",
        "zypper",
    ];
    let is_kernel = package_name == "linux"
        || package_name.starts_with("linux-image")
        || ["linux-lts", "linux-zen", "linux-hardened", "linux-cachyos"].iter().any(|kernel| {
            package_name.strip_prefix(kernel).is_some_and(|rest| {
                !["-headers", "-docs", "-nvidia", "-zfs", "-dbg"].iter().any(|part| rest.contains(part))
            })
        });
    is_kernel || ESSENTIAL.contains(&package_name)
}
