//! Every temperature and fan the kernel knows.

use std::sync::Arc;

use hyunarium_system::monitor::{FanDriver, Reading, SensorDevice, load_fan_driver, suggested_fan_driver};
use hyunarium_system::{Environment, Error, Result};
use iced::widget::{Column, column, container, grid, responsive, row, text};
use iced::{Center, Element, Fill, Right};

use crate::format;
use crate::history::History;
use crate::icon::{Icon, icon};
use crate::pages::overview::fan_speed;
use crate::pages::{Effect, in_background};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    Severity, card, command_button, empty_state, hint, loading_state, meter, page, page_header, section_title,
};

/// Used for the bar when the manufacturer names no critical temperature.
const ASSUMED_LIMIT: f32 = 100.0;

#[derive(Debug, Clone)]
pub enum Message {
    LoadDriver(FanDriver),
    DriverLoaded(FanDriver, Result<()>),
}

pub struct SensorsPage {
    environment: Arc<Environment>,
    is_loading_driver: bool,
    /// The driver found no chip it knows; asking again would not help.
    has_driver_failed: bool,
}

impl SensorsPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self { environment: Arc::clone(environment), is_loading_driver: false, has_driver_failed: false }
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::LoadDriver(driver) => {
                self.is_loading_driver = true;
                in_background(
                    &self.environment,
                    move |_| load_fan_driver(driver),
                    move |result| Message::DriverLoaded(driver, result),
                )
                .into()
            }
            Message::DriverLoaded(driver, result) => {
                self.is_loading_driver = false;
                self.has_driver_failed = matches!(result, Err(Error::CommandFailed { .. }));
                if self.has_driver_failed {
                    return Effect::none();
                }
                Effect::of(
                    &result,
                    format!("{} yüklendi, yeni sensörler birazdan görünür.", driver.module_name()),
                )
            }
        }
    }

    pub fn view<'a>(&'a self, history: &'a History) -> Element<'a, Message> {
        let Some(snapshot) = &history.latest else { return loading_state("Sensörler okunuyor…") };
        let header = || {
            page_header(
                "Sıcaklık ve Fanlar",
                "En düşük ve en yüksek değerler Hyunarium açıldığından beri",
                row![],
            )
        };
        if snapshot.sensors.is_empty() {
            return page(header(), empty_state(Icon::Thermometer, "Çekirdek hiçbir sensör bildirmiyor."));
        }
        responsive(move |size| {
            let columns = ((size.width / 400.0) as usize).clamp(1, 3);
            // Balanced by hand: the cards differ a lot in height.
            let mut stacks: Vec<(usize, Vec<Element<'a, Message>>)> =
                (0..columns).map(|_| (0, Vec::new())).collect();
            let mut devices: Vec<&SensorDevice> =
                snapshot.sensors.iter().filter(|device| device.temperatures().next().is_some()).collect();
            devices.sort_by_key(|device| format::sensor_rank(device));
            for device in devices {
                if let Some(shortest) = stacks.iter_mut().min_by_key(|(height, _)| *height) {
                    shortest.0 += device.temperatures().count() + 1;
                    shortest.1.push(temperature_card(history, device));
                }
            }
            let stacks =
                stacks.into_iter().map(|(_, cards)| Column::from_vec(cards).spacing(16).width(Fill).into());
            page(
                header(),
                column![self.fan_card(history, &snapshot.sensors), row(stacks).spacing(16)].spacing(16),
            )
        })
        .into()
    }

    fn fan_card<'a>(&'a self, history: &'a History, devices: &'a [SensorDevice]) -> Element<'a, Message> {
        let fans: Vec<Element<'a, Message>> = devices
            .iter()
            .flat_map(|device| device.fans().map(move |fan| fan_tile(history, device, fan)))
            .collect();
        let has_fans = !fans.is_empty();
        let mut content = column![section_title("Fanlar")].spacing(16);
        if has_fans {
            content = content.push(grid(fans).fluid(420).spacing(16).height(iced::Shrink));
        }
        if let Some(driver) = suggested_fan_driver(devices) {
            content = content.push(self.driver_hint(driver));
        } else if !has_fans {
            content = content.push(hint(Icon::Information, Tint::Muted, "Çekirdek hiçbir fan bildirmiyor."));
        }
        card(content).into()
    }

    fn driver_hint(&self, driver: FanDriver) -> Element<'_, Message> {
        let explanation = if self.has_driver_failed {
            format!(
                "Çekirdekteki {} sürücüsü bu anakartın sensör çipini tanımadı. İşlemci ve kasa fanlarını görmek için \
                 çipini destekleyen ayrı bir sürücü paketi gerekiyor.",
                driver.module_name()
            )
        } else {
            format!(
                "İşlemci ve kasa fanları anakarttaki bir çipten okunur, şu an onun sürücüsü yüklü değil. \
                 {} sürücüsünü yüklemeyi deneyebilirsin; yeniden başlatınca kendiliğinden kalkar.",
                driver.module_name()
            )
        };
        let load_button = (!self.has_driver_failed).then(|| {
            command_button(
                ButtonKind::Secondary,
                Icon::Fan,
                if self.is_loading_driver { "Yükleniyor…" } else { "Sürücüyü yükle" },
                (!self.is_loading_driver).then_some(Message::LoadDriver(driver)),
            )
        });
        row![container(hint(Icon::Information, Tint::Accent, explanation)).width(Fill), load_button]
            .spacing(16)
            .align_y(Center)
            .into()
    }
}

