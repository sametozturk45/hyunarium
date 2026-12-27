//! Wine installations with their games, and the Wine and Proton versions they run with.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hyunarium_system::applications::Catalog;
use hyunarium_system::shortcuts::{self, Shortcut};
use hyunarium_system::wine::{self, PrefixOwner, WineInstallations, WinePrefix, WineRunner};
use hyunarium_system::wine_tools::{self, WineBackup};
use hyunarium_system::{Environment, Result, launcher};
use iced::widget::{Column, checkbox, column, container, row, scrollable, space, text};
use iced::{Center, Element, Fill, Right, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, LANGUAGE, in_background, matches_search};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    action_bar, badge, clipped, command_button, dialog, empty_state, hint, icon_button, loading_state,
    page_header, program_icon, search_field, section_title, segmented, separated, small_button,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Prefixes,
    Runners,
    Backups,
}

#[derive(Debug, Clone)]
pub enum Message {
    Found {
        installations: Arc<WineInstallations>,
        backups: Vec<WineBackup>,
    },
    SelectTab(Tab),
    Search(String),
    Mark(PathBuf, bool),
    ClearMarks,
    OpenFolder(PathBuf),
    /// Starts what is installed in the folder.
    Start(PathBuf),
    /// Starts everything selected, for several clients of one game.
    StartMarked,
    AddToMenu(PathBuf),
    /// Shows what can be done with an installation.
    Manage(PathBuf),
    BackUp(PathBuf),
    Duplicate(PathBuf),
    SetRunner {
        script: PathBuf,
        runner: PathBuf,
    },
    AskRestore(WineBackup),
    Restore(WineBackup),
    ToolFinished {
        success: String,
        result: Result<()>,
    },
    AskTrash,
    Trash,
    CloseDialog,
    Trashed {
        bytes: u64,
        result: Result<()>,
    },
}

enum Question {
    Trash,
    Restore(WineBackup),
    Manage {
        path: PathBuf,
        /// The start script, when its Proton version can be exchanged.
        script: Option<PathBuf>,
    },
}

pub struct WinePage {
    environment: Arc<Environment>,
    installations: Option<Arc<WineInstallations>>,
    tab: Tab,
    search: String,
    marked: HashSet<PathBuf>,
    backups: Vec<WineBackup>,
    question: Option<Question>,
    /// What a tool does right now.
    activity: Option<String>,
}

