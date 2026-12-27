//! Saves the customizations of the system into one file and brings them back.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hyunarium_system::backup::{
    self, Backup, BackupItem, BackupPart, Content, Destination, MissingPackages, RestoreOutcome,
};
use hyunarium_system::{Environment, Result, launcher};
use iced::widget::{Column, checkbox, column, container, progress_bar, row, scrollable, text};
use iced::{Center, Element, Fill, Right, Task, Theme, border};

use crate::format;
use crate::history::share;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, OutputLines, TERMINAL_CLOSING_TEXT, in_background, in_background_reporting};
use crate::theme::{self, ButtonKind, Tint, colors};
use crate::widgets::{
    badge, card, clipped, command_button, dialog, empty_state, hint, icon_button, loading_state, output_log,
    page_header, section_title, segmented, separated, small_button,
};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Create,
    Restore,
}

#[derive(Debug, Clone)]
pub enum Message {
    Collected { content: Arc<Content>, destinations: Vec<Destination> },
    Found(Vec<Backup>),
    SelectTab(Tab),
    SelectDestination(usize),
    TogglePart(BackupPart, bool),
    ToggleItem(BackupItem, bool),
    Expand(BackupPart),
    Create,
    Tick,
    Created(Result<Box<Backup>>),
    OpenFolder(PathBuf),
    Open(Box<Backup>),
    MissingFound(MissingPackages),
    Close,
    AskRestore,
    Restore,
    Line(String),
    Restored(Result<RestoreOutcome>),
    BuildPackages,
    CloseDialog,
}

/// What the user marked of a [`Content`].
#[derive(Debug, Clone, Default)]
struct Choice {
    items: HashSet<(BackupPart, PathBuf)>,
    has_applications: bool,
}

impl Choice {
    fn suggested(content: &Content) -> Self {
        let mut choice = Self { has_applications: content.package_count() > 0, ..Self::default() };
        for item in content.items.iter().filter(|item| item.is_suggested()) {
            choice.set(item, true);
        }
        choice
    }

    fn has(&self, item: &BackupItem) -> bool {
        self.items.contains(&(item.part, item.path.clone()))
    }

    fn set(&mut self, item: &BackupItem, is_chosen: bool) {
        let key = (item.part, item.path.clone());
        if is_chosen {
            self.items.insert(key);
        } else {
            self.items.remove(&key);
        }
    }

    fn set_part(&mut self, content: &Content, part: BackupPart, is_chosen: bool) {
        if part == BackupPart::Applications {
            self.has_applications = is_chosen;
        }
        let items = || content.items.iter().filter(|item| item.part == part);
        // Everything in the private parts is unusual; asking for them means all of it.
        let is_private = !items().any(BackupItem::is_suggested);
        for item in items() {
            self.set(item, is_chosen && (is_private || item.is_suggested()));
        }
    }

    fn chosen(&self, content: &Content) -> Vec<BackupItem> {
        content.items.iter().filter(|item| self.has(item)).cloned().collect()
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty() && !self.has_applications
    }

    /// The part of the content that goes into a new backup.
    fn apply(&self, content: &Content) -> Content {
        let items = self.chosen(content);
        let has_system = items.iter().any(|item| item.part == BackupPart::System);
        let applications = |names: &[String]| if self.has_applications { names.to_vec() } else { Vec::new() };
        Content {
            items,
            packages: if self.has_applications { content.packages.clone() } else { Vec::new() },
            user_repository_packages: applications(&content.user_repository_packages),
            services: if has_system { content.services.clone() } else { Vec::new() },
        }
    }
}

enum Activity {
    Creating { written_bytes: Arc<AtomicU64>, total_bytes: u64 },
    Restoring(OutputLines),
}

/// A backup the user looks at before restoring it.
struct OpenedBackup {
    backup: Box<Backup>,
    choice: Choice,
    /// `None` while the installed applications are compared.
    missing: Option<MissingPackages>,
    outcome: Option<RestoreOutcome>,
}

pub struct BackupPage {
    environment: Arc<Environment>,
    tab: Tab,
    content: Option<Arc<Content>>,
    choice: Choice,
    expanded: HashSet<BackupPart>,
    destinations: Vec<Destination>,
    destination: usize,
    backups: Option<Vec<Backup>>,
    opened: Option<OpenedBackup>,
    activity: Option<Activity>,
    is_asking: bool,
}

