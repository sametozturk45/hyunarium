//! Running processes: what they use, and ending them.

mod graphics;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use rustix::process::{Pid, Signal, kill_process};

use crate::command::{self, Invocation};
use crate::error::{Error, Refusal, Result};
use graphics::GraphicsCounters;

pub use graphics::parse_graphics_client;

#[derive(Debug, Clone, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub parent_pid: u32,
    /// File name of the program or script, e.g. `Palworld-Win64-Shipping.exe`. The kernel
    /// only knows the name of the main thread, which may be `GameThread`.
    pub name: String,
    /// Full command line; empty when the process hides it.
    pub command: String,
    pub user: String,
    pub is_own: bool,
    /// Share of the whole processor, 0 to 100.
    pub cpu_usage: f32,
    /// Share of one graphics card, 0 to 100; `None` when it does not use any.
    pub graphics_usage: Option<f32>,
    pub graphics_memory_bytes: u64,
    /// Memory only this process uses.
    pub memory_bytes: u64,
    /// Read and written bytes per second; `None` for processes of other users.
    pub disk_rate: Option<f64>,
    pub thread_count: u32,
    pub origin: Arc<ProcessOrigin>,
    /// Start time in ticks since boot. Together with `pid` it identifies the process.
    pub started_at: u64,
}

/// Hints about the application a process belongs to. They do not change while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProcessOrigin {
    /// The words of the command line.
    pub arguments: Vec<String>,
    /// Program file; unknown for processes of other users.
    pub executable: Option<PathBuf>,
    /// Steam starts every process of a game with the number of the game.
    pub steam_application_id: Option<String>,
    /// Set for Windows programs.
    pub wine_prefix: Option<PathBuf>,
    /// The unit systemd runs it in, e.g. `app-discord-27185.scope`.
    pub unit: Option<String>,
}

/// The fields of `/proc/<pid>/stat` Hyunarium needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessStatus {
    pub name: String,
    pub parent_pid: u32,
    pub cpu_ticks: u64,
    pub thread_count: u32,
    pub started_at: u64,
}

struct PreviousValues {
    started_at: u64,
    cpu_ticks: u64,
    disk_bytes: Option<u64>,
    command: String,
    origin: Arc<ProcessOrigin>,
    graphics: GraphicsCounters,
}

/// Lists processes and remembers their counters to calculate rates.
pub struct ProcessSampler {
    previous: HashMap<u32, PreviousValues>,
    previous_at: Instant,
    user_names: HashMap<u32, String>,
    own_user_id: u32,
    thread_count: f64,
    home: PathBuf,
    sample_number: u32,
}

impl Default for ProcessSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessSampler {
    pub fn new() -> Self {
        let mut sampler = Self {
            previous: HashMap::new(),
            previous_at: Instant::now(),
            user_names: parse_user_names(&fs::read_to_string("/etc/passwd").unwrap_or_default()),
            own_user_id: rustix::process::getuid().as_raw(),
            thread_count: std::thread::available_parallelism().map_or(1.0, |count| count.get() as f64),
            home: std::env::home_dir().unwrap_or_default(),
            sample_number: 0,
        };
        // Fills the counters, so the first real sample already has rates.
        sampler.sample();
        sampler
    }

