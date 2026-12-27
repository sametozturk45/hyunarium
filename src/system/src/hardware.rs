//! What this computer consists of. Read once, because it does not change while running.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use crate::command;
use crate::desktop_entry::split_command;
use crate::environment::Environment;
use crate::monitor::parse_memory;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComputerInformation {
    pub distribution: String,
    pub kernel: String,
    pub host_name: String,
    pub desktop: String,
    pub processor: String,
    pub core_count: usize,
    pub thread_count: usize,
    pub maximum_frequency_mhz: Option<u32>,
    pub memory_bytes: u64,
    pub memory_modules: Vec<MemoryModule>,
    /// Including empty ones.
    pub memory_slot_count: usize,
    pub processor_caches: Vec<ProcessorCache>,
    /// How the clock is controlled, e.g. `amd-pstate-epp` and `powersave`.
    pub frequency_control: String,
    pub supports_virtualization: bool,
    pub board: String,
    pub firmware: String,
    pub graphics_cards: Vec<String>,
    pub network_adapters: Vec<String>,
}

/// One level of cache, added up over all cores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessorCache {
    pub level: u32,
    pub bytes: u64,
}

/// One installed memory stick.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemoryModule {
    pub kind: String,
    pub manufacturer: String,
    pub part_number: String,
    /// E.g. `DIMM` or `SODIMM`.
    pub form_factor: String,
    pub size_bytes: u64,
    /// The speed it runs at now, in megatransfers per second (what shops call MHz).
    pub speed: Option<u32>,
}

impl ComputerInformation {
    pub fn read(environment: &Environment) -> Self {
        let cpu_information = read("/proc/cpuinfo");
        let (memory_modules, memory_slot_count) = read_memory_modules();
        let firmware = ["bios_vendor", "bios_version", "bios_date"].map(board_value).join(" ");
        Self {
            distribution: parse_distribution_name(&read("/etc/os-release")),
            kernel: read("/proc/sys/kernel/osrelease"),
            host_name: read("/proc/sys/kernel/hostname"),
            desktop: environment.desktops.join(", "),
            processor: cpu_value(&cpu_information, "model name").unwrap_or_default(),
            core_count: count_cores(&cpu_information),
            thread_count: std::thread::available_parallelism().map_or(1, usize::from),
            maximum_frequency_mhz: read("/sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")
                .parse::<u32>()
                .ok()
                .map(|kilohertz| kilohertz / 1000),
            memory_bytes: parse_memory(&read("/proc/meminfo")).total,
            memory_modules,
            memory_slot_count,
            processor_caches: read_processor_caches(),
            frequency_control: ["scaling_driver", "scaling_governor"]
                .map(|name| read(&format!("/sys/devices/system/cpu/cpu0/cpufreq/{name}")))
                .join(" ")
                .trim()
                .to_owned(),
            supports_virtualization: cpu_value(&cpu_information, "flags")
                .is_some_and(|flags| flags.split(' ').any(|flag| ["svm", "vmx"].contains(&flag))),
            board: ["board_vendor", "board_name"].map(board_value).join(" ").trim().to_owned(),
            firmware: firmware.trim().to_owned(),
            graphics_cards: devices_of_class("/sys/class/drm"),
            network_adapters: devices_of_class("/sys/class/net"),
        }
    }
}

/// `PRETTY_NAME` of `/etc/os-release`.
pub fn parse_distribution_name(text: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .and_then(|value| split_command(value).into_iter().next())
        .unwrap_or_else(|| "Linux".to_owned())
}

/// The firmware table itself is readable by root only, but udev publishes its content at boot.
fn read_memory_modules() -> (Vec<MemoryModule>, usize) {
    command::run("udevadm", &["info", "--query=property", "--path=/sys/class/dmi/id"])
        .map(|output| {
            let slots = output
                .lines()
                .filter(|line| line.starts_with("MEMORY_DEVICE_") && line.contains("_LOCATOR="));
            // `BANK_LOCATOR` describes the same slot a second time.
            let count = slots.filter(|line| !line.contains("_BANK_LOCATOR=")).count();
            (parse_memory_modules(&output), count)
        })
        .unwrap_or_default()
}

/// Reads `MEMORY_DEVICE_<slot>_<PROPERTY>=<value>` lines. Empty slots have no size.
pub fn parse_memory_modules(properties: &str) -> Vec<MemoryModule> {
    let mut slots: BTreeMap<u32, MemoryModule> = BTreeMap::new();
    for line in properties.lines() {
        let Some((slot, name, value)) = line.strip_prefix("MEMORY_DEVICE_").and_then(|rest| {
            let (slot, property) = rest.split_once('_')?;
            let (name, value) = property.split_once('=')?;
            Some((slot.parse().ok()?, name, value.trim()))
        }) else {
            continue;
        };
        let module = slots.entry(slot).or_default();
        let known = || if value == "Unknown" { String::new() } else { value.to_owned() };
        match name {
            "TYPE" => module.kind = known(),
            "MANUFACTURER" => module.manufacturer = known(),
            "FORM_FACTOR" => module.form_factor = known(),
            "PART_NUMBER" => module.part_number = known(),
            "SIZE" => module.size_bytes = value.parse().unwrap_or(0),
            "CONFIGURED_SPEED_MTS" => module.speed = value.parse().ok(),
            _ => {}
        }
    }
    slots.into_values().filter(|module| module.size_bytes > 0).collect()
}

