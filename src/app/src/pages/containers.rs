//! Docker and Podman: what runs and what takes up space.

use std::collections::BTreeMap;
use std::sync::Arc;

use hyunarium_system::containers::{self, Container, ContainerChange, Containers, Engine, Image, Volume};
use hyunarium_system::{Environment, Result};
use iced::widget::{Column, column, container as frame, row, scrollable, text};
use iced::{Center, Element, Fill, Right, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, Load, in_background};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    badge, card, clipped, command_button, dialog, empty_state, hint, icon_button, loading_state, page_header,
    section_title, segmented, separated, small_button,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Containers,
    Images,
    Volumes,
}

#[derive(Debug, Clone)]
pub enum Message {
    Refresh,
    Read(Result<Arc<Containers>>),
    SelectTab(Tab),
    /// Changes nothing is lost with.
    Change(ContainerChange),
    /// Asks first; the text names what would be deleted.
    Ask(ContainerChange, String),
    Changed {
        success: &'static str,
        result: Result<()>,
    },
    CloseDialog,
}

pub struct ContainersPage {
    environment: Arc<Environment>,
    engine: Option<Engine>,
    containers: Load<Arc<Containers>>,
    tab: Tab,
    question: Option<(ContainerChange, String)>,
    is_working: bool,
}

