//! What starts with the computer: applications, services and the time it takes.

use std::sync::Arc;

use hyunarium_system::autostart::{self, AutostartEntry};
use hyunarium_system::services::{self, BootTimes, Service, ServiceChange, ServiceScope, StartMode};
use hyunarium_system::{Environment, Result};
use iced::widget::{Column, column, container, row, scrollable, space, text, toggler};
use iced::{Center, Element, Fill, Right, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, LANGUAGE, Load, in_background, matches_search};
use crate::theme::{self, Tint};
use crate::widgets::{
    ScrollPosition, badge, clipped, empty_state, hint, icon_button, labeled_toggle, loading_state,
    page_header, search_field, segmented, virtual_list,
};

const SERVICE_ROW_HEIGHT: f32 = 58.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Applications,
    SystemServices,
    UserServices,
}

impl Tab {
    fn scope(self) -> Option<ServiceScope> {
        match self {
            Self::Applications => None,
            Self::SystemServices => Some(ServiceScope::System),
            Self::UserServices => Some(ServiceScope::User),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Loaded {
    autostart: Vec<AutostartEntry>,
    is_autostart_supported: bool,
    boot_times: Option<BootTimes>,
    system_services: Load<Vec<Service>>,
    user_services: Load<Vec<Service>>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Loaded(Arc<Loaded>),
    SelectTab(Tab),
    Search(String),
    ToggleAll(bool),
    Scrolled(ScrollPosition),
    SetAutostart(Box<AutostartEntry>, bool),
    RemoveAutostart(Box<AutostartEntry>),
    ChangeService { scope: ServiceScope, name: String, change: ServiceChange },
    Finished { result: Result<()>, success: String },
}

pub struct StartupPage {
    environment: Arc<Environment>,
    loaded: Option<Arc<Loaded>>,
    tab: Tab,
    search: String,
    is_showing_all: bool,
    position: ScrollPosition,
    /// The service that is being changed right now.
    busy_service: Option<String>,
}

impl StartupPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            loaded: None,
            tab: Tab::Applications,
            search: String::new(),
            is_showing_all: false,
            position: ScrollPosition::default(),
            busy_service: None,
        }
    }

