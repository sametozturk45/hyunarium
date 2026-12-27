//! The window: sidebar, current page, dialogs and notices.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hyunarium_system::alerts::{Alert, AlertWatcher};
use hyunarium_system::monitor::{Monitor, Snapshot};
use hyunarium_system::network::{ProgramTraffic, TrafficSampler};
use hyunarium_system::power::{self, PowerProfile, PowerProfiles};
use hyunarium_system::processes::{Process, ProcessSampler};
use hyunarium_system::settings::Appearance;
use hyunarium_system::{Environment, Result, launcher};
use iced::futures::StreamExt;
use iced::widget::{
    Column, button, center, column, container, mouse_area, opaque, row, scrollable, space, stack, svg, text,
};
use iced::{Center, Element, Fill, Size, Subscription, Task, Theme, keyboard, window};

use crate::background::{self, Health, TrayEvent};
use crate::format;
use crate::history::{History, SAMPLE_SECONDS};
use crate::icon::{Icon, icon};
use crate::pages::{
    Effect, Notice, applications, backup, cleanup, computer, containers, in_background, network, overview,
    performance, problems, processes, sensors, settings, space as disk_space, startup, store, updates, wine,
};
use crate::theme::{self, Tint};
use crate::widgets::{badge, icon_button};

const APPLICATION_ID: &str = "hyunarium";
const NOTICE_DURATION: Duration = Duration::from_secs(6);
/// The first values appear quickly, but rates need some time between two readings.
const FIRST_SAMPLE_AFTER: Duration = Duration::from_millis(250);
/// Often enough to notice heat and a filling graphics memory while nobody looks.
const HIDDEN_SAMPLE_INTERVAL: Duration = Duration::from_secs(5);
const HEALTH_INTERVAL: Duration = Duration::from_secs(5 * 60);
const UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Overview,
    Performance,
    Processes,
    Sensors,
    Problems,
    Applications,
    Store,
    Updates,
    Wine,
    Startup,
    Cleanup,
    Space,
    Containers,
    Backup,
    Network,
    Computer,
    Settings,
}

