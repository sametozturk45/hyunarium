//! Everything Hyunarium knows about the Linux system.
//!
//! This crate never touches the user interface. Parsers are pure functions that take text,
//! so they are tested without the host system; the functions around them do the actual IO.

pub mod alerts;
pub mod applications;
pub mod autostart;
pub mod backup;
pub mod cleanup;
pub mod command;
pub mod containers;
pub mod desktop_entry;
pub mod disk_usage;
pub mod download;
pub mod environment;
pub mod error;
pub mod hardware;
pub mod icons;
pub mod identity;
pub mod launcher;
pub mod leftovers;
pub mod monitor;
pub mod network;
pub mod packages;
pub mod power;
pub mod problems;
pub mod processes;
pub mod programs;
pub mod services;
pub mod settings;
pub mod shortcuts;
pub mod snapshots;
pub mod space;
pub mod steam;
pub mod storage;
pub mod store;
pub mod trash;
pub mod updates;
pub mod wine;
pub mod wine_tools;

pub use environment::Environment;
pub use error::{Error, Refusal, Result};
