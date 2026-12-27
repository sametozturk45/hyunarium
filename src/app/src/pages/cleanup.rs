//! Finds and deletes files that only take up space.

use std::collections::HashSet;
use std::sync::Arc;

use hyunarium_system::Environment;
use hyunarium_system::applications::Catalog;
use hyunarium_system::cleanup::{self, CleanupItem, CleanupKind, CleanupReport};
use hyunarium_system::launcher;
use iced::widget::{Column, checkbox, column, container, row, space, text};
use iced::{Center, Element, Fill, Right, Task};

use crate::format;
use crate::icon::Icon;
use crate::pages::{Effect, LANGUAGE, Notice, in_background};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    badge, card, clipped, command_button, dialog, empty_state, hint, icon_button, loading_state, page,
    page_header, section_title, small_button,
};

/// Longer sections start folded.
const PREVIEW_COUNT: usize = 8;

#[derive(Debug, Clone)]
pub enum Message {
    Scan,
    Scanned(Arc<Vec<CleanupItem>>),
    Toggle(usize, bool),
    ToggleKind(CleanupKind, bool),
    SelectSafe,
    Expand(CleanupKind),
    OpenFolder(usize),
    AskClean,
    Clean,
    Cancel,
    Cleaned(CleanupReport),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Work {
    Idle,
    Scanning,
    Cleaning,
}

pub struct CleanupPage {
    environment: Arc<Environment>,
    items: Option<Arc<Vec<CleanupItem>>>,
    /// Indices into `items`.
    selected: HashSet<usize>,
    expanded: HashSet<CleanupKind>,
    work: Work,
    is_confirming: bool,
}

impl CleanupPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            items: None,
            selected: HashSet::new(),
            expanded: HashSet::new(),
            work: Work::Idle,
            is_confirming: false,
        }
    }

    /// Keeps an earlier result, so a selection survives a visit to another page.
    pub fn enter(&mut self) -> Task<Message> {
        if self.items.is_none() && self.work == Work::Idle { self.scan() } else { Task::none() }
    }

    pub fn close_dialog(&mut self) {
        self.is_confirming = false;
    }

    fn scan(&mut self) -> Task<Message> {
        self.work = Work::Scanning;
        self.selected.clear();
        in_background(
            &self.environment,
            |environment| cleanup::scan(environment, &Catalog::load(environment, LANGUAGE)),
            |items| Message::Scanned(Arc::new(items)),
        )
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Scan => return self.scan().into(),
            Message::Scanned(items) => {
                self.items = Some(items);
                self.work = Work::Idle;
            }
            Message::Toggle(index, is_selected) => {
                if is_selected {
                    self.selected.insert(index);
                } else {
                    self.selected.remove(&index);
                }
            }
            Message::ToggleKind(kind, is_selected) => {
                let indices: Vec<usize> = self.items_of(kind).map(|(index, _)| index).collect();
                for index in indices {
                    if is_selected {
                        self.selected.insert(index);
                    } else {
                        self.selected.remove(&index);
                    }
                }
            }
            Message::SelectSafe => {
                let items = self.items();
                self.selected = (0..items.len()).filter(|index| items[*index].is_safe).collect();
            }
            Message::Expand(kind) => {
                self.expanded.insert(kind);
            }
            Message::OpenFolder(index) => {
                if let Some(path) = self.items().get(index).and_then(|item| item.path.as_ref())
                    && let Err(error) = launcher::open_folder(&self.environment, path)
                {
                    return Effect::failure(&error);
                }
            }
            Message::AskClean => self.is_confirming = true,
            Message::Cancel => self.is_confirming = false,
            Message::Clean => {
                self.is_confirming = false;
                self.work = Work::Cleaning;
                let items: Vec<CleanupItem> = self.selected_items().cloned().collect();
                return in_background(
                    &self.environment,
                    move |environment| cleanup::clean(environment, &items),
                    Message::Cleaned,
                )
                .into();
            }
            Message::Cleaned(report) => {
                let notice = Some(report_notice(&report));
                return Effect { task: self.scan(), notice };
            }
        }
        Effect::none()
    }

    fn items(&self) -> &[CleanupItem] {
        self.items.as_deref().map_or(&[], Vec::as_slice)
    }

    fn items_of(&self, kind: CleanupKind) -> impl Iterator<Item = (usize, &CleanupItem)> {
        self.items().iter().enumerate().filter(move |(_, item)| item.kind == kind)
    }

    fn selected_items(&self) -> impl Iterator<Item = &CleanupItem> {
        self.items()
            .iter()
            .enumerate()
            .filter(|(index, _)| self.selected.contains(index))
            .map(|(_, item)| item)
    }

    fn selected_bytes(&self) -> u64 {
        self.selected_items().map(|item| item.bytes).sum()
    }

    pub fn view(&self) -> Element<'_, Message> {
        if self.work == Work::Cleaning {
            return loading_state("Temizleniyor… Parola penceresi açılırsa onaylaman gerekir.");
        }
        let (Some(items), Work::Idle) = (&self.items, self.work) else {
            return loading_state("Gereksiz dosyalar aranıyor…");
        };
        let rescan =
            command_button(ButtonKind::Secondary, Icon::Refresh, "Yeniden tara", Some(Message::Scan));
        if items.is_empty() {
            let header = page_header("Temizlik", "Temizlenecek bir şey bulunamadı", rescan);
            return page(header, empty_state(Icon::Check, "Sistemin temiz görünüyor."));
        }

        let total: u64 = items.iter().map(|item| item.bytes).sum();
        let actions = row![
            rescan,
            command_button(
                ButtonKind::Secondary,
                Icon::Check,
                "Güvenli olanları seç",
                Some(Message::SelectSafe)
            ),
        ]
        .spacing(10);
        let header =
            page_header("Temizlik", format!("{} yer kaplayan dosya bulundu", format::bytes(total)), actions);
        let sections = SECTIONS.iter().filter_map(|section| self.section(section));
        column![
            container(page(header, Column::from_iter(sections).spacing(16))).height(Fill),
            self.selection_bar(),
        ]
        .into()
    }

    fn section<'a>(&'a self, section: &'static Section) -> Option<Element<'a, Message>> {
        let items: Vec<(usize, &CleanupItem)> = self.items_of(section.kind).collect();
        if items.is_empty() {
            return None;
        }
        let bytes: u64 = items.iter().map(|(_, item)| item.bytes).sum();
        let is_all_selected = items.iter().all(|(index, _)| self.selected.contains(index));
        let is_folded = items.len() > PREVIEW_COUNT + 2 && !self.expanded.contains(&section.kind);
        let visible_count = if is_folded { PREVIEW_COUNT } else { items.len() };
        let more = is_folded.then(|| {
            let label = text(format!("{} öğe daha göster", items.len() - PREVIEW_COUNT));
            iced::widget::button(label.size(theme::TEXT_NORMAL))
                .padding([8, 12])
                .style(theme::button_style(ButtonKind::Quiet))
                .on_press(Message::Expand(section.kind))
        });

        let rows = items[..visible_count].iter().map(|(index, item)| self.item_row(*index, item));
        Some(
            card(
                column![
                    row![
                        checkbox(is_all_selected)
                            .size(18)
                            .on_toggle(|is_selected| Message::ToggleKind(section.kind, is_selected))
                            .style(theme::checkbox_style),
                        column![
                            section_title(section.title),
                            text(section.explanation).size(theme::TEXT_SMALL).style(theme::secondary),
                        ]
                        .spacing(3)
                        .width(Fill),
                        text(format::bytes(bytes)).size(theme::TEXT_HEADING).font(theme::BOLD),
                    ]
                    .spacing(14)
                    .align_y(Center),
                    Column::from_iter(rows).spacing(2),
                    more,
                ]
                .spacing(12),
            )
            .into(),
        )
    }

    fn item_row<'a>(&'a self, index: usize, item: &'a CleanupItem) -> Element<'a, Message> {
        let title = match item.kind {
            CleanupKind::PackageCache => "Eski paket sürümleri",
            CleanupKind::Trash => "Çöp kutusundaki her şey",
            CleanupKind::SystemLog => "Eski sistem kayıtları",
            _ => &item.title,
        };
        let details =
            [item.path.as_ref().map(|path| path.display().to_string()), item.age_in_days.map(format::age)];
        let details: Vec<String> = details.into_iter().flatten().collect();
        let is_unsure = !item.is_safe && item.kind == CleanupKind::ApplicationCache;
        row![
            checkbox(self.selected.contains(&index))
                .size(18)
                .on_toggle(move |is_selected| Message::Toggle(index, is_selected))
                .style(theme::checkbox_style),
            text(title).size(theme::TEXT_NORMAL),
            clipped(text(details.join(" · ")).size(theme::TEXT_SMALL).style(theme::muted), Fill),
            is_unsure.then(|| badge("Kontrol et")),
            text(format::bytes(item.bytes)).size(theme::TEXT_NORMAL).width(80).align_x(Right),
            match item.path {
                Some(_) => icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(index))),
                None => space().width(32).into(),
            },
        ]
        .height(34)
        .spacing(14)
        .align_y(Center)
        .into()
    }

    fn selection_bar(&self) -> Element<'_, Message> {
        let count = self.selected.len();
        let summary = match count {
            0 => "Silmek istediklerini seç".to_owned(),
            _ => format!("{count} öğe seçildi · {}", format::bytes(self.selected_bytes())),
        };
        container(
            row![
                text(summary).size(theme::TEXT_NORMAL).font(theme::MEDIUM).width(Fill),
                command_button(
                    ButtonKind::Danger,
                    Icon::Trash,
                    "Seçilenleri temizle",
                    (count > 0).then_some(Message::AskClean),
                ),
            ]
            .align_y(Center),
        )
        .padding([14, 28])
        .style(theme::sidebar)
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        if !self.is_confirming {
            return None;
        }
        let rows = SECTIONS.iter().filter_map(|section| {
            let items: Vec<&CleanupItem> =
                self.selected_items().filter(|item| item.kind == section.kind).collect();
            (!items.is_empty()).then(|| {
                let bytes: u64 = items.iter().map(|item| item.bytes).sum();
                row![
                    text(format!("{} ({} öğe)", section.title, items.len()))
                        .size(theme::TEXT_NORMAL)
                        .width(Fill),
                    text(format::bytes(bytes)).size(theme::TEXT_NORMAL),
                ]
                .into()
            })
        });
        let has = |kind: CleanupKind| self.selected_items().any(|item| item.kind == kind);
        let is_permanent =
            SECTIONS.iter().any(|section| section.kind != CleanupKind::AbandonedData && has(section.kind));
        let permanent = is_permanent
            .then(|| hint(Icon::Warning, Tint::Warning, "Bunlar kalıcı olarak silinir, geri alınamaz."));
        let trashed = has(CleanupKind::AbandonedData).then(|| {
            hint(
                Icon::Information,
                Tint::Accent,
                "Sahipsiz uygulama verileri çöp kutusuna taşınır, gerekirse geri alabilirsin.",
            )
        });
        let running = has(CleanupKind::ApplicationCache).then(|| {
            hint(
                Icon::Information,
                Tint::Accent,
                "Önbelleğini sildiğin uygulamaları önce kapatman daha iyi olur.",
            )
        });
        Some(dialog(
            format!("{} temizlensin mi?", format::bytes(self.selected_bytes())),
            column![Column::from_iter(rows).spacing(8), permanent, trashed, running],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::Cancel)).into(),
                small_button(ButtonKind::Danger, "Temizle", Some(Message::Clean)).into(),
            ],
        ))
    }
}

