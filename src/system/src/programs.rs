//! Joins processes into the programs people know: all processes of a browser, or everything
//! Wine and Steam start for one game.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::applications::{Catalog, MenuState, Origin};
use crate::environment::Environment;
use crate::icons::IconFinder;
use crate::identity::{normalize, without_package_suffix};
use crate::leftovers::names_of;
use crate::processes::{Process, is_interpreter, script_of};
use crate::wine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgramKind {
    /// Has a menu entry or is a game.
    Application,
    /// Services and helpers of the system.
    Background,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Stays the same between samples.
    pub key: String,
    pub name: String,
    pub icon: Option<PathBuf>,
    pub kind: ProgramKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Usage {
    pub cpu: f32,
    pub memory_bytes: u64,
    pub disk_rate: Option<f64>,
    pub graphics: Option<f32>,
    pub graphics_memory_bytes: u64,
}

impl From<&Process> for Usage {
    fn from(process: &Process) -> Self {
        Self {
            cpu: process.cpu_usage,
            memory_bytes: process.memory_bytes,
            disk_rate: process.disk_rate,
            graphics: process.graphics_usage,
            graphics_memory_bytes: process.graphics_memory_bytes,
        }
    }
}

impl std::iter::Sum for Usage {
    fn sum<Iter: Iterator<Item = Self>>(usages: Iter) -> Self {
        usages.fold(Self::default(), |sum, usage| Self {
            cpu: sum.cpu + usage.cpu,
            memory_bytes: sum.memory_bytes + usage.memory_bytes,
            disk_rate: add(sum.disk_rate, usage.disk_rate),
            graphics: add(sum.graphics, usage.graphics).map(|value| value.min(100.0)),
            graphics_memory_bytes: sum.graphics_memory_bytes + usage.graphics_memory_bytes,
        })
    }
}

fn add<Number: std::ops::Add<Output = Number>>(
    left: Option<Number>,
    right: Option<Number>,
) -> Option<Number> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left + right),
        (left, right) => left.or(right),
    }
}

/// A process with the processes it started, as far as they belong to the same program.
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessNode {
    pub process: Process,
    pub children: Vec<ProcessNode>,
    /// Of the process and everything below it.
    pub total: Usage,
}

