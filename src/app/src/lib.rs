//! The user interface of Hyunarium. All system work happens in `hyunarium_system`.

mod application;
mod background;
pub mod format;
mod history;
mod icon;
mod pages;
mod theme;
mod widgets;

pub use application::run;
