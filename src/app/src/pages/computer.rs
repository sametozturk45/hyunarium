//! Hardware, disks and their health.

use std::sync::Arc;

use hyunarium_system::Environment;
use hyunarium_system::hardware::{ComputerInformation, MemoryModule};
use hyunarium_system::storage::{self, Disk, FileSystem};
use iced::Task;
use iced::widget::{Column, column, container, grid, responsive, row, text};
use iced::{Center, Element, Fill};

use crate::format;
use crate::history::{History, share};
use crate::icon::{Icon, icon};
use crate::pages::{Load, in_background};
use crate::theme::{self, Tint};
use crate::widgets::{
    Severity, badge, card, detail_row, hint, loading_state, meter, page, page_header, section_title,
};

#[derive(Debug, Clone)]
pub struct Details {
    information: ComputerInformation,
    file_systems: Vec<FileSystem>,
    disks: Load<Vec<Disk>>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Loaded(Arc<Details>),
}

pub struct ComputerPage {
    environment: Arc<Environment>,
    details: Option<Arc<Details>>,
}

impl ComputerPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self { environment: Arc::clone(environment), details: None }
    }

    pub fn information(&self) -> Option<&ComputerInformation> {
        self.details.as_ref().map(|details| &details.information)
    }

    pub fn file_systems(&self) -> &[FileSystem] {
        self.details.as_ref().map_or(&[], |details| &details.file_systems)
    }

    pub fn enter(&mut self) -> Task<Message> {
        in_background(
            &self.environment,
            |environment| Details {
                information: ComputerInformation::read(environment),
                file_systems: storage::file_systems(),
                disks: storage::disks().into(),
            },
            |details| Message::Loaded(Arc::new(details)),
        )
    }

    pub fn update(&mut self, message: Message) {
        let Message::Loaded(details) = message;
        self.details = Some(details);
    }

    pub fn view<'a>(&'a self, history: &'a History) -> Element<'a, Message> {
        let Some(details) = &self.details else { return loading_state("Donanım okunuyor…") };
        responsive(move |size| {
            let columns = if size.width >= 1000.0 { 2 } else { 1 };
            let subtitle =
                format!("{} · {}", details.information.host_name, details.information.distribution);
            page(
                page_header("Bilgisayarım", subtitle, row![]),
                column![
                    grid![system_card(&details.information, history), hardware_card(&details.information)]
                        .columns(columns)
                        .spacing(16)
                        .height(iced::Shrink),
                    disks_card(&details.disks, columns),
                    file_systems_card(&details.file_systems),
                ]
                .spacing(16),
            )
        })
        .into()
    }
}

fn system_card<'a>(information: &'a ComputerInformation, history: &History) -> Element<'a, Message> {
    let uptime =
        history.latest.as_ref().map(|snapshot| format::duration(snapshot.uptime)).unwrap_or_default();
    rows_card(
        "Sistem",
        [
            ("Dağıtım", information.distribution.clone()),
            ("Çekirdek", information.kernel.clone()),
            ("Masaüstü", information.desktop.clone()),
            ("Bilgisayar adı", information.host_name.clone()),
            ("Açık kaldığı süre", uptime),
        ],
    )
}

fn hardware_card(information: &ComputerInformation) -> Element<'_, Message> {
    let processor = format!(
        "{}\n{} çekirdek, {} iş parçacığı{}",
        information.processor,
        information.core_count,
        information.thread_count,
        information
            .maximum_frequency_mhz
            .map(|frequency| format!(", en fazla {}", format::frequency(frequency)))
            .unwrap_or_default()
    );
    let memory = std::iter::once(format::bytes(information.memory_bytes))
        .chain(information.memory_modules.iter().map(memory_module))
        .collect::<Vec<_>>()
        .join("\n");
    rows_card(
        "Donanım",
        [
            ("İşlemci", processor),
            ("Bellek", memory),
            ("Ekran kartı", information.graphics_cards.join("\n")),
            ("Anakart", information.board.clone()),
            ("BIOS", information.firmware.clone()),
            ("Ağ", information.network_adapters.join("\n")),
        ],
    )
}

