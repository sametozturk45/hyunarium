//! Graphics cards: amdgpu and Intel through sysfs, NVIDIA through `nvidia-smi`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::command;
use crate::hardware::pci_device_name;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GraphicsReading {
    pub name: String,
    /// 0 to 100.
    pub usage: Option<f32>,
    pub memory_used: Option<u64>,
    pub memory_total: Option<u64>,
    pub temperature: Option<f32>,
    pub power_watts: Option<f32>,
    pub clock_mhz: Option<u32>,
    pub memory_clock_mhz: Option<u32>,
    /// Load of the video decoder and encoder, 0 to 100.
    pub video_usage: Option<f32>,
    pub power_limit_watts: Option<f32>,
    /// Kernel driver, e.g. `amdgpu`.
    pub driver: String,
    /// E.g. `16.0 GT/s PCIe x16`.
    pub connection: Option<String>,
    pub fan_rpm: Option<u32>,
    /// The card is switched off to save power; it is not woken up just to be measured.
    pub is_sleeping: bool,
}

#[derive(Debug, Clone)]
pub struct GraphicsCard {
    name: String,
    device_directory: PathBuf,
    hwmon_directory: Option<PathBuf>,
    /// PCI address, when `nvidia-smi` has to be asked.
    nvidia_address: Option<String>,
}

/// All cards, the one with the most memory first (that is the dedicated one).
pub fn graphics_cards() -> Vec<GraphicsCard> {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else { return Vec::new() };
    let mut cards: Vec<GraphicsCard> = entries
        .flatten()
        .filter(|entry| {
            // `card0`, but not the connector `card0-DP-1`.
            let name = entry.file_name().to_string_lossy().into_owned();
            name.strip_prefix("card").is_some_and(|number| number.parse::<u32>().is_ok())
        })
        .filter_map(|entry| fs::canonicalize(entry.path().join("device")).ok())
        .map(|device_directory| {
            let is_nvidia = read_text(&device_directory, "vendor").as_deref() == Some("0x10de");
            GraphicsCard {
                name: pci_device_name(&device_directory).unwrap_or_else(|| "GPU".to_owned()),
                hwmon_directory: fs::read_dir(device_directory.join("hwmon"))
                    .ok()
                    .and_then(|mut entries| entries.next()?.ok())
                    .map(|entry| entry.path()),
                nvidia_address: (is_nvidia && command::is_installed("nvidia-smi"))
                    .then(|| device_directory.file_name().unwrap_or_default().to_string_lossy().into_owned()),
                device_directory,
            }
        })
        .collect();
    cards.sort_by_cached_key(|card| {
        let memory: u64 = read_number(&card.device_directory, "mem_info_vram_total").unwrap_or(0);
        std::cmp::Reverse((card.nvidia_address.is_some(), memory))
    });
    cards
}

impl GraphicsCard {
    pub fn read(&self) -> GraphicsReading {
        let mut reading = GraphicsReading {
            name: self.name.clone(),
            driver: fs::read_link(self.device_directory.join("driver"))
                .ok()
                .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
                .unwrap_or_default(),
            ..GraphicsReading::default()
        };
        if read_text(&self.device_directory, "power/runtime_status").as_deref() == Some("suspended") {
            reading.is_sleeping = true;
            return reading;
        }
        if let Some(address) = &self.nvidia_address {
            return read_nvidia(address, reading);
        }

        let device = &self.device_directory;
        reading.usage = read_number(device, "gpu_busy_percent");
        reading.video_usage = read_number(device, "vcn_busy_percent");
        reading.connection = read_text(device, "current_link_speed")
            .zip(read_text(device, "current_link_width"))
            .map(|(speed, width)| format!("{speed} x{width}"));
        reading.memory_used = read_number(device, "mem_info_vram_used");
        reading.memory_total = read_number(device, "mem_info_vram_total");
        if let Some(hwmon) = &self.hwmon_directory {
            reading.temperature = read_number::<f32>(hwmon, "temp1_input").map(|value| value / 1000.0);
            reading.power_watts = read_number::<f32>(hwmon, "power1_average")
                .or_else(|| read_number(hwmon, "power1_input"))
                .map(|value| value / 1e6);
            let clock = |name: &str| read_number::<u64>(hwmon, name).map(|hertz| (hertz / 1_000_000) as u32);
            reading.clock_mhz = clock("freq1_input");
            reading.memory_clock_mhz = clock("freq2_input");
            reading.power_limit_watts = read_number::<f32>(hwmon, "power1_cap").map(|value| value / 1e6);
            reading.fan_rpm = read_number(hwmon, "fan1_input");
        }
        reading
    }
}

fn read_nvidia(address: &str, mut reading: GraphicsReading) -> GraphicsReading {
    const QUERY: &str =
        "--query-gpu=utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,clocks.gr";
    let Ok(output) =
        command::run("nvidia-smi", &[QUERY, "--format=csv,noheader,nounits", &format!("--id={address}")])
    else {
        return reading;
    };
    let values: Vec<Option<f32>> = output.trim().split(',').map(|value| value.trim().parse().ok()).collect();
    let value = |index: usize| values.get(index).copied().flatten();
    // Reported in MiB.
    let bytes = |index: usize| value(index).map(|mebibytes| mebibytes as u64 * 1024 * 1024);
    reading.usage = value(0);
    reading.memory_used = bytes(1);
    reading.memory_total = bytes(2);
    reading.temperature = value(3);
    reading.power_watts = value(4);
    reading.clock_mhz = value(5).map(|megahertz| megahertz as u32);
    reading
}

fn read_text(directory: &Path, name: &str) -> Option<String> {
    fs::read_to_string(directory.join(name)).ok().map(|text| text.trim().to_owned())
}

fn read_number<Number: std::str::FromStr>(directory: &Path, name: &str) -> Option<Number> {
    read_text(directory, name)?.parse().ok()
}
