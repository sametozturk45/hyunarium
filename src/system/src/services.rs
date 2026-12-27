//! systemd services and the time the computer needs to start.

use std::collections::HashMap;

use serde_json::Value;

use crate::command::{self, Invocation};
use crate::error::{Error, Refusal, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceScope {
    /// Runs for the whole computer; changes need the root password.
    System,
    /// Runs in the session of the user.
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMode {
    Enabled,
    Disabled,
    /// Started by other units; there is nothing to switch on or off.
    Automatic,
    /// Blocked by the administrator.
    Masked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub scope: ServiceScope,
    /// Unit name without `.service`.
    pub name: String,
    pub description: String,
    pub start_mode: StartMode,
    pub is_running: bool,
    pub has_failed: bool,
    /// How long the unit took during the last start of the computer.
    pub startup_milliseconds: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceChange {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

impl ServiceChange {
    fn verb(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
            Self::Enable => "enable",
            Self::Disable => "disable",
        }
    }
}

pub fn list(scope: ServiceScope) -> Result<Vec<Service>> {
    let scope_option = match scope {
        ServiceScope::System => "--system",
        ServiceScope::User => "--user",
    };
    let query = |verb: &str| {
        command::run("systemctl", &[scope_option, verb, "--type=service", "--all", "--output=json"])
    };
    let startup_times = command::run("systemd-analyze", &[scope_option, "blame"]).unwrap_or_default();
    parse_services(scope, &query("list-unit-files")?, &query("list-units")?, &startup_times)
}

/// Joins the installed unit files with the units systemd has loaded.
pub fn parse_services(
    scope: ServiceScope,
    unit_files_json: &str,
    units_json: &str,
    startup_times: &str,
) -> Result<Vec<Service>> {
    let parse = |json: &str| -> Result<Vec<Value>> {
        serde_json::from_str(json).map_err(|error| Error::CommandFailed {
            program: "systemctl".to_owned(),
            detail: error.to_string(),
        })
    };
    let unit_files = parse(unit_files_json)?;
    let units = parse(units_json)?;
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();

    let start_modes: HashMap<String, StartMode> = unit_files
        .iter()
        .map(|file| (text(file, "unit_file"), parse_start_mode(file["state"].as_str().unwrap_or_default())))
        .collect();
    let startup_times: HashMap<&str, u64> = startup_times.lines().filter_map(parse_blame_line).collect();

    let mut services: HashMap<String, Service> = HashMap::new();
    let mut add = |unit_name: &str, description: String, is_running: bool, has_failed: bool| {
        // Templates (`getty@`) cannot run themselves; aliases have no unit of their own.
        let Some(name) = unit_name.strip_suffix(".service").filter(|name| !name.ends_with('@')) else {
            return;
        };
        services.insert(
            name.to_owned(),
            Service {
                scope,
                name: name.to_owned(),
                description,
                start_mode: start_modes.get(unit_name).copied().unwrap_or(StartMode::Automatic),
                is_running,
                has_failed,
                startup_milliseconds: startup_times.get(unit_name).copied(),
            },
        );
    };
    for file in &unit_files {
        if file["state"].as_str() != Some("alias") {
            add(&text(file, "unit_file"), String::new(), false, false);
        }
    }
    for unit in units.iter().filter(|unit| unit["load"].as_str() != Some("not-found")) {
        add(
            &text(unit, "unit"),
            text(unit, "description"),
            unit["sub"].as_str() == Some("running"),
            unit["active"].as_str() == Some("failed"),
        );
    }
    let mut services: Vec<Service> = services.into_values().collect();
    services.sort_by_cached_key(|service| service.name.to_lowercase());
    Ok(services)
}

fn parse_start_mode(state: &str) -> StartMode {
    match state {
        "enabled" | "enabled-runtime" => StartMode::Enabled,
        "disabled" => StartMode::Disabled,
        "masked" | "masked-runtime" => StartMode::Masked,
        _ => StartMode::Automatic,
    }
}

pub fn change(scope: ServiceScope, name: &str, change: ServiceChange) -> Result<()> {
    command::validate_name(name)?;
    let is_harmful = matches!(change, ServiceChange::Stop | ServiceChange::Disable | ServiceChange::Restart);
    if is_harmful && is_essential(name) {
        return Err(Error::Refused(Refusal::EssentialService(name.to_owned())));
    }
    let unit_name = format!("{name}.service");
    match scope {
        ServiceScope::User => command::run("systemctl", &["--user", change.verb(), &unit_name]).map(|_| ()),
        ServiceScope::System => {
            command::run_as_root(&Invocation::new("systemctl", [change.verb(), &unit_name])).map(|_| ())
        }
    }
}

/// Stopping one of these ends the session, or keeps the computer from starting.
pub fn is_essential(service_name: &str) -> bool {
    const ESSENTIAL: &[&str] = &[
        "accounts-daemon",
        "dbus",
        "dbus-broker",
        "display-manager",
        "gdm",
        "greetd",
        "lightdm",
        "ly",
        "plasmalogin",
        "polkit",
        "sddm",
    ];
    ESSENTIAL.contains(&service_name)
        || ["systemd-", "user@", "getty@", "user-runtime-dir@"]
            .iter()
            .any(|prefix| service_name.starts_with(prefix))
}

/// Parts of the last start of the computer, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BootTimes {
    pub firmware: Option<u64>,
    pub loader: Option<u64>,
    pub kernel: Option<u64>,
    pub early_userspace: Option<u64>,
    pub userspace: Option<u64>,
    pub total: u64,
}

pub fn boot_times() -> Result<BootTimes> {
    let output = command::run("systemd-analyze", &["time"])?;
    parse_boot_times(&output)
        .ok_or_else(|| Error::CommandFailed { program: "systemd-analyze".to_owned(), detail: output })
}

/// Parses `Startup finished in 31.131s (firmware) + … = 52.880s`.
pub fn parse_boot_times(output: &str) -> Option<BootTimes> {
    let (parts, total) = output.lines().next()?.strip_prefix("Startup finished in ")?.rsplit_once(" = ")?;
    let mut times = BootTimes { total: parse_duration(total.trim())?, ..BootTimes::default() };
    for part in parts.split(" + ") {
        let (duration, name) = part.rsplit_once(" (")?;
        let milliseconds = parse_duration(duration);
        match name.trim_end_matches(')') {
            "firmware" => times.firmware = milliseconds,
            "loader" => times.loader = milliseconds,
            "kernel" => times.kernel = milliseconds,
            "initrd" => times.early_userspace = milliseconds,
            "userspace" => times.userspace = milliseconds,
            _ => {}
        }
    }
    Some(times)
}

/// `2min 12.936s plocate-updatedb.service`
fn parse_blame_line(line: &str) -> Option<(&str, u64)> {
    let (duration, unit_name) = line.trim().rsplit_once(' ')?;
    Some((unit_name, parse_duration(duration)?))
}

/// Parses systemd durations such as `1h 2min 12.936s` or `850ms` into milliseconds.
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut milliseconds = 0.0;
    for part in text.split_whitespace() {
        let unit_start = part.find(|character: char| character.is_alphabetic() || character == 'µ')?;
        let (number, unit) = part.split_at(unit_start);
        let factor = match unit {
            "h" => 3_600_000.0,
            "min" => 60_000.0,
            "s" => 1000.0,
            "ms" => 1.0,
            "us" | "µs" => 0.001,
            _ => return None,
        };
        milliseconds += number.parse::<f64>().ok()? * factor;
    }
    Some(milliseconds.round() as u64)
}
