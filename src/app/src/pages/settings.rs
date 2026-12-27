//! What the user can choose about Hyunarium itself.

use std::sync::Arc;

use hyunarium_system::Environment;
use hyunarium_system::settings::{Appearance, Settings};
use iced::widget::{column, row, slider, text};
use iced::{Center, Element, Fill, Right};

use crate::format;
use crate::pages::Effect;
use crate::theme;
use crate::widgets::{card, page, page_header, section_title, segmented, switch};

#[derive(Debug, Clone)]
pub enum Message {
    SelectAppearance(Appearance),
    StayInTray(bool),
    ShowAlerts(bool),
    ChangeHotTemperature(f32),
    ChangeFullDisk(f32),
    ChangeFullGraphicsMemory(f32),
    /// A slider was released.
    Save,
}

pub struct SettingsPage {
    environment: Arc<Environment>,
    pub settings: Settings,
}

impl SettingsPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self { environment: Arc::clone(environment), settings: Settings::load(environment) }
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::SelectAppearance(appearance) => self.settings.appearance = appearance,
            Message::StayInTray(stays) => self.settings.stays_in_tray = stays,
            Message::ShowAlerts(shows) => self.settings.shows_alerts = shows,
            Message::ChangeHotTemperature(celsius) => {
                self.settings.hot_temperature = celsius;
                return Effect::none();
            }
            Message::ChangeFullDisk(percent) => {
                self.settings.full_disk_percent = percent;
                return Effect::none();
            }
            Message::ChangeFullGraphicsMemory(percent) => {
                self.settings.full_graphics_memory_percent = percent;
                return Effect::none();
            }
            Message::Save => {}
        }
        match self.settings.save(&self.environment) {
            Ok(()) => Effect::none(),
            Err(error) => Effect::failure(&error),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let settings = &self.settings;
        let appearance = card(
            row![
                column![
                    section_title("Görünüm"),
                    text("“Sistem” masaüstünün açık ya da koyu ayarını izler.")
                        .size(theme::TEXT_SMALL)
                        .style(theme::secondary),
                ]
                .spacing(4)
                .width(Fill),
                segmented(
                    [
                        (Appearance::System, "Sistem".to_owned()),
                        (Appearance::Light, "Açık".to_owned()),
                        (Appearance::Dark, "Koyu".to_owned()),
                    ],
                    settings.appearance,
                    Message::SelectAppearance,
                ),
            ]
            .align_y(Center),
        );
        let limits = settings.shows_alerts.then(|| {
            column![
                limit(
                    "Şu sıcaklığın üstünde uyar",
                    settings.hot_temperature,
                    60.0..=105.0,
                    format::temperature(settings.hot_temperature),
                    Message::ChangeHotTemperature,
                ),
                limit(
                    "Ekran kartı belleği şu kadar dolunca uyar",
                    settings.full_graphics_memory_percent,
                    70.0..=99.0,
                    format::percent(settings.full_graphics_memory_percent),
                    Message::ChangeFullGraphicsMemory,
                ),
                limit(
                    "Disk şu kadar dolunca uyar",
                    settings.full_disk_percent,
                    70.0..=99.0,
                    format::percent(settings.full_disk_percent),
                    Message::ChangeFullDisk,
                ),
            ]
            .spacing(16)
        });
        let alerts = card(
            column![
                option(
                    "Uyarılar",
                    "Aşırı ısınma, dolan ekran kartı belleği, dolan disk, yıpranan disk, çöken program ve servisler için bildirim gönderir.",
                    settings.shows_alerts,
                    Message::ShowAlerts,
                ),
                limits,
            ]
            .spacing(18),
        );
        let tray = card(option(
            "Kapatınca simge durumunda kal",
            "Pencereyi kapatınca çalışmaya devam eder ve uyarır. Tamamen kapatmak için panel simgesindeki “Çık” seçeneğini kullan.",
            settings.stays_in_tray,
            Message::StayInTray,
        ));
        page(
            page_header("Ayarlar", format!("Hyunarium {}", env!("CARGO_PKG_VERSION")), row![]),
            column![appearance, alerts, tray].spacing(16),
        )
    }
}

fn option<'a>(
    name: &'a str,
    explanation: &'a str,
    is_on: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        column![section_title(name), text(explanation).size(theme::TEXT_SMALL).style(theme::secondary),]
            .spacing(4)
            .width(Fill),
        switch(is_on, on_toggle),
    ]
    .spacing(16)
    .align_y(Center)
    .into()
}

fn limit<'a>(
    name: &'a str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    label: String,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    row![
        text(name).size(theme::TEXT_NORMAL).width(Fill),
        slider(range, value, on_change)
            .on_release(Message::Save)
            .step(1.0_f32)
            .width(260)
            .style(theme::slider_style),
        text(label).size(theme::TEXT_NORMAL).font(theme::MEDIUM).width(60).align_x(Right),
    ]
    .spacing(16)
    .align_y(Center)
    .into()
}
