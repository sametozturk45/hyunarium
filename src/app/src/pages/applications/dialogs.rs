//! Uninstall confirmation and the shortcut form.

use hyunarium_system::applications::{Origin, Software};
use hyunarium_system::leftovers::Leftover;
use hyunarium_system::shortcuts::{CATEGORIES, Shortcut};
use iced::widget::{Column, checkbox, column, pick_list, row, text, text_input};
use iced::{Element, Fill};

use super::{ApplicationsPage, Category, Dialog, FormField, Message};
use crate::icon::Icon;
use crate::pages::Load;
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{command_button, dialog, hint, labeled_toggle, section_title, small_button};

impl ApplicationsPage {
    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        self.dialog.as_ref().map(|dialog| match dialog {
            Dialog::Uninstall { targets, plan, leftovers } => self.uninstall_dialog(targets, plan, leftovers),
            Dialog::Shortcut { form, edited, error } => {
                self.shortcut_dialog(form, edited.is_some(), error.as_deref())
            }
        })
    }

    fn uninstall_dialog<'a>(
        &'a self,
        targets: &'a [Software],
        plan: &'a Load<Vec<String>>,
        leftovers: &'a Load<Vec<(String, Vec<Leftover>)>>,
    ) -> Element<'a, Message> {
        let paragraph = |content: String| {
            text(content)
                .size(theme::TEXT_NORMAL)
                .style(theme::secondary)
                .wrapping(text::Wrapping::WordOrGlyph)
        };
        let names = (targets.len() > 1).then(|| {
            let names: Vec<&str> = targets.iter().map(|software| software.name.as_str()).collect();
            paragraph(names.join(", "))
        });
        let shortcut_count = targets.iter().filter(|software| software.origin == Origin::Local).count();
        let is_only_shortcuts = shortcut_count == targets.len();
        let shortcuts = (shortcut_count > 0).then(|| {
            hint(
                Icon::Information,
                Tint::Accent,
                if is_only_shortcuts {
                    "Yalnızca menüdeki kayıt silinir ve çöp kutusuna gider. Programın kendisi yerinde kalır."
                        .to_owned()
                } else {
                    format!(
                        "{shortcut_count} tanesi yalnızca kısayol: menü kaydı silinir, program yerinde kalır."
                    )
                },
            )
        });
        let game_count =
            targets.iter().filter(|software| matches!(software.origin, Origin::Steam { .. })).count();
        let games = (game_count > 0).then(|| {
            hint(
                Icon::Information,
                Tint::Accent,
                format!("{game_count} Steam oyunu için Steam kendi kaldırma penceresini açacak."),
            )
        });
        let packages: Option<Element<'a, Message>> = match plan {
            Load::Pending => Some(text("Neyin kaldırılacağı hesaplanıyor…").size(theme::TEXT_NORMAL).into()),
            Load::Failed(reason) => Some(hint(Icon::Warning, Tint::Critical, reason)),
            Load::Ready(packages) if packages.is_empty() => None,
            Load::Ready(packages) => Some(
                column![
                    text(format!("Kaldırılacak {} paket:", packages.len())).size(theme::TEXT_NORMAL),
                    paragraph(packages.join(", ")),
                ]
                .spacing(6)
                .into(),
            ),
        };
        let leftovers = match leftovers {
            Load::Ready(leftovers) if !leftovers.is_empty() => Some(self.leftover_choice(leftovers)),
            Load::Pending => Some(
                text("Ayar ve veri klasörleri aranıyor…").size(theme::TEXT_SMALL).style(theme::muted).into(),
            ),
            Load::Ready(_) | Load::Failed(_) => None,
        };

        let title = match (targets, is_only_shortcuts) {
            ([software], true) => format!("{} kısayolu silinsin mi?", software.name),
            ([software], false) => format!("{} kaldırılsın mı?", software.name),
            (_, true) => format!("{} kısayol silinsin mi?", targets.len()),
            (_, false) => format!("{} uygulama kaldırılsın mı?", targets.len()),
        };
        let confirm_label = if is_only_shortcuts { "Kısayolu sil" } else { "Kaldır" };
        dialog(
            title,
            column![names, packages, shortcuts, games, leftovers],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Danger, confirm_label, plan.ready().map(|_| Message::Uninstall))
                    .into(),
            ],
        )
    }

    fn leftover_choice<'a>(&'a self, leftovers: &'a [(String, Vec<Leftover>)]) -> Element<'a, Message> {
        let all: Vec<&Leftover> = leftovers.iter().flat_map(|(_, leftovers)| leftovers).collect();
        let is_all_selected = all.iter().all(|leftover| self.selected_leftovers.contains(&leftover.path));
        let bytes = all.iter().map(|leftover| leftover.usage.bytes).sum();
        let lists = leftovers.iter().map(|(name, list)| {
            // A single application is already named in the title.
            let name = (leftovers.len() > 1).then(|| text(name).size(theme::TEXT_NORMAL).font(theme::MEDIUM));
            column![name, self.leftover_list(list)].spacing(8).into()
        });
        column![
            section_title("Bunlar da çöpe taşınsın mı?"),
            text("Seçmezsen yerinde kalır. Uygulamayı yeniden kurarsan ayarların durur.")
                .size(theme::TEXT_SMALL)
                .style(theme::secondary),
            checkbox(is_all_selected)
                .label(format!("Hepsini seç ({})", crate::format::bytes(bytes)))
                .size(18)
                .text_size(theme::TEXT_NORMAL)
                .on_toggle(Message::ToggleAllLeftovers)
                .style(theme::checkbox_style),
            Column::from_iter(lists).spacing(14),
        ]
        .spacing(10)
        .into()
    }

    fn shortcut_dialog<'a>(
        &'a self,
        form: &'a Shortcut,
        is_edit: bool,
        error: Option<&'a str>,
    ) -> Element<'a, Message> {
        let field = |label: &'a str,
                     placeholder: &'a str,
                     value: &'a str,
                     to_field: fn(String) -> FormField| {
            let input = text_input(placeholder, value)
                .on_input(move |value| Message::ChangeForm(to_field(value)))
                .on_submit(Message::SaveShortcut)
                .size(theme::TEXT_NORMAL)
                .padding([9, 12])
                .style(theme::input);
            column![text(label).size(theme::TEXT_SMALL).style(theme::secondary), input].spacing(5).width(Fill)
        };
        let pick_button = self
            .can_pick_file
            .then(|| command_button(ButtonKind::Secondary, Icon::Folder, "Seç", Some(Message::PickProgram)));
        let categories: Vec<Category> =
            std::iter::once("").chain(CATEGORIES).map(|category| Category(category.to_owned())).collect();
        let category = pick_list(categories, Some(Category(form.category.clone())), |category| {
            Message::ChangeForm(FormField::Category(category))
        })
        .text_size(theme::TEXT_NORMAL)
        .padding([9, 12])
        .width(Fill)
        .style(theme::pick_list_style)
        .menu_style(theme::menu);

        let body = column![
            field("Ad", "Uygulama menüsünde görünecek ad", &form.name, FormField::Name),
            row![
                field(
                    "Komut ya da program dosyası",
                    "/home/…/Uygulama.AppImage",
                    &form.command,
                    FormField::Command
                ),
                pick_button,
            ]
            .spacing(8)
            .align_y(iced::Bottom),
            field("Açıklama", "İsteğe bağlı", &form.comment, FormField::Comment),
            field("Simge adı ya da resim dosyası", "İsteğe bağlı", &form.icon, FormField::Icon),
            column![text("Kategori").size(theme::TEXT_SMALL).style(theme::secondary), category].spacing(5),
            labeled_toggle("Uçbirimde çalıştır", form.runs_in_terminal, |is_on| {
                Message::ChangeForm(FormField::Terminal(is_on))
            }),
            error.map(|error| hint(Icon::Warning, Tint::Critical, error)),
        ];
        dialog(
            if is_edit { "Kısayolu düzenle" } else { "Menüye kısayol ekle" },
            body,
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Primary, "Kaydet", Some(Message::SaveShortcut)).into(),
            ],
        )
    }
}
