//! Task manager: which programs run, what they use, and ending them.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use hyunarium_system::applications::Catalog;
use hyunarium_system::icons::IconFinder;
use hyunarium_system::processes::{Process, end_processes};
use hyunarium_system::programs::{ProcessNode, ProgramGroup, ProgramKind, ProgramResolver, Usage};
use hyunarium_system::{Environment, Result, launcher};
use iced::widget::{Row, button, column, container, responsive, row, rule, space, text};
use iced::{Center, Element, Fill, Length, Right};

use crate::format;
use crate::history::{History, share};
use crate::icon::{Icon, icon};
use crate::pages::{Effect, in_background, matches_search};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    ScrollPosition, clipped, command_button, dialog, empty_state, hint, labeled_toggle, loading_state,
    page_header, program_icon, search_field, small_button, virtual_list,
};

const ROW_HEIGHT: f32 = 38.0;
const INDENTATION: f32 = 22.0;
const LIST_ID: &str = "processes";
/// Narrower lists leave out the user and the process id, so that names stay readable.
const FULL_WIDTH: f32 = 860.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Name,
    User,
    Processor,
    Memory,
    Graphics,
    Disk,
    Identifier,
}

impl Column {
    const ALL: [Self; 7] =
        [Self::Name, Self::User, Self::Processor, Self::Memory, Self::Graphics, Self::Disk, Self::Identifier];

    fn title(self) -> &'static str {
        match self {
            Self::Name => "Ad",
            Self::User => "Kullanıcı",
            Self::Processor => "İşlemci",
            Self::Memory => "Bellek",
            Self::Graphics => "Ekran kartı",
            Self::Disk => "Disk",
            Self::Identifier => "PID",
        }
    }

    fn width(self) -> Length {
        match self {
            Self::Name => Fill,
            Self::User => 110.into(),
            Self::Processor | Self::Identifier => 84.into(),
            Self::Memory | Self::Disk | Self::Graphics => 100.into(),
        }
    }

    fn is_number(self) -> bool {
        !matches!(self, Self::Name | Self::User)
    }

    fn is_optional(self) -> bool {
        matches!(self, Self::User | Self::Identifier)
    }
}

/// Identifies a line across refreshes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LineKey {
    Program(String),
    /// Process id and start time.
    Process(u32, u64),
}

/// One line of the list: a program or, when it is unfolded, one of its processes.
#[derive(Debug, Clone)]
struct Line {
    key: LineKey,
    depth: usize,
    name: String,
    /// What the program is for, in plain words.
    explanation: Option<&'static str>,
    icon: Option<PathBuf>,
    kind: ProgramKind,
    user: String,
    command: String,
    executable: Option<PathBuf>,
    usage: Usage,
    thread_count: u32,
    /// Process id and start time of everything that ends together with this line.
    members: Vec<(u32, u64)>,
    /// `None` when there is nothing below.
    is_unfolded: Option<bool>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Search(String),
    SortBy(Column),
    ToggleGrouping(bool),
    ToggleOwn(bool),
    Select(LineKey),
    ToggleFold(LineKey),
    FoldAll(bool),
    Scrolled(ScrollPosition),
    OpenLocation,
    /// `true` ends the program immediately.
    AskEnd(bool),
    End(bool),
    CancelEnd,
    Ended {
        name: String,
        result: Result<()>,
    },
}

pub struct ProcessesPage {
    environment: Arc<Environment>,
    /// Missing until the installed applications are known.
    resolver: Option<ProgramResolver>,
    processes: Arc<Vec<Process>>,
    groups: Vec<ProgramGroup>,
    /// The filtered and sorted lines on screen.
    lines: Vec<Line>,
    search: String,
    sort_column: Column,
    is_ascending: bool,
    is_grouped: bool,
    is_own_only: bool,
    unfolded_programs: HashSet<LineKey>,
    /// Processes are unfolded unless the user folds them.
    folded_processes: HashSet<LineKey>,
    selection: Option<LineKey>,
    /// Asks before ending the selected line; `true` for ending it immediately.
    confirmation: Option<bool>,
    position: ScrollPosition,
}

