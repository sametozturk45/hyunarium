//! Every device on its own: what it does now, how that developed and what it is.

use std::collections::BTreeMap;
use std::sync::Arc;

use hyunarium_system::Environment;
use hyunarium_system::hardware::{ComputerInformation, network_addresses};
use hyunarium_system::monitor::{DiskActivity, GraphicsReading, NetworkActivity, NetworkKind, Snapshot};
use iced::widget::{Column, button, column, container, grid, responsive, row, rule, scrollable, space, text};
use iced::{Center, Element, Fill, Task};

use crate::format;
use crate::history::{CAPACITY, History, SAMPLE_SECONDS, Series, share};
use crate::pages::in_background;
use crate::pages::overview::fan_speed;
use crate::theme;
use crate::widgets::{
    ChartSeries, card, clipped, detail_row, fitting_maximum, grid_chart, labeled_toggle, loading_state,
    miniature_chart, statistic,
};

const CHART_HEIGHT: f32 = 250.0;
const SECOND_CHART_HEIGHT: f32 = 150.0;
const DEVICE_LIST_WIDTH: f32 = 252.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Device {
    Processor,
    Memory,
    /// By kernel name.
    Disk(String),
    Network(String),
    /// Position in the list of cards.
    Graphics(usize),
}

#[derive(Debug, Clone)]
pub enum Message {
    AddressesFound(BTreeMap<String, Vec<String>>),
    Select(Device),
    ShowThreads(bool),
    ShowVirtualNetworks(bool),
}

pub struct PerformancePage {
    environment: Arc<Environment>,
    selected: Device,
    is_showing_threads: bool,
    /// Bridges of containers and virtual machines, and tunnels without a connection.
    is_showing_virtual_networks: bool,
    addresses: BTreeMap<String, Vec<String>>,
}

