//! Power profiles of the power-profiles-daemon (or tuned, which offers the same command).

use crate::command;
use crate::error::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerProfile {
    Saver,
    Balanced,
    Performance,
}

impl PowerProfile {
    const ALL: [(Self, &'static str); 3] =
        [(Self::Saver, "power-saver"), (Self::Balanced, "balanced"), (Self::Performance, "performance")];

    fn name(self) -> &'static str {
        Self::ALL.iter().find(|(profile, _)| *profile == self).map_or("balanced", |(_, name)| name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerProfiles {
    /// From the most economical to the fastest.
    pub available: Vec<PowerProfile>,
    pub active: Option<PowerProfile>,
}

/// `None` when this computer has no profiles.
pub fn read() -> Option<PowerProfiles> {
    let output = command::run("powerprofilesctl", &["list"]).ok()?;
    Some(parse_power_profiles(&output)).filter(|profiles| !profiles.available.is_empty())
}

/// Profiles are headings such as `* balanced:`; the star marks the active one.
pub fn parse_power_profiles(output: &str) -> PowerProfiles {
    let has_heading =
        |marker: &str, name: &str| output.lines().any(|line| line.trim_end() == format!("{marker} {name}:"));
    let active =
        PowerProfile::ALL.into_iter().find(|(_, name)| has_heading("*", name)).map(|(profile, _)| profile);
    PowerProfiles {
        available: PowerProfile::ALL
            .into_iter()
            .filter(|(profile, name)| active == Some(*profile) || has_heading(" ", name))
            .map(|(profile, _)| profile)
            .collect(),
        active,
    }
}

pub fn activate(profile: PowerProfile) -> Result<()> {
    command::run("powerprofilesctl", &["set", profile.name()]).map(|_| ())
}
