//! A horizontal bar that shows how full something is.

use iced::widget::{container, progress_bar};
use iced::{Element, Theme, border};

use crate::theme::colors;

/// Only the fill changes its colour; the value is always written next to the bar as well.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Normal,
    Warning,
    Critical,
}

impl Severity {
    /// `warning` and `critical` are the values where the colour changes.
    pub fn of(value: f32, warning: f32, critical: f32) -> Self {
        if value >= critical {
            Self::Critical
        } else if value >= warning {
            Self::Warning
        } else {
            Self::Normal
        }
    }
}

pub fn meter<'a, Message: 'a>(percent: f32, severity: Severity) -> Element<'a, Message> {
    let bar = progress_bar(0.0..=100.0, percent.clamp(0.0, 100.0)).girth(6).style(move |theme: &Theme| {
        let colors = colors(theme);
        let fill = match severity {
            Severity::Normal => colors.series[0],
            Severity::Warning => colors.warning,
            Severity::Critical => colors.critical,
        };
        progress_bar::Style {
            // The track is a faint step of the same colour.
            background: fill.scale_alpha(0.2).into(),
            bar: fill.into(),
            border: border::rounded(3.0),
        }
    });
    container(bar).into()
}