impl PerformancePage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            selected: Device::Processor,
            is_showing_threads: false,
            is_showing_virtual_networks: false,
            addresses: BTreeMap::new(),
        }
    }

    /// Addresses change when another network is joined, so they are read on every visit.
    pub fn enter(&mut self) -> Task<Message> {
        in_background(&self.environment, |_| network_addresses(), Message::AddressesFound)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::AddressesFound(addresses) => self.addresses = addresses,
            Message::Select(device) => self.selected = device,
            Message::ShowVirtualNetworks(is_showing) => self.is_showing_virtual_networks = is_showing,
            Message::ShowThreads(is_showing) => self.is_showing_threads = is_showing,
        }
    }

    pub fn view<'a>(
        &'a self,
        history: &'a History,
        information: Option<&'a ComputerInformation>,
    ) -> Element<'a, Message> {
        let Some(snapshot) = &history.latest else { return loading_state("Ölçülüyor…") };
        let details = responsive(move |size| {
            let view = DeviceView { history, snapshot, information, width: size.width };
            // A device that was just unplugged falls back to the processor.
            let content = match &self.selected {
                Device::Processor => None,
                Device::Memory => Some(view.memory()),
                Device::Disk(name) => {
                    snapshot.disks.iter().find(|disk| disk.name == *name).map(|disk| view.disk(disk))
                }
                Device::Network(name) => {
                    let network = snapshot.networks.iter().find(|network| network.name == *name);
                    network.map(|network| view.network(network, self.addresses.get(name)))
                }
                Device::Graphics(index) => {
                    snapshot.graphics.get(*index).map(|card| view.graphics(*index, card))
                }
            };
            let content = content.unwrap_or_else(|| view.processor(self.is_showing_threads));
            scrollable(container(content).padding(28).max_width(1500))
                .style(theme::scrollable_style)
                .width(Fill)
                .height(Fill)
                .into()
        });
        row![self.device_list(history, snapshot), rule::vertical(1).style(theme::separator), details].into()
    }

    fn device_list<'a>(&'a self, history: &'a History, snapshot: &'a Snapshot) -> Element<'a, Message> {
        let mut entries = vec![
            self.device_entry(
                Device::Processor,
                "İşlemci".to_owned(),
                with_temperature(
                    format::precise_percent(snapshot.processor.usage),
                    snapshot.processor.temperature,
                ),
                history.processor.values(),
                100.0,
            ),
            self.device_entry(
                Device::Memory,
                "Bellek".to_owned(),
                format!(
                    "{} / {}",
                    format::bytes(snapshot.memory.used()),
                    format::bytes(snapshot.memory.total)
                ),
                history.memory.values(),
                100.0,
            ),
        ];
        for (index, card) in snapshot.graphics.iter().enumerate() {
            let value = match card.usage {
                _ if card.is_sleeping => "Uykuda".to_owned(),
                Some(usage) => with_temperature(format::percent(usage), card.temperature),
                None => with_temperature("—".to_owned(), card.temperature),
            };
            entries.push(self.device_entry(
                Device::Graphics(index),
                card.name.clone(),
                value,
                history.graphics[index].usage.values(),
                100.0,
            ));
        }
        for disk in &snapshot.disks {
            entries.push(self.device_entry(
                Device::Disk(disk.name.clone()),
                disk.model.clone(),
                with_temperature(format::precise_percent(disk.active_percent), disk.temperature),
                history.disks.get(&disk.name).map(|disk| disk.active.values()).unwrap_or_default(),
                100.0,
            ));
        }
        let is_minor = |network: &NetworkActivity| match network.kind {
            NetworkKind::Wired | NetworkKind::Wireless => false,
            NetworkKind::Virtual => !network.is_connected,
            NetworkKind::Bridge => true,
        };
        let mut networks: Vec<&NetworkActivity> = snapshot
            .networks
            .iter()
            .filter(|network| self.is_showing_virtual_networks || !is_minor(network))
            .collect();
        // Stable: otherwise the order of the system stays.
        networks.sort_by_key(|network| !network.is_connected);
        for network in networks {
            let value = if network.is_connected {
                format!(
                    "↓ {}  ↑ {}",
                    format::rate(network.traffic.incoming),
                    format::rate(network.traffic.outgoing)
                )
            } else {
                "Bağlı değil".to_owned()
            };
            let received = history
                .networks
                .get(&network.name)
                .map(|network| network.received.values())
                .unwrap_or_default();
            let maximum = received.iter().copied().fold(100.0 * 1024.0, f32::max);
            entries.push(self.device_entry(
                Device::Network(network.name.clone()),
                network_title(network),
                value,
                received,
                maximum,
            ));
        }
        if snapshot.networks.iter().any(is_minor) {
            entries.push(
                container(labeled_toggle(
                    "Sanal ağlar",
                    self.is_showing_virtual_networks,
                    Message::ShowVirtualNetworks,
                ))
                .padding([10, 8])
                .into(),
            );
        }
        scrollable(Column::from_iter(entries).spacing(4).padding([28, 12]))
            .style(theme::scrollable_style)
            .width(DEVICE_LIST_WIDTH)
            .height(Fill)
            .into()
    }

    fn device_entry<'a>(
        &self,
        device: Device,
        name: String,
        value: String,
        values: Vec<f32>,
        maximum: f32,
    ) -> Element<'a, Message> {
        let is_selected = self.selected == device;
        button(
            row![
                miniature_chart(values, maximum, 52, 36.0),
                column![
                    clipped(text(name).size(theme::TEXT_NORMAL).font(theme::MEDIUM), Fill),
                    clipped(text(value).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
                ]
                .spacing(3)
                .width(Fill),
            ]
            .spacing(10)
            .align_y(Center),
        )
        .padding(8)
        .width(Fill)
        .style(theme::row_button(is_selected))
        .on_press(Message::Select(device))
        .into()
    }
}

struct DeviceView<'a> {
    history: &'a History,
    snapshot: &'a Snapshot,
    information: Option<&'a ComputerInformation>,
    width: f32,
}

