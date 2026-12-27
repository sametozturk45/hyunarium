//! One module per page. A page owns its state and never knows about other pages.

pub mod applications;
pub mod backup;
pub mod cleanup;
pub mod computer;
pub mod containers;
pub mod network;
pub mod overview;
pub mod performance;
pub mod problems;
pub mod processes;
pub mod sensors;
pub mod settings;
pub mod space;
pub mod startup;
pub mod store;
pub mod updates;
pub mod wine;

use std::sync::Arc;

use hyunarium_system::Environment;
use iced::Task;

use crate::format;

/// Language of names read from `.desktop` files.
pub const LANGUAGE: &str = "tr";

/// A short message at the bottom of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub is_error: bool,
}

/// What a page wants to happen after an update.
pub struct Effect<Message> {
    pub task: Task<Message>,
    pub notice: Option<Notice>,
}

impl<Message> Effect<Message> {
    pub fn none() -> Self {
        Task::none().into()
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self { task: Task::none(), notice: Some(Notice { text: text.into(), is_error: false }) }
    }

    pub fn failure(error: &hyunarium_system::Error) -> Self {
        Self { task: Task::none(), notice: Some(Notice { text: format::error(error), is_error: true }) }
    }

    /// Success with the given text, or the error.
    pub fn of<Output>(result: &hyunarium_system::Result<Output>, success: impl Into<String>) -> Self {
        match result {
            Ok(_) => Self::success(success),
            Err(error) => Self::failure(error),
        }
    }

    pub fn with_task(self, task: Task<Message>) -> Self {
        Self { task, ..self }
    }
}

impl<Message> From<Task<Message>> for Effect<Message> {
    fn from(task: Task<Message>) -> Self {
        Self { task, notice: None }
    }
}

/// Data that is loaded in the background.
#[derive(Debug, Clone, Default)]
pub enum Load<Value> {
    #[default]
    Pending,
    Ready(Value),
    Failed(String),
}

impl<Value> Load<Value> {
    pub fn ready(&self) -> Option<&Value> {
        match self {
            Self::Ready(value) => Some(value),
            Self::Pending | Self::Failed(_) => None,
        }
    }
}

impl<Value> From<hyunarium_system::Result<Value>> for Load<Value> {
    fn from(result: hyunarium_system::Result<Value>) -> Self {
        match result {
            Ok(value) => Self::Ready(value),
            Err(error) => Self::Failed(format::error(&error)),
        }
    }
}

/// Runs blocking work outside of the interface thread.
pub fn in_background<Output: Send + 'static, Message: Send + 'static>(
    environment: &Arc<Environment>,
    work: impl FnOnce(&Environment) -> Output + Send + 'static,
    to_message: impl Fn(Output) -> Message + Send + 'static,
) -> Task<Message> {
    let environment = Arc::clone(environment);
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    // An own thread instead of the executor: work may wait for the password dialog.
    std::thread::spawn(move || {
        let _ = sender.send(work(&environment));
    });
    // The sender only disappears without an answer when the work panicked.
    Task::future(receiver).then(move |output| match output {
        Ok(output) => Task::done(to_message(output)),
        Err(_) => Task::none(),
    })
}

/// Like [`in_background`] for long work that prints lines while it runs.
pub fn in_background_reporting<Output: Send + 'static, Message: Send + 'static>(
    environment: &Arc<Environment>,
    work: impl FnOnce(&Environment, &mut dyn FnMut(&str)) -> Output + Send + 'static,
    on_line: impl Fn(String) -> Message + Send + 'static,
    to_message: impl FnOnce(Output) -> Message + Send + 'static,
) -> Task<Message> {
    let environment = Arc::clone(environment);
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        let output = work(&environment, &mut |line| {
            let _ = sender.unbounded_send(on_line(line.to_owned()));
        });
        let _ = sender.unbounded_send(to_message(output));
    });
    Task::run(receiver, |message| message)
}

/// The lines of a running program, of which only the last ones are kept.
#[derive(Debug, Clone, Default)]
pub struct OutputLines(Vec<String>);

impl OutputLines {
    const KEPT: usize = 300;

    pub fn push(&mut self, line: String) {
        if self.0.len() == Self::KEPT {
            self.0.remove(0);
        }
        self.0.push(line);
    }

    pub fn as_slice(&self) -> &[String] {
        &self.0
    }
}

/// What a terminal says when its program is done.
pub const TERMINAL_CLOSING_TEXT: &str = "Bitti. Pencereyi kapatmak için Enter'a bas.";

/// Whether a text contains the search words, ignoring upper and lower case.
pub fn matches_search(search: &str, texts: &[&str]) -> bool {
    let search = search.trim().to_lowercase();
    search.is_empty() || texts.iter().any(|text| text.to_lowercase().contains(&search))
}
