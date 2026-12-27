//! The most important values at a glance.

use hyunarium_system::monitor::Snapshot;
use hyunarium_system::power::{PowerProfile, PowerProfiles};
use hyunarium_system::programs::ProgramGroup;
use iced::widget::{Column, column, container, grid, responsive, row, text};
use iced::{Center, Element, Fill};

use crate::format;
use crate::history::{History, Series, share};
use crate::icon::{Icon, icon};
use crate::pages::computer::ComputerPage;
use crate::theme::{self, Tint};
use crate::widgets::{
    ChartSeries, Severity, card, clipped, line_chart, loading_state, meter, page, page_header, program_icon,
    section_title, segmented,
};

const CHART_HEIGHT: f32 = 84.0;
const MOST_ACTIVE_COUNT: usize = 6;

pub fn view<'a, Message: Clone + 'a>(
    history: &'a History,
    computer: &'a ComputerPage,
    programs: &'a [ProgramGroup],
    power: Option<&'a PowerProfiles>,
    select_power: fn(PowerProfile) -> Message,
) -> Element<'a, Message> {
    let Some(snapshot) = &history.latest else { return loading_state("Ölçülüyor…") };
    responsive(move |size| {
        let columns = if size.width >= 1500.0 { 4 } else { 2 };
        let live = grid![
            processor_card(history, snapshot),
            memory_card(history, snapshot),
            graphics_card(history, snapshot),
            traffic_card(history, snapshot),
        ]
        .columns(columns)
        .spacing(16)
        .height(iced::Shrink);
        let lists = grid![most_active_card(programs), temperature_card(snapshot), storage_card(computer)]
            .columns(if size.width >= 900.0 { 3 } else { 1 })
            .spacing(16)
            .height(iced::Shrink);

        let subtitle = format!(
            "{} süredir açık · yük {}",
            format::duration(snapshot.uptime),
            format::number(f64::from(snapshot.load_average), 2)
        );
        let actions = power.map(|power| {
            segmented(
                power
                    .available
                    .iter()
                    .map(|profile| (Some(*profile), format::power_profile(*profile).to_owned())),
                power.active,
                move |profile| select_power(profile.unwrap_or(PowerProfile::Balanced)),
            )
        });
        let actions = row![actions];
        page(page_header("Genel Bakış", subtitle, actions), column![live, lists].spacing(16))
    })
    .into()
}

/// A card with a name, one big number, details and a chart.
fn live_card<'a, Message: 'a>(
    title: &'a str,
    figure: String,
    details: String,
    chart: Element<'a, Message>,
) -> Element<'a, Message> {
    card(
        column![
            row![
                column![
                    text(title).size(theme::TEXT_NORMAL).style(theme::secondary),
                    text(figure).size(theme::TEXT_FIGURE).font(theme::BOLD),
                ]
                .spacing(2),
                container(text(details).size(theme::TEXT_SMALL).style(theme::secondary).align_x(iced::Right))
                    .align_right(Fill),
            ],
            chart,
        ]
        .spacing(14),
    )
    .into()
}

fn percent_chart<'a, Message: 'a>(series: &Series) -> Element<'a, Message> {
    let series = vec![ChartSeries { name: "", values: series.values(), color_index: 0 }];
    line_chart(series, Some(100.0), CHART_HEIGHT, format::precise_percent)
}

fn processor_card<'a, Message: 'a>(history: &History, snapshot: &Snapshot) -> Element<'a, Message> {
    let processor = &snapshot.processor;
    let details =
        [processor.temperature.map(format::temperature), processor.frequency_mhz.map(format::frequency)];
    live_card(
        "İşlemci",
        format::precise_percent(processor.usage),
        join_lines(details),
        percent_chart(&history.processor),
    )
}

fn memory_card<'a, Message: 'a>(history: &History, snapshot: &Snapshot) -> Element<'a, Message> {
    let memory = &snapshot.memory;
    let details = [
        Some(format!("{} / {}", format::bytes(memory.used()), format::bytes(memory.total))),
        (memory.swap_total > 0).then(|| format!("Takas {}", format::bytes(memory.swap_used()))),
    ];
    live_card(
        "Bellek",
        format::percent(share(memory.used(), memory.total)),
        join_lines(details),
        percent_chart(&history.memory),
    )
}

