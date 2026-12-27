//! Page structure: headers, cards, dialogs and placeholders.

use iced::widget::{Column, column, container, row, rule, scrollable, space, text};
use iced::{Center, Element, Fill, Length};

use crate::icon::{Icon, icon};
use crate::theme::{self, Tint};

/// Wide windows would tear labels and values apart, so content stops growing here.
const MAXIMUM_CONTENT_WIDTH: f32 = 1500.0;
pub const PAGE_PADDING: f32 = 28.0;

pub fn page_header<'a, Message: 'a>(
    title: &'a str,
    subtitle: impl text::IntoFragment<'a>,
    actions: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    row![
        column![
            text(title).size(theme::TEXT_TITLE).font(theme::BOLD),
            text(subtitle).size(theme::TEXT_NORMAL).style(theme::secondary),
        ]
        .spacing(4)
        .width(Fill),
        actions.into(),
    ]
    .spacing(16)
    .align_y(Center)
    .into()
}

/// A page whose content scrolls as a whole.
pub fn page<'a, Message: 'a>(
    header: impl Into<Element<'a, Message>>,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content = column![header.into(), content.into()].spacing(20).max_width(MAXIMUM_CONTENT_WIDTH);
    scrollable(container(content).padding(PAGE_PADDING).center_x(Fill))
        .style(theme::scrollable_style)
        .width(Fill)
        .height(Fill)
        .into()
}

pub fn card<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content).padding(18).width(Fill).style(theme::card)
}

pub fn section_title<'a, Message: 'a>(title: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(title).size(theme::TEXT_HEADING).font(theme::BOLD).into()
}

/// One line of text that is cut off instead of wrapped.
pub fn clipped<'a, Message: 'a>(content: text::Text<'a>, width: impl Into<Length>) -> Element<'a, Message> {
    container(content.wrapping(text::Wrapping::None)).width(width).clip(true).into()
}

/// Name on the left, value on the right.
pub fn detail_row<'a, Message: 'a>(
    name: impl text::IntoFragment<'a>,
    value: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    row![
        text(name).size(theme::TEXT_NORMAL).style(theme::secondary).width(150),
        text(value).size(theme::TEXT_NORMAL).width(Fill).wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(12)
    .into()
}

/// An explanation with a symbol in front.
pub fn hint<'a, Message: 'a>(
    symbol: Icon,
    tint: Tint,
    content: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    row![
        icon(symbol, 16.0, tint),
        text(content)
            .size(theme::TEXT_NORMAL)
            .style(theme::secondary)
            .width(Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(10)
    .into()
}

pub fn empty_state<'a, Message: 'a>(
    symbol: Icon,
    content: impl text::IntoFragment<'a>,
) -> Element<'a, Message> {
    container(
        column![
            icon(symbol, 32.0, Tint::Muted),
            text(content).size(theme::TEXT_NORMAL).style(theme::secondary).center(),
        ]
        .spacing(14)
        .align_x(Center),
    )
    .padding(40)
    .center(Fill)
    .into()
}

pub fn loading_state<'a, Message: 'a>(content: &'a str) -> Element<'a, Message> {
    container(text(content).size(theme::TEXT_NORMAL).style(theme::secondary)).padding(40).center(Fill).into()
}

/// Content of a dialog window: title, body and a row of buttons at the bottom right.
pub fn dialog<'a, Message: 'a>(
    title: impl text::IntoFragment<'a>,
    body: Column<'a, Message>,
    buttons: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let buttons = std::iter::once(space::horizontal().into()).chain(buttons);
    container(column![
        container(text(title).size(18).font(theme::BOLD)).padding([18, 22]),
        rule::horizontal(1).style(theme::separator),
        scrollable(container(body.spacing(14)).padding([18, 22])).style(theme::scrollable_style).width(Fill),
        rule::horizontal(1).style(theme::separator),
        container(row(buttons).spacing(10)).padding([14, 22]),
    ])
    .width(560)
    .max_height(720)
    .style(theme::dialog)
    .into()
}

/// The newest lines a running program printed.
pub fn output_log<'a, Message: 'a>(lines: &'a [String]) -> Element<'a, Message> {
    let lines = lines.iter().map(|line| {
        text(line)
            .size(theme::TEXT_SMALL)
            .font(iced::Font::MONOSPACE)
            .style(theme::secondary)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into()
    });
    container(
        scrollable(Column::from_iter(lines).spacing(3).width(Fill))
            .anchor_bottom()
            .style(theme::scrollable_style)
            .height(Fill),
    )
    .padding(14)
    .width(Fill)
    .style(theme::card)
    .into()
}

/// Rows below each other with thin lines in between.
pub fn separated<'a, Message: 'a>(
    rows: impl IntoIterator<Item = Element<'a, Message>>,
) -> Column<'a, Message> {
    let mut list = Column::new();
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            list = list.push(rule::horizontal(1).style(theme::separator));
        }
        list = list.push(row);
    }
    list
}

/// Appears below a list while entries are selected: what is selected and what to do with it.
pub fn action_bar<'a, Message: 'a>(
    description: impl text::IntoFragment<'a>,
    actions: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let description = text(description).size(theme::TEXT_NORMAL).font(theme::MEDIUM).width(Fill);
    container(row![description, row(actions).spacing(8).align_y(Center)].spacing(16).align_y(Center))
        .padding([10, 14])
        .width(Fill)
        .style(theme::selection_bar)
        .into()
}