impl Page {
    /// In the order of the menu.
    const GROUPS: [(&'static str, &'static [Self]); 4] = [
        ("Durum", &[Self::Overview, Self::Performance, Self::Processes, Self::Sensors, Self::Problems]),
        ("Yazılım", &[Self::Applications, Self::Store, Self::Updates, Self::Wine, Self::Startup]),
        ("Depolama", &[Self::Cleanup, Self::Space, Self::Containers, Self::Backup]),
        ("Sistem", &[Self::Network, Self::Computer, Self::Settings]),
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Overview => "Genel Bakış",
            Self::Performance => "Performans",
            Self::Processes => "Görev Yöneticisi",
            Self::Sensors => "Sıcaklık ve Fanlar",
            Self::Problems => "Sorunlar",
            Self::Applications => "Uygulamalar",
            Self::Store => "Market",
            Self::Updates => "Güncellemeler",
            Self::Wine => "Wine ve Proton",
            Self::Startup => "Başlangıç ve Servisler",
            Self::Cleanup => "Temizlik",
            Self::Space => "Disk Analizi",
            Self::Containers => "Docker",
            Self::Backup => "Yedekleme",
            Self::Network => "Ağ ve Güvenlik",
            Self::Computer => "Bilgisayarım",
            Self::Settings => "Ayarlar",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Overview => Icon::Dashboard,
            Self::Performance => Icon::Gauge,
            Self::Processes => Icon::Activity,
            Self::Sensors => Icon::Thermometer,
            Self::Problems => Icon::Warning,
            Self::Applications => Icon::Package,
            Self::Store => Icon::Bag,
            Self::Updates => Icon::Download,
            Self::Wine => Icon::Wine,
            Self::Startup => Icon::Power,
            Self::Cleanup => Icon::Eraser,
            Self::Space => Icon::Chart,
            Self::Containers => Icon::Layers,
            Self::Backup => Icon::Archive,
            Self::Network => Icon::Globe,
            Self::Computer => Icon::Computer,
            Self::Settings => Icon::Sliders,
        }
    }

    /// `HYUNARIUM_PAGE=cleanup` opens a page directly; used for screenshots.
    fn from_environment() -> Self {
        let name = std::env::var("HYUNARIUM_PAGE").unwrap_or_default();
        let mut pages = Self::GROUPS.iter().flat_map(|(_, pages)| pages.iter().copied());
        pages.find(|page| format!("{page:?}").eq_ignore_ascii_case(&name)).unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
enum Message {
    Open(Page),
    Sampled(Arc<Snapshot>),
    ProcessesListed(Arc<Vec<Process>>),
    Performance(performance::Message),
    Processes(processes::Message),
    Sensors(sensors::Message),
    Applications(applications::Message),
    Wine(wine::Message),
    Cleanup(cleanup::Message),
    Startup(startup::Message),
    Computer(computer::Message),
    Problems(problems::Message),
    Store(store::Message),
    Updates(updates::Message),
    Space(disk_space::Message),
    Containers(containers::Message),
    Backup(backup::Message),
    Network(network::Message),
    Settings(settings::Message),
    TrafficMeasured(Arc<Vec<ProgramTraffic>>),
    PowerRead(Option<PowerProfiles>),
    SelectPower(PowerProfile),
    PowerSelected(Result<()>),
    HealthRead(Arc<Health>),
    /// Who uses the graphics card, asked for when its memory is full.
    GraphicsUsersRead {
        alert: Alert,
        processes: Arc<Vec<Process>>,
    },
    CheckUpdates,
    Tray(TrayEvent),
    ShowWindow,
    CloseRequested,
    WindowClosed(window::Id),
    /// For tasks nobody waits for.
    Done,
    CloseDialog,
    /// Hides the notice with this number, unless a newer one is shown.
    HideNotice(u64),
}

struct Hyunarium {
    page: Page,
    history: History,
    performance: performance::PerformancePage,
    processes: processes::ProcessesPage,
    sensors: sensors::SensorsPage,
    applications: applications::ApplicationsPage,
    wine: wine::WinePage,
    cleanup: cleanup::CleanupPage,
    startup: startup::StartupPage,
    computer: computer::ComputerPage,
    problems: problems::ProblemsPage,
    store: store::StorePage,
    updates: updates::UpdatesPage,
    space: disk_space::SpacePage,
    containers: containers::ContainersPage,
    backup: backup::BackupPage,
    network: network::NetworkPage,
    settings: settings::SettingsPage,
    environment: Arc<Environment>,
    power: Option<PowerProfiles>,
    alerts: AlertWatcher,
    /// `None` before the first check. Only services that fail later are news.
    failed_services: Option<HashSet<String>>,
    /// Seconds since the epoch; older crashes are no news either.
    started_at: u64,
    /// `None` while Hyunarium only lives in the tray.
    window: Option<window::Id>,
    has_tray: bool,
    notice: Option<Notice>,
    notice_number: u64,
}

pub fn run() -> iced::Result {
    let runtime_directory = Environment::from_host().runtime_directory;
    if runtime_directory.is_some_and(|directory| !background::claim_single_instance(&directory)) {
        return Ok(());
    }
    iced::daemon(Hyunarium::boot, Hyunarium::update, Hyunarium::view)
        .title(|state: &Hyunarium, _| format!("{} — Hyunarium", state.page.title()))
        .subscription(Hyunarium::subscription)
        .theme(|state: &Hyunarium, _| state.theme())
        .style(|_, theme| theme::application(theme))
        .font(include_bytes!("../resources/HyunariumSans-Regular.ttf").as_slice())
        .font(include_bytes!("../resources/HyunariumSans-Medium.ttf").as_slice())
        .font(include_bytes!("../resources/HyunariumSans-Bold.ttf").as_slice())
        .default_font(theme::REGULAR)
        // Multisampling in iced 0.14 loses all charts but the last; they smooth their lines
        // themselves instead.
        .antialiasing(false)
        .run()
}

fn open_window() -> (window::Id, Task<Message>) {
    let (id, task) = window::open(window::Settings {
        size: Size::new(1280.0, 820.0),
        min_size: Some(Size::new(960.0, 600.0)),
        exit_on_close_request: false,
        platform_specific: window::settings::PlatformSpecific {
            application_id: APPLICATION_ID.to_owned(),
            ..window::settings::PlatformSpecific::default()
        },
        ..window::Settings::default()
    });
    (id, task.map(|_| Message::Done))
}

impl Hyunarium {
    fn boot() -> (Self, Task<Message>) {
        let environment = Arc::new(Environment::from_host());
        let (window, open_window) = open_window();
        let mut state = Self {
            page: Page::default(),
            history: History::default(),
            performance: performance::PerformancePage::new(&environment),
            processes: processes::ProcessesPage::new(&environment),
            sensors: sensors::SensorsPage::new(&environment),
            applications: applications::ApplicationsPage::new(&environment),
            wine: wine::WinePage::new(&environment),
            cleanup: cleanup::CleanupPage::new(&environment),
            startup: startup::StartupPage::new(&environment),
            computer: computer::ComputerPage::new(&environment),
            problems: problems::ProblemsPage::new(&environment),
            store: store::StorePage::new(&environment),
            updates: updates::UpdatesPage::new(&environment),
            space: disk_space::SpacePage::new(&environment),
            containers: containers::ContainersPage::new(&environment),
            backup: backup::BackupPage::new(&environment),
            network: network::NetworkPage::new(&environment),
            settings: settings::SettingsPage::new(&environment),
            environment,
            power: None,
            alerts: AlertWatcher::default(),
            failed_services: None,
            started_at: format::now(),
            window: Some(window),
            has_tray: false,
            notice: None,
            notice_number: 0,
        };
        let page = Page::from_environment();
        let load_catalog = match page {
            // Opening the page loads it anyway.
            Page::Applications => Task::none(),
            // The task manager takes names and icons from the installed applications.
            _ => state.applications.enter().map(Message::Applications),
        };
        let task = Task::batch([
            open_window,
            load_catalog,
            state.read_power(),
            // The overview shows the file systems of this page.
            state.computer.enter().map(Message::Computer),
            state.open(page),
        ]);
        (state, task)
    }

    /// `HYUNARIUM_THEME` counts before the settings; `None` follows the desktop.
    fn theme(&self) -> Option<Theme> {
        let forced = std::env::var("HYUNARIUM_THEME").unwrap_or_default();
        match (forced.as_str(), self.settings.settings.appearance) {
            ("light", _) | ("", Appearance::Light) => Some(Theme::Light),
            ("dark", _) | ("", Appearance::Dark) => Some(Theme::Dark),
            _ => None,
        }
    }

    fn read_power(&self) -> Task<Message> {
        in_background(&self.environment, |_| power::read(), Message::PowerRead)
    }

    /// Whether something runs that should not be interrupted.
    fn is_working(&self) -> bool {
        self.updates.is_installing()
            || self.store.is_installing()
            || self.wine.is_working()
            || self.backup.is_working()
    }

    fn stays_in_tray(&self) -> bool {
        self.settings.settings.stays_in_tray && self.has_tray
    }

    fn show_window(&mut self) -> Task<Message> {
        if let Some(id) = self.window {
            return Task::batch([
                window::minimize(id, false),
                window::gain_focus(id),
                window::request_user_attention(id, Some(window::UserAttention::Informational)),
            ]);
        }
        // The charts would show old values as if they were new.
        self.history = History::default();
        let (id, task) = open_window();
        self.window = Some(id);
        Task::batch([task, self.open(self.page)])
    }

    fn quit(&mut self) -> Task<Message> {
        if !self.is_working() {
            return iced::exit();
        }
        let text = "Süren bir işlem var. Bitince kapatabilirsin.".to_owned();
        let show = self.show_window();
        let notice = self.show_notice(Notice { text, is_error: true });
        Task::batch([show, notice])
    }

    fn notify(&self, alerts: Vec<Alert>) -> Task<Message> {
        let describe = |alert: &Alert| {
            let (title, body) = format::alert(alert);
            (title, body, alert.is_urgent())
        };
        self.send_notifications(alerts.iter().map(describe).collect())
    }

    /// Title, text and whether it is urgent.
    fn send_notifications(&self, notifications: Vec<(String, String, bool)>) -> Task<Message> {
        if notifications.is_empty() {
            return Task::none();
        }
        let send = move |_: &Environment| {
            for (title, body, is_urgent) in &notifications {
                // Without a notification service there is nobody to tell.
                let _ = launcher::notify(title, body, *is_urgent);
            }
        };
        in_background(&self.environment, send, |()| Message::Done)
    }

    fn read_graphics_users(&self, alert: Alert) -> Task<Message> {
        in_background(
            &self.environment,
            |_| Arc::new(ProcessSampler::new().sample()),
            move |processes| Message::GraphicsUsersRead { alert: alert.clone(), processes },
        )
    }

    fn check_health(&mut self, health: &Health) -> Task<Message> {
        let failed: HashSet<String> = health.failed_services.iter().cloned().collect();
        let known = self.failed_services.replace(failed.clone()).unwrap_or_else(|| failed.clone());
        let settings = &self.settings.settings;
        if !settings.shows_alerts {
            return Task::none();
        }
        let now = Instant::now();
        let services = failed.difference(&known).map(|name| Alert::FailedService { name: name.clone() });
        let crashes = health
            .crashes
            .iter()
            .filter(|crash| crash.last_at >= self.started_at)
            .map(|crash| Alert::Crash { program: crash.program.clone() });
        let alerts = services.chain(crashes).collect();
        let mut new = self.alerts.unreported(alerts, now);
        new.extend(self.alerts.check_disks(&health.file_systems, &health.disks, settings, now));
        self.notify(new)
    }

    /// Pages refresh their data whenever they are opened.
    fn open(&mut self, page: Page) -> Task<Message> {
        self.page = page;
        match page {
            Page::Applications => self.applications.enter().map(Message::Applications),
            Page::Performance => self.performance.enter().map(Message::Performance),
            Page::Wine => self.wine.enter().map(Message::Wine),
            Page::Cleanup => self.cleanup.enter().map(Message::Cleanup),
            Page::Startup => self.startup.enter().map(Message::Startup),
            Page::Computer => self.computer.enter().map(Message::Computer),
            Page::Problems => self.problems.enter().map(Message::Problems),
            Page::Store => self.store.enter().map(Message::Store),
            Page::Updates => self.updates.enter().map(Message::Updates),
            Page::Space => self.space.enter().map(Message::Space),
            Page::Containers => self.containers.enter().map(Message::Containers),
            Page::Backup => self.backup.enter().map(Message::Backup),
            Page::Network => self.network.enter().map(Message::Network),
            Page::Overview => self.read_power(),
            Page::Processes | Page::Sensors | Page::Settings => Task::none(),
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Open(page) => self.open(page),
            Message::Sampled(snapshot) => {
                let settings = &self.settings.settings;
                let now = Instant::now();
                let (alerts, full_cards) = if settings.shows_alerts {
                    (
                        self.alerts.check_temperatures(&snapshot, settings, now),
                        self.alerts.check_graphics_memory(&snapshot, settings, now),
                    )
                } else {
                    (Vec::new(), Vec::new())
                };
                if self.window.is_some() {
                    self.history.record(Arc::unwrap_or_clone(snapshot));
                }
                let mut tasks = vec![self.notify(alerts)];
                tasks.extend(full_cards.into_iter().map(|alert| self.read_graphics_users(alert)));
                Task::batch(tasks)
            }
            Message::ProcessesListed(list) => {
                self.processes.set_processes(list);
                Task::none()
            }
            Message::Processes(message) => {
                let effect = self.processes.update(message);
                self.apply(effect, Message::Processes)
            }
            Message::Sensors(message) => {
                let effect = self.sensors.update(message);
                self.apply(effect, Message::Sensors)
            }
            Message::Performance(message) => {
                self.performance.update(message);
                Task::none()
            }
            Message::Wine(message) => {
                let effect = self.wine.update(message);
                self.apply(effect, Message::Wine)
            }
            Message::Applications(message) => {
                if let applications::Message::Loaded(loaded) = &message {
                    self.updates.set_catalog(&loaded.catalog);
                    self.store.set_catalog(&loaded.catalog, loaded.icons.clone());
                    self.processes.set_catalog(Arc::clone(&loaded.catalog), loaded.icons.clone());
                }
                let effect = self.applications.update(message);
                self.apply(effect, Message::Applications)
            }
            Message::Cleanup(message) => {
                let effect = self.cleanup.update(message);
                self.apply(effect, Message::Cleanup)
            }
            Message::Startup(message) => {
                let effect = self.startup.update(message);
                self.apply(effect, Message::Startup)
            }
            Message::Computer(message) => {
                self.computer.update(message);
                Task::none()
            }
            Message::Problems(message) => {
                let effect = self.problems.update(message);
                self.apply(effect, Message::Problems)
            }
            Message::Store(message) => {
                let has_installed = matches!(message, store::Message::Installed { result: Ok(()), .. });
                let effect = self.store.update(message);
                let task = self.apply(effect, Message::Store);
                Task::batch([task, self.reload_catalog(has_installed)])
            }
            Message::Updates(message) => {
                let has_installed = matches!(message, updates::Message::Installed { result: Ok(()), .. });
                let effect = self.updates.update(message);
                let task = self.apply(effect, Message::Updates);
                Task::batch([task, self.reload_catalog(has_installed)])
            }
            Message::Space(message) => {
                let effect = self.space.update(message);
                self.apply(effect, Message::Space)
            }
            Message::Containers(message) => {
                let effect = self.containers.update(message);
                self.apply(effect, Message::Containers)
            }
            Message::Backup(message) => {
                let has_restored = matches!(message, backup::Message::Restored(Ok(_)));
                let effect = self.backup.update(message);
                let task = self.apply(effect, Message::Backup);
                Task::batch([task, self.reload_catalog(has_restored)])
            }
            Message::Network(message) => {
                let effect = self.network.update(message);
                self.apply(effect, Message::Network)
            }
            Message::Settings(message) => {
                let effect = self.settings.update(message);
                if !self.settings.settings.stays_in_tray {
                    self.has_tray = false;
                }
                self.apply(effect, Message::Settings)
            }
            Message::TrafficMeasured(traffic) => {
                self.network.set_traffic(traffic);
                Task::none()
            }
            Message::PowerRead(power) => {
                self.power = power;
                Task::none()
            }
            Message::SelectPower(profile) => {
                in_background(&self.environment, move |_| power::activate(profile), Message::PowerSelected)
            }
            Message::PowerSelected(result) => {
                let read = self.read_power();
                match result {
                    Ok(()) => read,
                    Err(error) => {
                        Task::batch([read, self.apply(Effect::failure(&error), |()| Message::Done)])
                    }
                }
            }
            Message::GraphicsUsersRead { alert, processes } => {
                let users = self.processes.largest_graphics_users(&processes);
                let (title, mut body) = format::alert(&alert);
                if !users.is_empty() {
                    body = format!("{}\n{body}", format::graphics_users(&users));
                }
                self.send_notifications(vec![(title, body, alert.is_urgent())])
            }
            Message::HealthRead(health) => self.check_health(&health),
            Message::CheckUpdates => self.updates.check().map(Message::Updates),
            Message::Tray(TrayEvent::Appeared) => {
                self.has_tray = true;
                Task::none()
            }
            Message::Tray(TrayEvent::Activated) | Message::ShowWindow => self.show_window(),
            Message::Tray(TrayEvent::QuitSelected) => self.quit(),
            Message::CloseRequested => match self.window {
                Some(id) if self.stays_in_tray() => window::close(id),
                _ => self.quit(),
            },
            Message::WindowClosed(id) => {
                if self.window == Some(id) {
                    self.window = None;
                    if !self.stays_in_tray() && !self.is_working() {
                        return iced::exit();
                    }
                }
                Task::none()
            }
            Message::Done => Task::none(),
            Message::CloseDialog => {
                match self.page {
                    Page::Store => self.store.close_dialog(),
                    Page::Updates => self.updates.close_dialog(),
                    Page::Space => self.space.close_dialog(),
                    Page::Containers => self.containers.close_dialog(),
                    Page::Backup => self.backup.close_dialog(),
                    Page::Network => self.network.close_dialog(),
                    Page::Applications => self.applications.close_dialog(),
                    Page::Processes => self.processes.close_dialog(),
                    Page::Wine => self.wine.close_dialog(),
                    Page::Cleanup => self.cleanup.close_dialog(),
                    _ => {}
                }
                Task::none()
            }
            Message::HideNotice(number) => {
                if number == self.notice_number {
                    self.notice = None;
                }
                Task::none()
            }
        }
    }

    fn apply<PageMessage: Send + 'static>(
        &mut self,
        effect: Effect<PageMessage>,
        wrap: fn(PageMessage) -> Message,
    ) -> Task<Message> {
        let task = effect.task.map(wrap);
        match effect.notice {
            Some(notice) => Task::batch([task, self.show_notice(notice)]),
            None => task,
        }
    }

    /// Names and icons of what was just installed.
    fn reload_catalog(&mut self, is_needed: bool) -> Task<Message> {
        if is_needed { self.applications.enter().map(Message::Applications) } else { Task::none() }
    }

    fn show_notice(&mut self, notice: Notice) -> Task<Message> {
        self.notice = Some(notice);
        self.notice_number += 1;
        let number = self.notice_number;
        let (sender, receiver) = iced::futures::channel::oneshot::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(NOTICE_DURATION);
            drop(sender);
        });
        Task::perform(receiver, move |_| Message::HideNotice(number))
    }

    fn subscription(&self) -> Subscription<Message> {
        let settings = &self.settings.settings;
        let mut subscriptions = vec![
            window::close_requests().map(|_| Message::CloseRequested),
            window::close_events().map(Message::WindowClosed),
            Subscription::run(background::further_starts).map(|()| Message::ShowWindow),
            Subscription::run(check_updates),
            Subscription::run(read_health),
        ];
        if settings.stays_in_tray {
            subscriptions.push(Subscription::run(background::tray_events).map(Message::Tray));
        }
        if self.window.is_none() {
            if settings.shows_alerts {
                subscriptions.push(Subscription::run(sample_system_slowly));
            }
            return Subscription::batch(subscriptions);
        }
        subscriptions.push(Subscription::run(sample_system));
        // Reading hundreds of processes is only worth it while they are visible.
        if matches!(self.page, Page::Overview | Page::Processes | Page::Network) {
            subscriptions.push(Subscription::run(sample_processes));
        }
        if self.page == Page::Network {
            subscriptions.push(Subscription::run(sample_traffic));
        }
        subscriptions.push(keyboard::listen().filter_map(|event| match event {
            keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape), ..
            } => Some(Message::CloseDialog),
            _ => None,
        }));
        Subscription::batch(subscriptions)
    }

    /// There is only one window.
    fn view(&self, _window: window::Id) -> Element<'_, Message> {
        let page = match self.page {
            Page::Overview => overview::view(
                &self.history,
                &self.computer,
                self.processes.programs(),
                self.power.as_ref(),
                Message::SelectPower,
            ),
            Page::Problems => self.problems.view().map(Message::Problems),
            Page::Store => self.store.view().map(Message::Store),
            Page::Updates => self.updates.view().map(Message::Updates),
            Page::Space => self.space.view().map(Message::Space),
            Page::Containers => self.containers.view().map(Message::Containers),
            Page::Backup => self.backup.view().map(Message::Backup),
            Page::Network => self.network.view(self.processes.programs()).map(Message::Network),
            Page::Settings => self.settings.view().map(Message::Settings),
            Page::Performance => {
                self.performance.view(&self.history, self.computer.information()).map(Message::Performance)
            }
            Page::Processes => self.processes.view(&self.history).map(Message::Processes),
            Page::Sensors => self.sensors.view(&self.history).map(Message::Sensors),
            Page::Applications => self.applications.view().map(Message::Applications),
            Page::Wine => self.wine.view().map(Message::Wine),
            Page::Cleanup => self.cleanup.view().map(Message::Cleanup),
            Page::Startup => self.startup.view().map(Message::Startup),
            Page::Computer => self.computer.view(&self.history).map(Message::Computer),
        };
        let dialog = match self.page {
            Page::Store => self.store.dialog().map(|dialog| dialog.map(Message::Store)),
            Page::Updates => self.updates.dialog().map(|dialog| dialog.map(Message::Updates)),
            Page::Space => self.space.dialog().map(|dialog| dialog.map(Message::Space)),
            Page::Containers => self.containers.dialog().map(|dialog| dialog.map(Message::Containers)),
            Page::Backup => self.backup.dialog().map(|dialog| dialog.map(Message::Backup)),
            Page::Network => self.network.dialog().map(|dialog| dialog.map(Message::Network)),
            Page::Applications => self.applications.dialog().map(|dialog| dialog.map(Message::Applications)),
            Page::Processes => self.processes.dialog().map(|dialog| dialog.map(Message::Processes)),
            Page::Wine => self.wine.dialog().map(|dialog| dialog.map(Message::Wine)),
            Page::Cleanup => self.cleanup.dialog().map(|dialog| dialog.map(Message::Cleanup)),
            _ => None,
        };

        let mut layers = stack![row![self.sidebar(), container(page).width(Fill).height(Fill)]];
        if let Some(dialog) = dialog {
            let scrim = mouse_area(center(opaque(dialog)).padding(24).style(theme::scrim))
                .on_press(Message::CloseDialog);
            layers = layers.push(opaque(scrim));
        }
        if let Some(notice) = &self.notice {
            layers = layers.push(self.notice_view(notice));
        }
        layers.width(Fill).height(Fill).into()
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let logo = svg(svg::Handle::from_memory(include_bytes!("../resources/hyunarium.svg").as_slice()));
        let groups = Page::GROUPS.into_iter().map(|(name, pages)| {
            let entries =
                pages.iter().filter(|page| self.is_offered(**page)).map(|page| self.sidebar_entry(*page));
            let title = container(text(name).size(theme::TEXT_SMALL).style(theme::muted)).padding([4, 12]);
            column![title, Column::from_iter(entries).spacing(2)].spacing(2).into()
        });

        container(column![
            row![logo.width(30).height(30), text("Hyunarium").size(17).font(theme::BOLD)]
                .spacing(10)
                .align_y(Center)
                .padding([4, 8]),
            space().height(14),
            scrollable(Column::from_iter(groups).spacing(10))
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::new().width(4).scroller_width(4)
                ))
                .style(theme::scrollable_style)
                .height(Fill),
        ])
        .width(236)
        .height(Fill)
        .padding([18, 12])
        .style(theme::sidebar)
        .into()
    }

    fn is_offered(&self, page: Page) -> bool {
        page != Page::Containers || self.containers.is_available()
    }

    fn sidebar_entry(&self, page: Page) -> Element<'_, Message> {
        let is_active = page == self.page;
        let (tint, font) =
            if is_active { (Tint::Accent, theme::MEDIUM) } else { (Tint::Secondary, theme::REGULAR) };
        let count = match page {
            Page::Updates => self.updates.count(),
            Page::Problems => self.failed_services.as_ref().map_or(0, HashSet::len),
            _ => 0,
        };
        button(
            row![
                icon(page.icon(), 18.0, tint),
                text(page.title()).size(theme::TEXT_NORMAL).font(font).width(Fill),
                (count > 0).then(|| badge(count.to_string())),
            ]
            .spacing(12)
            .height(20)
            .align_y(Center),
        )
        .padding([6, 12])
        .width(Fill)
        .style(theme::row_button(is_active))
        .on_press(Message::Open(page))
        .into()
    }

    fn notice_view<'a>(&'a self, notice: &'a Notice) -> Element<'a, Message> {
        let (symbol, tint) =
            if notice.is_error { (Icon::Warning, Tint::Critical) } else { (Icon::Check, Tint::Good) };
        let content = container(
            row![
                icon(symbol, 18.0, tint),
                container(text(&notice.text).size(theme::TEXT_NORMAL).wrapping(text::Wrapping::WordOrGlyph))
                    .max_width(620),
                icon_button(Icon::Close, "Kapat", Some(Message::HideNotice(self.notice_number))),
            ]
            .spacing(12)
            .align_y(Center),
        )
        .padding([8, 14])
        .style(theme::notice);
        container(opaque(content)).padding(24).align_bottom(Fill).center_x(Fill).into()
    }
}