impl<'a> DeviceView<'a> {
    fn processor(&self, is_showing_threads: bool) -> Element<'a, Message> {
        let processor = &self.snapshot.processor;
        let charts: Element<'a, Message> = if is_showing_threads {
            let charts = self.history.threads.iter().zip(&processor.usage_per_thread).enumerate().map(
                |(index, (series, usage))| {
                    column![
                        row![
                            text(index.to_string()).size(theme::TEXT_SMALL).style(theme::muted).width(Fill),
                            text(format::percent(*usage)).size(theme::TEXT_SMALL).style(theme::secondary),
                        ],
                        miniature_chart(series.values(), 100.0, Fill, 58.0),
                    ]
                    .spacing(3)
                    .into()
                },
            );
            let columns = if self.width >= 900.0 { 8 } else { 4 };
            grid(charts).columns(columns).spacing(10).height(iced::Shrink).into()
        } else {
            let series = vec![
                series("Toplam", &self.history.processor, 0),
                series("Çekirdek (sistem)", &self.history.kernel, 1),
            ];
            labeled_chart("Kullanım", series, 100.0, "%100".to_owned(), CHART_HEIGHT, format::precise_percent)
        };
        let toggle =
            labeled_toggle("Her iş parçacığını ayrı göster", is_showing_threads, Message::ShowThreads);
        let statistics = vec![
            ("Kullanım", Some(format::precise_percent(processor.usage))),
            ("Hız", processor.frequency_mhz.map(format::frequency)),
            ("Sıcaklık", processor.temperature.map(format::temperature)),
            ("İşlem", Some(self.snapshot.process_count.to_string())),
            ("İş parçacığı", Some(self.snapshot.thread_count.to_string())),
            ("Sistem yükü", Some(format::number(f64::from(self.snapshot.load_average), 2))),
            ("Açık kaldığı süre", Some(format::duration(self.snapshot.uptime))),
        ];
        let facts = self.information.map(|information| {
            let cache = |level: u32| {
                let cache = information.processor_caches.iter().find(|cache| cache.level == level)?;
                Some(format::bytes(cache.bytes))
            };
            vec![
                ("Çekirdek", Some(information.core_count.to_string())),
                ("İş parçacığı", Some(information.thread_count.to_string())),
                ("En yüksek hız", information.maximum_frequency_mhz.map(format::frequency)),
                ("Hız yönetimi", Some(information.frequency_control.clone())),
                ("L1 önbellek", cache(1)),
                ("L2 önbellek", cache(2)),
                ("L3 önbellek", cache(3)),
                (
                    "Sanallaştırma",
                    Some(
                        if information.supports_virtualization { "Açık" } else { "Yok ya da kapalı" }
                            .to_owned(),
                    ),
                ),
            ]
        });
        let model = self.information.map(|information| information.processor.clone()).unwrap_or_default();
        self.page(
            "İşlemci",
            model,
            column![toggle, charts].spacing(14),
            statistics,
            facts.unwrap_or_default(),
        )
    }

    fn memory(&self) -> Element<'a, Message> {
        let memory = &self.snapshot.memory;
        let percent = share(memory.used(), memory.total);
        let usage = labeled_chart(
            "Bellek kullanımı",
            vec![series("Kullanılan", &self.history.memory, 0)],
            100.0,
            format::bytes(memory.total),
            CHART_HEIGHT,
            format::precise_percent,
        );
        let swap = (memory.swap_total > 0).then(|| {
            labeled_chart(
                "Takas kullanımı",
                vec![series("Takas", &self.history.swap, 2)],
                100.0,
                format::bytes(memory.swap_total),
                SECOND_CHART_HEIGHT,
                format::precise_percent,
            )
        });
        let cached = memory.total.saturating_sub(memory.used() + memory.free);
        let composition = column![
            text("Belleğin dağılımı").size(theme::TEXT_NORMAL).style(theme::secondary),
            composition_bar([(memory.used(), 1.0), (cached, 0.4), (memory.free, 0.1)]),
            row![
                composition_legend("Programlar", memory.used(), 1.0),
                composition_legend("Önbellek (gerekince boşalır)", cached, 0.4),
                composition_legend("Boş", memory.free, 0.1),
            ]
            .spacing(18)
            .wrap(),
        ]
        .spacing(8);
        let compressed = self.snapshot.compressed_swap;
        let statistics = vec![
            ("Kullanılan", Some(format!("{} ({})", format::bytes(memory.used()), format::percent(percent)))),
            ("Kullanılabilir", Some(format::bytes(memory.available))),
            ("Önbellek", Some(format::bytes(memory.cached))),
            ("Programlara ayrılan", Some(format::bytes(memory.committed))),
            (
                "Takas",
                Some(format!("{} / {}", format::bytes(memory.swap_used()), format::bytes(memory.swap_total))),
            ),
            ("Sıkıştırılmış", compressed.map(|swap| format::bytes(swap.used_bytes))),
            (
                "Sıkıştırma kazancı",
                compressed.map(|swap| format::bytes(swap.original_bytes.saturating_sub(swap.used_bytes))),
            ),
        ];
        let facts = self.information.map(|information| {
            let modules = &information.memory_modules;
            let first = modules.first();
            vec![
                ("Tür", first.map(|module| module.kind.clone())),
                ("Hız", first.and_then(|module| module.speed).map(|speed| format!("{speed} MT/s"))),
                (
                    "Dolu yuva",
                    (information.memory_slot_count > 0)
                        .then(|| format!("{} / {}", modules.len(), information.memory_slot_count)),
                ),
                ("Biçim", first.map(|module| module.form_factor.clone())),
                ("Model", first.map(|module| format!("{} {}", module.manufacturer, module.part_number))),
            ]
        });
        let charts = column![usage, swap, composition].spacing(18);
        self.page("Bellek", format::bytes(memory.total), charts, statistics, facts.unwrap_or_default())
    }

    fn disk(&self, disk: &'a DiskActivity) -> Element<'a, Message> {
        let history = self.history.disks.get(&disk.name);
        let empty = Series::default();
        let (active, read, written) = history
            .map_or((&empty, &empty, &empty), |history| (&history.active, &history.read, &history.written));
        let active = labeled_chart(
            "Meşguliyet",
            vec![series("Meşgul", active, 0)],
            100.0,
            "%100".to_owned(),
            CHART_HEIGHT,
            format::precise_percent,
        );
        let charts = column![active, traffic_chart("Aktarım", ("Okuma", read), ("Yazma", written))];
        let statistics = vec![
            ("Meşguliyet", Some(format::precise_percent(disk.active_percent))),
            ("Okuma", Some(format::rate(disk.traffic.incoming))),
            ("Yazma", Some(format::rate(disk.traffic.outgoing))),
            (
                "Yanıt süresi",
                disk.response_milliseconds.map(|time| format!("{} ms", format::number(f64::from(time), 1))),
            ),
            ("Sıcaklık", disk.temperature.map(format::temperature)),
        ];
        let kind = match (disk.is_rotational, disk.name.starts_with("nvme")) {
            (true, _) => "Sabit disk (HDD)",
            (false, true) => "NVMe SSD",
            (false, false) => "SSD",
        };
        let facts = vec![
            ("Kapasite", Some(format::bytes(disk.size_bytes))),
            ("Tür", Some(kind.to_owned())),
            ("Bağlantı", Some(if disk.is_removable { "Harici (USB)" } else { "Dahili" }.to_owned())),
            ("Aygıt", Some(format!("/dev/{}", disk.name))),
            ("Açılıştan beri okunan", Some(format::bytes(disk.totals.incoming))),
            ("Açılıştan beri yazılan", Some(format::bytes(disk.totals.outgoing))),
        ];
        self.page("Disk", disk.model.clone(), charts.spacing(18), statistics, facts)
    }

    fn network(
        &self,
        network: &'a NetworkActivity,
        addresses: Option<&'a Vec<String>>,
    ) -> Element<'a, Message> {
        let empty = Series::default();
        let (received, sent) = self
            .history
            .networks
            .get(&network.name)
            .map_or((&empty, &empty), |history| (&history.received, &history.sent));
        let chart = traffic_chart("Aktarım", ("İndirme", received), ("Yükleme", sent));
        let statistics = vec![
            ("İndirme", Some(format::rate(network.traffic.incoming))),
            ("Yükleme", Some(format::rate(network.traffic.outgoing))),
            ("Toplam indirilen", Some(format::bytes(network.totals.incoming))),
            ("Toplam yüklenen", Some(format::bytes(network.totals.outgoing))),
        ];
        let facts = vec![
            ("Durum", Some(if network.is_connected { "Bağlı" } else { "Bağlı değil" }.to_owned())),
            ("Bağlantı hızı", network.link_megabits.map(link_speed)),
            ("IP adresi", addresses.map(|addresses| addresses.join("\n"))),
            ("MAC adresi", Some(network.hardware_address.clone())),
            ("Aygıt", Some(network.name.clone())),
        ];
        self.page(network_kind(network.kind), network.name.clone(), column![chart], statistics, facts)
    }

    fn graphics(&self, index: usize, card: &'a GraphicsReading) -> Element<'a, Message> {
        let history = &self.history.graphics[index];
        let usage = labeled_chart(
            "Kullanım",
            vec![series("Kullanım", &history.usage, 0)],
            100.0,
            "%100".to_owned(),
            CHART_HEIGHT,
            format::precise_percent,
        );
        let memory = card.memory_total.map(|total| {
            labeled_chart(
                "Ekran kartı belleği",
                vec![series("Kullanılan", &history.memory, 2)],
                100.0,
                format::bytes(total),
                SECOND_CHART_HEIGHT,
                format::precise_percent,
            )
        });
        let watts = |value: f32| format!("{} W", format::number(f64::from(value), 0));
        let statistics = vec![
            ("Kullanım", card.usage.map(format::percent)),
            (
                "Bellek",
                card.memory_used
                    .zip(card.memory_total)
                    .map(|(used, total)| format!("{} / {}", format::bytes(used), format::bytes(total))),
            ),
            ("Sıcaklık", card.temperature.map(format::temperature)),
            ("Güç", card.power_watts.map(watts)),
            ("Hız", card.clock_mhz.map(format::frequency)),
            ("Bellek hızı", card.memory_clock_mhz.map(format::frequency)),
            ("Video işleme", card.video_usage.map(format::percent)),
            ("Fan", card.fan_rpm.map(|speed| fan_speed(speed as f32))),
        ];
        let facts = vec![
            ("Sürücü", Some(card.driver.clone())),
            ("Bağlantı", card.connection.clone()),
            ("Güç sınırı", card.power_limit_watts.map(watts)),
            ("Durum", card.is_sleeping.then(|| "Güç tasarrufu için uykuda".to_owned())),
        ];
        self.page("Ekran Kartı", card.name.clone(), column![usage, memory].spacing(18), statistics, facts)
    }

    fn page(
        &self,
        title: &'static str,
        model: String,
        charts: Column<'a, Message>,
        statistics: Vec<(&'static str, Option<String>)>,
        facts: Vec<(&'static str, Option<String>)>,
    ) -> Element<'a, Message> {
        let header = row![
            text(title).size(theme::TEXT_TITLE).font(theme::BOLD),
            container(text(model).size(theme::TEXT_NORMAL).style(theme::secondary)).align_right(Fill),
        ]
        .spacing(16)
        .align_y(Center);
        let known = |values: Vec<(&'static str, Option<String>)>| {
            values
                .into_iter()
                .filter_map(|(name, value)| Some((name, value.filter(|value| !value.trim().is_empty())?)))
        };
        let columns = ((self.width / 190.0) as usize).clamp(2, 5);
        let statistics = grid(known(statistics).map(|(name, value)| statistic(name, value)))
            .columns(columns)
            .spacing(18)
            .height(iced::Shrink);
        let facts = grid(known(facts).map(|(name, value)| detail_row(name, value)))
            .columns(if self.width >= 800.0 { 2 } else { 1 })
            .spacing(12)
            .height(iced::Shrink);
        column![
            header,
            charts,
            card(column![statistics, rule::horizontal(1).style(theme::separator), facts].spacing(18)),
        ]
        .spacing(18)
        .into()
    }
}

fn series(name: &'static str, series: &Series, color_index: usize) -> ChartSeries {
    ChartSeries { name, values: series.values(), color_index }
}

/// A chart with its title, legend and the meaning of its upper edge.
fn labeled_chart<'a>(
    title: &'a str,
    series: Vec<ChartSeries>,
    maximum: f32,
    maximum_label: String,
    height: f32,
    format_value: fn(f32) -> String,
) -> Element<'a, Message> {
    let small = |content: String| text(content).size(theme::TEXT_SMALL).style(theme::muted);
    // One line needs no legend; the title already names it.
    let legend = (series.len() > 1).then(|| {
        row(series.iter().map(|series| {
            row![
                container("").width(8).height(8).style(theme::chart_color(series.color_index, 1.0)),
                text(series.name).size(theme::TEXT_SMALL).style(theme::secondary),
            ]
            .spacing(6)
            .align_y(Center)
            .into()
        }))
        .spacing(14)
    });
    let seconds = CAPACITY as f32 * SAMPLE_SECONDS;
    column![
        row![
            text(title).size(theme::TEXT_NORMAL).style(theme::secondary),
            legend,
            space::horizontal(),
            small(maximum_label),
        ]
        .spacing(18)
        .align_y(Center),
        grid_chart(series, maximum, height, format_value),
        row![
            small(format!("{} dakika önce", (seconds / 60.0).round())),
            space::horizontal(),
            small("Şimdi".to_owned())
        ],
    ]
    .spacing(6)
    .into()
}