impl WinePage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            installations: None,
            tab: Tab::Prefixes,
            search: String::new(),
            marked: HashSet::new(),
            backups: Vec::new(),
            question: None,
            activity: None,
        }
    }

    pub fn enter(&mut self) -> Task<Message> {
        in_background(
            &self.environment,
            |environment| {
                let installations = wine::scan(environment, &Catalog::load(environment, LANGUAGE));
                (installations, wine_tools::backups(environment))
            },
            |(installations, backups)| Message::Found { installations: Arc::new(installations), backups },
        )
    }

    /// Whether files are being copied, which should not be interrupted.
    pub fn is_working(&self) -> bool {
        self.activity.is_some()
    }

    pub fn close_dialog(&mut self) {
        self.question = None;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Found { installations, backups } => {
                self.backups = backups;
                self.installations = Some(installations);
                let marked = self.marked_entries().iter().map(|entry| entry.path.clone()).collect();
                self.marked = marked;
            }
            Message::SelectTab(tab) => {
                self.tab = tab;
                self.marked.clear();
            }
            Message::Search(search) => self.search = search,
            Message::Mark(path, true) => {
                self.marked.insert(path);
            }
            Message::Mark(path, false) => {
                self.marked.remove(&path);
            }
            Message::ClearMarks => self.marked.clear(),
            Message::OpenFolder(path) => {
                if let Err(error) = launcher::open_folder(&self.environment, &path) {
                    return Effect::failure(&error);
                }
            }
            Message::Start(path) => {
                if let Some(prefix) = self.prefix(&path) {
                    return self.start(prefix);
                }
            }
            Message::StartMarked => {
                let prefixes = self.startable_marked();
                let count = prefixes.len();
                for prefix in prefixes {
                    if let Err(error) = self.run(prefix) {
                        return Effect::failure(&error);
                    }
                }
                self.marked.clear();
                return Effect::of(&Ok(()), format!("{count} oyun başlatılıyor."));
            }
            Message::Manage(path) => {
                let script = self.prefix(&path).and_then(|prefix| prefix.launch_script.clone());
                let script = script.filter(|script| {
                    std::fs::read_to_string(script)
                        .is_ok_and(|text| wine_tools::script_runner(&text).is_some())
                });
                self.question = Some(Question::Manage { path, script });
            }
            Message::BackUp(path) => {
                let Some(name) = self.prefix(&path).map(format::prefix_name) else { return Effect::none() };
                return self.use_tool(
                    format!("{name} yedekleniyor…"),
                    format!("{name} yedeklendi. Yedekler sekmesinden geri yükleyebilirsin."),
                    move |environment| {
                        wine_tools::back_up(environment, &path, &name, format::now()).map(|_| ())
                    },
                );
            }
            Message::Duplicate(path) => {
                return self.use_tool(
                    "Kopyalanıyor…".to_owned(),
                    "Kopya, aslının yanında oluşturuldu.".to_owned(),
                    move |environment| wine_tools::duplicate(environment, &path).map(|_| ()),
                );
            }
            Message::SetRunner { script, runner } => {
                let name = runner.file_name().unwrap_or_default().to_string_lossy().into_owned();
                return self.use_tool(
                    "Sürüm değiştiriliyor…".to_owned(),
                    format!("Bir sonraki açılışta {name} kullanılacak."),
                    move |environment| wine_tools::set_script_runner(environment, &script, &runner),
                );
            }
            Message::AskRestore(backup) => self.question = Some(Question::Restore(backup)),
            Message::Restore(backup) => {
                return self.use_tool(
                    format!("{} geri yükleniyor…", backup.name),
                    format!("{} geri yüklendi.", backup.name),
                    move |environment| wine_tools::restore(environment, &backup),
                );
            }
            Message::ToolFinished { success, result } => {
                self.activity = None;
                return Effect::of(&result, success).with_task(self.enter());
            }
            Message::AddToMenu(path) => {
                if let Some(prefix) = self.prefix(&path).cloned() {
                    return self.add_to_menu(&prefix);
                }
            }
            Message::AskTrash => self.question = Some(Question::Trash),
            Message::CloseDialog => self.close_dialog(),
            Message::Trash => {
                self.question = None;
                let entries = self.marked_entries();
                let bytes = entries.iter().map(|entry| entry.bytes).sum();
                let paths: Vec<PathBuf> = entries.into_iter().map(|entry| entry.path).collect();
                return in_background(
                    &self.environment,
                    move |environment| {
                        paths.iter().try_for_each(|path| wine::move_to_trash(environment, path))
                    },
                    move |result| Message::Trashed { bytes, result },
                )
                .into();
            }
            Message::Trashed { bytes, result } => {
                let text = format!(
                    "{} çöp kutusuna taşındı. Yer açılması için Temizlik sayfasından çöpü boşalt.",
                    format::bytes(bytes)
                );
                return Effect::of(&result, text).with_task(self.enter());
            }
        }
        Effect::none()
    }

    fn prefix(&self, path: &Path) -> Option<&WinePrefix> {
        self.installations.as_ref()?.prefixes.iter().find(|prefix| prefix.path == *path)
    }

    /// One at a time, as they work on the same files.
    fn use_tool(
        &mut self,
        activity: String,
        success: String,
        work: impl FnOnce(&Environment) -> Result<()> + Send + 'static,
    ) -> Effect<Message> {
        self.question = None;
        if self.is_working() {
            return Effect::none();
        }
        self.activity = Some(activity);
        in_background(&self.environment, work, move |result| Message::ToolFinished {
            success: success.clone(),
            result,
        })
        .into()
    }

    fn startable_marked(&self) -> Vec<&WinePrefix> {
        let prefixes = self.installations.iter().flat_map(|installations| &installations.prefixes);
        prefixes.filter(|prefix| self.marked.contains(&prefix.path) && can_start(prefix)).collect()
    }

    fn start(&self, prefix: &WinePrefix) -> Effect<Message> {
        Effect::of(&self.run(prefix), format!("{} başlatılıyor.", prefix.name))
    }

    fn run(&self, prefix: &WinePrefix) -> Result<()> {
        match (&prefix.owner, &prefix.launch_script) {
            (PrefixOwner::Steam { application_id, .. }, _) => {
                launcher::start_steam_game(&self.environment, application_id)
            }
            (_, Some(script)) => launcher::run_file(&self.environment, script),
            (_, None) => Ok(()),
        }
    }

    fn add_to_menu(&mut self, prefix: &WinePrefix) -> Effect<Message> {
        let Some(script) = &prefix.launch_script else { return Effect::none() };
        let folder_name = prefix.game_folder.as_ref().and_then(|folder| folder.path.file_name());
        let name =
            folder_name.map_or_else(|| prefix.name.clone(), |name| name.to_string_lossy().into_owned());
        let shortcut = Shortcut {
            name: name.clone(),
            command: script.to_string_lossy().into_owned(),
            comment: "Windows oyunu".to_owned(),
            icon: prefix.icon.as_ref().map(|path| path.display().to_string()).unwrap_or_default(),
            category: "Game".to_owned(),
            runs_in_terminal: false,
        };
        let result = shortcuts::create(&self.environment, &shortcut);
        Effect::of(&result, format!("{name} uygulama menüsüne eklendi.")).with_task(self.enter())
    }

    fn marked_entries(&self) -> Vec<MarkedEntry> {
        let Some(installations) = &self.installations else { return Vec::new() };
        let prefixes = installations.prefixes.iter().map(|prefix| MarkedEntry {
            path: prefix.path.clone(),
            name: format::prefix_name(prefix),
            bytes: prefix.bytes,
            users: Vec::new(),
        });
        let runners = installations.runners.iter().map(|runner| MarkedEntry {
            path: runner.path.clone(),
            name: runner.name.clone(),
            bytes: runner.bytes,
            users: user_names(runner),
        });
        prefixes.chain(runners).filter(|entry| self.marked.contains(&entry.path)).collect()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let Some(installations) = &self.installations else {
            return loading_state("Wine kurulumları aranıyor ve ölçülüyor…");
        };
        let summary = format!(
            "{} kurulum ve {} sürüm, oyunlarıyla birlikte {}",
            installations.prefixes.len(),
            installations.runners.len(),
            format::bytes(installations.total_bytes())
        );
        let subtitle = self.activity.clone().unwrap_or(summary);
        let tabs = segmented(
            [
                (Tab::Prefixes, format!("Kurulumlar  {}", installations.prefixes.len())),
                (Tab::Runners, format!("Wine ve Proton sürümleri  {}", installations.runners.len())),
                (Tab::Backups, format!("Yedekler  {}", self.backups.len())),
            ],
            self.tab,
            Message::SelectTab,
        );
        let rows: Vec<Element<'_, Message>> = match self.tab {
            Tab::Prefixes => installations
                .prefixes
                .iter()
                .filter(|prefix| {
                    let path = prefix.path.to_string_lossy();
                    matches_search(&self.search, &[&prefix.name, &path, &prefix.programs.join(" ")])
                })
                .map(|prefix| self.prefix_row(prefix))
                .collect(),
            Tab::Runners => installations
                .runners
                .iter()
                .filter(|runner| matches_search(&self.search, &[&runner.name]))
                .map(|runner| self.runner_row(runner))
                .collect(),
            Tab::Backups => self
                .backups
                .iter()
                .filter(|backup| matches_search(&self.search, &[&backup.name]))
                .map(|backup| self.backup_row(backup))
                .collect(),
        };
        let list: Element<'_, Message> = if rows.is_empty() {
            let explanation = match self.tab {
                Tab::Backups if self.backups.is_empty() => {
                    "Henüz yedek yok. Bir kurulumun ayar düğmesinden yedek alabilirsin."
                }
                _ => "Burada gösterilecek bir şey yok.",
            };
            empty_state(Icon::Search, explanation)
        } else {
            scrollable(separated(rows).padding(iced::Padding::ZERO.right(14)))
                .style(theme::scrollable_style)
                .width(Fill)
                .height(Fill)
                .into()
        };
        let marked = self.marked_entries();
        let bar = (!marked.is_empty()).then(|| {
            let bytes = marked.iter().map(|entry| entry.bytes).sum();
            action_bar(
                format!("{} seçili · {}", marked.len(), format::bytes(bytes)),
                vec![
                    command_button(ButtonKind::Quiet, Icon::Close, "Seçimi bırak", Some(Message::ClearMarks))
                        .into(),
                    command_button(
                        ButtonKind::Secondary,
                        Icon::Play,
                        "Birlikte başlat",
                        (!self.startable_marked().is_empty()).then_some(Message::StartMarked),
                    )
                    .into(),
                    command_button(ButtonKind::Danger, Icon::Trash, "Çöpe taşı", Some(Message::AskTrash))
                        .into(),
                ],
            )
        });
        column![
            page_header(
                "Wine ve Proton",
                subtitle,
                container(search_field("Oyun, program ya da klasör ara", &self.search, Message::Search))
                    .width(280),
            ),
            tabs,
            container(list).style(theme::card).padding(6).width(Fill).height(Fill),
            bar,
        ]
        .spacing(16)
        .padding(28)
        .into()
    }

    fn mark<'a>(&self, path: &'a PathBuf, is_possible: bool) -> Element<'a, Message> {
        checkbox(self.marked.contains(path))
            .size(18)
            .on_toggle_maybe(is_possible.then_some(|is_marked| Message::Mark(path.clone(), is_marked)))
            .style(theme::checkbox_style)
            .into()
    }

    fn home_relative(&self, path: &Path) -> String {
        match path.strip_prefix(&self.environment.home) {
            Ok(relative_path) => format!("~/{}", relative_path.display()),
            Err(_) => path.display().to_string(),
        }
    }

    fn prefix_row<'a>(&'a self, prefix: &'a WinePrefix) -> Element<'a, Message> {
        let symbol: Element<'a, Message> = match &prefix.icon {
            Some(path) => program_icon(Some(path), 36.0),
            None => container(icon(Icon::Wine, 22.0, Tint::Muted)).center_x(36).center_y(36).into(),
        };
        let mut facts: Vec<String> = Vec::new();
        facts.extend(prefix.runner.clone());
        facts.extend(prefix.last_used.map(|time| format!("son kullanım {}", format::date(time))));
        facts.push(self.home_relative(&prefix.path));
        let programs = (!prefix.programs.is_empty()).then(|| {
            clipped(
                text(format!("İçinde: {}", prefix.programs.join(", ")))
                    .size(theme::TEXT_SMALL)
                    .style(theme::secondary),
                Fill,
            )
        });
        let sizes = match &prefix.game_folder {
            Some(folder) => {
                format!("Wine {} + oyun {}", format::bytes(prefix.bytes), format::bytes(folder.bytes))
            }
            None => "Wine klasörü".to_owned(),
        };
        let start = can_start(prefix)
            .then(|| icon_button(Icon::Play, "Başlat", Some(Message::Start(prefix.path.clone()))));
        let add = prefix.launch_script.is_some().then(|| {
            icon_button(Icon::Plus, "Uygulama menüsüne ekle", Some(Message::AddToMenu(prefix.path.clone())))
        });
        let folder = prefix.game_folder.as_ref().map_or(&prefix.path, |folder| &folder.path);
        row![
            self.mark(&prefix.path, true),
            symbol,
            column![
                row![
                    text(format::prefix_name(prefix)).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                    badge(format::prefix_owner(&prefix.owner)),
                ]
                .spacing(10)
                .align_y(Center),
                programs,
                clipped(text(facts.join(" · ")).size(theme::TEXT_SMALL).style(theme::muted), Fill),
            ]
            .spacing(3)
            .width(Fill),
            size_cell(prefix.total_bytes(), sizes),
            row![
                space::horizontal(),
                start,
                add,
                icon_button(
                    Icon::Sliders,
                    "Yedekle, kopyala, sürüm değiştir",
                    (!self.is_working()).then(|| Message::Manage(prefix.path.clone())),
                ),
                icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(folder.clone())))
            ]
            .width(138),
        ]
        .spacing(14)
        .padding([10, 12])
        .align_y(Center)
        .into()
    }

    fn runner_row<'a>(&'a self, runner: &'a WineRunner) -> Element<'a, Message> {
        let usage = if runner.used_by.is_empty() {
            "Bulunan hiçbir kurulum bu sürümü kullanmıyor".to_owned()
        } else {
            format!("Kullanan: {}", user_names(runner).join(", "))
        };
        let steam = runner.is_managed_by_steam.then(|| badge("Steam kütüphanesinden kaldırılır"));
        row![
            self.mark(&runner.path, !runner.is_managed_by_steam),
            container(icon(Icon::Wine, 22.0, Tint::Muted)).center_x(36).center_y(36),
            column![
                row![text(&runner.name).size(theme::TEXT_NORMAL).font(theme::MEDIUM), steam]
                    .spacing(10)
                    .align_y(Center),
                clipped(text(usage).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
                clipped(
                    text(self.home_relative(&runner.path)).size(theme::TEXT_SMALL).style(theme::muted),
                    Fill
                ),
            ]
            .spacing(3)
            .width(Fill),
            text(format::bytes(runner.bytes)).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(runner.path.clone()))),
        ]
        .spacing(14)
        .padding([10, 12])
        .align_y(Center)
        .into()
    }

    fn backup_row<'a>(&'a self, backup: &'a WineBackup) -> Element<'a, Message> {
        let folder = backup.archive.parent().map(Path::to_owned).unwrap_or_default();
        row![
            container(icon(Icon::Archive, 22.0, Tint::Muted)).center_x(36).center_y(36),
            column![
                text(&backup.name).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
                clipped(
                    text(format!(
                        "{} · {}",
                        format::ago(backup.created_at),
                        self.home_relative(&backup.original_path)
                    ))
                    .size(theme::TEXT_SMALL)
                    .style(theme::muted),
                    Fill,
                ),
            ]
            .spacing(3)
            .width(Fill),
            text(format::bytes(backup.bytes)).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(folder))),
            small_button(
                ButtonKind::Secondary,
                "Geri yükle",
                (!self.is_working()).then(|| Message::AskRestore(backup.clone())),
            ),
        ]
        .spacing(14)
        .padding([10, 12])
        .align_y(Center)
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        match self.question.as_ref()? {
            Question::Trash => Some(self.trash_dialog()),
            Question::Restore(backup) => Some(restore_dialog(backup)),
            Question::Manage { path, script } => self.manage_dialog(path, script.as_deref()),
        }
    }

    fn manage_dialog<'a>(&'a self, path: &Path, script: Option<&'a Path>) -> Option<Element<'a, Message>> {
        let prefix = self.prefix(path)?;
        let is_steam = matches!(prefix.owner, PrefixOwner::Steam { .. });
        let back_up = tool_row(
            Icon::Archive,
            "Yedekle",
            "Kayıtlar ve ayarlarla birlikte Wine klasörünü tek dosyada saklar. Dışarıda duran oyun dosyaları \
             girmez.",
            small_button(ButtonKind::Secondary, "Yedekle", Some(Message::BackUp(path.to_owned()))).into(),
        );
        let duplicate = (!is_steam).then(|| {
            tool_row(
                Icon::Copy,
                "Kopyala",
                "Yanına bir kopyasını açar. Kopyayı kullanmak için başlatma betiğinde klasörünü göstermen gerekir.",
                small_button(ButtonKind::Secondary, "Kopyala", Some(Message::Duplicate(path.to_owned()))).into(),
            )
        });
        let runners: Element<'a, Message> = match script {
            Some(script) => {
                let runners = self.installations.iter().flat_map(|installations| &installations.runners);
                let choices = runners.filter(|runner| runner.path.join("proton").is_file()).map(|runner| {
                    let is_current = prefix.runner_path.as_ref() == Some(&runner.path);
                    let message =
                        Message::SetRunner { script: script.to_owned(), runner: runner.path.clone() };
                    let action: Element<'a, Message> = if is_current {
                        badge("Kullanılıyor")
                    } else {
                        small_button(ButtonKind::Quiet, "Bunu kullan", Some(message)).into()
                    };
                    row![text(&runner.name).size(theme::TEXT_NORMAL).width(Fill), action]
                        .height(38)
                        .align_y(Center)
                        .into()
                });
                scrollable(separated(choices).padding(iced::Padding::ZERO.right(14)))
                    .style(theme::scrollable_style)
                    .into()
            }
            None => text(if is_steam {
                "Steam oyunlarında sürüm Steam'den değiştirilir: oyunun Özellikler penceresinde Uyumluluk bölümü."
            } else {
                "Bu kurulumun başlatma betiğinde değiştirilebilecek bir Proton sürümü bulunamadı."
            })
            .size(theme::TEXT_SMALL)
            .style(theme::secondary)
            .into(),
        };
        Some(dialog(
            format::prefix_name(prefix),
            column![
                back_up,
                duplicate,
                column![section_title("Proton sürümü"), container(runners).max_height(220)].spacing(8),
            ],
            vec![small_button(ButtonKind::Secondary, "Kapat", Some(Message::CloseDialog)).into()],
        ))
    }

    fn trash_dialog(&self) -> Element<'_, Message> {
        let entries = self.marked_entries();
        let names = entries.iter().map(|entry| {
            row![
                text(entry.name.clone()).size(theme::TEXT_NORMAL).width(Fill),
                text(format::bytes(entry.bytes)).size(theme::TEXT_NORMAL).style(theme::secondary),
            ]
            .into()
        });
        let users: Vec<String> = entries.iter().flat_map(|entry| entry.users.clone()).collect();
        let warning = match self.tab {
            Tab::Prefixes => hint(
                Icon::Warning,
                Tint::Warning,
                "Wine klasörünün içindeki kayıtlı oyunlar, ayarlar ve kurulu Windows programları da gider. \
                 Dışarıda duran oyun dosyalarına dokunulmaz.",
            ),
            Tab::Runners | Tab::Backups if users.is_empty() => hint(
                Icon::Information,
                Tint::Accent,
                "Başlatma betiklerin bu sürümün klasörünü elle yazıyorsa çalışmaz hale gelebilir.",
            ),
            Tab::Runners | Tab::Backups => hint(
                Icon::Warning,
                Tint::Warning,
                format!("Bunlar şu anda bu sürümleri kullanıyor ve açılmayabilir: {}", users.join(", ")),
            ),
        };
        dialog(
            format!("{} öğe çöpe taşınsın mı?", entries.len()),
            column![
                Column::from_iter(names).spacing(8),
                warning,
                hint(Icon::Information, Tint::Muted, "Çöpü boşaltana kadar geri alabilirsin."),
            ],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Danger, "Çöpe taşı", Some(Message::Trash)).into(),
            ],
        )
    }
}

