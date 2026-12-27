//! Finds and installs applications from the distribution, Flathub and the AUR.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use hyunarium_system::applications::{Catalog, Origin};
use hyunarium_system::icons::IconFinder;
use hyunarium_system::packages::PackageManagerKind;
use hyunarium_system::store::{self, Offer, Store, StoreApplication, StoreSource};
use hyunarium_system::{Environment, Result, launcher};
use iced::widget::{Column, button, column, container, grid, image, responsive, row, scrollable, text};
use iced::{Center, Element, Fill, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{
    Effect, LANGUAGE, OutputLines, TERMINAL_CLOSING_TEXT, in_background, in_background_reporting,
};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    badge, card, clipped, command_button, dialog, hint, loading_state, output_log, page_header, program_icon,
    search_field, section_title, segmented, small_button,
};

const RESULT_COUNT: usize = 48;
/// Waiting for a pause while typing saves searches nobody looks at.
const TYPING_PAUSE: Duration = Duration::from_millis(450);
const SHORTEST_SEARCH: usize = 2;
const SCREENSHOT_COUNT: usize = 4;

/// Well-known applications for the first look, by the id Flathub gives them.
const SUGGESTIONS: [&str; 18] = [
    "org.mozilla.firefox",
    "com.discordapp.Discord",
    "com.spotify.Client",
    "org.videolan.VLC",
    "com.obsproject.Studio",
    "org.gimp.GIMP",
    "org.kde.krita",
    "org.libreoffice.LibreOffice",
    "org.blender.Blender",
    "org.telegram.desktop",
    "com.visualstudio.code",
    "org.kde.kdenlive",
    "com.valvesoftware.Steam",
    "com.usebottles.bottles",
    "com.heroicgameslauncher.hgl",
    "net.lutris.Lutris",
    "org.qbittorrent.qBittorrent",
    "org.audacityteam.Audacity",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Suggested,
    Internet,
    Games,
    Media,
    Graphics,
    Office,
    Development,
    Tools,
}

