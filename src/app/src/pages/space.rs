//! Shows where the space on a disk went, folder by folder.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use hyunarium_system::space::{self, Folder, Progress};
use hyunarium_system::storage::{self, FileSystem};
use hyunarium_system::{Environment, Result, launcher};
use iced::widget::{Row, button, column, container, progress_bar, row, scrollable, space as gap, text};
use iced::{Center, Element, Fill, Right, Task, Theme, border};

use crate::format;
use crate::history::share;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, in_background};
use crate::theme::{self, ButtonKind, Tint, colors};
use crate::widgets::{
    card, clipped, command_button, dialog, empty_state, hint, icon_button, page, page_header, segmented,
    separated, small_button,
};

const LISTED_COUNT: usize = 200;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Folders,
    LargestFiles,
}

#[derive(Debug, Clone)]
pub enum Message {
    PlacesFound(Vec<FileSystem>),
    Scan(PathBuf),
    Tick,
    Cancel,
    Scanned {
        root: PathBuf,
        result: Result<Arc<Folder>>,
    },
    ShowPlaces,
    SelectTab(Tab),
    Enter(String),
    /// Goes up to the folder at this depth.
    GoTo(usize),
    OpenFolder(PathBuf),
    /// Path below the measured folder, with its size.
    AskTrash(PathBuf, u64),
    Trash,
    Trashed {
        path: PathBuf,
        result: Result<()>,
    },
    CloseDialog,
}

struct Measurement {
    root: PathBuf,
    tree: Folder,
    /// Folders the user went into.
    location: Vec<String>,
    largest_files: Vec<(PathBuf, u64)>,
}

pub struct SpacePage {
    environment: Arc<Environment>,
    places: Vec<FileSystem>,
    running: Option<(PathBuf, Arc<Progress>)>,
    measurement: Option<Measurement>,
    tab: Tab,
    question: Option<(PathBuf, u64)>,
}

