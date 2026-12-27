//! A list that only builds the rows on screen. The package list has thousands of rows.

use iced::widget::{Column, container, responsive, scrollable, space};
use iced::{Element, Fill, widget};

use crate::theme;

/// Rows built above and below the visible part, so fast scrolling shows no gaps.
const EXTRA_ROWS: usize = 6;

/// How far a list is scrolled, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ScrollPosition(pub f32);

pub fn virtual_list<'a, Message: 'a>(
    id: &'static str,
    row_count: usize,
    row_height: f32,
    position: ScrollPosition,
    on_scroll: impl Fn(ScrollPosition) -> Message + Clone + 'a,
    build_row: impl Fn(usize) -> Element<'a, Message> + 'a,
) -> Element<'a, Message> {
    responsive(move |size| {
        let on_scroll = on_scroll.clone();
        // The position may be stale after a filter made the list shorter.
        let furthest = (row_count as f32 * row_height - size.height).max(0.0);
        let first_visible = (position.0.min(furthest) / row_height) as usize;
        let visible_count = (size.height / row_height).ceil() as usize + 1;
        let first = first_visible.saturating_sub(EXTRA_ROWS);
        let end = (first_visible + visible_count + EXTRA_ROWS).min(row_count);

        let rows = (first..end)
            .map(|index| container(build_row(index)).height(row_height).center_y(row_height).into());
        let content = Column::new()
            .push(space().height(first as f32 * row_height))
            .extend(rows)
            .push(space().height((row_count - end) as f32 * row_height))
            // Keeps the scrollbar from covering the last column.
            .padding(iced::Padding::ZERO.right(12));
        scrollable(content)
            .id(widget::Id::new(id))
            .on_scroll(move |viewport| on_scroll(ScrollPosition(viewport.absolute_offset().y)))
            .style(theme::scrollable_style)
            .width(Fill)
            .height(Fill)
            .into()
    })
    .into()
}
