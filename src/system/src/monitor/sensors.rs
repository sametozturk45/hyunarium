//! Temperature and fan sensors of the kernel (`/sys/class/hwmon`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::command::{self, Invocation};
use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SensorKind {
    /// Degrees Celsius.
    Temperature,
    /// Revolutions per minute.
    Fan,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub kind: SensorKind,
    /// Label of the driver, e.g. `Tctl`; without one the file name, e.g. `temp1`.
    pub label: String,
    pub value: f32,
    /// Temperature the manufacturer calls critical, or the highest fan speed.
    pub limit: Option<f32>,
    /// How hard the fan is driven, 0 to 100.
    pub duty: Option<f32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SensorDevice {
    /// Stays the same between readings.
    pub id: String,
    /// Name of the driver, e.g. `k10temp`.
    pub driver: String,
    /// Model of the device, when the kernel knows it.
    pub model: Option<String>,
    pub readings: Vec<Reading>,
}

impl SensorDevice {
    pub fn is_processor(&self) -> bool {
        ["k10temp", "zenpower", "coretemp", "cpu_thermal"].contains(&self.driver.as_str())
    }

    pub fn processor_temperature(&self) -> Option<f32> {
        // The first sensor is the one of the whole package.
        self.is_processor().then(|| self.temperatures().next()).flatten().map(|reading| reading.value)
    }

    pub fn temperatures(&self) -> impl Iterator<Item = &Reading> {
        self.readings.iter().filter(|reading| reading.kind == SensorKind::Temperature)
    }

    pub fn fans(&self) -> impl Iterator<Item = &Reading> {
        self.readings.iter().filter(|reading| reading.kind == SensorKind::Fan)
    }
}

pub fn read_sensor_devices() -> Vec<SensorDevice> {
    read_sensor_devices_in(Path::new("/sys/class/hwmon"))
}

/// Reads every device of a hwmon folder; devices without temperatures and fans are left out.
pub fn read_sensor_devices_in(hwmon_directory: &Path) -> Vec<SensorDevice> {
    let Ok(entries) = fs::read_dir(hwmon_directory) else { return Vec::new() };
    let mut directories: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    // `hwmon10` belongs after `hwmon9`.
    directories.sort_by_key(|path| (path.as_os_str().len(), path.clone()));
    directories.iter().filter_map(|directory| read_device(directory)).collect()
}

fn read_device(directory: &Path) -> Option<SensorDevice> {
    let status = read_text(&directory.join("device/power/runtime_status"));
    if status.as_deref() == Some("suspended") {
        return None;
    }

    let mut inputs: Vec<(SensorKind, u32)> = fs::read_dir(directory)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix("_input")?;
            let (kind, number) = match stem.strip_prefix("temp") {
                Some(number) => (SensorKind::Temperature, number),
                None => (SensorKind::Fan, stem.strip_prefix("fan")?),
            };
            Some((kind, number.parse().ok()?))
        })
        .collect();
    inputs.sort_by_key(|(kind, number)| (*kind == SensorKind::Fan, *number));

    let readings: Vec<Reading> =
        inputs.into_iter().filter_map(|(kind, number)| read_input(directory, kind, number)).collect();
    (!readings.is_empty()).then(|| SensorDevice {
        id: directory.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        driver: read_text(&directory.join("name")).unwrap_or_default(),
        model: read_text(&directory.join("device/model")),
        readings,
    })
}

fn read_input(directory: &Path, kind: SensorKind, number: u32) -> Option<Reading> {
    let read = |name: String| read_text(&directory.join(name));
    let read_number = |name: String| read(name)?.parse::<f32>().ok();
    match kind {
        SensorKind::Temperature => {
            let value = read_number(format!("temp{number}_input"))? / 1000.0;
            // Unconnected sensors report impossible values.
            (-40.0..=150.0).contains(&value).then(|| Reading {
                kind,
                label: read(format!("temp{number}_label")).unwrap_or_else(|| format!("temp{number}")),
                value,
                limit: read_number(format!("temp{number}_crit"))
                    .or_else(|| read_number(format!("temp{number}_max")))
                    .map(|limit| limit / 1000.0)
                    .filter(|limit| (40.0..=150.0).contains(limit)),
                duty: None,
            })
        }
        SensorKind::Fan => Some(Reading {
            kind,
            label: read(format!("fan{number}_label")).unwrap_or_else(|| format!("fan{number}")),
            value: read_number(format!("fan{number}_input"))?,
            limit: read_number(format!("fan{number}_max")).filter(|limit| *limit > 0.0),
            duty: read_number(format!("pwm{number}")).map(|value| value / 255.0 * 100.0),
        }),
    }
}

/// Kernel drivers for the sensor chips on mainboards. The kernel does not load them by
/// itself, so case and processor fans are often invisible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FanDriver {
    /// ITE chips, used by Gigabyte.
    It87,
    /// Nuvoton chips, used by ASUS, ASRock, MSI and others.
    Nct6775,
}

impl FanDriver {
    pub fn module_name(self) -> &'static str {
        match self {
            Self::It87 => "it87",
            Self::Nct6775 => "nct6775",
        }
    }
}

/// The driver to try when no mainboard sensor chip is visible yet.
pub fn suggested_fan_driver(devices: &[SensorDevice]) -> Option<FanDriver> {
    let has_board_sensors = devices.iter().any(|device| {
        ["it8", "nct", "f718", "w836", "asus", "dell", "thinkpad", "applesmc", "hp"]
            .iter()
            .any(|prefix| device.driver.starts_with(prefix))
    });
    if has_board_sensors {
        return None;
    }
    let vendor = read_text(Path::new("/sys/class/dmi/id/board_vendor"))?.to_lowercase();
    if vendor.contains("gigabyte") {
        Some(FanDriver::It87)
    } else if ["asus", "asrock", "micro-star", "msi"].iter().any(|name| vendor.contains(name)) {
        Some(FanDriver::Nct6775)
    } else {
        None
    }
}

/// Loads the driver until the next restart. Fails when the chip is not supported.
pub fn load_fan_driver(driver: FanDriver) -> Result<()> {
    command::run_as_root(&Invocation::new("modprobe", [driver.module_name()])).map(|_| ())
}

fn read_text(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}
