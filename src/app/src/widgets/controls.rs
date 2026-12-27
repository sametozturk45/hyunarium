//! Buttons, fields and other things to click.

use std::path::Path;

use iced::widget::{
    Button, Row, button, column, container, image, row, svg, text, text_input, toggler, tooltip,
};
use iced::{Center, Element};

use crate::icon::{Icon, icon};
use crate::theme::{self, ButtonKind, Tint};

/// A button with a symbol and a label. Without a message it is disabled.
pub fn command_button<'a, Message: Clone + 'a>(
    kind: ButtonKind,
    symbol: Icon,
    label: &'a str,
    message: Option<Message>,
) -> Button<'a, Message> {
    let tint = match kind {
        ButtonKind::Primary | ButtonKind::Danger => Tint::OnAccent,
        ButtonKind::Secondary => Tint::Text,
        ButtonKind::Quiet => Tint::Secondary,
    };
    button(
        row![icon(symbol, 15.0, tint), text(label).size(theme::TEXT_NORMAL).font(theme::MEDIUM)]
            .spacing(8)
            .align_y(Center),
    )
    .padding([8, 14])
    .style(theme::button_style(kind))
    .on_press_maybe(message)
}

/// A button with only a label.
pub fn small_button<'a, Message: Clone + 'a>(
    kind: ButtonKind,
    label: &'a str,
    message: Option<Message>,
) -> Button<'a, Message> {
    button(text(label).size(theme::TEXT_NORMAL).font(theme::MEDIUM))
        .padding([8, 14])
        .style(theme::button_style(kind))
        .on_press_maybe(message)
}

/// A button with only a symbol; the explanation appears on hover.
pub fn icon_button<'a, Message: Clone + 'a>(
    symbol: Icon,
    explanation: &'a str,
    message: Option<Message>,
) -> Element<'a, Message> {
    tooltip(
        button(icon(symbol, 16.0, Tint::Secondary))
            .padding(8)
            .style(theme::button_style(ButtonKind::Quiet))
            .on_press_maybe(message),
        container(text(explanation).size(theme::TEXT_SMALL)).padding([5, 9]).style(theme::notice),
        tooltip::Position::Bottom,
    )
    .into()
}

pub fn search_field<'a, Message: Clone + 'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
) -> Element<'a, Message> {
    text_input(placeholder, value)
        .on_input(on_input)
        .size(theme::TEXT_NORMAL)
        .padding([9, 12])
        .style(theme::input)
        .into()
}

pub fn labeled_toggle<'a, Message: 'a>(
    label: &'a str,
    is_on: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    toggler(is_on)
        .label(label)
        .text_size(theme::TEXT_NORMAL)
        .size(20)
        .spacing(8)
        .on_toggle(on_toggle)
        .style(theme::toggler_style)
        .into()
}

/// A toggle without a label, for rows that explain it next to it.
pub fn switch<'a, Message: 'a>(
    is_on: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    toggler(is_on).size(22).on_toggle(on_toggle).style(theme::toggler_style).into()
}

/// A few choices next to each other, of which one is active.
pub fn segmented<'a, Choice: PartialEq + Copy, Message: Clone + 'a>(
    choices: impl IntoIterator<Item = (Choice, String)>,
    active: Choice,
    on_select: impl Fn(Choice) -> Message,
) -> Element<'a, Message> {
    let buttons = choices.into_iter().map(|(choice, label)| {
        let is_active = choice == active;
        let font = if is_active { theme::MEDIUM } else { theme::REGULAR };
        button(text(label).size(theme::TEXT_NORMAL).font(font))
            .padding([7, 12])
            .style(theme::row_button(is_active))
            .on_press(on_select(choice))
            .into()
    });
    Row::from_iter(buttons).spacing(4).into()
}

pub fn badge<'a, Message: 'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    container(text(label).size(theme::TEXT_SMALL)).padding([3, 8]).style(theme::badge).into()
}

/// The icon of an application, or a neutral symbol when there is none.
pub fn program_icon<'a, Message: 'a>(path: Option<&Path>, size: f32) -> Element<'a, Message> {
    match path {
        Some(path) if path.extension().is_some_and(|extension| extension == "svg") => {
            svg(svg::Handle::from_path(path)).width(size).height(size).into()
        }
        Some(path) => image(path).width(size).height(size).into(),
        None => container(icon(Icon::Package, size * 0.6, Tint::Muted)).center_x(size).center_y(size).into(),
    }
}

/// A value with its name above it.
pub fn statistic<'a, Message: 'a>(
    name: impl text::IntoFragment<'a>,
    value: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    column![
        text(name).size(theme::TEXT_SMALL).style(theme::secondary),
        text(value).size(17).font(theme::MEDIUM),
    ]
    .spacing(3)
    .into()
}