struct Section {
    kind: CleanupKind,
    title: &'static str,
    explanation: &'static str,
}

const SECTIONS: [Section; 6] = [
    Section {
        kind: CleanupKind::PackageCache,
        title: "Paket önbelleği",
        explanation: "Kurulumdan kalan indirilmiş paketler. Mümkünse son sürümler saklanır.",
    },
    Section {
        kind: CleanupKind::ApplicationCache,
        title: "Uygulama önbellekleri",
        explanation: "Uygulamalar gerektiğinde yeniden oluşturur. “Kontrol et” yazanları silmeden önce bir bak.",
    },
    Section {
        kind: CleanupKind::Trash, title: "Çöp kutusu", explanation: "Daha önce sildiğin dosyalar."
    },
    Section {
        kind: CleanupKind::OrphanPackages,
        title: "Sahipsiz paketler",
        explanation: "Başka bir paket için kurulmuş, artık hiçbir paketin ihtiyaç duymadığı paketler.",
    },
    Section {
        kind: CleanupKind::AbandonedData,
        title: "Kaldırılmış uygulamalardan kalanlar",
        explanation: "Kurulu bir uygulamayla eşleşmeyen ve 60 gündür değişmeyen klasörler. Bu bir tahmindir, tek tek kontrol et.",
    },
    Section {
        kind: CleanupKind::SystemLog,
        title: "Sistem kayıtları",
        explanation: "Son 100 MB saklanır, daha eskisi silinir.",
    },
];

fn report_notice(report: &CleanupReport) -> Notice {
    let mut parts = Vec::new();
    if report.freed_bytes > 0 {
        parts.push(format!("{} yer açıldı.", format::bytes(report.freed_bytes)));
    }
    if report.trashed_bytes > 0 {
        parts.push(format!("{} çöp kutusuna taşındı.", format::bytes(report.trashed_bytes)));
    }
    if let Some(error) = report.errors.first() {
        let others = match report.errors.len() {
            1 => String::new(),
            count => format!(" (ve {} hata daha)", count - 1),
        };
        parts.push(format!("Bazıları silinemedi: {}{others}", format::error(error)));
    }
    if parts.is_empty() {
        parts.push("Temizlik bitti.".to_owned());
    }
    Notice { text: parts.join(" "), is_error: !report.errors.is_empty() }
}
