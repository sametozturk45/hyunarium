//! Installed software: starting, hiding, editing, uninstalling and its leftover data.

mod dialogs;
mod view;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use hyunarium_system::applications::{Catalog, MenuState, Origin, Software};
use hyunarium_system::icons::IconFinder;
use hyunarium_system::leftovers::{self, KnownNames, Leftover};
use hyunarium_system::packages::PackageManagerKind;
use hyunarium_system::shortcuts::{self, Shortcut};
use hyunarium_system::{Environment, Result, autostart, launcher, packages, trash};
use iced::Task;

use crate::pages::{Effect, LANGUAGE, Load, Notice, in_background, matches_search};
use crate::widgets::ScrollPosition;

const LIST_ID: &str = "software";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    Visible,
    Hidden,
    /// Installed on request, but without a menu entry: mostly command line tools.
    Tools,
    Dependencies,
}

impl Filter {
    const ALL: [Self; 4] = [Self::Visible, Self::Hidden, Self::Tools, Self::Dependencies];

    fn accepts(self, software: &Software) -> bool {
        match self {
            // Games count as applications even when Steam made no menu entry for them.
            Self::Visible => software.menu_state == MenuState::Visible || is_steam_without_entry(software),
            Self::Hidden => software.menu_state == MenuState::Hidden,
            Self::Tools => {
                software.menu_state == MenuState::Missing
                    && software.is_explicit
                    && !is_steam_without_entry(software)
            }
            Self::Dependencies => software.menu_state == MenuState::Missing && !software.is_explicit,
        }
    }
}

fn is_steam_without_entry(software: &Software) -> bool {
    matches!(software.origin, Origin::Steam { .. }) && software.menu_state == MenuState::Missing
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Name,
    Size,
    Newest,
}

impl std::fmt::Display for SortOrder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Name => "Ada göre",
            Self::Size => "Boyuta göre",
            Self::Newest => "En yeniler",
        })
    }
}

/// A category as shown in the shortcut form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category(pub String);

impl std::fmt::Display for Category {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(crate::format::category(&self.0))
    }
}

#[derive(Debug, Clone)]
pub enum FormField {
    Name(String),
    Command(String),
    Comment(String),
    Icon(String),
    Category(Category),
    Terminal(bool),
}

#[derive(Debug, Clone)]
pub enum Message {
    Loaded(Arc<LoadedCatalog>),
    Search(String),
    SelectFilter(Filter),
    SelectOrder(SortOrder),
    Scrolled(ScrollPosition),
    Select(String),
    LeftoversFound {
        key: String,
        leftovers: Vec<Leftover>,
    },
    ToggleLeftover(PathBuf, bool),
    ToggleAllLeftovers(bool),
    TrashLeftovers,
    Trashed {
        bytes: u64,
        result: Result<()>,
    },
    OpenFolder(PathBuf),

    Launch,
    SetVisible(bool),
    AddToAutostart,

    /// Marks software for doing something with several at once.
    Mark(String, bool),
    MarkAll(bool),
    HideMarked,
    ShowMarked,
    AskUninstallMarked,

    AskUninstall,
    PlanReady {
        keys: Vec<String>,
        plan: Result<Vec<String>>,
    },
    AllLeftoversFound {
        keys: Vec<String>,
        leftovers: Vec<(String, Vec<Leftover>)>,
    },
    Uninstall,
    Uninstalled {
        name: String,
        result: Result<()>,
    },

    NewShortcut,
    EditShortcut,
    ChangeForm(FormField),
    PickProgram,
    ProgramPicked(Option<String>),
    SaveShortcut,
    CloseDialog,
}

#[derive(Debug)]
pub struct LoadedCatalog {
    pub catalog: Arc<Catalog>,
    pub icons: IconFinder,
    known_names: KnownNames,
}

enum Dialog {
    Uninstall {
        targets: Vec<Software>,
        plan: Load<Vec<String>>,
        /// Data of the targets, by name of the software.
        leftovers: Load<Vec<(String, Vec<Leftover>)>>,
    },
    Shortcut {
        form: Shortcut,
        /// The entry that is edited; `None` creates a new one.
        edited: Option<Box<Software>>,
        error: Option<String>,
    },
}