impl ProcessesPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            resolver: None,
            processes: Arc::default(),
            groups: Vec::new(),
            lines: Vec::new(),
            search: String::new(),
            sort_column: Column::Processor,
            is_ascending: false,
            is_grouped: true,
            is_own_only: false,
            unfolded_programs: HashSet::new(),
            folded_processes: HashSet::new(),
            selection: None,
            confirmation: None,
            position: ScrollPosition::default(),
        }
    }

    /// Running programs; empty until the first sample.
    pub fn programs(&self) -> &[ProgramGroup] {
        &self.groups
    }

    /// Names and icons come from the installed applications.
    pub fn set_catalog(&mut self, catalog: Arc<Catalog>, icons: IconFinder) {
        self.resolver = Some(ProgramResolver::new(&self.environment, catalog, icons));
        self.regroup();
    }

    /// The programs that hold the most graphics memory, with its size.
    pub fn largest_graphics_users(&mut self, processes: &[Process]) -> Vec<(String, u64)> {
        const COUNT: usize = 3;
        let Some(resolver) = &mut self.resolver else { return Vec::new() };
        let mut users: Vec<(String, u64)> = resolver
            .group(processes)
            .iter()
            .map(|group| (group.program.name.clone(), group.total.graphics_memory_bytes))
            .filter(|(_, bytes)| *bytes > 0)
            .collect();
        users.sort_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
        users.truncate(COUNT);
        users
    }

    pub fn set_processes(&mut self, processes: Arc<Vec<Process>>) {
        self.processes = processes;
        self.regroup();
    }

    fn regroup(&mut self) {
        let Some(resolver) = &mut self.resolver else { return };
        self.groups = resolver.group(&self.processes);
        self.refresh_lines();
        if self.selected().is_none() {
            self.selection = None;
            self.confirmation = None;
        }
    }

    pub fn close_dialog(&mut self) {
        self.confirmation = None;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Search(search) => {
                self.search = search;
                self.refresh_lines();
            }
            Message::SortBy(column) => {
                // The first click on a number shows the largest values.
                self.is_ascending =
                    if column == self.sort_column { !self.is_ascending } else { !column.is_number() };
                self.sort_column = column;
                self.refresh_lines();
            }
            Message::ToggleGrouping(is_grouped) => {
                self.is_grouped = is_grouped;
                self.selection = None;
                self.refresh_lines();
            }
            Message::ToggleOwn(is_own_only) => {
                self.is_own_only = is_own_only;
                self.refresh_lines();
            }
            Message::Select(key) => {
                self.selection = (self.selection.as_ref() != Some(&key)).then_some(key);
            }
            Message::ToggleFold(key) => {
                let set = match key {
                    LineKey::Program(_) => &mut self.unfolded_programs,
                    LineKey::Process(..) => &mut self.folded_processes,
                };
                if !set.remove(&key) {
                    set.insert(key);
                }
                self.refresh_lines();
            }
            Message::FoldAll(is_folded) => {
                self.folded_processes.clear();
                self.unfolded_programs = if is_folded {
                    HashSet::new()
                } else {
                    self.groups.iter().map(|group| LineKey::Program(group.program.key.clone())).collect()
                };
                self.refresh_lines();
            }
            Message::Scrolled(position) => self.position = position,
            Message::OpenLocation => {
                let folder = self.selected().and_then(|line| line.executable.as_deref()?.parent());
                if let Some(folder) = folder
                    && let Err(error) = launcher::open_folder(&self.environment, folder)
                {
                    return Effect::failure(&error);
                }
            }
            Message::AskEnd(is_forced) => self.confirmation = Some(is_forced),
            Message::CancelEnd => self.confirmation = None,
            Message::End(is_forced) => {
                self.confirmation = None;
                return self.end_selected(is_forced);
            }
            Message::Ended { name, result } => {
                return Effect::of(&result, format!("{name} için kapatma isteği gönderildi."));
            }
        }
        Effect::none()
    }

    fn end_selected(&self, is_forced: bool) -> Effect<Message> {
        let Some(line) = self.selected() else { return Effect::none() };
        let members = line.members.clone();
        let name = line.name.clone();
        in_background(
            &self.environment,
            move |_| end_processes(&members, is_forced),
            move |result| Message::Ended { name: name.clone(), result },
        )
        .into()
    }

    fn selected(&self) -> Option<&Line> {
        let selection = self.selection.as_ref()?;
        self.lines.iter().find(|line| line.key == *selection)
    }

    fn refresh_lines(&mut self) {
        let mut lines = Vec::new();
        if self.is_grouped {
            let mut groups: Vec<&ProgramGroup> = self
                .groups
                .iter()
                .filter(|group| !self.is_own_only || group.roots.iter().any(|node| node.process.is_own))
                .collect();
            groups.sort_by(|left, right| {
                let ordering = self.compare(
                    (&left.program.name, left.user(), &left.total, left.first_id()),
                    (&right.program.name, right.user(), &right.total, right.first_id()),
                );
                ordering.then_with(|| left.program.key.cmp(&right.program.key))
            });
            for group in groups {
                self.add_program(&mut lines, group);
            }
        } else {
            let mut processes: Vec<(&Process, &ProgramGroup)> = self
                .groups
                .iter()
                .flat_map(|group| group.processes().into_iter().map(move |process| (process, group)))
                .filter(|(process, _)| process.is_own || !self.is_own_only)
                .filter(|(process, group)| self.matches(process) || self.matches_program(group))
                .collect();
            processes.sort_by(|(left, _), (right, _)| self.compare_processes(left, right));
            lines.extend(processes.into_iter().map(|(process, group)| Line {
                icon: group.program.icon.clone(),
                ..process_line(process, group.program.kind, 0)
            }));
        }
        self.lines = lines;
    }

    fn matches(&self, process: &Process) -> bool {
        matches_search(&self.search, &[&process.name, &process.command, &process.pid.to_string()])
    }

    fn matches_program(&self, group: &ProgramGroup) -> bool {
        matches_search(&self.search, &[&group.program.name])
    }

    fn add_program(&self, lines: &mut Vec<Line>, group: &ProgramGroup) {
        let is_program_found = self.matches_program(group);
        let processes = group.processes();
        if !is_program_found && !processes.iter().any(|process| self.matches(process)) {
            return;
        }
        let key = LineKey::Program(group.program.key.clone());
        // A search for a single process shows it right away.
        let is_unfolded = self.unfolded_programs.contains(&key) || !is_program_found;
        let first = processes[0];
        let is_single = processes.len() == 1;
        lines.push(Line {
            depth: 0,
            name: group.program.name.clone(),
            explanation: format::process_explanation(&first.name, &first.origin.arguments)
                .filter(|_| group.program.kind == ProgramKind::Background),
            icon: group.program.icon.clone(),
            kind: group.program.kind,
            user: group.user().to_owned(),
            command: first.command.clone(),
            executable: main_executable(&processes),
            usage: group.total,
            thread_count: processes.iter().map(|process| process.thread_count).sum(),
            members: processes.iter().map(|process| (process.pid, process.started_at)).collect(),
            is_unfolded: (!is_single).then_some(is_unfolded),
            key,
        });
        if is_unfolded && !is_single {
            self.add_processes(lines, &group.roots, group.program.kind, 1, is_program_found);
        }
    }

    fn add_processes(
        &self,
        lines: &mut Vec<Line>,
        nodes: &[ProcessNode],
        kind: ProgramKind,
        depth: usize,
        is_program_found: bool,
    ) {
        let mut nodes: Vec<&ProcessNode> = nodes
            .iter()
            .filter(|node| is_program_found || node.processes().iter().any(|process| self.matches(process)))
            .collect();
        nodes.sort_by(|left, right| {
            let ordering = self.compare(
                (&left.process.name, &left.process.user, &left.total, left.process.pid),
                (&right.process.name, &right.process.user, &right.total, right.process.pid),
            );
            ordering.then_with(|| left.process.pid.cmp(&right.process.pid))
        });
        for node in nodes {
            let mut line = process_line(&node.process, kind, depth);
            let is_unfolded = !self.folded_processes.contains(&line.key);
            if !node.children.is_empty() {
                line.is_unfolded = Some(is_unfolded);
                if !is_unfolded {
                    // What is hidden below still has to be visible somewhere.
                    line.usage = node.total;
                }
            }
            lines.push(line);
            if is_unfolded {
                self.add_processes(lines, &node.children, kind, depth + 1, is_program_found);
            }
        }
    }

    fn compare_processes(&self, left: &Process, right: &Process) -> std::cmp::Ordering {
        self.compare(
            (&left.name, &left.user, &Usage::from(left), left.pid),
            (&right.name, &right.user, &Usage::from(right), right.pid),
        )
        .then_with(|| left.pid.cmp(&right.pid))
    }

    /// Compares name, user, usage and process id by the chosen column.
    fn compare(
        &self,
        left: (&str, &str, &Usage, u32),
        right: (&str, &str, &Usage, u32),
    ) -> std::cmp::Ordering {
        let ordering = match self.sort_column {
            Column::Name => left.0.to_lowercase().cmp(&right.0.to_lowercase()),
            Column::User => left.1.cmp(right.1),
            Column::Processor => left.2.cpu.total_cmp(&right.2.cpu),
            Column::Memory => left.2.memory_bytes.cmp(&right.2.memory_bytes),
            Column::Graphics => {
                let key = |usage: &Usage| usage.graphics.unwrap_or(-1.0);
                key(left.2).total_cmp(&key(right.2))
            }
            Column::Disk => {
                let key = |usage: &Usage| usage.disk_rate.unwrap_or(-1.0);
                key(left.2).total_cmp(&key(right.2))
            }
            Column::Identifier => left.3.cmp(&right.3),
        };
        let ordering = if self.is_ascending { ordering } else { ordering.reverse() };
        // Idle programs all use nothing; without a second key they would jump around.
        ordering.then_with(|| right.2.memory_bytes.cmp(&left.2.memory_bytes))
    }

    pub fn view<'a>(&'a self, history: &'a History) -> Element<'a, Message> {
        if self.groups.is_empty() {
            return loading_state("İşlemler okunuyor…");
        }
        let applications =
            self.groups.iter().filter(|group| group.program.kind == ProgramKind::Application).count();
        let subtitle = format!("{applications} uygulama, toplam {} işlem çalışıyor", self.processes.len());
        let is_all_folded = self.unfolded_programs.is_empty();
        let fold_all = self.is_grouped.then(|| {
            small_button(
                ButtonKind::Quiet,
                if is_all_folded { "Tümünü genişlet" } else { "Tümünü daralt" },
                Some(Message::FoldAll(!is_all_folded)),
            )
        });
        let filters = row![
            fold_all,
            space::horizontal(),
            labeled_toggle("Uygulamalara göre grupla", self.is_grouped, Message::ToggleGrouping),
            labeled_toggle("Yalnızca benimkiler", self.is_own_only, Message::ToggleOwn),
        ]
        .spacing(18)
        .align_y(Center);

        let total_memory = history.latest.as_ref().map_or(0, |snapshot| snapshot.memory.total);
        let table = responsive(move |size| {
            let columns: Vec<Column> = Column::ALL
                .into_iter()
                .filter(|column| !column.is_optional() || size.width >= FULL_WIDTH)
                .collect();
            let headers = columns.iter().map(|column| self.column_header(*column));
            let headers =
                container(Row::from_iter(headers).spacing(6)).padding(iced::Padding::new(6.0).right(18));
            let list: Element<'_, Message> = if self.lines.is_empty() {
                empty_state(Icon::Search, "Aramana uyan bir işlem yok.")
            } else {
                virtual_list(
                    LIST_ID,
                    self.lines.len(),
                    ROW_HEIGHT,
                    self.position,
                    Message::Scrolled,
                    move |index| self.line_view(&self.lines[index], &columns, total_memory),
                )
            };
            column![
                headers,
                rule::horizontal(1).style(theme::separator),
                container(list).padding([4, 6]).height(Fill)
            ]
            .into()
        });
        column![
            page_header(
                "Görev Yöneticisi",
                subtitle,
                container(search_field("Ad ya da PID ara", &self.search, Message::Search)).width(280),
            ),
            filters,
            container(column![
                container(table).height(Fill),
                rule::horizontal(1).style(theme::separator),
                self.selection_details(),
            ])
            .style(theme::card)
            .height(Fill),
        ]
        .spacing(18)
        .padding(28)
        .into()
    }

    fn column_header(&self, column: Column) -> Element<'_, Message> {
        let is_active = column == self.sort_column;
        let title = text(column.title()).size(theme::TEXT_SMALL).font(theme::MEDIUM).style(if is_active {
            text::default
        } else {
            theme::muted
        });
        let arrow = is_active.then(|| {
            let symbol = if self.is_ascending { Icon::ArrowUp } else { Icon::ArrowDown };
            icon(symbol, 12.0, Tint::Accent)
        });
        let content = container(row![title, arrow].spacing(4).align_y(Center));
        let content = if column.is_number() { content.align_right(Fill) } else { content.width(Fill) };
        button(content)
            .padding([6, 8])
            .width(column.width())
            .style(theme::button_style(ButtonKind::Quiet))
            .on_press(Message::SortBy(column))
            .into()
    }

    fn line_view<'a>(&self, line: &'a Line, columns: &[Column], total_memory: u64) -> Element<'a, Message> {
        let usage = &line.usage;
        let cells = columns.iter().map(|column| {
            let number = |value: String, load: f32| {
                container(text(value).size(theme::TEXT_NORMAL))
                    .width(column.width())
                    .height(ROW_HEIGHT - 8.0)
                    .align_x(Right)
                    .align_y(Center)
                    .padding([0, 8])
                    .style(theme::load(load))
            };
            match column {
                Column::Name => container(name_cell(line)).width(Fill).clip(true),
                Column::User => {
                    let user = text(&line.user).size(theme::TEXT_NORMAL).style(theme::secondary);
                    container(clipped(user, Fill)).width(column.width()).padding([0, 8])
                }
                Column::Processor => number(format::precise_percent(usage.cpu), usage.cpu),
                Column::Memory => {
                    number(format::bytes(usage.memory_bytes), share(usage.memory_bytes, total_memory))
                }
                Column::Graphics => match usage.graphics {
                    Some(graphics) => number(format::precise_percent(graphics), graphics),
                    None => number("—".to_owned(), 0.0),
                },
                Column::Disk => number(
                    match usage.disk_rate {
                        Some(rate) if rate >= 1.0 => format::rate(rate),
                        Some(_) => "0".to_owned(),
                        None => "—".to_owned(),
                    },
                    0.0,
                ),
                Column::Identifier => number(
                    match line.members.as_slice() {
                        [(pid, _)] => pid.to_string(),
                        _ => String::new(),
                    },
                    0.0,
                ),
            }
            .into()
        });
        let is_selected = self.selection.as_ref() == Some(&line.key);
        button(Row::from_iter(cells).spacing(6).align_y(Center).height(Fill))
            .padding(0)
            .height(ROW_HEIGHT - 2.0)
            .style(theme::row_button(is_selected))
            .on_press_with(|| Message::Select(line.key.clone()))
            .into()
    }

    fn selection_details(&self) -> Element<'_, Message> {
        let selected = self.selected();
        let (title, details) = match selected {
            Some(line) => {
                // Scripts passed as an argument contain line breaks.
                let command = line.command.split_whitespace().take(40).collect::<Vec<_>>().join(" ");
                let mut parts = Vec::new();
                if line.members.len() > 1 {
                    parts.push(format!("{} işlem", line.members.len()));
                }
                parts.push(format!("{} iş parçacığı", line.thread_count));
                if line.usage.graphics_memory_bytes > 0 {
                    let bytes = format::bytes(line.usage.graphics_memory_bytes);
                    parts.push(format!("{bytes} ekran kartı belleği"));
                }
                if !command.is_empty() {
                    parts.push(command);
                }
                (line.name.as_str(), parts.join(" · "))
            }
            None => ("Seçim yok", "Kapatmak istediğin uygulamayı ya da işlemi seç.".to_owned()),
        };
        // Ending parts of the system deserves a question even when it is done politely.
        let is_background = selected.is_some_and(|line| line.kind == ProgramKind::Background);
        let end = if is_background { Message::AskEnd(false) } else { Message::End(false) };
        let has_location = selected.is_some_and(|line| line.executable.is_some());
        container(
            row![
                column![
                    clipped(text(title).size(theme::TEXT_NORMAL).font(theme::MEDIUM), Fill),
                    clipped(text(details).size(theme::TEXT_SMALL).style(theme::secondary), Fill),
                ]
                .spacing(2)
                .width(Fill),
                command_button(
                    ButtonKind::Quiet,
                    Icon::Folder,
                    "Konumu aç",
                    has_location.then_some(Message::OpenLocation)
                ),
                command_button(ButtonKind::Secondary, Icon::Close, "Kapat", selected.map(|_| end)),
                command_button(
                    ButtonKind::Danger,
                    Icon::Power,
                    "Zorla kapat",
                    selected.map(|_| Message::AskEnd(true)),
                ),
            ]
            .spacing(10)
            .align_y(Center),
        )
        .padding([10, 14])
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let is_forced = self.confirmation?;
        let line = self.selected()?;
        let question = match line.members.len() {
            1 => format!("{} kapatılacak.", line.name),
            count => format!("{} ve ona ait toplam {count} işlem kapatılacak.", line.name),
        };
        let unsaved =
            is_forced.then(|| hint(Icon::Warning, Tint::Warning, "Kaydetmediğin değişiklikler kaybolur."));
        let system = (line.kind == ProgramKind::Background).then(|| {
            hint(
                Icon::Warning,
                Tint::Warning,
                "Bu bir arka plan programı. Kapatırsan masaüstünün ya da sistemin bir parçası çalışmayabilir.",
            )
        });
        let (title, label) = if is_forced {
            ("Zorla kapatılsın mı?", "Zorla kapat")
        } else {
            ("Kapatılsın mı?", "Kapat")
        };
        Some(dialog(
            title,
            column![text(question).size(theme::TEXT_NORMAL), system, unsaved],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CancelEnd)).into(),
                small_button(ButtonKind::Danger, label, Some(Message::End(is_forced))).into(),
            ],
        ))
    }
}