impl BackupPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            tab: Tab::Create,
            content: None,
            choice: Choice::default(),
            expanded: HashSet::new(),
            destinations: Vec::new(),
            destination: 0,
            backups: None,
            opened: None,
            activity: None,
            is_asking: false,
        }
    }

    pub fn is_working(&self) -> bool {
        self.activity.is_some()
    }

    pub fn enter(&mut self) -> Task<Message> {
        if self.is_working() {
            return Task::none();
        }
        let collect = in_background(
            &self.environment,
            |environment| (backup::collect(environment), backup::destinations(environment)),
            |(content, destinations)| Message::Collected { content: Arc::new(content), destinations },
        );
        Task::batch([collect, self.find()])
    }

    fn find(&self) -> Task<Message> {
        in_background(&self.environment, backup::find, Message::Found)
    }

    pub fn close_dialog(&mut self) {
        self.is_asking = false;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Collected { content, destinations } => {
                // The choice of the user survives coming back to the page.
                if self.content.is_none() {
                    self.choice = Choice::suggested(&content);
                    // A backup on another drive is worth more.
                    self.destination =
                        destinations.iter().position(|destination| !destination.is_same_disk).unwrap_or(0);
                }
                self.destination = self.destination.min(destinations.len().saturating_sub(1));
                self.content = Some(content);
                self.destinations = destinations;
            }
            Message::Found(backups) => self.backups = Some(backups),
            Message::SelectTab(tab) => self.tab = tab,
            Message::SelectDestination(index) => self.destination = index,
            Message::TogglePart(part, is_chosen) => {
                self.edit_choice(|content, choice| choice.set_part(content, part, is_chosen));
            }
            Message::ToggleItem(item, is_chosen) => {
                self.edit_choice(|_, choice| choice.set(&item, is_chosen));
            }
            Message::Expand(part) => {
                if !self.expanded.remove(&part) {
                    self.expanded.insert(part);
                }
            }
            Message::Create => return self.create().into(),
            Message::Tick => {
                if matches!(self.activity, Some(Activity::Creating { .. })) {
                    return self.tick().into();
                }
            }
            Message::Created(result) => {
                self.activity = None;
                let text = result.as_ref().map_or_else(
                    |_| String::new(),
                    |backup| {
                        format!("Yedek alındı ve kontrol edildi: {}", format::bytes(backup.archive_bytes))
                    },
                );
                return Effect::of(&result.map(|_| ()), text).with_task(self.find());
            }
            Message::OpenFolder(path) => {
                if let Err(error) = launcher::open_folder(&self.environment, &path) {
                    return Effect::failure(&error);
                }
            }
            Message::Open(backup) => return self.open(backup).into(),
            Message::MissingFound(missing) => {
                if let Some(opened) = &mut self.opened {
                    opened.missing = Some(missing);
                }
            }
            Message::Close => {
                if !self.is_working() {
                    self.opened = None;
                }
            }
            Message::AskRestore => self.is_asking = true,
            Message::CloseDialog => self.is_asking = false,
            Message::Restore => return self.restore().into(),
            Message::Line(line) => {
                if let Some(Activity::Restoring(lines)) = &mut self.activity {
                    lines.push(line);
                }
            }
            Message::Restored(result) => {
                self.activity = None;
                match (result, &mut self.opened) {
                    (Ok(outcome), Some(opened)) => opened.outcome = Some(outcome),
                    (Err(error), _) => return Effect::failure(&error),
                    (Ok(_), None) => {}
                }
            }
            Message::BuildPackages => {
                let names = self
                    .opened
                    .as_ref()
                    .and_then(|opened| opened.missing.as_ref())
                    .map(|missing| missing.user_repository.clone())
                    .unwrap_or_default();
                let result = backup::install_user_repository_packages(
                    &self.environment,
                    &names,
                    TERMINAL_CLOSING_TEXT,
                );
                return Effect::of(&result, "AUR paketleri terminalde kuruluyor. Sorularını orada yanıtla.");
            }
        }
        Effect::none()
    }

    fn edit_choice(&mut self, edit: impl FnOnce(&Content, &mut Choice)) {
        match (&mut self.opened, &self.content) {
            (Some(opened), _) if self.tab == Tab::Restore => edit(&opened.backup.content, &mut opened.choice),
            (_, Some(content)) => edit(content, &mut self.choice),
            _ => {}
        }
    }

    fn create(&mut self) -> Task<Message> {
        let (Some(content), Some(destination)) = (&self.content, self.destinations.get(self.destination))
        else {
            return Task::none();
        };
        if self.is_working() {
            return Task::none();
        }
        let content = self.choice.apply(content);
        let root = destination.root.clone();
        let written_bytes = Arc::new(AtomicU64::new(0));
        self.activity = Some(Activity::Creating {
            written_bytes: Arc::clone(&written_bytes),
            total_bytes: content.items.iter().map(|item| item.bytes).sum(),
        });
        let create = in_background(
            &self.environment,
            move |environment| {
                let backup = backup::create(environment, &content, &root, format::now(), &written_bytes)?;
                // Only a convenience; the backup is complete without it.
                let _ = backup::save_program(&root);
                Ok(Box::new(backup))
            },
            Message::Created,
        );
        Task::batch([create, self.tick()])
    }

    fn tick(&self) -> Task<Message> {
        in_background(&self.environment, |_| std::thread::sleep(PROGRESS_INTERVAL), |()| Message::Tick)
    }

    fn open(&mut self, backup: Box<Backup>) -> Task<Message> {
        let mut choice = Choice::suggested(&backup.content);
        // System files of another distribution may do harm; the user can still choose them.
        if !backup.is_from_this_distribution() {
            choice.set_part(&backup.content, BackupPart::System, false);
        }
        let compared = backup.clone();
        self.opened = Some(OpenedBackup { backup, choice, missing: None, outcome: None });
        self.expanded.clear();
        in_background(
            &self.environment,
            move |environment| backup::missing_packages(environment, &compared),
            Message::MissingFound,
        )
    }

    fn restore(&mut self) -> Task<Message> {
        self.is_asking = false;
        let Some(opened) = self.opened.as_ref().filter(|_| !self.is_working()) else { return Task::none() };
        let items = opened.choice.chosen(&opened.backup.content);
        let archive = opened.backup.archive.clone();
        let missing = match &opened.missing {
            Some(missing) if opened.choice.has_applications => missing.clone(),
            _ => MissingPackages::default(),
        };
        self.activity = Some(Activity::Restoring(OutputLines::default()));
        in_background_reporting(
            &self.environment,
            move |environment, report| backup::restore(environment, &archive, &items, &missing, report),
            Message::Line,
            Message::Restored,
        )
    }

    pub fn view(&self) -> Element<'_, Message> {
        let tabs = segmented(
            [
                (Tab::Create, "Yedek al".to_owned()),
                (Tab::Restore, format!("Geri yükle  {}", self.backups.as_ref().map_or(0, Vec::len))),
            ],
            self.tab,
            Message::SelectTab,
        );
        let content = match (&self.activity, self.tab) {
            (Some(Activity::Creating { written_bytes, total_bytes }), _) => {
                creation_view(written_bytes.load(Ordering::Relaxed), *total_bytes)
            }
            (Some(Activity::Restoring(lines)), _) => column![
                hint(
                    Icon::History,
                    Tint::Accent,
                    "Geri yükleniyor. Parola penceresi açılırsa onaylaman gerekir. Bilgisayarı kapatma.",
                ),
                output_log(lines.as_slice()),
            ]
            .spacing(14)
            .height(Fill)
            .into(),
            (None, Tab::Create) => self.create_view(),
            (None, Tab::Restore) => match &self.opened {
                Some(opened) => self.opened_view(opened),
                None => self.backups_view(),
            },
        };
        column![
            page_header(
                "Yedekleme",
                "Ayarların, temaların ve uygulama listen tek dosyada; bu bilgisayara ya da yenisine geri yükle",
                row![],
            ),
            tabs,
            content,
        ]
        .spacing(16)
        .padding(28)
        .into()
    }

    fn create_view(&self) -> Element<'_, Message> {
        let Some(content) = &self.content else { return loading_state("Ayarların aranıyor…") };
        let bytes = self.choice.chosen(content).iter().map(|item| item.bytes).sum();
        let destination = self.destinations.get(self.destination);
        let choices = self.destinations.iter().enumerate().map(|(index, destination)| {
            let name = if destination.is_same_disk {
                "Bu disk".to_owned()
            } else {
                destination.root.file_name().unwrap_or_default().to_string_lossy().into_owned()
            };
            (index, format!("{name}  ({} boş)", format::bytes(destination.available_bytes)))
        });
        let advice = destination.is_some_and(|destination| destination.is_same_disk).then(|| {
            hint(
                Icon::Warning,
                Tint::Warning,
                "Disk bozulursa yedek de gider. Harici bir disk bağlarsan burada görünür, onu seç ya da dosyayı başka yere kopyala.",
            )
        });
        let bar = card(
            column![
                row![
                    text("Nereye").size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                    segmented(choices, self.destination, Message::SelectDestination),
                    icon_text(format!("En çok {}", format::bytes(bytes))),
                    command_button(
                        ButtonKind::Primary,
                        Icon::Archive,
                        "Yedek al",
                        (!self.choice.is_empty() && destination.is_some()).then_some(Message::Create),
                    ),
                ]
                .spacing(14)
                .align_y(Center),
                advice,
            ]
            .spacing(10),
        );
        let excluded = hint(
            Icon::Information,
            Tint::Muted,
            "Belgelerin, fotoğrafların, projelerin ve oyunların bu yedeğe girmez.",
        );
        column![bar, self.parts_view(content, &self.choice, None, excluded)].spacing(16).height(Fill).into()
    }

    fn parts_view<'a>(
        &'a self,
        content: &'a Content,
        choice: &'a Choice,
        missing: Option<Option<&'a MissingPackages>>,
        end: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let cards = BackupPart::ALL
            .into_iter()
            .filter_map(|part| self.part_card(content, choice, part, missing))
            .chain(std::iter::once(end));
        scrollable(Column::from_iter(cards).spacing(12).padding(iced::Padding::ZERO.right(14)))
            .style(theme::scrollable_style)
            .height(Fill)
            .into()
    }

    /// `missing` is only known, or at least expected, while looking at an existing backup.
    fn part_card<'a>(
        &'a self,
        content: &'a Content,
        choice: &'a Choice,
        part: BackupPart,
        missing: Option<Option<&'a MissingPackages>>,
    ) -> Option<Element<'a, Message>> {
        let items: Vec<&BackupItem> = content.items.iter().filter(|item| item.part == part).collect();
        let (is_chosen, summary) = if part == BackupPart::Applications {
            if content.package_count() == 0 {
                return None;
            }
            let summary = match missing {
                None => format!("{} uygulama", content.package_count()),
                Some(None) => "Karşılaştırılıyor…".to_owned(),
                Some(Some(missing)) => {
                    let count = missing.installable_count() + missing.user_repository.len();
                    format!("{} uygulamadan {count} tanesi eksik", content.package_count())
                }
            };
            (choice.has_applications, summary)
        } else {
            if items.is_empty() {
                return None;
            }
            let chosen: Vec<&&BackupItem> = items.iter().filter(|item| choice.has(item)).collect();
            let bytes = chosen.iter().map(|item| item.bytes).sum();
            let summary = format!("{} / {} seçili · {}", chosen.len(), items.len(), format::bytes(bytes));
            (!chosen.is_empty(), summary)
        };
        let is_expanded = self.expanded.contains(&part);
        let (symbol, name, explanation) = describe(part);
        let expand = icon_button(
            if is_expanded { Icon::ChevronDown } else { Icon::ChevronRight },
            if is_expanded { "Gizle" } else { "İçindekileri göster" },
            Some(Message::Expand(part)),
        );
        let header = row![
            checkbox(is_chosen)
                .size(20)
                .on_toggle(move |is_chosen| Message::TogglePart(part, is_chosen))
                .style(theme::checkbox_style),
            icon(symbol, 20.0, Tint::Accent),
            column![section_title(name), text(explanation).size(theme::TEXT_SMALL).style(theme::secondary),]
                .spacing(3)
                .width(Fill),
            text(summary).size(theme::TEXT_SMALL).style(theme::secondary),
            expand,
        ]
        .spacing(14)
        .align_y(Center);
        let details = is_expanded.then(|| -> Element<'a, Message> {
            if part == BackupPart::Applications {
                return packages_view(content, missing.flatten());
            }
            separated(items.into_iter().map(|item| item_row(item, choice.has(item)))).into()
        });
        Some(card(column![header, details].spacing(12)).into())
    }

    fn backups_view(&self) -> Element<'_, Message> {
        let Some(backups) = &self.backups else { return loading_state("Yedekler aranıyor…") };
        if backups.is_empty() {
            return empty_state(
                Icon::Archive,
                "Yedek bulunamadı. Harici disk bağlıysa en üst klasörüne, değilse İndirilenler klasörüne koyarsan burada görünür.",
            );
        }
        let rows = backups.iter().map(|backup| {
            let folder = backup.archive.parent().map(PathBuf::from).unwrap_or_default();
            row![
                icon(Icon::Archive, 22.0, Tint::Accent),
                column![
                    text(format!("{} · {}", format::date(backup.created_at), format::ago(backup.created_at)))
                        .size(theme::TEXT_NORMAL)
                        .font(theme::MEDIUM),
                    clipped(
                        text(format!("{} · {} · {}", backup.computer, backup.distribution, folder.display()))
                            .size(theme::TEXT_SMALL)
                            .style(theme::secondary),
                        Fill,
                    ),
                ]
                .spacing(3)
                .width(Fill),
                text(format::bytes(backup.archive_bytes)).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(folder))),
                small_button(ButtonKind::Primary, "Aç", Some(Message::Open(Box::new(backup.clone())))),
            ]
            .spacing(14)
            .padding([12, 12])
            .align_y(Center)
            .into()
        });
        container(
            scrollable(separated(rows).padding(iced::Padding::ZERO.right(14)))
                .style(theme::scrollable_style)
                .height(Fill),
        )
        .style(theme::card)
        .padding(6)
        .height(Fill)
        .into()
    }

    fn opened_view<'a>(&'a self, opened: &'a OpenedBackup) -> Element<'a, Message> {
        let backup = &opened.backup;
        let back = command_button(ButtonKind::Quiet, Icon::ArrowLeft, "Yedeklere dön", Some(Message::Close));
        if let Some(outcome) = &opened.outcome {
            return column![back, outcome_view(outcome, opened)].spacing(14).height(Fill).into();
        }
        let is_ready = !opened.choice.is_empty() && opened.missing.is_some();
        let header = row![
            back,
            text(format!(
                "{} · {} · {}",
                format::date(backup.created_at),
                backup.computer,
                backup.distribution
            ))
            .size(theme::TEXT_NORMAL)
            .style(theme::secondary)
            .width(Fill),
            command_button(
                ButtonKind::Primary,
                Icon::History,
                "Seçilenleri geri yükle",
                is_ready.then_some(Message::AskRestore),
            ),
        ]
        .spacing(14)
        .align_y(Center);
        let is_other_home = backup.home != self.environment.home;
        let warning = is_other_home.then(|| {
            hint(
                Icon::Warning,
                Tint::Warning,
                format!(
                    "Yedekteki kullanıcı klasörü {}. Bazı programlar ayarlarında bu adresi arayabilir.",
                    backup.home.display()
                ),
            )
        });
        let end = hint(
            Icon::Information,
            Tint::Muted,
            "Değişen her dosyanın eski hali saklanır. Yedekte olmayan dosyalarına dokunulmaz.",
        );
        let parts = self.parts_view(&backup.content, &opened.choice, Some(opened.missing.as_ref()), end);
        column![header, warning, parts].spacing(14).height(Fill).into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let opened = self.opened.as_ref().filter(|_| self.is_asking)?;
        let chosen = opened.choice.chosen(&opened.backup.content);
        let files: u64 = chosen.iter().map(|item| item.file_count).sum();
        let missing = opened.missing.as_ref().filter(|_| opened.choice.has_applications);
        let install_count = missing.map_or(0, MissingPackages::installable_count);
        let packages = (install_count > 0).then(|| {
            hint(Icon::Download, Tint::Accent, format!("{install_count} eksik uygulama kurulacak."))
        });
        let build_count = missing.map_or(0, |missing| missing.user_repository.len());
        let build = (build_count > 0).then(|| {
            hint(
                Icon::Terminal,
                Tint::Accent,
                format!("AUR'dan gelen {build_count} uygulamayı bitince terminalde kurabileceksin."),
            )
        });
        let system = chosen.iter().any(|item| item.part == BackupPart::System).then(|| {
            hint(
                Icon::Warning,
                Tint::Warning,
                "Sistem ayarları yönetici yetkisiyle yazılır. Yalnızca kendi aldığın yedekleri kullan.",
            )
        });
        Some(dialog(
            "Yedek geri yüklensin mi?",
            column![
                text(format!("{} dosya yerine konacak.", format::grouped(files))).size(theme::TEXT_NORMAL),
                packages,
                build,
                system,
                hint(
                    Icon::Information,
                    Tint::Muted,
                    "Açık programlar kapanırken eski ayarlarını geri yazabilir. Önce onları kapat, bitince oturumu kapatıp aç.",
                ),
            ],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Primary, "Geri yükle", Some(Message::Restore)).into(),
            ],
        ))
    }
}