pub struct ApplicationsPage {
    environment: Arc<Environment>,
    loaded: Option<Arc<LoadedCatalog>>,
    filter: Filter,
    order: SortOrder,
    search: String,
    /// Indices into the catalog, filtered and sorted.
    visible: Vec<usize>,
    position: ScrollPosition,
    selected_key: Option<String>,
    /// Data of the selected software in the home directory.
    leftovers: Load<Vec<Leftover>>,
    selected_leftovers: HashSet<PathBuf>,
    /// Keys of the software with a check mark.
    marked: HashSet<String>,
    dialog: Option<Dialog>,
    /// Name of the software that is being removed.
    removing: Option<String>,
    can_pick_file: bool,
}

impl ApplicationsPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            can_pick_file: launcher::can_pick_file(environment),
            environment: Arc::clone(environment),
            loaded: None,
            filter: Filter::Visible,
            order: SortOrder::Name,
            search: String::new(),
            visible: Vec::new(),
            position: ScrollPosition::default(),
            selected_key: None,
            leftovers: Load::Pending,
            selected_leftovers: HashSet::new(),
            marked: HashSet::new(),
            dialog: None,
            removing: None,
        }
    }

    /// Reads the catalog again; the old one stays visible until the new one is ready.
    pub fn enter(&mut self) -> Task<Message> {
        in_background(
            &self.environment,
            |environment| {
                let catalog = Arc::new(Catalog::load(environment, LANGUAGE));
                LoadedCatalog {
                    known_names: KnownNames::collect(environment, &catalog),
                    icons: IconFinder::from_host(environment),
                    catalog,
                }
            },
            |loaded| Message::Loaded(Arc::new(loaded)),
        )
    }

    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Loaded(loaded) => {
                self.loaded = Some(loaded);
                self.refresh_visible();
                let keys: HashSet<&String> = self.software().iter().map(|software| &software.key).collect();
                let marked = self.marked.iter().filter(|key| keys.contains(key)).cloned().collect();
                self.marked = marked;
                if self.selected().is_none() {
                    self.selected_key = None;
                }
            }
            Message::Search(search) => {
                self.search = search;
                self.refresh_visible();
                return self.scroll_to_top().into();
            }
            Message::SelectFilter(filter) => {
                self.filter = filter;
                self.refresh_visible();
                return self.scroll_to_top().into();
            }
            Message::SelectOrder(order) => {
                self.order = order;
                self.refresh_visible();
                return self.scroll_to_top().into();
            }
            Message::Scrolled(position) => self.position = position,
            Message::Select(key) => {
                self.selected_key = Some(key);
                return self.find_leftovers().into();
            }
            Message::LeftoversFound { key, leftovers } => {
                if self.selected_key.as_ref() == Some(&key) {
                    self.leftovers = Load::Ready(leftovers);
                }
            }
            Message::ToggleLeftover(path, is_selected) => {
                if is_selected {
                    self.selected_leftovers.insert(path);
                } else {
                    self.selected_leftovers.remove(&path);
                }
            }
            Message::ToggleAllLeftovers(is_selected) => {
                if let Some(Dialog::Uninstall { leftovers: Load::Ready(leftovers), .. }) = &self.dialog {
                    let all = leftovers.iter().flat_map(|(_, leftovers)| leftovers);
                    let all = all.map(|leftover| leftover.path.clone()).collect();
                    self.selected_leftovers = if is_selected { all } else { HashSet::new() };
                }
            }
            Message::Mark(key, is_marked) => {
                if is_marked {
                    self.marked.insert(key);
                } else {
                    self.marked.remove(&key);
                }
            }
            Message::MarkAll(is_marked) => {
                self.marked = if is_marked {
                    self.visible.iter().map(|index| self.software()[*index].key.clone()).collect()
                } else {
                    HashSet::new()
                };
            }
            Message::HideMarked => return self.set_marked_visible(false),
            Message::ShowMarked => return self.set_marked_visible(true),
            Message::AskUninstallMarked => {
                self.selected_leftovers.clear();
                return self.ask_uninstall(self.marked_software().into_iter().cloned().collect());
            }
            Message::AllLeftoversFound { keys, leftovers: found } => {
                if let Some(Dialog::Uninstall { targets, leftovers, .. }) = &mut self.dialog
                    && keys_of(targets) == keys
                {
                    *leftovers = Load::Ready(found);
                }
            }
            Message::TrashLeftovers => {
                let (paths, bytes) = self.leftovers_to_trash();
                return in_background(
                    &self.environment,
                    move |environment| trash_all(environment, &paths),
                    move |result| Message::Trashed { bytes, result },
                )
                .into();
            }
            Message::Trashed { bytes, result } => {
                let success = format!("{} çöp kutusuna taşındı.", crate::format::bytes(bytes));
                return Effect::of(&result, success).with_task(self.find_leftovers());
            }
            Message::OpenFolder(path) => {
                if let Err(error) = launcher::open_folder(&self.environment, &path) {
                    return Effect::failure(&error);
                }
            }
            Message::Launch => {
                if let Some(Software { origin: Origin::Steam { application_id }, name, .. }) = self.selected()
                {
                    let result = launcher::start_steam_game(&self.environment, application_id);
                    return Effect::of(&result, format!("{name} açılıyor."));
                }
                if let Some(entry) = self.selected().and_then(|software| software.entry.as_ref()) {
                    let result = launcher::launch(&self.environment, entry);
                    return Effect::of(&result, format!("{} açılıyor.", entry.name));
                }
            }
            Message::SetVisible(is_visible) => return self.set_visible(is_visible),
            Message::AddToAutostart => {
                if let Some(software) = self.selected() {
                    let result = autostart::add(&self.environment, software);
                    return Effect::of(&result, format!("{} oturumla birlikte başlayacak.", software.name));
                }
            }
            Message::AskUninstall => {
                return self.ask_uninstall(self.selected().cloned().into_iter().collect());
            }
            Message::PlanReady { keys, plan: new_plan } => {
                if let Some(Dialog::Uninstall { targets, plan, .. }) = &mut self.dialog
                    && keys_of(targets) == keys
                {
                    *plan = new_plan.into();
                }
            }
            Message::Uninstall => return self.uninstall(),
            Message::Uninstalled { name, result } => {
                self.removing = None;
                if result.is_ok() {
                    self.marked.clear();
                }
                return Effect::of(&result, format!("{name} kaldırıldı.")).with_task(self.enter());
            }
            Message::NewShortcut => {
                self.dialog = Some(Dialog::Shortcut { form: Shortcut::default(), edited: None, error: None });
            }
            Message::EditShortcut => {
                if let Some(software) = self.selected().cloned() {
                    self.dialog = Some(Dialog::Shortcut {
                        form: Shortcut::from_software(&software),
                        edited: software.entry.is_some().then(|| Box::new(software)),
                        error: None,
                    });
                }
            }
            Message::ChangeForm(field) => {
                if let Some(Dialog::Shortcut { form, error, .. }) = &mut self.dialog {
                    *error = None;
                    match field {
                        FormField::Name(name) => form.name = name,
                        FormField::Command(command) => form.command = command,
                        FormField::Comment(comment) => form.comment = comment,
                        FormField::Icon(icon) => form.icon = icon,
                        FormField::Category(category) => form.category = category.0,
                        FormField::Terminal(runs_in_terminal) => form.runs_in_terminal = runs_in_terminal,
                    }
                }
            }
            Message::PickProgram => {
                return in_background(&self.environment, launcher::pick_file, Message::ProgramPicked).into();
            }
            Message::ProgramPicked(path) => {
                if let (Some(path), Some(Dialog::Shortcut { form, .. })) = (path, &mut self.dialog) {
                    if form.name.is_empty() {
                        let file_name = PathBuf::from(&path).file_stem().unwrap_or_default().to_os_string();
                        form.name = file_name.to_string_lossy().into_owned();
                    }
                    form.command = path;
                }
            }
            Message::SaveShortcut => return self.save_shortcut(),
            Message::CloseDialog => self.close_dialog(),
        }
        Effect::none()
    }

    fn software(&self) -> &[Software] {
        self.loaded.as_ref().map_or(&[], |loaded| &loaded.catalog.software)
    }

    fn marked_software(&self) -> Vec<&Software> {
        self.software().iter().filter(|software| self.marked.contains(&software.key)).collect()
    }

    fn selected(&self) -> Option<&Software> {
        let key = self.selected_key.as_ref()?;
        self.software().iter().find(|software| software.key == *key)
    }

    fn refresh_visible(&mut self) {
        let software = self.software();
        let mut visible: Vec<usize> = (0..software.len())
            .filter(|index| self.filter.accepts(&software[*index]))
            .filter(|index| {
                let software = &software[*index];
                let package_name = software.package().map_or("", |(_, name)| name);
                matches_search(&self.search, &[&software.name, &software.summary, package_name])
            })
            .collect();
        match self.order {
            // The catalog is already sorted by name.
            SortOrder::Name => {}
            SortOrder::Size => {
                visible.sort_by_key(|index| std::cmp::Reverse(software[*index].installed_bytes))
            }
            SortOrder::Newest => {
                visible.sort_by_key(|index| std::cmp::Reverse(software[*index].installed_at))
            }
        }
        self.visible = visible;
    }

    fn scroll_to_top(&mut self) -> Task<Message> {
        self.position = ScrollPosition::default();
        iced::widget::operation::scroll_to(
            iced::widget::Id::new(LIST_ID),
            iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: 0.0 },
        )
    }

    fn find_leftovers(&mut self) -> Task<Message> {
        self.leftovers = Load::Pending;
        self.selected_leftovers.clear();
        let (Some(software), Some(loaded)) = (self.selected().cloned(), self.loaded.clone()) else {
            return Task::none();
        };
        let key = software.key.clone();
        in_background(
            &self.environment,
            move |environment| leftovers::find_for(environment, &software, &loaded.known_names),
            move |leftovers| Message::LeftoversFound { key: key.clone(), leftovers },
        )
    }

    /// Paths and total size of the selected leftovers.
    fn leftovers_to_trash(&self) -> (Vec<PathBuf>, u64) {
        let selected = self
            .leftovers
            .ready()
            .into_iter()
            .flatten()
            .filter(|leftover| self.selected_leftovers.contains(&leftover.path));
        let mut paths = Vec::new();
        let mut bytes = 0;
        for leftover in selected {
            paths.push(leftover.path.clone());
            bytes += leftover.usage.bytes;
        }
        (paths, bytes)
    }

    fn set_visible(&mut self, is_visible: bool) -> Effect<Message> {
        let Some(software) = self.selected() else { return Effect::none() };
        let result = shortcuts::set_visible(&self.environment, software, is_visible);
        let success = if is_visible {
            format!("{} uygulama menüsünde görünecek.", software.name)
        } else {
            format!("{} uygulama menüsünden gizlendi.", software.name)
        };
        Effect::of(&result, success).with_task(self.enter())
    }

    fn set_marked_visible(&mut self, is_visible: bool) -> Effect<Message> {
        let mut changed_count = 0;
        let mut first_error = None;
        let software = self.marked_software();
        for software in software.iter().filter(|software| software.entry.is_some()) {
            let is_done = (software.menu_state == MenuState::Visible) == is_visible;
            if is_done {
                continue;
            }
            match shortcuts::set_visible(&self.environment, software, is_visible) {
                Ok(()) => changed_count += 1,
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        self.marked.clear();
        let effect = match first_error {
            Some(error) => Effect::failure(&error),
            None if is_visible => Effect::success(format!("{changed_count} uygulama menüde görünecek.")),
            None => Effect::success(format!("{changed_count} uygulama menüden gizlendi.")),
        };
        effect.with_task(self.enter())
    }

    /// Opens the dialog and finds out what would be removed and what would stay behind.
    fn ask_uninstall(&mut self, targets: Vec<Software>) -> Effect<Message> {
        if targets.is_empty() {
            return Effect::none();
        }
        // Steam has its own dialog; for a single game there is nothing to add to it.
        if let [Software { origin: Origin::Steam { application_id }, .. }] = targets.as_slice() {
            let result = launcher::open_steam_uninstall(&self.environment, application_id);
            return Effect::of(&result, "Steam kaldırma penceresini açıyor.");
        }

        let packages = packages_of(&targets);
        let plan_task = {
            let packages = packages.clone();
            let keys = keys_of(&targets);
            in_background(
                &self.environment,
                move |environment| {
                    let mut plan = Vec::new();
                    for (manager, names) in &packages {
                        plan.extend(packages::plan_removal(environment, *manager, names)?);
                    }
                    Ok(plan)
                },
                move |plan| Message::PlanReady { keys: keys.clone(), plan },
            )
        };
        let leftovers_task = match self.loaded.clone() {
            Some(loaded) => {
                let keys = keys_of(&targets);
                let targets = targets.clone();
                in_background(
                    &self.environment,
                    move |environment| find_all_leftovers(environment, &targets, &loaded.known_names),
                    move |leftovers| Message::AllLeftoversFound { keys: keys.clone(), leftovers },
                )
            }
            None => Task::none(),
        };
        self.dialog = Some(Dialog::Uninstall { targets, plan: Load::Pending, leftovers: Load::Pending });
        Task::batch([plan_task, leftovers_task]).into()
    }

    fn uninstall(&mut self) -> Effect<Message> {
        let Some(Dialog::Uninstall { targets, leftovers, .. }) = self.dialog.take() else {
            return Effect::none();
        };
        let found = leftovers.ready().into_iter().flatten().flat_map(|(_, leftovers)| leftovers);
        let paths: Vec<PathBuf> = found
            .map(|leftover| leftover.path.clone())
            .filter(|path| self.selected_leftovers.contains(path))
            .collect();
        let name = match targets.as_slice() {
            [software] => software.name.clone(),
            targets => format!("{} uygulama", targets.len()),
        };
        self.removing = Some(name.clone());
        in_background(
            &self.environment,
            move |environment| {
                for (manager, names) in packages_of(&targets) {
                    packages::remove(environment, manager, &names)?;
                }
                for software in &targets {
                    if let Origin::Steam { application_id } = &software.origin {
                        launcher::open_steam_uninstall(environment, application_id)?;
                    } else {
                        // Only after the package is really gone.
                        shortcuts::remove(environment, software)?;
                    }
                }
                trash_all(environment, &paths)
            },
            move |result| Message::Uninstalled { name: name.clone(), result },
        )
        .into()
    }

    fn save_shortcut(&mut self) -> Effect<Message> {
        let Some(Dialog::Shortcut { form, edited, error }) = &mut self.dialog else { return Effect::none() };
        let result = match edited {
            Some(software) => shortcuts::edit(&self.environment, software, form),
            None => shortcuts::create(&self.environment, form).map(|_| ()),
        };
        if let Err(reason) = result {
            // Shown inside the dialog, where the mistake can be corrected.
            *error = Some(crate::format::error(&reason));
            return Effect::none();
        }
        let text = format!("{} uygulama menüsüne kaydedildi.", form.name.trim());
        self.dialog = None;
        Effect { task: self.enter(), notice: Some(Notice { text, is_error: false }) }
    }
}

fn keys_of(software: &[Software]) -> Vec<String> {
    software.iter().map(|software| software.key.clone()).collect()
}

/// Several entries may belong to one package, which is removed once.
fn packages_of(software: &[Software]) -> BTreeMap<PackageManagerKind, Vec<String>> {
    let mut packages: BTreeMap<PackageManagerKind, Vec<String>> = BTreeMap::new();
    for (manager, name) in software.iter().filter_map(Software::package) {
        let names = packages.entry(manager).or_default();
        if !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    packages
}

fn find_all_leftovers(
    environment: &Environment,
    targets: &[Software],
    known_names: &KnownNames,
) -> Vec<(String, Vec<Leftover>)> {
    let mut known_paths = HashSet::new();
    let mut found = Vec::new();
    for software in targets.iter().filter(|software| !matches!(software.origin, Origin::Steam { .. })) {
        let mut leftovers = leftovers::find_for(environment, software, known_names);
        leftovers.retain(|leftover| known_paths.insert(leftover.path.clone()));
        if !leftovers.is_empty() {
            found.push((software.name.clone(), leftovers));
        }
    }
    found
}

/// Moves everything it can and reports the first problem.
fn trash_all(environment: &Environment, paths: &[PathBuf]) -> Result<()> {
    let mut first_error = Ok(());
    for path in paths {
        let result = trash::move_to_trash(environment, path);
        if first_error.is_ok() {
            first_error = result;
        }
    }
    first_error
}