impl Category {
    const ALL: [(Self, &'static str); 8] = [
        (Self::Suggested, "Önerilen"),
        (Self::Internet, "İnternet"),
        (Self::Games, "Oyun"),
        (Self::Media, "Ses ve video"),
        (Self::Graphics, "Grafik"),
        (Self::Office, "Ofis"),
        (Self::Development, "Geliştirme"),
        (Self::Tools, "Araçlar"),
    ];

    /// Names of the desktop entry specification.
    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Suggested => &[],
            Self::Internet => &["Network"],
            Self::Games => &["Game"],
            Self::Media => &["AudioVideo", "Audio", "Video"],
            Self::Graphics => &["Graphics"],
            Self::Office => &["Office"],
            Self::Development => &["Development"],
            Self::Tools => &["Utility", "System", "Settings"],
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    Loaded(Arc<Store>),
    SelectCategory(Category),
    Search(String),
    /// The user stopped typing; the number tells whether more was typed since.
    SearchPackages(u64),
    PackagesFound {
        search_number: u64,
        packages: Arc<Vec<StoreApplication>>,
    },
    IconsFound(Vec<(String, Option<PathBuf>)>),
    ShowMore,
    Open(Box<StoreApplication>),
    Back,
    ScreenshotFound {
        id: String,
        index: usize,
        path: Option<PathBuf>,
    },
    OpenHomepage(String),
    AskInstall(Offer),
    Install(Offer),
    CloseDialog,
    Line(String),
    Installed {
        name: String,
        result: Result<()>,
    },
    HideOutput,
}

struct Installation {
    name: String,
    lines: OutputLines,
    error: Option<String>,
}

pub struct StorePage {
    environment: Arc<Environment>,
    store: Option<Arc<Store>>,
    icon_finder: Option<IconFinder>,
    /// Installed packages by manager.
    installed: HashSet<(PackageManagerKind, String)>,
    category: Category,
    search: String,
    search_number: u64,
    results: Vec<StoreApplication>,
    /// Packages without an entry in a catalog.
    packages: Arc<Vec<StoreApplication>>,
    is_searching: bool,
    result_count: usize,
    /// `None` for applications without an icon.
    icons: HashMap<String, Option<PathBuf>>,
    opened: Option<Box<StoreApplication>>,
    screenshots: Vec<Option<PathBuf>>,
    question: Option<Offer>,
    installation: Option<Installation>,
}

impl StorePage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            store: None,
            icon_finder: None,
            installed: HashSet::new(),
            category: Category::Suggested,
            search: String::new(),
            search_number: 0,
            results: Vec::new(),
            packages: Arc::default(),
            is_searching: false,
            result_count: RESULT_COUNT,
            icons: HashMap::new(),
            opened: None,
            screenshots: Vec::new(),
            question: None,
            installation: None,
        }
    }

    pub fn set_catalog(&mut self, catalog: &Catalog, icons: IconFinder) {
        self.icon_finder = Some(icons);
        self.installed = catalog
            .software
            .iter()
            .filter_map(|software| match &software.origin {
                Origin::Package { manager, name } => Some((*manager, name.clone())),
                Origin::Steam { .. } | Origin::Local => None,
            })
            .collect();
    }

    pub fn is_installing(&self) -> bool {
        self.installation.as_ref().is_some_and(|installation| installation.error.is_none())
    }

    pub fn enter(&mut self) -> Task<Message> {
        if self.store.is_some() {
            return Task::none();
        }
        in_background(
            &self.environment,
            |environment| Store::load(environment, LANGUAGE),
            |store| Message::Loaded(Arc::new(store)),
        )
    }

    pub fn close_dialog(&mut self) {
        if self.question.take().is_none() && !self.is_installing() {
            self.opened = None;
        }
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Loaded(store) => {
                self.store = Some(store);
                return self.refresh().into();
            }
            Message::SelectCategory(category) => {
                self.category = category;
                self.search.clear();
                return self.refresh().into();
            }
            Message::Search(search) => {
                self.search = search;
                self.search_number += 1;
                self.packages = Arc::default();
                let number = self.search_number;
                let refresh = self.refresh();
                self.is_searching = self.search.trim().chars().count() >= SHORTEST_SEARCH;
                if !self.is_searching {
                    return refresh.into();
                }
                let pause = in_background(
                    &self.environment,
                    |_| std::thread::sleep(TYPING_PAUSE),
                    move |()| Message::SearchPackages(number),
                );
                return Task::batch([refresh, pause]).into();
            }
            Message::SearchPackages(number) => {
                if number == self.search_number {
                    let words = self.search.trim().to_owned();
                    return in_background(
                        &self.environment,
                        move |environment| store::search_packages(environment, &words),
                        move |packages| Message::PackagesFound {
                            search_number: number,
                            packages: Arc::new(packages),
                        },
                    )
                    .into();
                }
            }
            Message::PackagesFound { search_number, packages } => {
                if search_number == self.search_number {
                    self.packages = packages;
                    self.is_searching = false;
                }
            }
            Message::IconsFound(icons) => self.icons.extend(icons),
            Message::ShowMore => {
                self.result_count += RESULT_COUNT;
                return self.load_icons().into();
            }
            Message::Open(application) => return self.open(application).into(),
            Message::Back => {
                if !self.is_installing() {
                    self.opened = None;
                    self.installation = None;
                }
            }
            Message::ScreenshotFound { id, index, path } => {
                if self.opened.as_ref().is_some_and(|application| application.id == id)
                    && let Some(place) = self.screenshots.get_mut(index)
                {
                    *place = path;
                }
            }
            Message::OpenHomepage(address) => {
                if let Err(error) = launcher::open_address(&self.environment, &address) {
                    return Effect::failure(&error);
                }
            }
            Message::AskInstall(offer) => self.question = Some(offer),
            Message::CloseDialog => self.question = None,
            Message::Install(offer) => return self.install(offer),
            Message::Line(line) => {
                if let Some(installation) = &mut self.installation {
                    installation.lines.push(line);
                }
            }
            Message::Installed { name, result } => {
                match (&mut self.installation, &result) {
                    (Some(installation), Err(error)) => installation.error = Some(format::error(error)),
                    _ => self.installation = None,
                }
                return Effect::of(&result, format!("{name} kuruldu."));
            }
            Message::HideOutput => {
                if !self.is_installing() {
                    self.installation = None;
                }
            }
        }
        Effect::none()
    }

    /// Finds the applications for the current category or search.
    fn refresh(&mut self) -> Task<Message> {
        self.result_count = RESULT_COUNT;
        let Some(store) = &self.store else { return Task::none() };
        self.results = if !self.search.trim().is_empty() {
            store.search(&self.search).into_iter().cloned().collect()
        } else if self.category == Category::Suggested {
            let find = |id: &&str| {
                store
                    .applications
                    .iter()
                    .find(|application| application.id.trim_end_matches(".desktop") == *id)
            };
            SUGGESTIONS.iter().filter_map(find).cloned().collect()
        } else {
            let names = self.category.names();
            let is_wanted = |application: &&StoreApplication| {
                application.categories.iter().any(|name| names.contains(&name.as_str()))
            };
            store.applications.iter().filter(is_wanted).cloned().collect()
        };
        self.load_icons()
    }

    fn load_icons(&self) -> Task<Message> {
        const THREADS: usize = 8;
        let Some(finder) = self.icon_finder.clone() else { return Task::none() };
        let missing: Vec<StoreApplication> = self
            .results
            .iter()
            .take(self.result_count)
            .filter(|application| !self.icons.contains_key(&application.id))
            .cloned()
            .collect();
        if missing.is_empty() {
            return Task::none();
        }
        // Small groups, so the first icons do not wait for the last ones.
        Task::batch(missing.chunks(missing.len().div_ceil(THREADS)).map(|group| {
            let group = group.to_vec();
            let finder = finder.clone();
            in_background(
                &self.environment,
                move |environment| {
                    group
                        .iter()
                        .map(|application| {
                            (application.id.clone(), store::icon(environment, &finder, application))
                        })
                        .collect()
                },
                Message::IconsFound,
            )
        }))
    }

    fn open(&mut self, application: Box<StoreApplication>) -> Task<Message> {
        let count = application.screenshots.len().min(SCREENSHOT_COUNT);
        self.screenshots = vec![None; count];
        let tasks = (0..count).map(|index| {
            let application = application.clone();
            let id = application.id.clone();
            in_background(
                &self.environment,
                move |environment| store::screenshot(environment, &application, index).ok(),
                move |path| Message::ScreenshotFound { id: id.clone(), index, path },
            )
        });
        let tasks = Task::batch(tasks);
        self.opened = Some(application);
        tasks
    }

    fn install(&mut self, offer: Offer) -> Effect<Message> {
        self.question = None;
        if self.is_installing() {
            return Effect::none();
        }
        let name = self.opened.as_ref().map_or_else(|| offer.package.clone(), |opened| opened.name.clone());
        if offer.source == StoreSource::UserRepository {
            let result =
                store::install_from_user_repository(&self.environment, &offer.package, TERMINAL_CLOSING_TEXT);
            return Effect::of(&result, format!("{name} terminalde kuruluyor. Sorularını orada yanıtla."));
        }
        self.installation =
            Some(Installation { name: name.clone(), lines: OutputLines::default(), error: None });
        in_background_reporting(
            &self.environment,
            move |environment, report| store::install(environment, &offer, report),
            Message::Line,
            move |result| Message::Installed { name, result },
        )
        .into()
    }

    fn is_installed(&self, application: &StoreApplication) -> bool {
        application.offers.iter().any(|offer| self.is_offer_installed(offer))
    }

    fn is_offer_installed(&self, offer: &Offer) -> bool {
        let kind = match offer.source {
            StoreSource::Packages(kind) => kind,
            StoreSource::UserRepository => PackageManagerKind::Pacman,
        };
        self.installed.contains(&(kind, offer.package.clone()))
    }

    pub fn view(&self) -> Element<'_, Message> {
        if let Some(application) = &self.opened {
            return self.details(application);
        }
        let Some(store) = &self.store else {
            return loading_state(
                "Uygulama kataloğu hazırlanıyor. İlk açılışta indirilmesi birkaç saniye sürer…",
            );
        };
        let is_searching = !self.search.trim().is_empty();
        let warning = store.warning.as_ref().map(|error| {
            hint(
                Icon::Warning,
                Tint::Warning,
                format!("Flathub kataloğu yenilenemedi: {}", format::error(error)),
            )
        });
        let categories = (!is_searching).then(|| {
            segmented(
                Category::ALL.map(|(category, name)| (category, name.to_owned())),
                self.category,
                Message::SelectCategory,
            )
        });
        let content = responsive(move |size| {
            let columns = (size.width / 330.0).max(1.0) as usize;
            let mut sections = Column::new().spacing(16);
            if is_searching {
                sections = sections.push(section_title(format!("Uygulamalar ({})", self.results.len())));
            }
            let visible = &self.results[..self.result_count.min(self.results.len())];
            sections = sections.push(self.tiles(visible, columns));
            if visible.len() < self.results.len() {
                sections = sections.push(small_button(
                    ButtonKind::Secondary,
                    "Daha fazla göster",
                    Some(Message::ShowMore),
                ));
            }
            if is_searching {
                sections = sections.push(section_title("Paketler ve AUR"));
                sections = sections.push(if self.packages.is_empty() {
                    let state =
                        if self.is_searching { "Aranıyor…" } else { "Bu adla bir paket bulunamadı." };
                    text(state).size(theme::TEXT_NORMAL).style(theme::secondary).into()
                } else {
                    self.tiles(&self.packages[..self.packages.len().min(RESULT_COUNT)], columns)
                });
            }
            scrollable(sections.padding(iced::Padding::ZERO.right(14)))
                .style(theme::scrollable_style)
                .width(Fill)
                .height(Fill)
                .into()
        });
        column![
            page_header(
                "Market",
                format!("{} uygulama; ayrıca bütün paketler ve AUR", store.applications.len()),
                container(search_field("Uygulama ya da paket ara", &self.search, Message::Search)).width(320),
            ),
            warning,
            categories,
            content,
        ]
        .spacing(16)
        .padding(28)
        .into()
    }

    fn symbol(&self, application: &StoreApplication, size: f32) -> Element<'_, Message> {
        let path = self.icons.get(&application.id).and_then(|path| path.as_deref());
        program_icon(path, size)
    }

    fn tiles<'a>(&'a self, applications: &'a [StoreApplication], columns: usize) -> Element<'a, Message> {
        grid(applications.iter().map(|application| self.tile(application)))
            .columns(columns)
            .spacing(12)
            .height(iced::Shrink)
            .into()
    }

    fn tile<'a>(&'a self, application: &'a StoreApplication) -> Element<'a, Message> {
        let is_from_user_repository =
            application.offers.iter().all(|offer| offer.source == StoreSource::UserRepository);
        let state = if self.is_installed(application) {
            Some(badge("Kurulu"))
        } else {
            is_from_user_repository.then(|| badge("AUR"))
        };
        button(
            row![
                self.symbol(application, 44.0),
                column![
                    row![
                        clipped(text(&application.name).size(theme::TEXT_NORMAL).font(theme::MEDIUM), Fill),
                        state
                    ]
                    .spacing(8)
                    .height(22)
                    .align_y(Center),
                    container(text(&application.summary).size(theme::TEXT_SMALL).style(theme::secondary))
                        .height(32)
                        .clip(true),
                ]
                .spacing(4)
                .width(Fill),
            ]
            .spacing(14)
            .align_y(Center),
        )
        .padding(14)
        .width(Fill)
        .style(theme::card_button)
        .on_press_with(|| Message::Open(Box::new(application.clone())))
        .into()
    }

    fn details<'a>(&'a self, application: &'a StoreApplication) -> Element<'a, Message> {
        let back = command_button(
            ButtonKind::Quiet,
            Icon::ArrowLeft,
            "Markete dön",
            (!self.is_installing()).then_some(Message::Back),
        );
        let homepage = application.homepage.as_ref().map(|address| {
            command_button(
                ButtonKind::Secondary,
                Icon::Globe,
                "Web sitesi",
                Some(Message::OpenHomepage(address.clone())),
            )
        });
        let header = row![
            self.symbol(application, 72.0),
            column![
                text(&application.name).size(theme::TEXT_TITLE).font(theme::BOLD),
                (!application.developer.is_empty())
                    .then(|| text(&application.developer).size(theme::TEXT_NORMAL).style(theme::secondary)),
                text(&application.summary).size(theme::TEXT_NORMAL).style(theme::secondary),
            ]
            .spacing(4)
            .width(Fill),
            homepage,
        ]
        .spacing(18)
        .align_y(Center);

        if let Some(installation) = &self.installation {
            let status = match &installation.error {
                Some(error) => hint(Icon::Warning, Tint::Critical, error.as_str()),
                None => hint(
                    Icon::Download,
                    Tint::Accent,
                    format!("{} kuruluyor. Parola penceresi açılırsa onaylaman gerekir.", installation.name),
                ),
            };
            let close = installation
                .error
                .is_some()
                .then(|| small_button(ButtonKind::Secondary, "Kapat", Some(Message::HideOutput)));
            return column![back, header, status, output_log(installation.lines.as_slice()), close]
                .spacing(18)
                .padding(28)
                .into();
        }

        let offers = application.offers.iter().map(|offer| self.offer_row(offer));
        let pictures: Vec<Element<'a, Message>> = self
            .screenshots
            .iter()
            .flatten()
            .map(|path| container(image(path).height(260)).style(theme::card).clip(true).into())
            .collect();
        let pictures = (!pictures.is_empty()).then(|| {
            scrollable(row(pictures).spacing(12).padding(iced::Padding::ZERO.bottom(14)))
                .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::default()))
                .style(theme::scrollable_style)
                .width(Fill)
        });
        let description = (!application.description.is_empty())
            .then(|| text(&application.description).size(theme::TEXT_NORMAL).width(Fill));
        scrollable(
            container(
                column![
                    back,
                    header,
                    card(
                        column![section_title("Kurulum"), Column::from_iter(offers).spacing(12)].spacing(12)
                    ),
                    pictures,
                    description,
                ]
                .spacing(18)
                .max_width(1100),
            )
            .padding(28),
        )
        .style(theme::scrollable_style)
        .width(Fill)
        .height(Fill)
        .into()
    }

    fn offer_row<'a>(&'a self, offer: &'a Offer) -> Element<'a, Message> {
        let (name, explanation) = match offer.source {
            StoreSource::Packages(PackageManagerKind::Flatpak) => {
                ("Flathub", "Sistemden yalıtılmış çalışır, en yeni sürümü hızlı gelir, daha çok yer kaplar.")
            }
            StoreSource::Packages(_) => {
                ("Sistem deposu", "Dağıtımının hazırladığı paket. Sistemle birlikte güncellenir.")
            }
            StoreSource::UserRepository => (
                "AUR",
                "Bir kullanıcının hazırladığı paket. Kimse denetlemez; kurmadan önce terminalde içeriğine bak.",
            ),
        };
        let action: Element<'a, Message> = if self.is_offer_installed(offer) {
            badge("Kurulu")
        } else {
            let symbol = match offer.source {
                StoreSource::UserRepository => Icon::Terminal,
                StoreSource::Packages(_) => Icon::Download,
            };
            command_button(ButtonKind::Primary, symbol, "Kur", Some(Message::AskInstall(offer.clone())))
                .into()
        };
        row![
            icon(Icon::Package, 20.0, Tint::Muted),
            column![
                row![
                    text(name).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                    text(format!("{} {}", offer.package, offer.version))
                        .size(theme::TEXT_SMALL)
                        .style(theme::muted),
                ]
                .spacing(10)
                .align_y(Center),
                text(explanation).size(theme::TEXT_SMALL).style(theme::secondary),
            ]
            .spacing(3)
            .width(Fill),
            action,
        ]
        .spacing(14)
        .align_y(Center)
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let offer = self.question.as_ref()?;
        let name = self.opened.as_ref().map_or(offer.package.as_str(), |opened| opened.name.as_str());
        let explanation = match offer.source {
            StoreSource::UserRepository => hint(
                Icon::Warning,
                Tint::Warning,
                "AUR paketleri denetlenmez ve kurulurken bilgisayarında kod çalıştırır. Terminalde sana \
                 kurulum dosyasını gösterecek; tanımadığın bir pakete güvenme.",
            ),
            StoreSource::Packages(_) => hint(
                Icon::Information,
                Tint::Accent,
                "Gerekli bileşenler de birlikte kurulur. “Bulunamadı” hatası alırsan önce sistemi güncelle.",
            ),
        };
        Some(dialog(
            format!("{name} kurulsun mu?"),
            column![text(&offer.package).size(theme::TEXT_NORMAL).style(theme::secondary), explanation],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Primary, "Kur", Some(Message::Install(offer.clone()))).into(),
            ],
        ))
    }
}