fn describe(part: BackupPart) -> (Icon, &'static str, &'static str) {
    match part {
        BackupPart::Settings => (
            Icon::Sliders,
            "Özelleştirmeler ve ayarlar",
            "Masaüstü, tema, simge, kısayollar, duvar kağıtları, terminal, program ayarları ve betiklerin.",
        ),
        BackupPart::Applications => (
            Icon::Package,
            "Uygulama listesi",
            "Kendin kurduğun uygulamaların adları. Geri yüklerken eksik olanlar yeniden indirilir.",
        ),
        BackupPart::System => (
            Icon::Gear,
            "Sistem ayarları",
            "Değiştirilmiş sistem dosyaları ve açılışta çalışan servisler. Diskler ve kullanıcılar girmez.",
        ),
        BackupPart::ApplicationData => (
            Icon::Globe,
            "Tarayıcı ve uygulama oturumları",
            "Yer imleri, açık hesaplar, geçmiş. Çok yer tutar ve özeldir; hesaplar başka bilgisayarda açılmayabilir.",
        ),
        BackupPart::Keys => (
            Icon::Shield,
            "Anahtarlar ve kayıtlı parolalar",
            "SSH, GPG ve parola deposu. Yedek şifrelenmez: eline geçiren kullanabilir.",
        ),
    }
}

