//! What the user chose in Hyunarium, kept in `~/.config/hyunarium/settings.json`.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::environment::Environment;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Appearance {
    /// Follows the desktop.
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    const NAMES: [(Self, &'static str); 3] =
        [(Self::System, "system"), (Self::Light, "light"), (Self::Dark, "dark")];
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub appearance: Appearance,
    /// Closing the window keeps Hyunarium in the tray, where it goes on watching.
    pub stays_in_tray: bool,
    pub shows_alerts: bool,
    /// Processor and graphics card, in degrees Celsius.
    pub hot_temperature: f32,
    /// How full a disk may get, in percent.
    pub full_disk_percent: f32,
    /// How full the memory of a graphics card may get, in percent.
    pub full_graphics_memory_percent: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            stays_in_tray: false,
            shows_alerts: true,
            hot_temperature: 90.0,
            full_disk_percent: 90.0,
            full_graphics_memory_percent: 95.0,
        }
    }
}

impl Settings {
    /// Missing or damaged values fall back to the default.
    pub fn load(environment: &Environment) -> Self {
        fs::read_to_string(path(environment)).map(|text| Self::parse(&text)).unwrap_or_default()
    }

    pub fn parse(text: &str) -> Self {
        let values: Value = serde_json::from_str(text).unwrap_or_default();
        let default = Self::default();
        let number = |key: &str, range: std::ops::RangeInclusive<f32>, default: f32| {
            values[key]
                .as_f64()
                .map(|value| value as f32)
                .filter(|value| range.contains(value))
                .unwrap_or(default)
        };
        let is_on = |key: &str, default: bool| values[key].as_bool().unwrap_or(default);
        let appearance = values["appearance"].as_str().unwrap_or_default();
        Self {
            appearance: Appearance::NAMES
                .into_iter()
                .find(|(_, name)| *name == appearance)
                .map_or(default.appearance, |(appearance, _)| appearance),
            stays_in_tray: is_on("stays_in_tray", default.stays_in_tray),
            shows_alerts: is_on("shows_alerts", default.shows_alerts),
            hot_temperature: number("hot_temperature", 50.0..=110.0, default.hot_temperature),
            full_disk_percent: number("full_disk_percent", 50.0..=99.0, default.full_disk_percent),
            full_graphics_memory_percent: number(
                "full_graphics_memory_percent",
                50.0..=99.0,
                default.full_graphics_memory_percent,
            ),
        }
    }

    pub fn save(&self, environment: &Environment) -> Result<()> {
        let path = path(environment);
        let directory = path.parent().unwrap_or(&environment.config_home);
        let appearance = Appearance::NAMES.iter().find(|(appearance, _)| *appearance == self.appearance);
        let values = json!({
            "appearance": appearance.map_or("system", |(_, name)| name),
            "stays_in_tray": self.stays_in_tray,
            "shows_alerts": self.shows_alerts,
            "hot_temperature": self.hot_temperature,
            "full_disk_percent": self.full_disk_percent,
            "full_graphics_memory_percent": self.full_graphics_memory_percent,
        });
        // Written next to the old file first, so a full disk does not damage it.
        let partial = path.with_extension("part");
        fs::create_dir_all(directory)
            .and_then(|()| fs::write(&partial, format!("{values:#}\n")))
            .and_then(|()| fs::rename(&partial, &path))
            .map_err(|error| Error::io(&path, &error))
    }
}

fn path(environment: &Environment) -> PathBuf {
    environment.config_home.join("hyunarium/settings.json")
}