impl ProcessNode {
    /// The process and everything below it, parents first.
    pub fn processes(&self) -> Vec<&Process> {
        let mut processes = vec![&self.process];
        processes.extend(self.children.iter().flat_map(Self::processes));
        processes
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProgramGroup {
    pub program: Arc<Program>,
    /// Processes that were not started by another process of the group.
    pub roots: Vec<ProcessNode>,
    pub total: Usage,
}

impl ProgramGroup {
    pub fn processes(&self) -> Vec<&Process> {
        self.roots.iter().flat_map(ProcessNode::processes).collect()
    }
}

/// They start the programs of the whole session, which therefore do not belong to them.
const SESSION_PROGRAMS: [&str; 36] = [
    "(sd-pam)",
    "Hyprland",
    "cinnamon",
    "cosmic-session",
    "dbus-broker",
    "dbus-broker-launch",
    "dbus-daemon",
    "gdm",
    "gdm-session-worker",
    "gnome-session-binary",
    "gnome-session-service",
    "gnome-shell",
    "greetd",
    "i3",
    "init",
    "kded6",
    "ksmserver",
    "kwin_wayland",
    "kwin_x11",
    "labwc",
    "lightdm",
    "login",
    "mate-session",
    "niri",
    "plasma_session",
    "plasmashell",
    "river",
    "sddm",
    "sddm-helper",
    "start-hyprland",
    "sway",
    "systemd",
    "uwsm",
    "wayfire",
    "xfce4-panel",
    "xfce4-session",
];

/// Parts of one service that are started separately.
const FAMILIES: [(&str, &[&str]); 5] = [
    ("Docker", &["containerd", "containerd-shim-runc-v2", "docker-proxy", "dockerd"]),
    ("PipeWire", &["pipewire", "pipewire-pulse", "wireplumber"]),
    ("D-Bus", &["dbus-broker", "dbus-broker-launch", "dbus-daemon"]),
    ("SDDM", &["sddm", "sddm-helper"]),
    ("Tailscale", &["tailscaled"]),
];

/// Knows the installed applications and remembers what it found out about processes.
pub struct ProgramResolver {
    environment: Environment,
    catalog: Arc<Catalog>,
    icons: IconFinder,
    /// Positions in the catalog by normalized name.
    names: HashMap<String, usize>,
    entry_ids: HashMap<String, usize>,
    /// Answers by process origin; most processes stay the same between samples.
    identities: HashMap<usize, (std::sync::Weak<crate::processes::ProcessOrigin>, Option<Arc<Program>>)>,
    background_programs: HashMap<String, Arc<Program>>,
}

impl ProgramResolver {
    pub fn new(environment: &Environment, catalog: Arc<Catalog>, icons: IconFinder) -> Self {
        let mut names = HashMap::new();
        let mut entry_ids = HashMap::new();
        // Packages know their program; own shortcuts often start the program of a package.
        let mut order: Vec<usize> =
            (0..catalog.software.len()).filter(|index| catalog.software[*index].entry.is_some()).collect();
        order.sort_by_key(|index| {
            let software = &catalog.software[*index];
            (software.origin == Origin::Local, software.menu_state != MenuState::Visible)
        });
        let mut packages = HashMap::new();
        for index in order {
            let software = &catalog.software[index];
            if let Some(entry_id) = &software.entry_id {
                entry_ids.entry(normalize(entry_id.trim_end_matches(".desktop"))).or_insert(index);
            }
            // Every Steam game starts `steam`; games are recognized by their number.
            if matches!(software.origin, Origin::Steam { .. }) {
                continue;
            }
            // One package may have several entries for the same program.
            let representative = match software.package() {
                Some(package) => *packages.entry(package).or_insert(index),
                None => index,
            };
            for name in names_of(software) {
                names.entry(name).or_insert(representative);
            }
        }
        Self {
            environment: environment.clone(),
            catalog,
            icons,
            names,
            entry_ids,
            identities: HashMap::new(),
            background_programs: HashMap::new(),
        }
    }

    pub fn group(&mut self, processes: &[Process]) -> Vec<ProgramGroup> {
        let positions: HashMap<u32, usize> =
            processes.iter().enumerate().map(|(index, process)| (process.pid, index)).collect();
        self.identities.retain(|_, (origin, _)| origin.strong_count() > 0);
        let identities: Vec<Option<Arc<Program>>> =
            processes.iter().map(|process| self.identify(process)).collect();

        let programs: Vec<Arc<Program>> = (0..processes.len())
            .map(|start| {
                let mut index = start;
                // Ids can be reused, so parents could form a circle.
                for _ in 0..processes.len() {
                    if let Some(program) = &identities[index] {
                        return Arc::clone(program);
                    }
                    let parent = positions.get(&processes[index].parent_pid).copied();
                    match parent.filter(|parent| !is_session_program(&processes[*parent])) {
                        Some(parent) if !is_session_program(&processes[index]) => index = parent,
                        _ => break,
                    }
                }
                self.background_program(&processes[index])
            })
            .collect();

        let mut members: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, program) in programs.iter().enumerate() {
            members.entry(&program.key).or_default().push(index);
        }
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut is_root = vec![true; processes.len()];
        for (index, process) in processes.iter().enumerate() {
            if let Some(parent) = positions.get(&process.parent_pid)
                && programs[*parent].key == programs[index].key
                // Started before its parent: the id of the real parent was reused.
                && processes[*parent].started_at <= process.started_at
                && *parent != index
            {
                children.entry(*parent).or_default().push(index);
                is_root[index] = false;
            }
        }
        members
            .into_values()
            .map(|indices| {
                let roots: Vec<ProcessNode> = indices
                    .iter()
                    .filter(|index| is_root[**index])
                    .map(|index| build_node(processes, &children, *index))
                    .collect();
                ProgramGroup {
                    program: Arc::clone(&programs[indices[0]]),
                    total: roots.iter().map(|node| node.total).sum(),
                    roots,
                }
            })
            .collect()
    }

    /// The program a process names itself, without looking at its parents.
    fn identify(&mut self, process: &Process) -> Option<Arc<Program>> {
        let key = Arc::as_ptr(&process.origin) as usize;
        if let Some((origin, program)) = self.identities.get(&key)
            && std::ptr::eq(origin.as_ptr(), Arc::as_ptr(&process.origin))
        {
            return program.clone();
        }
        let program = self
            .steam_game(process)
            .or_else(|| self.windows_program(process))
            .or_else(|| self.installed_application(process))
            .map(Arc::new);
        self.identities.insert(key, (Arc::downgrade(&process.origin), program.clone()));
        program
    }

    fn steam_game(&self, process: &Process) -> Option<Program> {
        let id = process.origin.steam_application_id.as_ref()?;
        let game = self.catalog.steam.iter().find(|game| game.id == *id)?;
        Some(Program {
            key: format!("steam:{id}"),
            name: game.name.clone(),
            icon: game.icon.clone(),
            kind: ProgramKind::Application,
        })
    }

    /// Everything in one prefix belongs together, including the services of Wine.
    fn windows_program(&self, process: &Process) -> Option<Program> {
        let prefix = process.origin.wine_prefix.as_deref()?;
        let identity = wine::identify_prefix(&self.environment, &self.catalog, prefix);
        Some(Program {
            key: format!("wine:{}", prefix.display()),
            name: identity.name,
            icon: identity.icon.or_else(|| self.icons.find("wine")),
            kind: ProgramKind::Application,
        })
    }

    fn installed_application(&self, process: &Process) -> Option<Program> {
        let origin = &process.origin;
        let script = script_of(&origin.arguments);
        let executable = origin.executable.as_deref();
        let started_as = origin.arguments.first().map(|program| Path::new(program.as_str()));
        let paths: Vec<&Path> = match script {
            Some(script) => vec![Path::new(script)],
            None => executable.into_iter().chain(started_as).collect(),
        };
        let by_folder = paths.iter().find_map(|path| self.find_by_name(&self.installation_folder(path)?));
        // The folder is more precise: both `/opt/brave-bin` and `/opt/brave-origin-bin`
        // contain a program called `brave`.
        let by_path = || {
            paths.iter().find_map(|path| {
                let name = path.file_name()?.to_string_lossy();
                let is_shared = is_interpreter(&name) || is_shell(&name);
                (!is_shared).then(|| self.find_by_name(&name)).flatten()
            })
        };
        let index = by_folder.or_else(by_path).or_else(|| self.find_by_unit(process))?;
        let software = &self.catalog.software[index];
        Some(Program {
            key: software.key.clone(),
            name: software.name.clone(),
            icon: software.icon.clone(),
            // Entries menus never show belong to parts of the desktop.
            kind: match software.menu_state {
                MenuState::Visible => ProgramKind::Application,
                MenuState::Hidden | MenuState::Missing => ProgramKind::Background,
            },
        })
    }

    fn find_by_name(&self, name: &str) -> Option<usize> {
        const MINIMUM_LENGTH: usize = 3;
        [normalize(name), normalize(without_package_suffix(name))]
            .iter()
            .filter(|name| name.len() >= MINIMUM_LENGTH)
            .find_map(|name| self.names.get(name).copied())
    }

    /// `/opt/<name>/…`, `/usr/lib/<name>/…` or `~/.local/share/<name>/…`.
    fn installation_folder(&self, path: &Path) -> Option<String> {
        let roots = [
            Path::new("/opt"),
            Path::new("/usr/lib"),
            Path::new("/usr/lib64"),
            Path::new("/usr/share"),
            &self.environment.data_home,
            &self.environment.config_home,
        ];
        roots.iter().find_map(|root| {
            let mut parts = path.strip_prefix(root).ok()?.components();
            let folder = parts.next()?;
            // A program directly in the root has no folder of its own.
            parts.next()?;
            Some(folder.as_os_str().to_string_lossy().into_owned())
        })
    }

    /// Desktops start applications in units like `app-flatpak-org.foo.Bar-123.scope`.
    fn find_by_unit(&self, process: &Process) -> Option<usize> {
        let unit = process.origin.unit.as_deref()?;
        // Terminals run shells and whatever is started in them inside their own unit.
        let program = process.origin.arguments.first()?;
        if is_shell(program.trim_start_matches('-').rsplit('/').next()?) {
            return None;
        }
        unit_application_names(unit).iter().find_map(|name| self.entry_ids.get(&normalize(name)).copied())
    }

    fn background_program(&mut self, process: &Process) -> Arc<Program> {
        let family = FAMILIES.iter().find(|(_, members)| members.contains(&process.name.as_str()));
        let name = family.map_or(process.name.as_str(), |(name, _)| *name);
        let icons = &self.icons;
        let program = self.background_programs.entry(name.to_owned()).or_insert_with(|| {
            Arc::new(Program {
                key: format!("background:{name}"),
                name: name.to_owned(),
                icon: icons.find(&name.to_lowercase()),
                kind: ProgramKind::Background,
            })
        });
        Arc::clone(program)
    }
}

/// Possible desktop entry ids in the name of a unit.
pub fn unit_application_names(unit: &str) -> Vec<String> {
    let unit = unit.replace("\\x2d", "\u{1}");
    let Some(rest) = unit.strip_prefix("app-") else { return Vec::new() };
    let rest = rest.trim_end_matches(".scope").trim_end_matches(".service");
    let rest = rest.split('@').next().unwrap_or(rest);
    let mut parts: Vec<&str> = rest.split('-').collect();
    if parts.len() > 1
        && parts.last().is_some_and(|part| part.chars().all(|digit| digit.is_ascii_alphanumeric()))
        && parts.last().is_some_and(|part| part.chars().any(|digit| digit.is_ascii_digit()))
    {
        parts.pop();
    }
    // The first part may be the launcher: `flatpak`, `gnome` or the name of the desktop.
    (0..parts.len()).map(|start| parts[start..].join("-").replace('\u{1}', "-")).collect()
}

fn is_session_program(process: &Process) -> bool {
    SESSION_PROGRAMS.contains(&process.name.as_str())
}

fn is_shell(name: &str) -> bool {
    ["bash", "dash", "fish", "nu", "sh", "tmux", "zsh"].contains(&name)
}

fn build_node(processes: &[Process], children: &HashMap<usize, Vec<usize>>, index: usize) -> ProcessNode {
    // Parents are always older than their children, so this ends.
    let children: Vec<ProcessNode> = children
        .get(&index)
        .into_iter()
        .flatten()
        .map(|child| build_node(processes, children, *child))
        .collect();
    let process = processes[index].clone();
    let own = Usage::from(&process);
    ProcessNode {
        total: std::iter::once(own).chain(children.iter().map(|node| node.total)).sum(),
        process,
        children,
    }
}