fn icon_text<'a>(content: String) -> Element<'a, Message> {
    text(content).size(theme::TEXT_SMALL).style(theme::secondary).width(Fill).align_x(Right).into()
}

fn item_row(item: &BackupItem, is_chosen: bool) -> Element<'_, Message> {
    let name = item.path.file_name().unwrap_or_default().to_string_lossy();
    let is_large = item.part == BackupPart::Settings && !item.is_suggested();
    row![
        checkbox(is_chosen)
            .size(18)
            .on_toggle(|is_chosen| Message::ToggleItem(item.clone(), is_chosen))
            .style(theme::checkbox_style),
        text(name).size(theme::TEXT_NORMAL),
        clipped(text(item.path.display().to_string()).size(theme::TEXT_SMALL).style(theme::muted), Fill),
        is_large.then(|| badge("Büyük olduğu için seçilmedi")),
        text(format::bytes(item.bytes)).size(theme::TEXT_NORMAL).width(80).align_x(Right),
    ]
    .spacing(12)
    .padding([7, 4])
    .align_y(Center)
    .into()
}

fn packages_view<'a>(content: &'a Content, missing: Option<&'a MissingPackages>) -> Element<'a, Message> {
    let group = |title: &'static str, names: Vec<&'a str>| {
        (!names.is_empty()).then(|| {
            column![
                text(format!("{title} ({})", names.len())).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                text(names.join(", ")).size(theme::TEXT_SMALL).style(theme::secondary),
            ]
            .spacing(4)
            .into()
        })
    };
    let names = |packages: &'a [backup::InstalledPackages]| -> Vec<&'a str> {
        packages.iter().flat_map(|packages| packages.names.iter().map(String::as_str)).collect()
    };
    let strings = |names: &'a [String]| -> Vec<&'a str> { names.iter().map(String::as_str).collect() };
    let groups = match missing {
        Some(missing) => vec![
            group("Kurulacak", names(&missing.installable)),
            group("Terminalde kurulacak, AUR", strings(&missing.user_repository)),
            group("Bu bilgisayarın depolarında yok", strings(&missing.unavailable)),
        ],
        None => vec![
            group("Depolardan", names(&content.packages)),
            group("AUR'dan", strings(&content.user_repository_packages)),
        ],
    };
    let groups: Vec<Element<'a, Message>> = groups.into_iter().flatten().collect();
    if groups.is_empty() {
        return hint(Icon::Check, Tint::Good, "Hepsi zaten kurulu.");
    }
    Column::from_iter(groups).spacing(12).into()
}

