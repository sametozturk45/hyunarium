//! Updates of the system and its applications, and the snapshots to go back to.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use hyunarium_system::applications::{Catalog, MenuState};
use hyunarium_system::packages::PackageManagerKind;
use hyunarium_system::snapshots::{self, Snapshot, SnapshotKind};
use hyunarium_system::updates::{self, Update, UpdateReport, UpdateSource};
use hyunarium_system::{Environment, Result, launcher};
use iced::widget::{checkbox, column, container, row, scrollable, space, text, text_input};
use iced::{Center, Element, Fill, Right, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{
    Effect, Load, OutputLines, TERMINAL_CLOSING_TEXT, in_background, in_background_reporting,
};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    action_bar, badge, card, clipped, command_button, dialog, empty_state, hint, icon_button, loading_state,
    output_log, page_header, program_icon, section_title, segmented, separated, small_button,
};

/// Written to the snapshot that is made before an update.
const SNAPSHOT_DESCRIPTION: &str = "Hyunarium: güncellemeden önce";
/// Parts of the system shown before the user asks for all of them.
const PREVIEW_COUNT: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Updates,
    Snapshots,
}

#[derive(Debug, Clone)]
pub enum Message {
    Check,
    Checked(Arc<UpdateReport>),
    SelectTab(Tab),
    ShowAll(UpdateSource),
    AskInstall(PackageManagerKind),
    Install(PackageManagerKind),
    Line(String),
    Installed { kind: PackageManagerKind, result: Result<()> },
    HideOutput,
    OpenBuildHelper,
    OpenFolder(PathBuf),
    CloseDialog,

    ShowSnapshots,
    SnapshotsListed(Result<Vec<Snapshot>>),
    Describe(String),
    CreateSnapshot,
    MarkSnapshot(u32, bool),
    AskDeleteSnapshots,
    DeleteSnapshots,
    SnapshotsChanged { success: String, result: Result<()> },
    MakePermanent,
}

struct Installation {
    kind: PackageManagerKind,
    lines: OutputLines,
    /// Set once it is over.
    result: Option<Result<()>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    Install(PackageManagerKind),
    DeleteSnapshots,
}

/// Name and icon of an installed application, by package.
type Applications = HashMap<(PackageManagerKind, String), (String, Option<PathBuf>)>;

pub struct UpdatesPage {
    environment: Arc<Environment>,
    tab: Tab,
    report: Option<Arc<UpdateReport>>,
    is_checking: bool,
    applications: Applications,
    expanded: HashSet<UpdateSource>,
    installation: Option<Installation>,
    question: Option<Question>,
    /// `None` until the user asks for them, which may need the password.
    snapshots: Option<Load<Vec<Snapshot>>>,
    marked_snapshots: HashSet<u32>,
    description: String,
}