fn traffic_chart<'a>(
    title: &'a str,
    incoming: (&'static str, &Series),
    outgoing: (&'static str, &Series),
) -> Element<'a, Message> {
    let lines = vec![series(incoming.0, incoming.1, 0), series(outgoing.0, outgoing.1, 1)];
    let maximum = fitting_maximum(&lines);
    let format_value = |value: f32| format::rate(f64::from(value));
    labeled_chart(title, lines, maximum, format_value(maximum), CHART_HEIGHT, format_value)
}

/// Shares of the whole width, in different strengths of one colour.
fn composition_bar<'a>(parts: [(u64, f32); 3]) -> Element<'a, Message> {
    let total: u64 = parts.iter().map(|(bytes, _)| bytes).sum();
    let parts = parts.into_iter().filter(|(bytes, _)| *bytes > 0).map(|(bytes, opacity)| {
        let portion = (share(bytes, total) * 10.0).max(1.0) as u16;
        container("")
            .width(iced::Length::FillPortion(portion))
            .height(26)
            .style(theme::chart_color(0, opacity))
            .into()
    });
    row(parts).spacing(2).into()
}

fn composition_legend<'a>(name: &'a str, bytes: u64, opacity: f32) -> Element<'a, Message> {
    row![
        container("").width(10).height(10).style(theme::chart_color(0, opacity)),
        text(format!("{name} {}", format::bytes(bytes))).size(theme::TEXT_SMALL).style(theme::secondary),
    ]
    .spacing(6)
    .align_y(Center)
    .into()
}

fn with_temperature(value: String, temperature: Option<f32>) -> String {
    match temperature {
        Some(temperature) => format!("{value} · {}", format::temperature(temperature)),
        None => value,
    }
}

/// Short enough for the list of devices.
fn network_title(network: &NetworkActivity) -> String {
    let kind = match network.kind {
        NetworkKind::Wired => "Kablolu",
        NetworkKind::Wireless => "Wi-Fi",
        NetworkKind::Bridge | NetworkKind::Virtual => return network.name.clone(),
    };
    format!("{kind} · {}", network.name)
}

fn network_kind(kind: NetworkKind) -> &'static str {
    match kind {
        NetworkKind::Wired => "Kablolu ağ",
        NetworkKind::Wireless => "Wi-Fi",
        NetworkKind::Bridge => "Köprü",
        NetworkKind::Virtual => "Sanal ağ",
    }
}

fn link_speed(megabits: u32) -> String {
    if megabits >= 1000 {
        format!(
            "{} Gbit/sn",
            format::number(f64::from(megabits) / 1000.0, usize::from(!megabits.is_multiple_of(1000)))
        )
    } else {
        format!("{megabits} Mbit/sn")
    }
}
