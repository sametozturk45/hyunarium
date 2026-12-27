//! The list of software and the details of the selected one.

use hyunarium_system::applications::{MenuState, Origin, Software};
use hyunarium_system::leftovers::Leftover;
use iced::widget::{
    Column, button, checkbox, column, container, pick_list, responsive, row, rule, scrollable, text,
};
use iced::{Center, Element, Fill, Right};

use super::{ApplicationsPage, Filter, LIST_ID, Message, SortOrder};
use crate::format;
use crate::icon::Icon;
use crate::pages::Load;
use crate::theme::{self, ButtonKind};
use crate::widgets::{
    action_bar, badge, clipped, command_button, detail_row, empty_state, icon_button, loading_state,
    page_header, program_icon, search_field, section_title, segmented, virtual_list,
};

const ROW_HEIGHT: f32 = 60.0;
const DETAIL_WIDTH: f32 = 400.0;
/// Below this width the list shows only names, so that they stay readable next to the details.
const COMPACT_WIDTH: f32 = 860.0;
const COMPACT_DETAIL_WIDTH: f32 = 350.0;

impl ApplicationsPage {
    pub fn view(&self) -> Element<'_, Message> {
        if self.loaded.is_none() {
            return loading_state("Kurulu uygulamalar okunuyor…");
        }
        let subtitle = match &self.removing {
            Some(name) => format!("{name} kaldırılıyor…"),
            None => format!("{} uygulama kurulu", self.count(Filter::Visible)),
        };
        let filters = Filter::ALL.map(|filter| {
            let name = match filter {
                Filter::Visible => "Uygulamalar",
                Filter::Hidden => "Menüde gizli",
                Filter::Tools => "Araçlar",
                Filter::Dependencies => "Bağımlılıklar",
            };
            (filter, format!("{name}  {}", self.count(filter)))
        });
        let is_all_marked = !self.visible.is_empty()
            && self.visible.iter().all(|index| self.marked.contains(&self.software()[*index].key));
        let order = pick_list(
            [SortOrder::Name, SortOrder::Size, SortOrder::Newest],
            Some(self.order),
            Message::SelectOrder,
        )
        .text_size(theme::TEXT_NORMAL)
        .padding([8, 12])
        .style(theme::pick_list_style)
        .menu_style(theme::menu);
        let controls = row![
            container(
                checkbox(is_all_marked).size(18).on_toggle(Message::MarkAll).style(theme::checkbox_style)
            )
            .padding(iced::Padding::ZERO.left(16)),
            segmented(filters, self.filter, Message::SelectFilter),
        ]
        .spacing(12)
        .align_y(Center);