impl ContainersPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            engine: containers::engine(),
            containers: Load::Pending,
            tab: Tab::Containers,
            question: None,
            is_working: false,
        }
    }

    pub fn is_available(&self) -> bool {
        self.engine.is_some()
    }

    pub fn enter(&mut self) -> Task<Message> {
        let Some(engine) = self.engine else { return Task::none() };
        in_background(&self.environment, move |_| containers::read(engine).map(Arc::new), Message::Read)
    }

    pub fn close_dialog(&mut self) {
        self.question = None;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Refresh => return self.enter().into(),
            Message::Read(result) => self.containers = result.into(),
            Message::SelectTab(tab) => self.tab = tab,
            Message::Ask(change, name) => self.question = Some((change, name)),
            Message::CloseDialog => self.question = None,
            Message::Change(change) => {
                self.question = None;
                let Some(engine) = self.engine.filter(|_| !self.is_working) else { return Effect::none() };
                self.is_working = true;
                let success = match change {
                    ContainerChange::Start(_) => "Başlatıldı.",
                    ContainerChange::Stop(_) => "Durduruldu.",
                    ContainerChange::Restart(_) => "Yeniden başlatıldı.",
                    ContainerChange::ClearBuildCache => "Derleme önbelleği temizlendi.",
                    _ => "Silindi.",
                };
                return in_background(
                    &self.environment,
                    move |_| containers::change(engine, &change),
                    move |result| Message::Changed { success, result },
                )
                .into();
            }
            Message::Changed { success, result } => {
                self.is_working = false;
                return Effect::of(&result, success).with_task(self.enter());
            }
        }
        Effect::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        if self.engine.is_none() {
            return empty_state(Icon::Layers, "Docker ya da Podman kurulu değil.");
        }
        let all = match &self.containers {
            Load::Pending => return loading_state("Docker okunuyor…"),
            Load::Failed(reason) => return empty_state(Icon::Warning, reason.as_str()),
            Load::Ready(all) => all,
        };
        let running = all.containers.iter().filter(|container| container.is_running).count();
        let subtitle = if self.is_working {
            "Çalışıyor, uzun sürebilir…".to_owned()
        } else {
            format!("{} kapsayıcıdan {running} tanesi çalışıyor", all.containers.len())
        };
        let tabs = segmented(
            [
                (Tab::Containers, format!("Kapsayıcılar  {}", all.containers.len())),
                (Tab::Images, format!("İmajlar  {}", all.images.len())),
                (Tab::Volumes, format!("Veri birimleri  {}", all.volumes.len())),
            ],
            self.tab,
            Message::SelectTab,
        );
        let content: Element<'_, Message> = match self.tab {
            Tab::Containers => containers_view(&all.containers),
            Tab::Images => list(all.images.iter().map(image_row)),
            Tab::Volumes => column![
                hint(
                    Icon::Warning,
                    Tint::Warning,
                    "Veri birimleri veritabanı gibi kalıcı verileri tutar. “Kullanılmıyor” yazan da önemli olabilir; silinen geri gelmez.",
                ),
                list(all.volumes.iter().map(volume_row)),
            ]
            .spacing(12)
            .into(),
        };
        column![
            page_header(
                "Docker",
                subtitle,
                command_button(ButtonKind::Secondary, Icon::Refresh, "Yenile", Some(Message::Refresh)),
            ),
            self.space_card(all),
            tabs,
            frame(content).height(Fill),
        ]
        .spacing(16)
        .padding(28)
        .into()
    }

    fn space_card<'a>(&'a self, all: &'a Containers) -> Element<'a, Message> {
        let images: u64 = all.images.iter().map(|image| image.own_bytes).sum();
        let volumes: u64 = all.volumes.iter().map(|volume| volume.bytes).sum();
        let part = |name: &'static str, bytes: u64| {
            column![
                text(name).size(theme::TEXT_SMALL).style(theme::secondary),
                text(format::bytes(bytes)).size(17).font(theme::MEDIUM),
            ]
            .spacing(3)
            .width(Fill)
        };
        let clear = (all.unused_build_cache_bytes > 0).then(|| {
            command_button(
                ButtonKind::Primary,
                Icon::Eraser,
                "Önbelleği temizle",
                (!self.is_working).then_some(Message::Ask(
                    ContainerChange::ClearBuildCache,
                    format::bytes(all.unused_build_cache_bytes),
                )),
            )
        });
        card(
            row![
                part("İmajların kendine ait yeri", images),
                part("Veri birimleri", volumes),
                part("Derleme önbelleği", all.build_cache_bytes),
                clear,
            ]
            .spacing(16)
            .align_y(Center),
        )
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let (change, name) = self.question.as_ref()?;
        let (title, warning) = match change {
            ContainerChange::ClearBuildCache => (
                format!("{name} derleme önbelleği silinsin mi?"),
                "Kapsayıcılarına, imajlarına ve verilerine dokunulmaz. Bir sonraki derleme baştan yapılacağı için daha uzun sürer.",
            ),
            ContainerChange::RemoveVolume(_) => {
                (format!("{name} silinsin mi?"), "İçindeki veriler kalıcı olarak silinir, geri getirilemez.")
            }
            ContainerChange::RemoveImage(_) => (
                format!("{name} silinsin mi?"),
                "Gerekirse yeniden indirilebilir ya da derlenebilir. Kendi derlediğin bir imajsa kaynağının durduğundan emin ol.",
            ),
            _ => (
                format!("{name} silinsin mi?"),
                "Kapsayıcının içinde değişen dosyalar da gider. Veri birimleri kalır.",
            ),
        };
        Some(dialog(
            title,
            column![hint(Icon::Warning, Tint::Warning, warning)],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Danger, "Sil", Some(Message::Change(change.clone()))).into(),
            ],
        ))
    }
}

fn list<'a>(rows: impl Iterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    let rows: Vec<_> = rows.collect();
    if rows.is_empty() {
        return empty_state(Icon::Layers, "Burada bir şey yok.");
    }
    frame(
        scrollable(separated(rows).padding(iced::Padding::ZERO.right(14)))
            .style(theme::scrollable_style)
            .width(Fill)
            .height(Fill),
    )
    .style(theme::card)
    .padding(6)
    .into()
}

/// Containers of one compose project belong together.
fn containers_view(containers: &[Container]) -> Element<'_, Message> {
    let mut projects: BTreeMap<Option<&str>, Vec<&Container>> = BTreeMap::new();
    for container in containers {
        projects.entry(container.project.as_deref()).or_default().push(container);
    }
    if projects.is_empty() {
        return empty_state(Icon::Layers, "Hiç kapsayıcı yok.");
    }
    let cards = projects.into_iter().map(|(project, containers)| {
        let title = project.unwrap_or("Tek başına çalışanlar");
        card(column![section_title(title), separated(containers.into_iter().map(container_row))].spacing(8))
            .into()
    });
    scrollable(Column::from_iter(cards).spacing(14).padding(iced::Padding::ZERO.right(14)))
        .style(theme::scrollable_style)
        .height(Fill)
        .into()
}