fn graphics_card<'a, Message: 'a>(history: &History, snapshot: &Snapshot) -> Element<'a, Message> {
    let Some(card) = snapshot.graphics.first() else {
        return live_card(
            "Ekran Kartı",
            "—".to_owned(),
            "Bulunamadı".to_owned(),
            percent_chart(&Series::default()),
        );
    };
    let usage = history.graphics.first().map(|card| card.usage.clone()).unwrap_or_default();
    let figure = match card.usage {
        _ if card.is_sleeping => "Uykuda".to_owned(),
        Some(usage) => format::percent(usage),
        None => card.clock_mhz.map_or_else(|| "—".to_owned(), format::frequency),
    };
    let memory = card.memory_used.zip(card.memory_total);
    let temperature_and_power: Vec<String> = [
        card.temperature.map(format::temperature),
        card.power_watts.map(|watts| format!("{} W", format::number(f64::from(watts), 0))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let details = [
        (!temperature_and_power.is_empty()).then(|| temperature_and_power.join(" · ")),
        memory.map(|(used, total)| format!("{} / {}", format::bytes(used), format::bytes(total))),
    ];
    live_card("Ekran Kartı", figure, join_lines(details), percent_chart(&usage))
}

/// Network and disk share a card but not a chart: their sizes have nothing in common.
fn traffic_card<'a, Message: 'a>(history: &History, snapshot: &Snapshot) -> Element<'a, Message> {
    let part = |title: &'a str, names: [&'static str; 2], values: [f64; 2], series: [&Series; 2]| {
        let legend = |index: usize| {
            row![
                container("").width(8).height(8).style(move |theme: &iced::Theme| container::Style {
                    background: Some(theme::colors(theme).series[index].into()),
                    border: iced::border::rounded(4.0),
                    ..container::Style::default()
                }),
                text(format!("{} {}", names[index], format::rate(values[index])))
                    .size(theme::TEXT_SMALL)
                    .style(theme::secondary),
            ]
            .spacing(6)
            .align_y(Center)
        };
        let chart_series = [0, 1]
            .map(|index| ChartSeries {
                name: names[index],
                values: series[index].values(),
                color_index: index,
            })
            .into();
        column![
            row![
                text(title).size(theme::TEXT_NORMAL).style(theme::secondary).width(Fill),
                legend(0),
                legend(1),
            ]
            .spacing(14)
            .align_y(Center),
            line_chart(chart_series, None, 48.0, |value| format::rate(f64::from(value))),
        ]
        .spacing(8)
    };
    card(
        column![
            part(
                "Ağ",
                ["İndirme", "Yükleme"],
                [snapshot.network().incoming, snapshot.network().outgoing],
                [&history.all_networks.received, &history.all_networks.sent],
            ),
            part(
                "Disk",
                ["Okuma", "Yazma"],
                [snapshot.disk().incoming, snapshot.disk().outgoing],
                [&history.all_disks.read, &history.all_disks.written],
            ),
        ]
        .spacing(16),
    )
    .into()
}

fn most_active_card<'a, Message: 'a>(programs: &'a [ProgramGroup]) -> Element<'a, Message> {
    let mut programs: Vec<&ProgramGroup> = programs.iter().collect();
    programs.sort_by(|left, right| right.total.cpu.total_cmp(&left.total.cpu));
    let rows = programs.into_iter().take(MOST_ACTIVE_COUNT).map(|group| {
        let symbol: Element<'a, Message> = match &group.program.icon {
            Some(path) => program_icon(Some(path), 18.0),
            None => icon(Icon::Gear, 18.0, Tint::Muted).into(),
        };
        row![
            symbol,
            clipped(text(&group.program.name).size(theme::TEXT_NORMAL), Fill),
            text(format::precise_percent(group.total.cpu))
                .size(theme::TEXT_NORMAL)
                .width(56)
                .align_x(iced::Right),
            text(format::bytes(group.total.memory_bytes))
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary)
                .width(76)
                .align_x(iced::Right),
        ]
        .spacing(8)
        .align_y(Center)
        .into()
    });
    list_card("İşlemciyi en çok kullananlar", rows)
}

fn temperature_card<'a, Message: 'a>(snapshot: &Snapshot) -> Element<'a, Message> {
    let mut devices: Vec<_> = snapshot.sensors.iter().collect();
    // The most interesting devices first; the full list is on its own page.
    devices.sort_by_key(|device| format::sensor_rank(device));
    let temperatures = devices.into_iter().filter_map(|device| {
        let hottest = device.temperatures().max_by(|left, right| left.value.total_cmp(&right.value))?;
        Some((Icon::Thermometer, format::sensor_device(device), format::temperature(hottest.value)))
    });
    let fans = snapshot.sensors.iter().flat_map(|device| {
        device.fans().map(move |fan| {
            let name = format!("{} · {}", format::sensor_device(device), format::sensor_label(&fan.label));
            (Icon::Fan, name, fan_speed(fan.value))
        })
    });
    let mut values: Vec<_> = temperatures.collect();
    let fans: Vec<_> = fans.collect();
    values.truncate(MOST_ACTIVE_COUNT.saturating_sub(fans.len().min(3)));
    let rows = values.into_iter().chain(fans.into_iter().take(3)).map(|(symbol, name, value)| {
        row![
            icon(symbol, 15.0, Tint::Muted),
            clipped(text(name).size(theme::TEXT_NORMAL), Fill),
            text(value).size(theme::TEXT_NORMAL),
        ]
        .spacing(10)
        .align_y(Center)
        .into()
    });
    list_card("Sıcaklık ve fanlar", rows)
}

pub fn fan_speed(rpm: f32) -> String {
    if rpm < 1.0 { "Duruyor".to_owned() } else { format!("{} dev/dk", format::number(f64::from(rpm), 0)) }
}

fn storage_card<'a, Message: 'a>(computer: &'a ComputerPage) -> Element<'a, Message> {
    let rows = computer.file_systems().iter().map(|file_system| {
        let used = share(file_system.used_bytes(), file_system.total_bytes);
        column![
            row![
                clipped(text(file_system.mount_point.display().to_string()).size(theme::TEXT_NORMAL), Fill),
                text(format!("{} boş", format::bytes(file_system.available_bytes)))
                    .size(theme::TEXT_NORMAL)
                    .style(theme::secondary),
            ],
            meter(used, Severity::of(used, 85.0, 95.0)),
        ]
        .spacing(8)
        .into()
    });
    list_card("Depolama", rows)
}

fn list_card<'a, Message: 'a>(
    title: &'a str,
    rows: impl Iterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    card(column![section_title(title), Column::from_iter(rows).spacing(11)].spacing(16)).into()
}

fn join_lines(lines: [Option<String>; 2]) -> String {
    lines.into_iter().flatten().collect::<Vec<_>>().join("\n")
}