        column![
            page_header(
                "Uygulamalar",
                subtitle,
                command_button(
                    ButtonKind::Primary,
                    Icon::Plus,
                    "Kısayol oluştur",
                    Some(Message::NewShortcut)
                ),
            ),
            row![search_field("Uygulama ya da paket ara", &self.search, Message::Search), order]
                .spacing(12)
                .align_y(Center),
            controls,
            responsive(|size| {
                let details = self.selected();
                let is_compact = details.is_some() && size.width < COMPACT_WIDTH;
                let detail_width = if is_compact { COMPACT_DETAIL_WIDTH } else { DETAIL_WIDTH };
                row![self.list(is_compact), details.map(|software| self.details(software, detail_width))]
                    .spacing(16)
                    .into()
            }),
            self.marked_bar(),
        ]
        .spacing(16)
        .padding(28)
        .into()
    }

    fn marked_bar(&self) -> Option<Element<'_, Message>> {
        let marked = self.marked_software();
        if marked.is_empty() {
            return None;
        }
        let bytes: u64 = marked.iter().filter_map(|software| software.installed_bytes).sum();
        // Shortcuts have no size.
        let size = if bytes > 0 { format!(" · {}", format::bytes(bytes)) } else { String::new() };
        let has = |state: MenuState| marked.iter().any(|software| software.menu_state == state);
        let mut commands = vec![
            command_button(ButtonKind::Quiet, Icon::Close, "Seçimi bırak", Some(Message::MarkAll(false)))
                .into(),
        ];
        // Only what makes a difference, so that the bar also fits a small window.
        if has(MenuState::Hidden) {
            commands.push(
                command_button(ButtonKind::Secondary, Icon::Eye, "Menüde göster", Some(Message::ShowMarked))
                    .into(),
            );
        }
        if has(MenuState::Visible) {
            commands.push(
                command_button(
                    ButtonKind::Secondary,
                    Icon::EyeOff,
                    "Menüden gizle",
                    Some(Message::HideMarked),
                )
                .into(),
            );
        }
        commands.push(
            command_button(
                ButtonKind::Danger,
                Icon::Trash,
                "Kaldır",
                self.removing.is_none().then_some(Message::AskUninstallMarked),
            )
            .into(),
        );
        Some(action_bar(format!("{} seçili{size}", marked.len()), commands))
    }

    fn count(&self, filter: Filter) -> usize {
        self.software().iter().filter(|software| filter.accepts(software)).count()
    }

    fn list(&self, is_compact: bool) -> Element<'_, Message> {
        let content = if self.visible.is_empty() {
            let explanation =
                if self.search.is_empty() { "Burada bir şey yok." } else { "Aramana uyan bir şey yok." };
            empty_state(Icon::Search, explanation)
        } else {
            virtual_list(
                LIST_ID,
                self.visible.len(),
                ROW_HEIGHT,
                self.position,
                Message::Scrolled,
                move |index| self.software_row(&self.software()[self.visible[index]], is_compact),
            )
        };
        container(content).padding(6).width(Fill).height(Fill).style(theme::card).into()
    }

    fn software_row<'a>(&'a self, software: &'a Software, is_compact: bool) -> Element<'a, Message> {
        let is_selected = self.selected_key.as_ref() == Some(&software.key);
        let size = software.installed_bytes.map(format::bytes).unwrap_or_default();
        let mark = checkbox(self.marked.contains(&software.key))
            .size(18)
            .on_toggle(|is_marked| Message::Mark(software.key.clone(), is_marked))
            .style(theme::checkbox_style);
        let content = button(
            row![
                program_icon(software.icon.as_deref(), 36.0),
                column![
                    clipped(text(&software.name).size(theme::TEXT_NORMAL).font(theme::MEDIUM), Fill),
                    clipped(
                        text(first_line(&software.summary)).size(theme::TEXT_SMALL).style(theme::secondary),
                        Fill
                    ),
                ]
                .spacing(2)
                .width(Fill),
                (!is_compact).then(|| badge(format::origin(&software.origin))),
                (!is_compact).then(|| {
                    text(size).size(theme::TEXT_NORMAL).style(theme::secondary).width(76).align_x(Right)
                }),
            ]
            .spacing(14)
            .align_y(Center)
            .height(Fill),
        )
        .padding([0, 12])
        .height(ROW_HEIGHT - 4.0)
        .style(theme::row_button(is_selected))
        .on_press_with(|| Message::Select(software.key.clone()));
        row![container(mark).padding(iced::Padding::ZERO.left(10)), content].spacing(6).align_y(Center).into()
    }

    fn details<'a>(&'a self, software: &'a Software, width: f32) -> Element<'a, Message> {
        let summary = (!software.summary.is_empty()).then(|| {
            text(&software.summary)
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary)
                .wrapping(text::Wrapping::WordOrGlyph)
        });
        let content = column![
            row![
                program_icon(software.icon.as_deref(), 56.0),
                column![
                    text(&software.name).size(18).font(theme::BOLD).wrapping(text::Wrapping::WordOrGlyph),
                    badge(format::origin(&software.origin)),
                ]
                .spacing(6)
                .width(Fill),
            ]
            .spacing(14)
            .align_y(Center),
            summary,
            self.action_buttons(software),
            rule::horizontal(1).style(theme::separator),
            information(software),
            rule::horizontal(1).style(theme::separator),
            self.leftover_section(),
        ]
        .spacing(16);
        container(scrollable(container(content).padding(18)).style(theme::scrollable_style).height(Fill))
            .width(width)
            .height(Fill)
            .style(theme::card)
            .into()
    }

    fn action_buttons<'a>(&'a self, software: &'a Software) -> Element<'a, Message> {
        let wide = |button: button::Button<'a, Message>| button.width(Fill);
        let can_start = software.entry.is_some() || matches!(software.origin, Origin::Steam { .. });
        let launch = can_start
            .then(|| wide(command_button(ButtonKind::Primary, Icon::Play, "Aç", Some(Message::Launch))));
        let uninstall_label = if software.origin == Origin::Local { "Kısayolu sil" } else { "Kaldır" };
        let uninstall = wide(command_button(
            ButtonKind::Danger,
            Icon::Trash,
            uninstall_label,
            self.removing.is_none().then_some(Message::AskUninstall),
        ));

        let menu_buttons = match software.menu_state {
            MenuState::Missing => row![wide(command_button(
                ButtonKind::Secondary,
                Icon::Plus,
                "Menüye kısayol ekle",
                Some(Message::EditShortcut),
            ))],
            MenuState::Visible | MenuState::Hidden => {
                let (symbol, label, is_visible) = if software.menu_state == MenuState::Visible {
                    (Icon::EyeOff, "Menüden gizle", false)
                } else {
                    (Icon::Eye, "Menüde göster", true)
                };
                row![
                    wide(command_button(
                        ButtonKind::Secondary,
                        symbol,
                        label,
                        Some(Message::SetVisible(is_visible))
                    )),
                    wide(command_button(
                        ButtonKind::Secondary,
                        Icon::Pencil,
                        "Düzenle",
                        Some(Message::EditShortcut)
                    )),
                ]
            }
        };
        let autostart = software.entry.is_some().then(|| {
            wide(command_button(
                ButtonKind::Secondary,
                Icon::Power,
                "Oturumla birlikte başlat",
                Some(Message::AddToAutostart),
            ))
        });
        column![row![launch, uninstall].spacing(8), menu_buttons.spacing(8), autostart].spacing(8).into()
    }

    fn leftover_section(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = match &self.leftovers {
            Load::Pending => text("Aranıyor…").size(theme::TEXT_NORMAL).style(theme::secondary).into(),
            Load::Failed(reason) => text(reason).size(theme::TEXT_NORMAL).style(theme::critical_text).into(),
            Load::Ready(leftovers) if leftovers.is_empty() => {
                text("Ev klasöründe bu uygulamaya ait bir dosya bulunamadı.")
                    .size(theme::TEXT_NORMAL)
                    .style(theme::secondary)
                    .into()
            }
            Load::Ready(leftovers) => {
                let has_selection = !self.selected_leftovers.is_empty();
                column![
                    self.leftover_list(leftovers),
                    command_button(
                        ButtonKind::Secondary,
                        Icon::Trash,
                        "Seçilenleri çöpe taşı",
                        has_selection.then_some(Message::TrashLeftovers),
                    )
                    .width(Fill),
                ]
                .spacing(12)
                .into()
            }
        };
        column![
            section_title("Ayarları ve verileri"),
            text("Uygulama kaldırılınca ev klasöründe kalan dosyalar.")
                .size(theme::TEXT_SMALL)
                .style(theme::muted),
            content,
        ]
        .spacing(8)
        .into()
    }

    /// Also used by the uninstall dialog; both share the selection.
    pub(super) fn leftover_list<'a>(&'a self, leftovers: &'a [Leftover]) -> Element<'a, Message> {
        let home = &self.environment.home;
        let rows = leftovers.iter().map(|leftover| {
            let path = match leftover.path.strip_prefix(home) {
                Ok(relative_path) => format!("~/{}", relative_path.display()),
                Err(_) => leftover.path.display().to_string(),
            };
            let folder = if leftover.path.is_dir() {
                leftover.path.clone()
            } else {
                leftover.path.parent().unwrap_or(home).to_owned()
            };
            row![
                checkbox(self.selected_leftovers.contains(&leftover.path))
                    .size(18)
                    .on_toggle(|is_selected| Message::ToggleLeftover(leftover.path.clone(), is_selected))
                    .style(theme::checkbox_style),
                column![
                    text(format!(
                        "{} · {}",
                        format::leftover_kind(leftover.kind),
                        format::bytes(leftover.usage.bytes)
                    ))
                    .size(theme::TEXT_NORMAL),
                    text(path)
                        .size(theme::TEXT_SMALL)
                        .style(theme::muted)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(2)
                .width(Fill),
                icon_button(Icon::Folder, "Klasörü aç", Some(Message::OpenFolder(folder))),
            ]
            .spacing(12)
            .align_y(Center)
            .into()
        });
        Column::from_iter(rows).spacing(10).into()
    }
}

fn information(software: &Software) -> Element<'_, Message> {
    let package = software.package().map(|(_, name)| name.to_owned());
    let rows = [
        ("Sürüm", Some(software.version.clone()).filter(|version| !version.is_empty())),
        ("Boyut", software.installed_bytes.map(format::bytes)),
        ("Kurulum tarihi", software.installed_at.map(format::date)),
        ("Paket", package),
        ("Depo", software.repository.clone()),
        ("Komut", software.entry.as_ref().map(|entry| entry.exec.clone())),
        ("Menü kaydı", software.entry.as_ref().map(|entry| entry.path.display().to_string())),
    ];
    let rows = rows.into_iter().filter_map(|(name, value)| Some(detail_row(name, value?)));
    Column::from_iter(rows).spacing(10).into()
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default()
}
