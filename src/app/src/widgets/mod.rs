//! Building blocks shared by the pages.

mod chart;
mod controls;
mod layout;
mod meter;
mod virtual_list;

pub use chart::{ChartSeries, fitting_maximum, grid_chart, line_chart, miniature_chart};
pub use controls::{
    badge, command_button, icon_button, labeled_toggle, program_icon, search_field, segmented, small_button,
    statistic, switch,
};
pub use layout::{
    action_bar, card, clipped, detail_row, dialog, empty_state, hint, loading_state, output_log, page,
    page_header, section_title, separated,
};
pub use meter::{Severity, meter};
pub use virtual_list::{ScrollPosition, virtual_list};