    pub fn enter(&mut self) -> Task<Message> {
        in_background(
            &self.environment,
            |environment| Loaded {
                autostart: autostart::list(environment, LANGUAGE),
                is_autostart_supported: autostart::is_supported(environment),
                boot_times: services::boot_times().ok(),
                system_services: services::list(ServiceScope::System).into(),
                user_services: services::list(ServiceScope::User).into(),
            },
            |loaded| Message::Loaded(Arc::new(loaded)),
        )
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Loaded(loaded) => self.loaded = Some(loaded),
            Message::SelectTab(tab) => {
                self.tab = tab;
                self.search.clear();
                self.position = ScrollPosition::default();
            }
            Message::Search(search) => self.search = search,
            Message::ToggleAll(is_showing_all) => self.is_showing_all = is_showing_all,
            Message::Scrolled(position) => self.position = position,
            Message::SetAutostart(entry, is_enabled) => {
                let result = autostart::set_enabled(&self.environment, &entry, is_enabled);
                let state =
                    if is_enabled { "açılışta başlayacak" } else { "açılışta başlamayacak" };
                return Effect::of(&result, format!("{} artık {state}.", entry.entry.name))
                    .with_task(self.enter());
            }
            Message::RemoveAutostart(entry) => {
                let result = autostart::remove(&self.environment, &entry);
                return Effect::of(
                    &result,
                    format!("{} listeden çıkarıldı, kaydı çöp kutusunda.", entry.entry.name),
                )
                .with_task(self.enter());
            }
            Message::ChangeService { scope, name, change } => {
                self.busy_service = Some(name.clone());
                let success = format!("{} {}.", readable_unit_name(&name), change_result(change));
                return in_background(
                    &self.environment,
                    move |_| services::change(scope, &name, change),
                    move |result| Message::Finished { result, success: success.clone() },
                )
                .into();
            }
            Message::Finished { result, success } => {
                self.busy_service = None;
                return Effect::of(&result, success).with_task(self.enter());
            }
        }
        Effect::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let Some(loaded) = &self.loaded else { return loading_state("Başlangıç bilgileri okunuyor…") };
        let subtitle = loaded.boot_times.map_or_else(
            || "Bilgisayarla birlikte neler başlıyor".to_owned(),
            |times| format!("Son açılış {} sürdü", format::milliseconds(times.total)),
        );
        let tabs = segmented(
            [
                (Tab::Applications, "Uygulamalar".to_owned()),
                (Tab::SystemServices, "Sistem servisleri".to_owned()),
                (Tab::UserServices, "Kullanıcı servisleri".to_owned()),
            ],
            self.tab,
            Message::SelectTab,
        );
        let content = match self.tab {
            Tab::Applications => self.autostart_view(loaded),
            Tab::SystemServices => self.services_view(&loaded.system_services),
            Tab::UserServices => self.services_view(&loaded.user_services),
        };
        let is_service_tab = self.tab.scope().is_some();
        let search = is_service_tab
            .then(|| container(search_field("Servis ara", &self.search, Message::Search)).width(240));
        let show_all = is_service_tab
            .then(|| labeled_toggle("Kapalı olanları da göster", self.is_showing_all, Message::ToggleAll));
        column![
            page_header("Başlangıç ve Servisler", subtitle, row![search]),
            loaded.boot_times.map(boot_times_row),
            row![tabs, space::horizontal(), show_all].align_y(Center),
            container(content).style(theme::card).padding([6, 6]).height(Fill).width(Fill),
        ]
        .spacing(18)
        .padding(28)
        .into()
    }

    fn autostart_view<'a>(&'a self, loaded: &'a Loaded) -> Element<'a, Message> {
        if loaded.autostart.is_empty() {
            return empty_state(
                Icon::Power,
                "Oturumla birlikte başlayan uygulama yok.\nUygulamalar sayfasından ekleyebilirsin.",
            );
        }
        let warning = (!loaded.is_autostart_supported).then(|| {
            container(hint(
                Icon::Information,
                Tint::Accent,
                "Masaüstün bu listeyi kendiliğinden başlatmıyor. Çalışması için oturumun uwsm ile açılması ya da \
                 yapılandırmanda “dex -a” komutunun olması gerekir.",
            ))
            .padding([12, 14])
        });
        let rows = loaded.autostart.iter().map(|autostart| {
            let entry = &autostart.entry;
            let description = if entry.comment.is_empty() { &entry.exec } else { &entry.comment };
            let remove = (!autostart.is_system_entry).then(|| {
                icon_button(
                    Icon::Trash,
                    "Listeden çıkar",
                    Some(Message::RemoveAutostart(Box::new(autostart.clone()))),
                )
            });
            container(
                row![
                    column![
                        text(&entry.name).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                        clipped(text(description).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
                    ]
                    .spacing(3)
                    .width(Fill),
                    autostart.is_system_entry.then(|| badge("Sistem")),
                    remove,
                    toggler(autostart.is_enabled)
                        .size(22)
                        .on_toggle(|is_enabled| Message::SetAutostart(
                            Box::new(autostart.clone()),
                            is_enabled
                        ))
                        .style(theme::toggler_style),
                ]
                .spacing(12)
                .align_y(Center),
            )
            .padding([10, 14])
            .into()
        });
        let list =
            scrollable(Column::from_iter(rows)).style(theme::scrollable_style).width(Fill).height(Fill);
        column![warning, list].into()
    }

    fn services_view<'a>(&'a self, services: &'a Load<Vec<Service>>) -> Element<'a, Message> {
        let services = match services {
            Load::Ready(services) => services,
            Load::Pending => return loading_state("Servisler okunuyor…"),
            Load::Failed(reason) => return empty_state(Icon::Warning, reason),
        };
        let mut visible: Vec<&Service> = services
            .iter()
            .filter(|service| {
                self.is_showing_all
                    || service.is_running
                    || service.has_failed
                    || service.start_mode == StartMode::Enabled
            })
            .filter(|service| matches_search(&self.search, &[&service.name, &service.description]))
            .collect();
        // Problems first.
        visible.sort_by_key(|service| !service.has_failed);
        if visible.is_empty() {
            return empty_state(Icon::Search, "Aramana uyan bir servis yok.");
        }
        virtual_list(
            "services",
            visible.len(),
            SERVICE_ROW_HEIGHT,
            self.position,
            Message::Scrolled,
            move |index| self.service_row(visible[index]),
        )
    }

    fn service_row<'a>(&'a self, service: &'a Service) -> Element<'a, Message> {
        let (symbol, tint, state) = if service.has_failed {
            (Icon::Warning, Tint::Critical, "Hata verdi")
        } else if service.is_running {
            (Icon::Check, Tint::Good, "Çalışıyor")
        } else {
            (Icon::Stop, Tint::Muted, "Durdu")
        };
        let is_changeable = self.busy_service.is_none() && !services::is_essential(&service.name);
        let message = |change: ServiceChange| {
            is_changeable.then(|| Message::ChangeService {
                scope: service.scope,
                name: service.name.clone(),
                change,
            })
        };
        let run_buttons = if service.is_running {
            row![
                icon_button(Icon::Refresh, "Yeniden başlat", message(ServiceChange::Restart)),
                icon_button(Icon::Stop, "Durdur", message(ServiceChange::Stop)),
            ]
        } else {
            row![icon_button(Icon::Play, "Başlat", message(ServiceChange::Start))]
        };
        let start_mode: Element<'_, Message> = match service.start_mode {
            StartMode::Enabled | StartMode::Disabled => {
                let is_enabled = service.start_mode == StartMode::Enabled;
                let change = if is_enabled { ServiceChange::Disable } else { ServiceChange::Enable };
                toggler(is_enabled)
                    .size(20)
                    .label("Açılışta")
                    .text_size(theme::TEXT_SMALL)
                    .on_toggle_maybe(message(change).map(|message| move |_| message.clone()))
                    .style(theme::toggler_style)
                    .into()
            }
            StartMode::Automatic => {
                text("Gerekince başlar").size(theme::TEXT_SMALL).style(theme::muted).into()
            }
            StartMode::Masked => text("Engellenmiş").size(theme::TEXT_SMALL).style(theme::muted).into(),
        };
        row![
            row![icon(symbol, 15.0, tint), text(state).size(theme::TEXT_SMALL).style(theme::secondary)]
                .spacing(7)
                .align_y(Center)
                .width(100),
            column![
                clipped(
                    text(readable_unit_name(&service.name)).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                    Fill
                ),
                clipped(text(&service.description).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
            ]
            .spacing(2)
            .width(Fill),
            text(service.startup_milliseconds.map(format::milliseconds).unwrap_or_default())
                .size(theme::TEXT_SMALL)
                .style(theme::secondary)
                .width(76)
                .align_x(Right),
            container(run_buttons).width(72).align_x(Right),
            container(start_mode).width(118).align_x(Right),
        ]
        .spacing(12)
        .align_y(Center)
        .padding([0, 12])
        .into()
    }
}