/// For example `16,0 GB DDR5 · 4800 MT/s · CORSAIR CMP32GX5M2X7200C34`.
fn memory_module(module: &MemoryModule) -> String {
    let parts = [
        format!("{} {}", format::bytes(module.size_bytes), module.kind),
        module.speed.map(|speed| format!("{speed} MT/s")).unwrap_or_default(),
        format!("{} {}", module.manufacturer, module.part_number),
    ];
    parts.iter().map(|part| part.trim()).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn rows_card<'a>(title: &'a str, rows: impl IntoIterator<Item = (&'a str, String)>) -> Element<'a, Message> {
    let rows =
        rows.into_iter().filter(|(_, value)| !value.is_empty()).map(|(name, value)| detail_row(name, value));
    card(column![section_title(title), Column::from_iter(rows).spacing(12)].spacing(16)).into()
}

fn disks_card(disks: &Load<Vec<Disk>>, columns: usize) -> Element<'_, Message> {
    let content: Element<'_, Message> = match disks {
        Load::Ready(disks) => {
            grid(disks.iter().map(disk_tile)).columns(columns).spacing(28).height(iced::Shrink).into()
        }
        Load::Failed(reason) => hint(
            Icon::Information,
            Tint::Muted,
            format!("Disk sağlığı udisks2 servisinden okunur, ona ulaşılamadı. {reason}"),
        ),
        Load::Pending => text("Okunuyor…").size(theme::TEXT_NORMAL).into(),
    };
    card(column![section_title("Diskler"), content].spacing(16)).into()
}

fn disk_tile(disk: &Disk) -> Element<'_, Message> {
    let (health_icon, health_tint, health) = match disk.is_healthy {
        Some(true) => (Icon::Check, Tint::Good, "Sağlıklı"),
        Some(false) => (Icon::Warning, Tint::Critical, "Arıza uyarısı"),
        None => (Icon::Information, Tint::Muted, "Sağlık bilgisi yok"),
    };
    let life = disk.wear_percent.map(|wear| {
        let wear = wear as f32;
        column![
            row![
                text("Kalan ömür").size(theme::TEXT_NORMAL).style(theme::secondary).width(Fill),
                text(format::percent((100.0 - wear).max(0.0))).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            ],
            meter(100.0 - wear, Severity::of(wear, 80.0, 95.0)),
        ]
        .spacing(7)
    });
    let days = |hours: u64| format!("{} gün ({hours} saat)", hours / 24);
    let rows = [
        ("Sıcaklık", disk.temperature.map(format::temperature)),
        ("Toplam yazılan", disk.written_bytes.map(format::bytes)),
        ("Toplam okunan", disk.read_bytes.map(format::bytes)),
        ("Çalışma süresi", disk.power_on_hours.map(days)),
        ("Hata sayısı", disk.media_errors.map(|count| count.to_string())),
        ("Seri no", Some(disk.serial.clone()).filter(|serial| !serial.is_empty())),
    ];
    let rows = rows.into_iter().filter_map(|(name, value)| Some(detail_row(name, value?)));
    column![
        row![
            icon(Icon::Drive, 20.0, Tint::Secondary),
            text(&disk.model).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            badge(format::bytes(disk.size_bytes)),
            disk.is_removable.then(|| badge("Harici")),
            container(
                row![icon(health_icon, 15.0, health_tint), text(health).size(theme::TEXT_SMALL)]
                    .spacing(6)
                    .align_y(Center)
            )
            .align_right(Fill),
        ]
        .spacing(10)
        .align_y(Center),
        life,
        Column::from_iter(rows).spacing(8),
    ]
    .spacing(14)
    .into()
}

fn file_systems_card(file_systems: &[FileSystem]) -> Element<'_, Message> {
    let rows = file_systems.iter().map(|file_system| {
        let used = share(file_system.used_bytes(), file_system.total_bytes);
        column![
            row![
                text(file_system.mount_point.display().to_string())
                    .size(theme::TEXT_NORMAL)
                    .font(theme::MEDIUM),
                text(format!("{} · {}", file_system.device, file_system.kind))
                    .size(theme::TEXT_SMALL)
                    .style(theme::muted)
                    .width(Fill),
                text(format!(
                    "{} / {} dolu, {} boş",
                    format::bytes(file_system.used_bytes()),
                    format::bytes(file_system.total_bytes),
                    format::bytes(file_system.available_bytes)
                ))
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary),
            ]
            .spacing(10)
            .align_y(Center),
            meter(used, Severity::of(used, 85.0, 95.0)),
        ]
        .spacing(8)
        .into()
    });
    card(column![section_title("Bölümler"), Column::from_iter(rows).spacing(18)].spacing(16)).into()
}