/// Proton itself has an installation too, but there is nothing to start in it.
fn can_start(prefix: &WinePrefix) -> bool {
    let is_steam_game = matches!(prefix.owner, PrefixOwner::Steam { is_installed: true, .. })
        && (prefix.game_folder.is_some() || prefix.is_steam_shortcut());
    is_steam_game || prefix.launch_script.is_some()
}

fn tool_row<'a>(
    symbol: Icon,
    name: &'a str,
    explanation: &'a str,
    action: Element<'a, Message>,
) -> Element<'a, Message> {
    row![
        icon(symbol, 20.0, Tint::Accent),
        column![
            text(name).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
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

fn restore_dialog(backup: &WineBackup) -> Element<'_, Message> {
    dialog(
        format!("{} geri yüklensin mi?", backup.name),
        column![
            text(format!("Yedek tarihi: {}", format::date(backup.created_at)))
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary),
            hint(
                Icon::Information,
                Tint::Accent,
                "Şu anki hali çöp kutusuna taşınır; yedekten sonraki kayıtlar onunla gider. Oyun kapalı olmalı.",
            ),
        ],
        vec![
            small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
            small_button(ButtonKind::Primary, "Geri yükle", Some(Message::Restore(backup.clone()))).into(),
        ],
    )
}

fn user_names(runner: &WineRunner) -> Vec<String> {
    runner.used_by.iter().map(|name| format::steam_name(name)).collect()
}

struct MarkedEntry {
    path: PathBuf,
    name: String,
    bytes: u64,
    /// Installations that need it.
    users: Vec<String>,
}

fn size_cell<'a>(bytes: u64, explanation: String) -> Element<'a, Message> {
    column![
        text(format::bytes(bytes)).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
        text(explanation).size(theme::TEXT_SMALL).style(theme::muted),
    ]
    .spacing(3)
    .align_x(Right)
    .into()
}