    pub fn sample(&mut self) -> Vec<Process> {
        let now = Instant::now();
        let elapsed = now.duration_since(self.previous_at).as_secs_f64().max(0.001);
        let available_ticks = elapsed * rustix::param::clock_ticks_per_second() as f64 * self.thread_count;

        // Looking through all open files is slow, so new users of a graphics card are only
        // searched every few samples.
        const GRAPHICS_SEARCH_INTERVAL: u32 = 4;
        let is_graphics_search = self.sample_number.is_multiple_of(GRAPHICS_SEARCH_INTERVAL);
        self.sample_number = self.sample_number.wrapping_add(1);
        let mut known_graphics_clients = HashSet::new();

        let mut processes = Vec::new();
        let mut current = HashMap::new();
        let Ok(entries) = fs::read_dir("/proc") else { return processes };
        for entry in entries.flatten() {
            let Some(pid) = entry.file_name().to_str().and_then(|name| name.parse::<u32>().ok()) else {
                continue;
            };
            let directory = entry.path();
            // Processes may end at any moment while they are read.
            let Some(status) = read_status(&directory) else { continue };
            // Kernel threads are children of `kthreadd` (2) and cannot be managed.
            if pid == 2 || status.parent_pid == 2 {
                continue;
            }
            let user_id = entry.metadata().map_or(0, |metadata| metadata.uid());
            let is_own = user_id == self.own_user_id;
            let disk_bytes = is_own.then(|| read_disk_bytes(&directory)).flatten();

            let previous =
                self.previous.get(&pid).filter(|previous| previous.started_at == status.started_at);
            let used_ticks =
                previous.map_or(0, |previous| status.cpu_ticks.saturating_sub(previous.cpu_ticks));
            let disk_rate = disk_bytes.map(|bytes| {
                let before = previous.and_then(|previous| previous.disk_bytes).unwrap_or(bytes);
                bytes.saturating_sub(before) as f64 / elapsed
            });
            let arguments = read_arguments(&directory);
            let command = arguments.join(" ").trim().to_owned();
            // A process that starts another program keeps its id, but not its command.
            let origin = previous.filter(|previous| previous.command == command).map_or_else(
                || Arc::new(read_origin(&directory, arguments, is_own, &self.home)),
                |previous| Arc::clone(&previous.origin),
            );

            let uses_graphics = previous.is_some_and(|previous| !previous.graphics.engine_times.is_empty());
            let graphics = if is_own && (uses_graphics || is_graphics_search || previous.is_none()) {
                graphics::read_counters(&directory, &mut known_graphics_clients)
            } else {
                GraphicsCounters::default()
            };
            let graphics_usage = (!graphics.engine_times.is_empty())
                .then(|| previous.map_or(0.0, |previous| graphics.usage_since(&previous.graphics, elapsed)));
            let graphics_memory_bytes = graphics.memory_bytes;
            processes.push(Process {
                pid,
                parent_pid: status.parent_pid,
                name: program_name(&status.name, &origin),
                command: command.clone(),
                user: self.user_names.get(&user_id).cloned().unwrap_or_else(|| user_id.to_string()),
                is_own,
                cpu_usage: (used_ticks as f64 / available_ticks * 100.0).clamp(0.0, 100.0) as f32,
                memory_bytes: read_private_memory(&directory),
                disk_rate,
                graphics_usage,
                graphics_memory_bytes,
                thread_count: status.thread_count,
                origin: Arc::clone(&origin),
                started_at: status.started_at,
            });
            current.insert(
                pid,
                PreviousValues {
                    started_at: status.started_at,
                    cpu_ticks: status.cpu_ticks,
                    disk_bytes,
                    command,
                    origin,
                    graphics,
                },
            );
        }
        self.previous = current;
        self.previous_at = now;
        processes
    }
}

/// Ends processes, given by id and start time: politely, or immediately when `is_forced`.
/// Processes of other users need the root password, which is asked for once.
pub fn end_processes(processes: &[(u32, u64)], is_forced: bool) -> Result<()> {
    if processes.iter().any(|(pid, _)| *pid <= 1 || *pid == std::process::id()) {
        return Err(Error::Refused(Refusal::ProtectedProcess));
    }
    let signal = if is_forced { Signal::KILL } else { Signal::TERM };
    let mut ended_count = 0;
    let mut denied = Vec::new();
    for (pid, started_at) in processes {
        // The id may have been given to a new process since the list was drawn.
        let is_same = read_status(&Path::new("/proc").join(pid.to_string()))
            .is_some_and(|status| status.started_at == *started_at);
        let target = i32::try_from(*pid).ok().and_then(Pid::from_raw).filter(|_| is_same);
        // Children often end together with their parent.
        let Some(target) = target else { continue };
        match kill_process(target, signal) {
            Ok(()) => ended_count += 1,
            Err(rustix::io::Errno::SRCH) => {}
            Err(rustix::io::Errno::PERM) => denied.push(pid.to_string()),
            Err(error) => {
                return Err(Error::CommandFailed { program: "kill".to_owned(), detail: error.to_string() });
            }
        }
    }
    if !denied.is_empty() {
        let option = if is_forced { "-KILL" } else { "-TERM" };
        let arguments = std::iter::once(option.to_owned()).chain(denied);
        command::run_as_root(&Invocation::new("kill", arguments))?;
    } else if ended_count == 0 {
        return Err(Error::Refused(Refusal::ProcessGone));
    }
    Ok(())
}

/// Parses `/proc/<pid>/stat`. The name is in parentheses and may itself contain any
/// character, so the fields are counted from the last closing parenthesis.
pub fn parse_process_status(text: &str) -> Option<ProcessStatus> {
    let (before, after) = text.rsplit_once(')')?;
    let (_, name) = before.split_once('(')?;
    let fields: Vec<&str> = after.split_whitespace().collect();
    let number = |index: usize| fields.get(index)?.parse::<u64>().ok();
    Some(ProcessStatus {
        name: name.to_owned(),
        parent_pid: u32::try_from(number(1)?).ok()?,
        cpu_ticks: number(11)? + number(12)?,
        thread_count: number(17).and_then(|count| u32::try_from(count).ok()).unwrap_or(1),
        started_at: number(19)?,
    })
}

/// Programs that run a script; the script is what matters.
const INTERPRETERS: [&str; 13] =
    ["bash", "bun", "dash", "deno", "electron", "gjs", "java", "node", "perl", "python", "ruby", "sh", "zsh"];

pub fn is_interpreter(program: &str) -> bool {
    // `python3.13`, `electron39`
    let name = program.trim_end_matches(|character: char| character.is_ascii_digit() || character == '.');
    INTERPRETERS.contains(&name)
}