impl UpdatesPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            tab: Tab::Updates,
            report: None,
            is_checking: false,
            applications: HashMap::new(),
            expanded: HashSet::new(),
            installation: None,
            question: None,
            snapshots: None,
            marked_snapshots: HashSet::new(),
            description: String::new(),
        }
    }

    pub fn set_catalog(&mut self, catalog: &Catalog) {
        self.applications = catalog
            .software
            .iter()
            .filter(|software| software.menu_state == MenuState::Visible)
            .filter_map(|software| {
                let (kind, package) = software.package()?;
                Some(((kind, package.to_owned()), (software.name.clone(), software.icon.clone())))
            })
            .collect();
    }

    /// Number of updates, for the menu.
    pub fn count(&self) -> usize {
        self.report.as_ref().map_or(0, |report| report.updates.len())
    }

    /// Whether closing the window now would hide a running change of the system.
    pub fn is_installing(&self) -> bool {
        self.installation.as_ref().is_some_and(|installation| installation.result.is_none())
    }

    pub fn enter(&mut self) -> Task<Message> {
        if self.report.is_none() { self.check() } else { Task::none() }
    }

    pub fn check(&mut self) -> Task<Message> {
        if self.is_checking || self.is_installing() {
            return Task::none();
        }
        self.is_checking = true;
        in_background(&self.environment, updates::check, |report| Message::Checked(Arc::new(report)))
    }

    pub fn close_dialog(&mut self) {
        self.question = None;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Check => return self.check().into(),
            Message::Checked(report) => {
                self.is_checking = false;
                self.report = Some(report);
            }
            Message::SelectTab(tab) => {
                self.tab = tab;
                // Works without a password where the configuration allows it.
                if tab == Tab::Snapshots && self.snapshots.is_none() && snapshots::is_available() {
                    return in_background(
                        &self.environment,
                        |_| snapshots::list(false),
                        Message::SnapshotsListed,
                    )
                    .into();
                }
            }
            Message::ShowAll(source) => {
                self.expanded.insert(source);
            }
            Message::AskInstall(kind) => self.question = Some(Question::Install(kind)),
            Message::CloseDialog => self.close_dialog(),
            Message::Install(kind) => return self.install(kind).into(),
            Message::Line(line) => {
                if let Some(installation) = &mut self.installation {
                    installation.lines.push(line);
                }
            }
            Message::Installed { kind, result } => {
                let effect = Effect::of(&result, "Güncellemeler kuruldu.");
                match &mut self.installation {
                    // The output explains a failure, so it stays visible.
                    Some(installation) if installation.kind == kind && result.is_err() => {
                        installation.result = Some(result);
                    }
                    _ => self.installation = None,
                }
                return effect.with_task(self.check());
            }
            Message::HideOutput => {
                if !self.is_installing() {
                    self.installation = None;
                }
            }
            Message::OpenBuildHelper => {
                let result = updates::open_build_helper(&self.environment, TERMINAL_CLOSING_TEXT);
                return Effect::of(&result, "AUR güncellemesi terminalde açıldı. Bitince yeniden denetle.");
            }
            Message::OpenFolder(path) => {
                if let Err(error) = launcher::open_folder(&self.environment, &path) {
                    return Effect::failure(&error);
                }
            }
            Message::ShowSnapshots => {
                self.snapshots = Some(Load::Pending);
                return in_background(&self.environment, |_| snapshots::list(true), Message::SnapshotsListed)
                    .into();
            }
            Message::SnapshotsListed(result) => {
                self.marked_snapshots.clear();
                let was_asked = self.snapshots.is_some();
                match result {
                    Ok(list) => self.snapshots = Some(Load::Ready(list)),
                    Err(error) => {
                        self.snapshots = None;
                        if was_asked {
                            return Effect::failure(&error);
                        }
                    }
                }
            }
            Message::Describe(description) => self.description = description,
            Message::CreateSnapshot => {
                let description = std::mem::take(&mut self.description);
                return self.change_snapshots("Geri dönüş noktası oluşturuldu.", move || {
                    snapshots::create(&description)
                });
            }
            Message::MarkSnapshot(number, true) => {
                self.marked_snapshots.insert(number);
            }
            Message::MarkSnapshot(number, false) => {
                self.marked_snapshots.remove(&number);
            }
            Message::AskDeleteSnapshots => self.question = Some(Question::DeleteSnapshots),
            Message::DeleteSnapshots => {
                self.question = None;
                let numbers: Vec<u32> = self.marked_snapshots.drain().collect();
                return self
                    .change_snapshots("Seçilen noktalar silindi.", move || snapshots::delete(&numbers));
            }
            Message::SnapshotsChanged { success, result } => {
                let effect = Effect::of(&result, success);
                if result.is_ok() && self.snapshots.is_some() {
                    return effect.with_task(in_background(
                        &self.environment,
                        |_| snapshots::list(true),
                        Message::SnapshotsListed,
                    ));
                }
                return effect;
            }
            Message::MakePermanent => {
                let result = snapshots::make_permanent(&self.environment, TERMINAL_CLOSING_TEXT);
                return Effect::of(&result, "Geri yükleme aracı terminalde açıldı.");
            }
        }
        Effect::none()
    }

    fn change_snapshots(
        &self,
        success: &'static str,
        work: impl FnOnce() -> Result<()> + Send + 'static,
    ) -> Effect<Message> {
        in_background(
            &self.environment,
            move |_| work(),
            move |result| Message::SnapshotsChanged { success: success.to_owned(), result },
        )
        .into()
    }

    fn install(&mut self, kind: PackageManagerKind) -> Task<Message> {
        self.question = None;
        if self.is_installing() {
            return Task::none();
        }
        self.installation = Some(Installation { kind, lines: OutputLines::default(), result: None });
        in_background_reporting(
            &self.environment,
            move |environment, report| updates::install(environment, kind, SNAPSHOT_DESCRIPTION, report),
            Message::Line,
            move |result| Message::Installed { kind, result },
        )
    }

    pub fn view(&self) -> Element<'_, Message> {
        let subtitle = match &self.report {
            _ if self.is_installing() => "Güncelleniyor…".to_owned(),
            _ if self.is_checking => "Güncellemeler denetleniyor…".to_owned(),
            Some(report) if report.updates.is_empty() => "Her şey güncel".to_owned(),
            Some(report) => {
                let bytes = report.updates.iter().filter_map(|update| update.package.download_bytes).sum();
                format!("{} güncelleme, {} indirilecek", report.updates.len(), format::bytes(bytes))
            }
            None => String::new(),
        };
        let can_check = !self.is_checking && !self.is_installing();
        let check = command_button(
            ButtonKind::Secondary,
            Icon::Refresh,
            "Yeniden denetle",
            can_check.then_some(Message::Check),
        );
        let tabs = segmented(
            [(Tab::Updates, "Güncellemeler".to_owned()), (Tab::Snapshots, "Geri dönüş noktaları".to_owned())],
            self.tab,
            Message::SelectTab,
        );
        let content = match (self.tab, &self.installation) {
            (Tab::Updates, Some(installation)) => installation_view(installation),
            (Tab::Updates, None) => self.updates_view(),
            (Tab::Snapshots, _) => self.snapshots_view(),
        };
        column![page_header("Güncellemeler", subtitle, check), tabs, content].spacing(16).padding(28).into()
    }

    fn updates_view(&self) -> Element<'_, Message> {
        let Some(report) = &self.report else {
            return loading_state("Depolara soruluyor, birkaç saniye sürebilir…");
        };
        let restart = report.needs_restart_now.then(|| {
            hint(
                Icon::Warning,
                Tint::Warning,
                "Çekirdek yenilenmiş. Bilgisayarı yeniden başlatman gerekiyor.",
            )
        });
        let errors = report
            .errors
            .iter()
            .map(|error| hint(Icon::Warning, Tint::Warning, format::error(error)))
            .collect::<Vec<_>>();
        let mut cards = Vec::new();
        let mut sources: Vec<UpdateSource> = Vec::new();
        for update in &report.updates {
            if !sources.contains(&update.source) {
                sources.push(update.source);
            }
        }
        cards.extend(sources.into_iter().map(|source| self.source_card(report, source)));
        if cards.is_empty() {
            cards.push(empty_state(Icon::Check, "Kurulacak güncelleme yok."));
        }
        cards.extend(self.configuration_card(&report.pending_configuration));
        scrollable(
            column![restart, column(errors).spacing(8), column(cards).spacing(16)]
                .spacing(16)
                .padding(iced::Padding::ZERO.right(14)),
        )
        .style(theme::scrollable_style)
        .height(Fill)
        .into()
    }

    fn source_card<'a>(&'a self, report: &'a UpdateReport, source: UpdateSource) -> Element<'a, Message> {
        let updates: Vec<&Update> = report.updates.iter().filter(|update| update.source == source).collect();
        let bytes: u64 = updates.iter().filter_map(|update| update.package.download_bytes).sum();
        let (title, explanation, action) = match source {
            UpdateSource::Packages(PackageManagerKind::Flatpak) => (
                "Flatpak uygulamaları",
                "Uygulamalar ve ortak bileşenleri.",
                command_button(
                    ButtonKind::Primary,
                    Icon::Download,
                    "Güncelle",
                    Some(Message::Install(PackageManagerKind::Flatpak)),
                ),
            ),
            UpdateSource::Packages(kind) => (
                "Sistem ve uygulamalar",
                "Hepsi birlikte güncellenir; tek tek güncellemek sistemi bozabilir.",
                command_button(
                    ButtonKind::Primary,
                    Icon::Download,
                    "Tümünü güncelle",
                    Some(Message::AskInstall(kind)),
                ),
            ),
            UpdateSource::UserRepository => (
                "AUR paketleri",
                "Kullanıcıların hazırladığı paketler. Bilgisayarında derlenir, sorularını terminalde yanıtlarsın.",
                command_button(
                    ButtonKind::Primary,
                    Icon::Terminal,
                    "Terminalde güncelle",
                    Some(Message::OpenBuildHelper),
                ),
            ),
        };

        let kind = match source {
            UpdateSource::Packages(kind) => kind,
            // Built packages are installed like all others.
            UpdateSource::UserRepository => PackageManagerKind::Pacman,
        };
        let known = |update: &Update| self.applications.get(&(kind, update.package.name.clone()));
        let (applications, parts): (Vec<&Update>, Vec<&Update>) =
            updates.iter().partition(|update| known(update).is_some());
        let is_expanded = self.expanded.contains(&source) || parts.len() <= PREVIEW_COUNT + 2;
        let visible_parts = if is_expanded { parts.len() } else { PREVIEW_COUNT };
        let application_rows = applications.iter().map(|update| {
            let (name, path) =
                known(update).map(|(name, path)| (name.as_str(), path.as_deref())).unwrap_or_default();
            update_row(update, name, program_icon(path, 24.0))
        });
        let part_rows = parts[..visible_parts].iter().map(|update| {
            let name = update.package.title.as_ref().unwrap_or(&update.package.name);
            update_row(
                update,
                name,
                container(icon(Icon::Package, 16.0, Tint::Muted)).center_x(24).center_y(24).into(),
            )
        });
        let more = (!is_expanded).then(|| {
            command_button(
                ButtonKind::Quiet,
                Icon::ChevronDown,
                "Kalan sistem parçalarını göster",
                Some(Message::ShowAll(source)),
            )
        });
        let summary = match bytes {
            0 => format!("{} güncelleme", updates.len()),
            _ => format!("{} güncelleme · {}", updates.len(), format::bytes(bytes)),
        };
        card(
            column![
                row![
                    column![
                        row![section_title(title), badge(summary)].spacing(10).align_y(Center),
                        text(explanation).size(theme::TEXT_SMALL).style(theme::secondary),
                    ]
                    .spacing(4)
                    .width(Fill),
                    action,
                ]
                .spacing(16)
                .align_y(Center),
                separated(application_rows.chain(part_rows)),
                more,
            ]
            .spacing(12),
        )
        .into()
    }

    fn configuration_card<'a>(&'a self, files: &'a [PathBuf]) -> Option<Element<'a, Message>> {
        if files.is_empty() {
            return None;
        }
        let rows = files.iter().map(|path| {
            let folder = path.parent().map(PathBuf::from).unwrap_or_default();
            row![
                text(path.display().to_string()).size(theme::TEXT_NORMAL).width(Fill),
                icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(folder))),
            ]
            .align_y(Center)
            .into()
        });
        Some(
            card(
                column![
                    section_title("Bekleyen ayar dosyaları"),
                    text(
                        "Güncelleme yeni bir ayar dosyası getirmiş ama senin değiştirdiğin dosyanın üzerine \
                         yazmamış. Yenisi yanında duruyor; farklarına bakıp hangisini istediğine karar verebilirsin."
                    )
                    .size(theme::TEXT_SMALL)
                    .style(theme::secondary),
                    separated(rows),
                ]
                .spacing(10),
            )
            .into(),
        )
    }

    fn snapshots_view(&self) -> Element<'_, Message> {
        if !snapshots::is_available() {
            return empty_state(
                Icon::History,
                "Geri dönüş noktaları için snapper ve Btrfs gerekiyor; bu sistemde ayarlı değil.",
            );
        }
        let explanation = if snapshots::is_in_boot_menu() {
            "Sistem bozulursa bilgisayarı yeniden başlat, açılış menüsünde geri dönüş noktalarından birini seç. \
             Kişisel dosyaların bundan etkilenmez."
        } else {
            "Noktalar kaydediliyor ama açılış menüsünde görünmüyor. Geri dönmek için snapper komutu gerekir."
        };
        let automatic = snapshots::is_made_by_package_manager().then(|| {
            hint(
                Icon::Check,
                Tint::Good,
                "Her kurulum, kaldırma ve güncellemeden önce ve sonra kendiliğinden bir nokta alınıyor.",
            )
        });
        let running = snapshots::is_running_from_snapshot().then(|| {
            let make_permanent = snapshots::can_make_permanent().then(|| {
                command_button(
                    ButtonKind::Primary,
                    Icon::History,
                    "Bu hali kalıcı yap",
                    Some(Message::MakePermanent),
                )
            });
            row![
                hint(
                    Icon::Warning,
                    Tint::Warning,
                    "Şu anda bir geri dönüş noktasındasın; değişiklikler kalıcı olmaz."
                ),
                make_permanent,
            ]
            .spacing(12)
            .align_y(Center)
        });
        let creation = row![
            text_input("Açıklama, örneğin “oyun kurmadan önce”", &self.description)
                .on_input(Message::Describe)
                .on_submit(Message::CreateSnapshot)
                .size(theme::TEXT_NORMAL)
                .padding([9, 12])
                .style(theme::input),
            command_button(
                ButtonKind::Primary,
                Icon::Plus,
                "Yeni nokta oluştur",
                (!self.description.trim().is_empty()).then_some(Message::CreateSnapshot),
            ),
        ]
        .spacing(10)
        .align_y(Center);

        let list: Element<'_, Message> = match &self.snapshots {
            None => container(
                column![
                    text("Listeyi görmek için sistem parolası gerekiyor.")
                        .size(theme::TEXT_NORMAL)
                        .style(theme::secondary),
                    command_button(
                        ButtonKind::Secondary,
                        Icon::Eye,
                        "Noktaları göster",
                        Some(Message::ShowSnapshots)
                    ),
                ]
                .spacing(14)
                .align_x(Center),
            )
            .center(Fill)
            .into(),
            Some(Load::Pending) => loading_state("Geri dönüş noktaları okunuyor…"),
            Some(Load::Failed(reason)) => empty_state(Icon::Warning, reason.as_str()),
            Some(Load::Ready(list)) if list.is_empty() => empty_state(Icon::History, "Henüz bir nokta yok."),
            Some(Load::Ready(list)) => scrollable(
                separated(list.iter().map(|entry| self.snapshot_row(entry)))
                    .padding(iced::Padding::ZERO.right(14)),
            )
            .style(theme::scrollable_style)
            .height(Fill)
            .into(),
        };
        let count = self.marked_snapshots.len();
        let bar = (count > 0).then(|| {
            action_bar(
                format!("{count} nokta seçili"),
                vec![
                    command_button(ButtonKind::Danger, Icon::Trash, "Sil", Some(Message::AskDeleteSnapshots))
                        .into(),
                ],
            )
        });
        column![
            card(
                column![hint(Icon::Information, Tint::Accent, explanation), automatic, running, creation]
                    .spacing(12)
            ),
            container(list).style(theme::card).padding(6).width(Fill).height(Fill),
            bar,
        ]
        .spacing(16)
        .into()
    }

    fn snapshot_row<'a>(&'a self, snapshot: &'a Snapshot) -> Element<'a, Message> {
        let number = snapshot.number;
        let kind = match snapshot.kind {
            SnapshotKind::Before => Some(badge("Önce")),
            SnapshotKind::After => Some(badge("Sonra")),
            SnapshotKind::Single => None,
        };
        let description =
            if snapshot.description.is_empty() { "Açıklama yok" } else { snapshot.description.as_str() };
        row![
            checkbox(self.marked_snapshots.contains(&number))
                .size(18)
                .on_toggle(move |is_marked| Message::MarkSnapshot(number, is_marked))
                .style(theme::checkbox_style),
            text(number.to_string()).size(theme::TEXT_NORMAL).style(theme::muted).width(48),
            clipped(text(description).size(theme::TEXT_NORMAL), Fill),
            kind,
            (!snapshot.is_temporary).then(|| badge("Kendiliğinden silinmez")),
            text(&snapshot.date).size(theme::TEXT_SMALL).style(theme::secondary),
            text(snapshot.used_bytes.map(format::bytes).unwrap_or_default())
                .size(theme::TEXT_NORMAL)
                .width(80)
                .align_x(Right),
        ]
        .spacing(14)
        .padding([10, 12])
        .align_y(Center)
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let cancel = small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into();
        Some(match self.question? {
            Question::Install(kind) => {
                let report = self.report.as_ref()?;
                let updates: Vec<&Update> = report
                    .updates
                    .iter()
                    .filter(|update| update.source == UpdateSource::Packages(kind))
                    .collect();
                let bytes: u64 = updates.iter().filter_map(|update| update.package.download_bytes).sum();
                let restart = updates
                    .iter()
                    .any(|update| updates::takes_effect_after_restart(&update.package.name))
                    .then(|| {
                        hint(
                            Icon::Information,
                            Tint::Accent,
                            "Sistemin temel parçaları da yenileniyor. Bitince bilgisayarı yeniden başlat.",
                        )
                    });
                let snapshot = if snapshots::is_available() {
                    hint(
                        Icon::Check,
                        Tint::Good,
                        "Önce bir geri dönüş noktası alınır; sorun çıkarsa geri dönebilirsin.",
                    )
                } else {
                    hint(Icon::Warning, Tint::Warning, "Bu sistemde geri dönüş noktası alınamıyor.")
                };
                dialog(
                    format!("{} paket güncellensin mi?", updates.len()),
                    column![
                        text(format!("{} indirilecek.", format::bytes(bytes))).size(theme::TEXT_NORMAL),
                        snapshot,
                        restart,
                        hint(Icon::Information, Tint::Muted, "Kurulum sürerken bilgisayarı kapatma.",),
                    ],
                    vec![
                        cancel,
                        small_button(ButtonKind::Primary, "Güncelle", Some(Message::Install(kind))).into(),
                    ],
                )
            }
            Question::DeleteSnapshots => dialog(
                format!("{} geri dönüş noktası silinsin mi?", self.marked_snapshots.len()),
                column![hint(
                    Icon::Warning,
                    Tint::Warning,
                    "Silinen noktalara bir daha dönemezsin. Kişisel dosyaların etkilenmez.",
                )],
                vec![cancel, small_button(ButtonKind::Danger, "Sil", Some(Message::DeleteSnapshots)).into()],
            ),
        })
    }
}

