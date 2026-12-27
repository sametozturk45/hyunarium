//! What went wrong on this computer: crashed programs, errors in the system log, services
//! that failed and logins that were refused.

use std::collections::HashMap;

use serde_json::Value;

use crate::command;
use crate::services::{self, Service, ServiceScope};

/// Programs that crashed longer ago are not interesting any more.
const CRASHES_SINCE: &str = "-14days";
const LOGINS_SINCE: &str = "-7days";

/// All crashes of one program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crash {
    pub program: String,
    pub path: String,
    pub count: usize,
    /// Seconds since the epoch.
    pub last_at: u64,
    /// Number of the signal that ended the program, e.g. 11 for a memory error.
    pub signal: u32,
}

/// Messages of one program that only differ in their numbers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedError {
    pub source: String,
    /// The latest one.
    pub message: String,
    pub count: usize,
    pub last_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Problems {
    pub crashes: Vec<Crash>,
    pub errors: Vec<LoggedError>,
    pub failed_services: Vec<Service>,
    pub refused_logins: Vec<LoggedError>,
}

pub fn find() -> Problems {
    std::thread::scope(|scope| {
        let crashes = scope.spawn(|| {
            // Exits with an error when there are none.
            command::run_lenient(
                "coredumpctl",
                &["list", "--json=short", "--no-pager", "--since", CRASHES_SINCE],
            )
            .map(|output| parse_crashes(&output))
        });
        let errors = scope.spawn(|| journal(&["--boot", "--priority=3"]));
        let logins = scope.spawn(|| {
            let pattern = "authentication failure|failed password|failed login";
            journal(&["--since", LOGINS_SINCE, "--case-sensitive=false", "--grep", pattern])
        });
        let services = scope.spawn(failed_services);
        Problems {
            crashes: crashes.join().ok().and_then(Result::ok).unwrap_or_default(),
            errors: errors.join().unwrap_or_default(),
            refused_logins: logins.join().unwrap_or_default(),
            failed_services: services.join().unwrap_or_default(),
        }
    })
}

pub fn failed_services() -> Vec<Service> {
    [ServiceScope::System, ServiceScope::User]
        .into_iter()
        .flat_map(|scope| services::list(scope).unwrap_or_default())
        .filter(|service| service.has_failed)
        .collect()
}

fn journal(options: &[&str]) -> Vec<LoggedError> {
    let fields = "--output-fields=MESSAGE,SYSLOG_IDENTIFIER,_COMM";
    let arguments: Vec<&str> = ["--quiet", "--no-pager", "--output=json", fields]
        .into_iter()
        .chain(options.iter().copied())
        .collect();
    command::run_lenient("journalctl", &arguments).map(|output| parse_journal(&output)).unwrap_or_default()
}

/// The list `coredumpctl` prints as JSON; most recent program first.
pub fn parse_crashes(json: &str) -> Vec<Crash> {
    let entries: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    let mut crashes: HashMap<String, Crash> = HashMap::new();
    for entry in entries {
        let path = entry["exe"].as_str().unwrap_or_default().to_owned();
        if path.is_empty() {
            continue;
        }
        let at = entry["time"].as_u64().unwrap_or(0) / 1_000_000;
        let crash = crashes.entry(path.clone()).or_insert_with(|| Crash {
            program: path.rsplit('/').next().unwrap_or_default().to_owned(),
            path,
            count: 0,
            last_at: 0,
            signal: 0,
        });
        crash.count += 1;
        if at >= crash.last_at {
            crash.last_at = at;
            crash.signal = entry["sig"].as_u64().and_then(|signal| u32::try_from(signal).ok()).unwrap_or(0);
        }
    }
    let mut crashes: Vec<Crash> = crashes.into_values().collect();
    crashes.sort_by_key(|crash| std::cmp::Reverse(crash.last_at));
    crashes
}

/// One JSON object per line. The most frequent message comes first.
pub fn parse_journal(output: &str) -> Vec<LoggedError> {
    let mut errors: HashMap<(String, String), LoggedError> = HashMap::new();
    for entry in output.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        let source = ["SYSLOG_IDENTIFIER", "_COMM"].iter().find_map(|key| entry[*key].as_str());
        let source = source.unwrap_or("?").to_owned();
        let message = message_text(&entry["MESSAGE"]);
        // Longer texts are stack traces; the first line names the problem.
        let Some(message) = message.lines().map(str::trim).find(|line| !line.is_empty()) else { continue };
        if source == "kernel" && is_part_of_dump(message) {
            continue;
        }
        let at =
            entry["__REALTIME_TIMESTAMP"].as_str().and_then(|time| time.parse::<u64>().ok()).unwrap_or(0)
                / 1_000_000;
        let error = errors.entry((source.clone(), without_numbers(message))).or_insert_with(|| LoggedError {
            source,
            message: String::new(),
            count: 0,
            last_at: 0,
        });
        error.count += 1;
        if at >= error.last_at {
            error.last_at = at;
            error.message = message.to_owned();
        }
    }
    let mut errors: Vec<LoggedError> = errors.into_values().collect();
    errors.sort_by(|left, right| right.count.cmp(&left.count).then_with(|| right.last_at.cmp(&left.last_at)));
    errors
}

/// Registers, addresses and memory tables the kernel prints after the message that matters.
fn is_part_of_dump(message: &str) -> bool {
    const STARTS: [&str; 15] = [
        "?",
        "<",
        "Node ",
        "Call Trace",
        "Mem-Info",
        "lowmem_reserve",
        "Modules linked",
        "---[",
        "Total swap",
        "Free swap",
        "Tainted",
        "Hardware name",
        "Workqueue",
        "Code:",
        "active_anon:",
    ];
    let mut words = message.split_whitespace();
    let first_word = words.next().unwrap_or_default();
    // Such as `RAX: 0000000000000000`, but not `BUG: unable to ...`.
    let is_register = first_word.ends_with(':')
        && first_word.len() <= 5
        && words.next().is_some_and(|value| {
            value.len() >= 4
                && value.chars().all(|character| character.is_ascii_hexdigit() || character == ':')
        });
    is_register
        || message.contains("+0x")
        || first_word.chars().all(|character| character.is_ascii_digit())
        || STARTS.iter().any(|start| message.starts_with(start))
}

/// Messages with unprintable characters are stored as a list of bytes.
fn message_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(bytes) => {
            let bytes: Vec<u8> = bytes.iter().filter_map(|byte| u8::try_from(byte.as_u64()?).ok()).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        }
        _ => String::new(),
    }
}

/// Addresses, times and process numbers would make every message unique.
fn without_numbers(message: &str) -> String {
    let words = message
        .split_whitespace()
        .map(|word| if word.chars().any(|character| character.is_ascii_digit()) { "#" } else { word });
    words.collect::<Vec<_>>().join(" ")
}