fn fan_tile<'a>(history: &History, device: &SensorDevice, fan: &Reading) -> Element<'a, Message> {
    let range = history.range(&device.id, &fan.label);
    let details = [
        fan.duty.map(|duty| format!("Güç {}", format::percent(duty))),
        range
            .filter(|range| range.highest >= 1.0)
            .map(|range| format!("en yüksek {}", fan_speed(range.highest))),
    ];
    let details: Vec<String> = details.into_iter().flatten().collect();
    row![
        icon(Icon::Fan, 28.0, if fan.value < 1.0 { Tint::Muted } else { Tint::Accent }),
        column![
            text(format!("{} · {}", format::sensor_device(device), format::sensor_label(&fan.label)))
                .size(theme::TEXT_SMALL)
                .style(theme::secondary),
            text(fan_speed(fan.value)).size(20).font(theme::BOLD),
            text(details.join(" · ")).size(theme::TEXT_SMALL).style(theme::muted),
        ]
        .spacing(3)
        .width(Fill),
    ]
    .spacing(14)
    .align_y(Center)
    .into()
}

fn temperature_card<'a>(history: &History, device: &SensorDevice) -> Element<'a, Message> {
    let rows = device.temperatures().map(|reading| {
        let limit = reading.limit.unwrap_or(ASSUMED_LIMIT);
        let share = reading.value / limit * 100.0;
        let range = history.range(&device.id, &reading.label);
        let range =
            range.filter(|range| range.highest - range.lowest >= 1.0).map_or_else(String::new, |range| {
                format!(
                    "{}–{}",
                    format::number(f64::from(range.lowest), 0),
                    format::temperature(range.highest)
                )
            });
        column![
            row![
                text(format::sensor_label(&reading.label)).size(theme::TEXT_NORMAL).width(Fill),
                text(range).size(theme::TEXT_SMALL).style(theme::muted),
                text(format::temperature(reading.value))
                    .size(theme::TEXT_NORMAL)
                    .font(theme::MEDIUM)
                    .width(56)
                    .align_x(Right),
            ]
            .spacing(10)
            .align_y(Center),
            meter(share, Severity::of(share, 80.0, 92.0)),
        ]
        .spacing(7)
        .into()
    });
    card(
        column![
            row![
                container(section_title(format::sensor_device(device))).width(Fill),
                text(device.driver.clone()).size(theme::TEXT_SMALL).style(theme::muted),
            ]
            .spacing(8)
            .align_y(Center),
            Column::from_iter(rows).spacing(14),
        ]
        .spacing(16),
    )
    .into()
}