/// Every thread lists the caches it uses; shared ones must only count once.
fn read_processor_caches() -> Vec<ProcessorCache> {
    let mut known = HashSet::new();
    let mut bytes_by_level: BTreeMap<u32, u64> = BTreeMap::new();
    let processors = fs::read_dir("/sys/devices/system/cpu").into_iter().flatten().flatten();
    for cache in processors.flat_map(|entry| fs::read_dir(entry.path().join("cache")).into_iter().flatten()) {
        let Ok(path) = cache.map(|cache| cache.path()) else { continue };
        let value = |name: &str| read(&path.join(name).to_string_lossy());
        let (Ok(level), Some(kibibytes)) = (value("level").parse(), parse_kibibytes(&value("size"))) else {
            continue;
        };
        if known.insert((level, value("type"), value("shared_cpu_list"))) {
            *bytes_by_level.entry(level).or_default() += kibibytes * 1024;
        }
    }
    bytes_by_level.into_iter().map(|(level, bytes)| ProcessorCache { level, bytes }).collect()
}

fn parse_kibibytes(text: &str) -> Option<u64> {
    text.strip_suffix('K')?.parse().ok()
}

/// Distinct pairs of socket and core number.
pub fn count_cores(cpu_information: &str) -> usize {
    let cores: HashSet<(String, String)> = cpu_information
        .split("\n\n")
        .filter_map(|block| Some((cpu_value(block, "physical id")?, cpu_value(block, "core id")?)))
        .collect();
    cores.len().max(1)
}

/// Name of a PCI device from the public database, e.g. `Radeon RX 9070 XT`.
pub fn pci_device_name(device_directory: &Path) -> Option<String> {
    let identifier = |name: &str| {
        let text = fs::read_to_string(device_directory.join(name)).ok()?;
        Some(text.trim().trim_start_matches("0x").to_owned())
    };
    let database = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"]
        .iter()
        .find_map(|path| fs::read(path).ok())?;
    find_pci_name(&String::from_utf8_lossy(&database), &identifier("vendor")?, &identifier("device")?)
}

/// Looks up a device in the text of `pci.ids`: vendors start a line, devices are indented.
pub fn find_pci_name(database: &str, vendor: &str, device: &str) -> Option<String> {
    let name = database
        .lines()
        .skip_while(|line| !line.starts_with(vendor))
        .skip(1)
        .take_while(|line| line.starts_with(['\t', '#']) || line.is_empty())
        .find_map(|line| line.strip_prefix('\t')?.strip_prefix(device))?
        .trim();
    // The name people know is in brackets: `Navi 48 [Radeon RX 9070 XT]`.
    let marketing_name = name.split_once('[').and_then(|(_, rest)| rest.strip_suffix(']'));
    Some(marketing_name.unwrap_or(name).to_owned())
}

fn devices_of_class(class_directory: &str) -> Vec<String> {
    let Ok(entries) = fs::read_dir(class_directory) else { return Vec::new() };
    // Several entries (connectors, render nodes) lead to the same device.
    let mut devices: Vec<_> = entries
        .flatten()
        .filter_map(|entry| fs::canonicalize(entry.path().join("device")).ok())
        .filter(|device| device.join("vendor").exists())
        .collect();
    devices.sort();
    devices.dedup();
    devices.iter().filter_map(|device| pci_device_name(device)).collect()
}

fn cpu_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim().to_owned())
}

fn board_value(name: &str) -> String {
    read(&format!("/sys/class/dmi/id/{name}"))
}

fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().to_owned()
}

/// Addresses of the network adapters, by name of the adapter.
pub fn network_addresses() -> BTreeMap<String, Vec<String>> {
    command::run("ip", &["-json", "address"]).map(|json| parse_network_addresses(&json)).unwrap_or_default()
}

pub fn parse_network_addresses(json: &str) -> BTreeMap<String, Vec<String>> {
    let Ok(adapters) = serde_json::from_str::<Vec<serde_json::Value>>(json) else { return BTreeMap::new() };
    adapters
        .iter()
        .filter_map(|adapter| {
            let addresses = adapter["addr_info"].as_array()?.iter();
            // Link-local addresses exist on every adapter and lead nowhere.
            let addresses = addresses.filter(|address| address["scope"] != "link");
            let addresses = addresses.filter_map(|address| address["local"].as_str().map(str::to_owned));
            Some((adapter["ifname"].as_str()?.to_owned(), addresses.collect()))
        })
        .collect()
}