fn container_row(container: &Container) -> Element<'_, Message> {
    let id = || container.id.clone();
    let mut details = vec![container.image.clone(), format::container_status(&container.status)];
    if !container.ports.is_empty() {
        details.push(format!("kapı {}", container.ports.join(", ")));
    }
    let actions = if container.is_running {
        row![
            icon_button(
                Icon::Refresh,
                "Yeniden başlat",
                Some(Message::Change(ContainerChange::Restart(id())))
            ),
            icon_button(Icon::Stop, "Durdur", Some(Message::Change(ContainerChange::Stop(id())))),
        ]
    } else {
        row![
            icon_button(Icon::Play, "Başlat", Some(Message::Change(ContainerChange::Start(id())))),
            icon_button(
                Icon::Trash,
                "Sil",
                Some(Message::Ask(ContainerChange::RemoveContainer(id()), container.name.clone())),
            ),
        ]
    };
    row![
        icon(Icon::Layers, 18.0, if container.is_running { Tint::Good } else { Tint::Muted }),
        column![
            text(&container.name).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            clipped(text(details.join(" · ")).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
        ]
        .spacing(3)
        .width(Fill),
        badge(if container.is_running { "Çalışıyor" } else { "Kapalı" }),
        actions,
    ]
    .spacing(14)
    .padding([8, 0])
    .align_y(Center)
    .into()
}

fn image_row(image: &Image) -> Element<'_, Message> {
    let is_used = image.container_count > 0;
    let name = if image.name.is_empty() { "Adsız (eski bir derlemeden kalmış)" } else { &image.name };
    let state = if is_used { "Kullanılıyor" } else { "Kullanılmıyor" };
    row![
        clipped(text(name).size(theme::TEXT_NORMAL), Fill),
        badge(state),
        text(format!("{} silinince açılır", format::bytes(image.own_bytes)))
            .size(theme::TEXT_SMALL)
            .style(theme::muted),
        text(format::bytes(image.bytes))
            .size(theme::TEXT_NORMAL)
            .font(theme::MEDIUM)
            .width(80)
            .align_x(Right),
        icon_button(
            Icon::Trash,
            if is_used { "Önce kapsayıcısını sil" } else { "Sil" },
            (!is_used).then(|| Message::Ask(ContainerChange::RemoveImage(image.id.clone()), name.to_owned())),
        ),
    ]
    .spacing(14)
    .padding([6, 12])
    .align_y(Center)
    .into()
}

fn volume_row(volume: &Volume) -> Element<'_, Message> {
    let state = if volume.is_used { "Kullanılıyor" } else { "Kullanılmıyor" };
    row![
        clipped(text(&volume.name).size(theme::TEXT_NORMAL), Fill),
        volume.is_anonymous.then(|| badge("Adsız")),
        badge(state),
        text(format::bytes(volume.bytes))
            .size(theme::TEXT_NORMAL)
            .font(theme::MEDIUM)
            .width(80)
            .align_x(Right),
        icon_button(
            Icon::Trash,
            if volume.is_used { "Önce kapsayıcısını sil" } else { "Sil" },
            (!volume.is_used).then(|| {
                Message::Ask(ContainerChange::RemoveVolume(volume.name.clone()), short_name(&volume.name))
            }),
        ),
    ]
    .spacing(14)
    .padding([6, 12])
    .align_y(Center)
    .into()
}

/// Volumes without a name have 64 random digits.
fn short_name(name: &str) -> String {
    const LONGEST: usize = 32;
    if name.chars().count() <= LONGEST {
        return name.to_owned();
    }
    let start: String = name.chars().take(12).collect();
    format!("{start}…")
}