/// Values of a group that are not part of the group itself.
trait GroupValues {
    fn user(&self) -> &str;
    fn first_id(&self) -> u32;
}

impl GroupValues for ProgramGroup {
    fn user(&self) -> &str {
        self.roots.first().map_or("", |node| &node.process.user)
    }

    fn first_id(&self) -> u32 {
        self.roots.iter().map(|node| node.process.pid).min().unwrap_or(0)
    }
}

fn process_line(process: &Process, kind: ProgramKind, depth: usize) -> Line {
    Line {
        key: LineKey::Process(process.pid, process.started_at),
        depth,
        name: process.name.clone(),
        explanation: format::process_explanation(&process.name, &process.origin.arguments),
        icon: None,
        kind,
        user: process.user.clone(),
        command: process.command.clone(),
        executable: process.origin.executable.clone(),
        usage: process.into(),
        thread_count: process.thread_count,
        members: vec![(process.pid, process.started_at)],
        is_unfolded: None,
    }
}

/// The program that does the work; the first one is often only a starter.
fn main_executable(processes: &[&Process]) -> Option<PathBuf> {
    processes.iter().max_by_key(|process| process.memory_bytes)?.origin.executable.clone()
}

fn name_cell(line: &Line) -> Element<'_, Message> {
    let fold: Element<'_, Message> = match line.is_unfolded {
        Some(is_unfolded) => {
            let symbol = if is_unfolded { Icon::ChevronDown } else { Icon::ChevronRight };
            button(icon(symbol, 16.0, Tint::Secondary))
                .padding(5)
                .style(theme::button_style(ButtonKind::Quiet))
                .on_press_with(|| Message::ToggleFold(line.key.clone()))
                .into()
        }
        None => space().width(26).into(),
    };
    let symbol: Option<Element<'_, Message>> = match (&line.icon, line.kind) {
        (Some(path), _) => Some(program_icon(Some(path), 22.0)),
        // Below a program the lines need no icon of their own.
        _ if line.depth > 0 => None,
        (None, ProgramKind::Application) => Some(program_icon(None, 22.0)),
        (None, ProgramKind::Background) => {
            Some(container(icon(Icon::Gear, 16.0, Tint::Muted)).center_x(22).into())
        }
    };
    let name = text(&line.name).size(theme::TEXT_NORMAL).wrapping(text::Wrapping::None);
    let explanation = line.explanation.map(|explanation| {
        text(explanation).size(theme::TEXT_SMALL).style(theme::muted).wrapping(text::Wrapping::None)
    });
    row![space().width(line.depth as f32 * INDENTATION), fold, symbol, name, explanation]
        .spacing(8)
        .align_y(Center)
        .into()
}