/// The script an interpreter runs: its first argument that is an existing kind of file.
pub fn script_of(arguments: &[String]) -> Option<&str> {
    let (program, rest) = arguments.split_first()?;
    if !is_interpreter(file_name(program)) {
        return None;
    }
    // `-c` is followed by the text of a script, not by a file.
    let first = rest.iter().take_while(|word| !["-c", "-e", "-lc"].contains(&word.as_str()));
    first.map(String::as_str).find(|word| !word.starts_with('-') && !word.is_empty())
}

/// The name people would call the program.
pub fn program_name(thread_name: &str, origin: &ProcessOrigin) -> String {
    let Some(program) = origin.arguments.first().filter(|program| !program.trim().is_empty()) else {
        return thread_name.to_owned();
    };
    if let Some(windows_program) = windows_program(program) {
        return windows_program.to_owned();
    }
    if let Some(script) = script_of(&origin.arguments) {
        return file_name(script).to_owned();
    }
    let is_plain = |name: &str| !name.is_empty() && !name.contains([' ', ':', '(']);
    // `/proc/self/exe` only makes sense to the process itself.
    if program.starts_with("/proc/")
        && let Some(executable) = &origin.executable
    {
        return executable.file_name().unwrap_or_default().to_string_lossy().into_owned();
    }
    // Login shells are called `-fish`; some programs replace the command line by a status
    // like `sshd: user`, where the kernel has the better name.
    let name = file_name(program).trim_start_matches('-');
    if is_plain(name) { name.to_owned() } else { thread_name.to_owned() }
}

/// File name of a Windows program: `S:\games\Game.exe` or `/home/me/Game.exe`.
pub fn windows_program(program: &str) -> Option<&str> {
    let end = program.to_ascii_lowercase().find(".exe")? + ".exe".len();
    let path = program.get(..end)?;
    // Not the middle of a longer name, as in `my.executor`.
    let is_complete = program[end..].chars().next().is_none_or(|next| !next.is_alphanumeric());
    is_complete.then(|| path.rsplit(['\\', '/']).next()).flatten()
}

fn file_name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

fn read_origin(directory: &Path, arguments: Vec<String>, is_own: bool, home: &Path) -> ProcessOrigin {
    let unit = fs::read_to_string(directory.join("cgroup"))
        .ok()
        .and_then(|text| Some(text.trim().rsplit('/').next()?.to_owned()));
    let mut origin = ProcessOrigin { arguments, unit, ..ProcessOrigin::default() };
    if !is_own {
        return origin;
    }
    origin.executable = fs::read_link(directory.join("exe")).ok();
    let environment = fs::read(directory.join("environ")).unwrap_or_default();
    let environment = String::from_utf8_lossy(&environment);
    let value = |name: &str| {
        environment
            .split('\0')
            .find_map(|variable| variable.strip_prefix(name)?.strip_prefix('='))
            .filter(|value| !value.is_empty())
    };
    origin.steam_application_id = value("SteamAppId")
        .or_else(|| value("STEAM_COMPAT_APP_ID"))
        .filter(|id| *id != "0")
        .map(str::to_owned);

    let is_wine = origin.arguments.first().is_some_and(|program| windows_program(program).is_some())
        || origin.executable.as_ref().is_some_and(|program| {
            program.file_name().is_some_and(|name| name.to_string_lossy().starts_with("wine"))
        });
    let prefix = value("WINEPREFIX").map(PathBuf::from).or_else(|| {
        let compatibility_data = value("STEAM_COMPAT_DATA_PATH")?;
        Some(Path::new(compatibility_data).join("pfx"))
    });
    if is_wine {
        // `components` drops a slash at the end.
        origin.wine_prefix =
            Some(prefix.map_or_else(|| home.join(".wine"), |path| path.components().collect()));
    }
    origin
}

pub fn parse_user_names(passwd: &str) -> HashMap<u32, String> {
    passwd
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?.to_owned();
            Some((fields.nth(1)?.parse().ok()?, name))
        })
        .collect()
}

fn read_status(directory: &Path) -> Option<ProcessStatus> {
    let text = fs::read(directory.join("stat")).ok()?;
    parse_process_status(&String::from_utf8_lossy(&text))
}

/// Programs that shorten their command line leave empty words behind.
fn read_arguments(directory: &Path) -> Vec<String> {
    let bytes = fs::read(directory.join("cmdline")).unwrap_or_default();
    let mut arguments: Vec<String> = String::from_utf8_lossy(&bytes).split('\0').map(str::to_owned).collect();
    while arguments.last().is_some_and(String::is_empty) {
        arguments.pop();
    }
    arguments
}

/// Resident minus shared pages.
fn read_private_memory(directory: &Path) -> u64 {
    let text = fs::read_to_string(directory.join("statm")).unwrap_or_default();
    let pages: Vec<u64> = text.split_whitespace().filter_map(|number| number.parse().ok()).collect();
    match pages.as_slice() {
        [_, resident, shared, ..] => resident.saturating_sub(*shared) * rustix::param::page_size() as u64,
        _ => 0,
    }
}

fn read_disk_bytes(directory: &Path) -> Option<u64> {
    let text = fs::read_to_string(directory.join("io")).ok()?;
    let value = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.trim().parse::<u64>().ok());
    Some(value("read_bytes:")? + value("write_bytes:")?)
}