fn boot_times_row<'a>(times: BootTimes) -> Element<'a, Message> {
    let parts = [
        ("BIOS", times.firmware),
        ("Önyükleyici", times.loader),
        ("Çekirdek", times.kernel),
        ("Erken açılış", times.early_userspace),
        ("Sistem ve servisler", times.userspace),
    ];
    let tiles = parts.into_iter().filter_map(|(name, milliseconds)| {
        let tile = container(
            column![
                text(name).size(theme::TEXT_SMALL).style(theme::secondary),
                text(format::milliseconds(milliseconds?)).size(18).font(theme::BOLD),
            ]
            .spacing(3),
        );
        Some(tile.padding([12, 16]).width(Fill).style(theme::card).into())
    });
    row(tiles).spacing(12).into()
}

fn change_result(change: ServiceChange) -> &'static str {
    match change {
        ServiceChange::Start => "başlatıldı",
        ServiceChange::Stop => "durduruldu",
        ServiceChange::Restart => "yeniden başlatıldı",
        ServiceChange::Enable => "artık açılışta başlayacak",
        ServiceChange::Disable => "artık açılışta başlamayacak",
    }
}

/// systemd writes `-` inside names as `\x2d`.
fn readable_unit_name(name: &str) -> String {
    name.replace("\\x2d", "-")
}
