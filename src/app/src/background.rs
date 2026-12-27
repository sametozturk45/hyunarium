//! Everything that goes on without the user asking: samples, alerts, the tray and the
//! socket through which a second start shows the first window.

use std::io::ErrorKind;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use hyunarium_system::problems::{self, Crash};
use hyunarium_system::storage::{self, Disk, FileSystem};
use iced::futures::Stream;
use iced::futures::channel::mpsc;
use ksni::blocking::TrayMethods;

/// What is checked once in a while to warn the user.
#[derive(Debug)]
pub struct Health {
    pub file_systems: Vec<FileSystem>,
    pub disks: Vec<Disk>,
    pub failed_services: Vec<String>,
    pub crashes: Vec<Crash>,
}

impl Health {
    pub fn read() -> Self {
        let problems = problems::find();
        Self {
            file_systems: storage::file_systems(),
            disks: storage::disks().unwrap_or_default(),
            failed_services: problems.failed_services.into_iter().map(|service| service.name).collect(),
            crashes: problems.crashes,
        }
    }
}

/// Produces a message at a fixed interval from an own thread, which ends together with the
/// subscription.
pub fn repeated<Sampler: 'static, Message: Send + 'static>(
    first_interval: Duration,
    interval: Duration,
    create: fn() -> Sampler,
    sample: fn(&mut Sampler) -> Message,
) -> impl Stream<Item = Message> {
    let (mut sender, receiver) = mpsc::channel(2);
    std::thread::spawn(move || {
        if !sleep_while_open(&sender, first_interval) {
            return;
        }
        let mut sampler = create();
        loop {
            // A full channel means the window is busy; the sample is skipped then.
            if sender.try_send(sample(&mut sampler)).is_err_and(|error| error.is_disconnected())
                || !sleep_while_open(&sender, interval)
            {
                break;
            }
        }
    });
    receiver
}

/// Sleeps in short steps, so that threads with long intervals end soon as well.
fn sleep_while_open<Message>(sender: &mpsc::Sender<Message>, duration: Duration) -> bool {
    const LONGEST_STEP: Duration = Duration::from_secs(2);
    let mut remaining = duration;
    while !remaining.is_zero() && !sender.is_closed() {
        let step = remaining.min(LONGEST_STEP);
        std::thread::sleep(step);
        remaining -= step;
    }
    !sender.is_closed()
}

#[derive(Debug, Clone, Copy)]
pub enum TrayEvent {
    /// The desktop shows the icon.
    Appeared,
    Activated,
    QuitSelected,
}

struct Tray(mpsc::UnboundedSender<TrayEvent>);

impl Tray {
    fn send(&self, event: TrayEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "hyunarium".to_owned()
    }

    fn title(&self) -> String {
        "Hyunarium".to_owned()
    }

    fn icon_name(&self) -> String {
        "hyunarium".to_owned()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.send(TrayEvent::Activated);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let entry = |label: &str, event: TrayEvent| {
            ksni::menu::StandardItem {
                label: label.to_owned(),
                activate: Box::new(move |tray: &mut Self| tray.send(event)),
                ..ksni::menu::StandardItem::default()
            }
            .into()
        };
        vec![
            entry("Hyunarium'u aç", TrayEvent::Activated),
            ksni::MenuItem::Separator,
            entry("Çık", TrayEvent::QuitSelected),
        ]
    }
}

/// Shows the icon for as long as the subscription exists. Nothing happens on desktops
/// without a tray.
pub fn tray_events() -> impl Stream<Item = TrayEvent> {
    const CHECK_INTERVAL: Duration = Duration::from_millis(500);
    let (sender, receiver) = mpsc::unbounded();
    std::thread::spawn(move || {
        let Ok(handle) = Tray(sender.clone()).spawn() else { return };
        let _ = sender.unbounded_send(TrayEvent::Appeared);
        while !sender.is_closed() && !handle.is_closed() {
            std::thread::sleep(CHECK_INTERVAL);
        }
        handle.shutdown().wait();
    });
    receiver
}

static LISTENER: OnceLock<UnixListener> = OnceLock::new();

/// Whether this is the only running Hyunarium. Otherwise the other one shows its window.
pub fn claim_single_instance(runtime_directory: &Path) -> bool {
    let path = runtime_directory.join("hyunarium.sock");
    match UnixStream::connect(&path) {
        Ok(_) => return false,
        // Left behind by a process that no longer listens.
        Err(error) if error.kind() == ErrorKind::ConnectionRefused => {
            let _ = std::fs::remove_file(&path);
        }
        Err(_) => {}
    }
    if let Ok(listener) = UnixListener::bind(&path) {
        let _ = LISTENER.set(listener);
    }
    true
}

/// One item for every further start of Hyunarium.
pub fn further_starts() -> impl Stream<Item = ()> {
    let (sender, receiver) = mpsc::unbounded();
    std::thread::spawn(move || {
        let Some(listener) = LISTENER.get() else { return };
        for connection in listener.incoming() {
            if connection.is_ok() && sender.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    receiver
}