type Messages = iced::futures::stream::BoxStream<'static, Message>;

fn sample_interval() -> Duration {
    Duration::from_secs_f32(SAMPLE_SECONDS)
}

fn sample_system() -> Messages {
    let sample = |monitor: &mut Monitor| Message::Sampled(Arc::new(monitor.sample()));
    background::repeated(FIRST_SAMPLE_AFTER, sample_interval(), Monitor::new, sample).boxed()
}

fn sample_system_slowly() -> Messages {
    let sample = |monitor: &mut Monitor| Message::Sampled(Arc::new(monitor.sample()));
    background::repeated(HIDDEN_SAMPLE_INTERVAL, HIDDEN_SAMPLE_INTERVAL, Monitor::new, sample).boxed()
}

fn sample_processes() -> Messages {
    let sample = |sampler: &mut ProcessSampler| Message::ProcessesListed(Arc::new(sampler.sample()));
    background::repeated(FIRST_SAMPLE_AFTER, sample_interval(), ProcessSampler::new, sample).boxed()
}

fn sample_traffic() -> Messages {
    let sample = |sampler: &mut TrafficSampler| Message::TrafficMeasured(Arc::new(sampler.sample()));
    background::repeated(FIRST_SAMPLE_AFTER, sample_interval(), TrafficSampler::default, sample).boxed()
}

fn read_health() -> Messages {
    const FIRST: Duration = Duration::from_secs(8);
    background::repeated(FIRST, HEALTH_INTERVAL, || (), |()| Message::HealthRead(Arc::new(Health::read())))
        .boxed()
}

fn check_updates() -> Messages {
    const FIRST: Duration = Duration::from_secs(3);
    background::repeated(FIRST, UPDATE_CHECK_INTERVAL, || (), |()| Message::CheckUpdates).boxed()
}
