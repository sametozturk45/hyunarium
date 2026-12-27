//! What went wrong on this computer, in words everybody understands.

use std::sync::Arc;

use hyunarium_system::problems::{self, Crash, LoggedError, Problems};
use hyunarium_system::services::{self, Service, ServiceChange, ServiceScope};
use hyunarium_system::{Environment, Result};
use iced::widget::{Column, column, row, text};
use iced::{Center, Element, Fill, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, in_background};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    badge, card, command_button, empty_state, loading_state, page, page_header, section_title, separated,
    small_button,
};

const LISTED_COUNT: usize = 25;

#[derive(Debug, Clone)]
pub enum Message {
    Search,
    Found(Arc<Problems>),
    Restart(ServiceScope, String),
    Restarted { name: String, result: Result<()> },
}

pub struct ProblemsPage {
    environment: Arc<Environment>,
    problems: Option<Arc<Problems>>,
}

impl ProblemsPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self { environment: Arc::clone(environment), problems: None }
    }

    pub fn enter(&mut self) -> Task<Message> {
        in_background(&self.environment, |_| problems::find(), |problems| Message::Found(Arc::new(problems)))
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::Search => {
                self.problems = None;
                return self.enter().into();
            }
            Message::Found(problems) => self.problems = Some(problems),
            Message::Restart(scope, name) => {
                let unit = name.clone();
                return in_background(
                    &self.environment,
                    move |_| services::change(scope, &unit, ServiceChange::Restart),
                    move |result| Message::Restarted { name: name.clone(), result },
                )
                .into();
            }
            Message::Restarted { name, result } => {
                return Effect::of(&result, format!("{name} yeniden başlatıldı.")).with_task(self.enter());
            }
        }
        Effect::none()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let Some(problems) = &self.problems else {
            return loading_state("Sistem kayıtları inceleniyor…");
        };
        let refresh =
            command_button(ButtonKind::Secondary, Icon::Refresh, "Yeniden bak", Some(Message::Search));
        let count = problems.failed_services.len() + problems.crashes.len() + problems.errors.len();
        if count + problems.refused_logins.len() == 0 {
            let header = page_header("Sorunlar", "Kayıtlarda sorun görünmüyor", refresh);
            return page(header, empty_state(Icon::Check, "Her şey yolunda."));
        }
        let services = section(
            "Çalışmayan servisler",
            "Arka planda çalışması gereken ama başlayamayan programlar.",
            problems.failed_services.iter().map(service_row),
        );
        let crashes = section(
            "Çöken programlar",
            "Son 14 günde beklenmedik şekilde kapananlar.",
            problems.crashes.iter().map(crash_row),
        );
        // Messages with an explanation are the ones worth reading.
        let (known, unknown): (Vec<&LoggedError>, Vec<&LoggedError>) = problems
            .errors
            .iter()
            .partition(|error| format::log_explanation(&error.source, &error.message).is_some());
        let errors = section(
            "Sistemin bildirdiği hatalar",
            "Bilgisayar açıldığından beri. Aynı hatalar tek satırda toplanır; çoğu tek başına zararsızdır.",
            known.into_iter().chain(unknown).take(LISTED_COUNT).map(error_row),
        );
        let logins = section(
            "Reddedilen girişler",
            "Son 7 günde yanlış parolayla yapılan denemeler. Tanımadığın çoksa uzaktan erişimi kapat.",
            problems.refused_logins.iter().take(LISTED_COUNT).map(error_row),
        );
        page(
            page_header("Sorunlar", format!("{count} farklı sorun bulundu"), refresh),
            Column::from_iter([services, crashes, errors, logins].into_iter().flatten()).spacing(16),
        )
    }
}

fn section<'a>(
    title: &'a str,
    explanation: &'a str,
    rows: impl Iterator<Item = Element<'a, Message>>,
) -> Option<Element<'a, Message>> {
    let rows: Vec<_> = rows.collect();
    (!rows.is_empty()).then(|| {
        card(
            column![
                column![
                    section_title(title),
                    text(explanation).size(theme::TEXT_SMALL).style(theme::secondary),
                ]
                .spacing(4),
                separated(rows),
            ]
            .spacing(10),
        )
        .into()
    })
}

fn entry_row<'a>(
    tint: Tint,
    title: &'a str,
    detail: String,
    count: usize,
    last_at: u64,
) -> iced::widget::Row<'a, Message> {
    row![
        icon(Icon::Warning, 18.0, tint),
        column![
            text(title).size(theme::TEXT_NORMAL).font(theme::MEDIUM),
            text(detail)
                .size(theme::TEXT_SMALL)
                .style(theme::secondary)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(3)
        .width(Fill),
        (count > 1).then(|| badge(format!("{} kez", format::grouped(count as u64)))),
        (last_at > 0).then(|| text(format::ago(last_at)).size(theme::TEXT_SMALL).style(theme::muted)),
    ]
    .spacing(14)
    .padding([10, 0])
    .align_y(Center)
}

fn service_row(service: &Service) -> Element<'_, Message> {
    let detail = if service.description.is_empty() { "Servis" } else { &service.description };
    entry_row(Tint::Critical, &service.name, detail.to_owned(), 1, 0)
        .push(small_button(
            ButtonKind::Secondary,
            "Yeniden başlat",
            Some(Message::Restart(service.scope, service.name.clone())),
        ))
        .into()
}

fn crash_row(crash: &Crash) -> Element<'_, Message> {
    let detail = format!("{} · {}", format::crash_reason(crash.signal), crash.path);
    entry_row(Tint::Warning, &crash.program, detail, crash.count, crash.last_at).into()
}

fn error_row(error: &LoggedError) -> Element<'_, Message> {
    let original = format!("{}: {}", error.source, error.message);
    match format::log_explanation(&error.source, &error.message) {
        Some(explanation) => {
            entry_row(Tint::Warning, explanation, original, error.count, error.last_at).into()
        }
        None => {
            entry_row(Tint::Muted, &error.source, error.message.clone(), error.count, error.last_at).into()
        }
    }
}
