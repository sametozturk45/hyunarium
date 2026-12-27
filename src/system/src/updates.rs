//! Newer versions of everything that is installed: distribution packages, Flatpak
//! applications and packages built from the AUR.

use std::path::{Path, PathBuf};

use crate::command::{self, Invocation};
use crate::environment::Environment;
use crate::error::{Error, Result};
use crate::launcher;
use crate::packages::{self, PackageManagerKind, PackageUpdate, parse_pacman_updates};
use crate::snapshots;

/// Programs that build packages from the AUR, most common first.
const BUILD_HELPERS: [&str; 2] = ["paru", "yay"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UpdateSource {
    Packages(PackageManagerKind),
    /// Built on this computer from the Arch User Repository.
    UserRepository,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub source: UpdateSource,
    pub package: PackageUpdate,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UpdateReport {
    pub updates: Vec<Update>,
    /// Sources that could not be asked.
    pub errors: Vec<Error>,
    /// Configuration files that came with an update but did not replace the changed one.
    pub pending_configuration: Vec<PathBuf>,
    /// The running kernel was replaced; new devices only work after a restart.
    pub needs_restart_now: bool,
}

/// The installed program that builds AUR packages.
pub fn build_helper() -> Option<&'static str> {
    BUILD_HELPERS.into_iter().find(|helper| command::is_installed(helper))
}

/// Asks all sources at the same time; each of them needs the network for some seconds.
pub fn check(environment: &Environment) -> UpdateReport {
    let managers = packages::detect(environment);
    let mut report = UpdateReport {
        pending_configuration: pending_configuration(Path::new("/etc")),
        needs_restart_now: needs_restart(),
        ..UpdateReport::default()
    };
    std::thread::scope(|scope| {
        let mut tasks: Vec<_> = managers
            .iter()
            .map(|manager| {
                let source = UpdateSource::Packages(manager.kind());
                scope.spawn(move || (source, manager.updates(environment)))
            })
            .collect();
        if let Some(helper) = build_helper() {
            tasks.push(scope.spawn(move || {
                // Exits with an error when there is nothing to update.
                let output = command::run_accepting(helper, &["-Qua", "--color=never"], &[1]);
                (UpdateSource::UserRepository, output.map(|output| parse_pacman_updates(&output)))
            }));
        }
        for (source, result) in tasks.into_iter().filter_map(|task| task.join().ok()) {
            match result {
                Ok(updates) => {
                    report.updates.extend(updates.into_iter().map(|package| Update { source, package }));
                }
                Err(error) => report.errors.push(error),
            }
        }
    });
    report
}

/// Brings all packages of one manager up to date and reports every line of the output.
/// Before the system itself changes, a snapshot is made where nothing else does that.
pub fn install(
    environment: &Environment,
    kind: PackageManagerKind,
    snapshot_description: &str,
    report: &mut dyn FnMut(&str),
) -> Result<()> {
    let manager = packages::find(environment, kind)?;
    let steps = manager.update_everything();
    if !manager.needs_root() {
        return steps.iter().try_for_each(|step| command::run_reporting(step, report));
    }
    let snapshot = snapshots::is_available() && !snapshots::is_made_by_package_manager();
    let snapshot = snapshot.then(|| snapshots::creation(snapshot_description));
    let steps: Vec<Invocation> = snapshot.into_iter().chain(steps).collect();
    command::run_steps_as_root(&steps, report)
}

/// AUR packages run build scripts strangers wrote, so the user sees them in a terminal and
/// answers the questions of the helper there.
pub fn open_build_helper(environment: &Environment, closing_text: &str) -> Result<()> {
    let helper = build_helper().ok_or_else(|| Error::MissingProgram(BUILD_HELPERS[0].to_owned()))?;
    launcher::run_in_terminal(environment, &Invocation::new(helper, ["-Sua"]), closing_text)
}

/// Whether the computer has to be restarted to use what is already installed.
pub fn needs_restart() -> bool {
    let release = rustix::system::uname().release().to_string_lossy().into_owned();
    let has_module_folder = Path::new("/usr/lib/modules").is_dir();
    let is_kernel_gone = has_module_folder && !Path::new("/usr/lib/modules").join(release).exists();
    is_kernel_gone || Path::new("/run/reboot-required").exists()
}

/// Whether an update of this package only takes effect after a restart.
pub fn takes_effect_after_restart(package_name: &str) -> bool {
    const EXACT: [&str; 7] =
        ["systemd", "glibc", "libc6", "dbus-broker", "amd-ucode", "intel-ucode", "linux-firmware"];
    let is_kernel = package_name.starts_with("linux") && packages::is_essential(package_name)
        || package_name.starts_with("kernel-");
    is_kernel || EXACT.contains(&package_name) || package_name.starts_with("nvidia")
}

/// `.pacnew`, `.rpmnew` and `.dpkg-dist` files. Folders only root may enter are skipped.
pub fn pending_configuration(directory: &Path) -> Vec<PathBuf> {
    const EXTENSIONS: [&str; 3] = ["pacnew", "rpmnew", "dpkg-dist"];
    let mut found = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        let Ok(children) = std::fs::read_dir(directory) else { continue };
        for child in children.flatten() {
            // `file_type` does not follow links.
            if child.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(child.path());
            } else if child
                .path()
                .extension()
                .is_some_and(|extension| EXTENSIONS.iter().any(|known| extension.eq_ignore_ascii_case(known)))
            {
                found.push(child.path());
            }
        }
    }
    found.sort();
    found
}