impl SpacePage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            places: Vec::new(),
            running: None,
            measurement: None,
            tab: Tab::Folders,
            question: None,
        }
    }

    pub fn enter(&mut self) -> Task<Message> {
        in_background(&self.environment, |_| storage::file_systems(), Message::PlacesFound)
    }

    pub fn close_dialog(&mut self) {
        self.question = None;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::PlacesFound(places) => self.places = places,
            Message::Scan(root) => return self.scan(root).into(),
            Message::Tick => {
                if self.running.is_some() {
                    return self.tick().into();
                }
            }
            Message::Cancel => {
                if let Some((_, progress)) = self.running.take() {
                    progress.is_cancelled.store(true, Ordering::Relaxed);
                }
            }
            Message::Scanned { root, result } => {
                // A cancelled measurement still answers.
                if self.running.as_ref().is_none_or(|(path, _)| *path != root) {
                    return Effect::none();
                }
                self.running = None;
                match result {
                    Ok(tree) => {
                        let tree = Arc::unwrap_or_clone(tree);
                        let largest_files = tree.largest_files(LISTED_COUNT);
                        self.measurement =
                            Some(Measurement { root, tree, location: Vec::new(), largest_files });
                    }
                    Err(error) => return Effect::failure(&error),
                }
            }
            Message::ShowPlaces => self.measurement = None,
            Message::SelectTab(tab) => self.tab = tab,
            Message::Enter(name) => {
                if let Some(measurement) = &mut self.measurement {
                    measurement.location.push(name);
                }
            }
            Message::GoTo(depth) => {
                if let Some(measurement) = &mut self.measurement {
                    measurement.location.truncate(depth);
                }
            }
            Message::OpenFolder(path) => {
                if let Err(error) = launcher::open_folder(&self.environment, &path) {
                    return Effect::failure(&error);
                }
            }
            Message::AskTrash(path, bytes) => self.question = Some((path, bytes)),
            Message::CloseDialog => self.question = None,
            Message::Trash => {
                if let (Some((path, _)), Some(measurement)) = (self.question.take(), &self.measurement) {
                    let full_path = measurement.root.join(&path);
                    return in_background(
                        &self.environment,
                        move |environment| space::move_to_trash(environment, &full_path),
                        move |result| Message::Trashed { path: path.clone(), result },
                    )
                    .into();
                }
            }
            Message::Trashed { path, result } => {
                if let (Ok(()), Some(measurement)) = (&result, &mut self.measurement) {
                    measurement.tree.remove(&path);
                    measurement.largest_files.retain(|(file, _)| !file.starts_with(&path));
                }
                return Effect::of(
                    &result,
                    "Çöp kutusuna taşındı. Yer açılması için Temizlik sayfasından çöpü boşalt.",
                );
            }
        }
        Effect::none()
    }

    fn scan(&mut self, root: PathBuf) -> Task<Message> {
        let progress = Arc::new(Progress::default());
        self.running = Some((root.clone(), Arc::clone(&progress)));
        self.measurement = None;
        self.tab = Tab::Folders;
        let path = root.clone();
        let scan = in_background(
            &self.environment,
            move |_| space::scan(&path, &progress).map(Arc::new),
            move |result| Message::Scanned { root: root.clone(), result },
        );
        Task::batch([scan, self.tick()])
    }

    /// Wakes the interface to show the progress.
    fn tick(&self) -> Task<Message> {
        in_background(&self.environment, |_| std::thread::sleep(PROGRESS_INTERVAL), |()| Message::Tick)
    }

    pub fn view(&self) -> Element<'_, Message> {
        if let Some((root, progress)) = &self.running {
            return progress_view(root, progress);
        }
        match &self.measurement {
            Some(measurement) => self.measurement_view(measurement),
            None => self.places_view(),
        }
    }

    fn places_view(&self) -> Element<'_, Message> {
        let home = &self.environment.home;
        let home_entry = place_row("Ev klasörüm".to_owned(), home.clone(), None);
        let others = self.places.iter().filter(|place| place.mount_point != *home).map(|place| {
            let name = match place.mount_point.to_str() {
                Some("/") => "Sistem diski".to_owned(),
                _ => place.mount_point.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            };
            place_row(name, place.mount_point.clone(), Some(place))
        });
        let explanation = hint(
            Icon::Information,
            Tint::Muted,
            "Btrfs gibi dosya sistemlerinde kopyalar yerini paylaşır ve veriler sıkıştırılır; bu yüzden \
             klasörlerin toplamı diskte kullanılan yerden büyük çıkabilir.",
        );
        page(
            page_header("Disk Analizi", "Yerin nereye gittiğini görmek için bir konum seç", row![]),
            column![card(separated(std::iter::once(home_entry).chain(others))), explanation].spacing(16),
        )
    }

    fn measurement_view<'a>(&'a self, measurement: &'a Measurement) -> Element<'a, Message> {
        let actions = row![
            command_button(ButtonKind::Quiet, Icon::ArrowLeft, "Başka konum", Some(Message::ShowPlaces)),
            command_button(
                ButtonKind::Secondary,
                Icon::Refresh,
                "Yeniden ölç",
                Some(Message::Scan(measurement.root.clone())),
            ),
        ]
        .spacing(10);
        let incomplete = measurement.tree.is_incomplete.then(|| {
            hint(Icon::Information, Tint::Muted, "Bazı klasörlere iznin olmadığı için içleri sayılamadı.")
        });
        let tabs = segmented(
            [(Tab::Folders, "Klasörler".to_owned()), (Tab::LargestFiles, "En büyük dosyalar".to_owned())],
            self.tab,
            Message::SelectTab,
        );
        let (path_bar, rows) = match self.tab {
            Tab::Folders => (Some(breadcrumbs(measurement)), self.folder_rows(measurement)),
            Tab::LargestFiles => {
                let largest = measurement.largest_files.first().map_or(0, |(_, bytes)| *bytes);
                let rows = measurement
                    .largest_files
                    .iter()
                    .map(|(path, bytes)| {
                        // The name says more than the start of a long path.
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        let folder = path.parent().unwrap_or(Path::new("")).display();
                        let name = format!("{name}   ({folder})");
                        self.entry_row(measurement, path.clone(), name, *bytes, share(*bytes, largest), false)
                    })
                    .collect();
                (None, rows)
            }
        };
        let list: Element<'a, Message> = if rows.is_empty() {
            empty_state(Icon::Folder, "Burada gösterilecek büyük bir şey yok.")
        } else {
            scrollable(separated(rows).padding(iced::Padding::ZERO.right(14)))
                .style(theme::scrollable_style)
                .width(Fill)
                .height(Fill)
                .into()
        };
        column![
            page_header(
                "Disk Analizi",
                format!(
                    "{} dosyada {}",
                    format::grouped(measurement.tree.file_count),
                    format::bytes(measurement.tree.bytes)
                ),
                actions,
            ),
            tabs,
            path_bar,
            container(list).style(theme::card).padding(6).width(Fill).height(Fill),
            incomplete,
        ]
        .spacing(14)
        .padding(28)
        .into()
    }

    fn folder_rows<'a>(&'a self, measurement: &'a Measurement) -> Vec<Element<'a, Message>> {
        let Some(folder) = measurement.tree.descend(&measurement.location) else { return Vec::new() };
        let base: PathBuf = measurement.location.iter().collect();
        let mut entries: Vec<(&str, u64, bool)> = folder
            .folders
            .iter()
            .map(|child| (child.name.as_str(), child.bytes, true))
            .chain(folder.files.iter().map(|file| (file.name.as_str(), file.bytes, false)))
            .collect();
        entries.sort_by_key(|(_, bytes, _)| std::cmp::Reverse(*bytes));
        entries
            .into_iter()
            .take(LISTED_COUNT)
            .map(|(name, bytes, is_folder)| {
                self.entry_row(
                    measurement,
                    base.join(name),
                    name.to_owned(),
                    bytes,
                    share(bytes, folder.bytes),
                    is_folder,
                )
            })
            .collect()
    }

    fn entry_row<'a>(
        &self,
        measurement: &Measurement,
        path: PathBuf,
        name: String,
        bytes: u64,
        percent: f32,
        is_folder: bool,
    ) -> Element<'a, Message> {
        let full_path = measurement.root.join(&path);
        let can_trash = space::ensure_removable(&self.environment, &full_path).is_ok();
        let bar = progress_bar(0.0..=100.0, percent).girth(6).style(|theme: &Theme| progress_bar::Style {
            background: colors(theme).raised.into(),
            bar: colors(theme).series[0].into(),
            border: border::rounded(3.0),
        });
        let folder_to_open =
            if is_folder { full_path } else { full_path.parent().map(Path::to_owned).unwrap_or(full_path) };
        let symbol = if is_folder { Icon::Folder } else { Icon::File };
        let content = row![
            icon(symbol, 18.0, if is_folder { Tint::Accent } else { Tint::Muted }),
            clipped(text(name.clone()).size(theme::TEXT_NORMAL), Fill),
            container(bar).width(160),
            text(if self.tab == Tab::Folders { format::precise_percent(percent) } else { String::new() })
                .size(theme::TEXT_SMALL)
                .style(theme::muted)
                .width(48)
                .align_x(Right),
            text(format::bytes(bytes)).size(theme::TEXT_NORMAL).font(theme::MEDIUM).width(80).align_x(Right),
        ]
        .spacing(12)
        .align_y(Center);
        row![
            button(content)
                .padding([9, 10])
                .width(Fill)
                .style(theme::row_button(false))
                .on_press_maybe(is_folder.then_some(Message::Enter(name))),
            icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(folder_to_open))),
            icon_button(
                Icon::Trash,
                if can_trash { "Çöpe taşı" } else { "Bu konum korunuyor" },
                can_trash.then_some(Message::AskTrash(path, bytes)),
            ),
        ]
        .spacing(4)
        .align_y(Center)
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let (path, bytes) = self.question.as_ref()?;
        let full_path = self.measurement.as_ref()?.root.join(path);
        let name = full_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        Some(dialog(
            format!("{name} çöpe taşınsın mı?"),
            column![
                text(format!("{} · {}", full_path.display(), format::bytes(*bytes)))
                    .size(theme::TEXT_NORMAL)
                    .style(theme::secondary)
                    .wrapping(text::Wrapping::WordOrGlyph),
                hint(Icon::Information, Tint::Accent, "Çöpü boşaltana kadar geri alabilirsin."),
            ],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Danger, "Çöpe taşı", Some(Message::Trash)).into(),
            ],
        ))
    }
}