fn creation_view<'a>(written_bytes: u64, total_bytes: u64) -> Element<'a, Message> {
    let percent = share(written_bytes.min(total_bytes), total_bytes);
    let bar = progress_bar(0.0..=100.0, percent).girth(8).style(|theme: &Theme| progress_bar::Style {
        background: colors(theme).raised.into(),
        bar: colors(theme).accent.into(),
        border: border::rounded(4.0),
    });
    container(
        column![
            icon(Icon::Archive, 32.0, Tint::Accent),
            text("Yedek alınıyor").size(theme::TEXT_HEADING).font(theme::BOLD),
            container(bar).width(360),
            text(format!(
                "{} / {}",
                format::bytes(written_bytes.min(total_bytes)),
                format::bytes(total_bytes)
            ))
            .size(theme::TEXT_NORMAL)
            .style(theme::secondary),
        ]
        .spacing(12)
        .align_x(Center),
    )
    .center(Fill)
    .into()
}

fn outcome_view<'a>(outcome: &'a RestoreOutcome, opened: &'a OpenedBackup) -> Element<'a, Message> {
    let errors = outcome.errors.iter().map(|error| {
        hint(
            Icon::Warning,
            Tint::Critical,
            format!("Ayarların geldi ama sistem ya da uygulama kısmı tamamlanmadı: {}", format::error(error)),
        )
    });
    let replaced = outcome.replaced_directory.as_ref().map(|directory| {
        row![
            text(format!("Değişen dosyaların eski halleri: {}", directory.display()))
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary)
                .width(Fill),
            small_button(ButtonKind::Secondary, "Klasörü aç", Some(Message::OpenFolder(directory.clone()))),
        ]
        .spacing(14)
        .align_y(Center)
    });
    let missing = opened.missing.as_ref().filter(|_| opened.choice.has_applications);
    let build = missing.filter(|missing| !missing.user_repository.is_empty()).map(|missing| {
        row![
            text(format!("AUR'dan kurulacak {} uygulama kaldı.", missing.user_repository.len()))
                .size(theme::TEXT_NORMAL)
                .width(Fill),
            small_button(ButtonKind::Primary, "Terminalde kur", Some(Message::BuildPackages)),
        ]
        .spacing(14)
        .align_y(Center)
    });
    let unavailable = missing.filter(|missing| !missing.unavailable.is_empty()).map(|missing| {
        text(format!("Depolarda bulunamayanlar: {}", missing.unavailable.join(", ")))
            .size(theme::TEXT_NORMAL)
            .style(theme::secondary)
    });
    let title = match outcome.changed_file_count {
        0 => "Ayarların zaten yedekteki gibiydi".to_owned(),
        count => format!("{} dosya geri yüklendi", format::grouped(count)),
    };
    card(
        column![
            row![icon(Icon::Check, 22.0, Tint::Good), section_title(title)].spacing(12).align_y(Center),
            Column::from_iter(errors).spacing(8),
            replaced,
            build,
            unavailable,
            hint(
                Icon::Information,
                Tint::Accent,
                "Her şeyin yerine oturması için oturumu kapatıp yeniden aç."
            ),
        ]
        .spacing(16),
    )
    .into()
}