fn update_row<'a>(update: &'a Update, name: &'a str, symbol: Element<'a, Message>) -> Element<'a, Message> {
    let package = &update.package;
    let versions = match package.installed_version.as_str() {
        // Several parts of Flatpak have the same title; the full name tells them apart.
        "" if package.new_version.is_empty() => package.name.clone(),
        "" => package.new_version.clone(),
        installed => format!("{installed}  →  {}", package.new_version),
    };
    let restart = updates::takes_effect_after_restart(&package.name).then(|| badge("Yeniden başlatma ister"));
    row![
        symbol,
        clipped(text(name).size(theme::TEXT_NORMAL), 260),
        clipped(text(versions).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
        restart,
        text(package.download_bytes.map(format::bytes).unwrap_or_default())
            .size(theme::TEXT_NORMAL)
            .width(80)
            .align_x(Right),
    ]
    .spacing(12)
    .height(40)
    .align_y(Center)
    .into()
}

fn installation_view(installation: &Installation) -> Element<'_, Message> {
    let status = match &installation.result {
        None => hint(
            Icon::Download,
            Tint::Accent,
            "Kuruluyor. Parola penceresi açılırsa onaylaman gerekir. Bilgisayarı kapatma.",
        ),
        Some(Err(error)) => hint(Icon::Warning, Tint::Critical, format::error(error)),
        Some(Ok(())) => hint(Icon::Check, Tint::Good, "Bitti."),
    };
    let close = installation.result.is_some().then(|| {
        row![space::horizontal(), small_button(ButtonKind::Secondary, "Kapat", Some(Message::HideOutput))]
    });
    column![status, output_log(installation.lines.as_slice()), close].spacing(14).height(Fill).into()
}