fn place_row<'a>(name: String, path: PathBuf, place: Option<&'a FileSystem>) -> Element<'a, Message> {
    let usage = place.map(|place| {
        text(format!(
            "{} dolu, {} boş",
            format::bytes(place.used_bytes()),
            format::bytes(place.available_bytes)
        ))
        .size(theme::TEXT_NORMAL)
        .style(theme::secondary)
    });
    row![
        icon(if place.is_some() { Icon::Drive } else { Icon::Folder }, 20.0, Tint::Accent),
        column![
            text(name).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            text(path.display().to_string()).size(theme::TEXT_SMALL).style(theme::muted),
        ]
        .spacing(3)
        .width(Fill),
        usage,
        small_button(ButtonKind::Primary, "Ölç", Some(Message::Scan(path))),
    ]
    .spacing(14)
    .padding([12, 4])
    .align_y(Center)
    .into()
}

fn progress_view<'a>(root: &Path, progress: &Progress) -> Element<'a, Message> {
    let files = progress.files.load(Ordering::Relaxed);
    let bytes = progress.bytes.load(Ordering::Relaxed);
    container(
        column![
            icon(Icon::Chart, 32.0, Tint::Accent),
            text(format!("{} ölçülüyor", root.display())).size(theme::TEXT_HEADING).font(theme::BOLD),
            text(format!("{} dosya, {}", format::grouped(files), format::bytes(bytes)))
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary),
            gap().height(4),
            small_button(ButtonKind::Secondary, "Durdur", Some(Message::Cancel)),
        ]
        .spacing(12)
        .align_x(Center),
    )
    .center(Fill)
    .into()
}

fn breadcrumbs(measurement: &Measurement) -> Element<'_, Message> {
    let root = measurement.root.to_string_lossy().into_owned();
    let names = std::iter::once(root).chain(measurement.location.iter().cloned());
    let last = measurement.location.len();
    let parts = names.enumerate().flat_map(|(depth, name)| {
        let arrow = (depth > 0).then(|| icon(Icon::ChevronRight, 14.0, Tint::Muted).into());
        let part = button(text(name).size(theme::TEXT_NORMAL))
            .padding([5, 8])
            .style(theme::row_button(depth == last))
            .on_press(Message::GoTo(depth))
            .into();
        arrow.into_iter().chain(std::iter::once(part))
    });
    Row::from_iter(parts).spacing(2).align_y(Center).wrap().into()
}
