//! Traffic per program, open ports and the firewall.

use std::path::Path;
use std::sync::Arc;

use hyunarium_system::network::{self, Exposure, Firewall, FirewallKind, OpenPort, ProgramTraffic};
use hyunarium_system::programs::ProgramGroup;
use hyunarium_system::{Environment, Result};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Center, Element, Fill, Right, Task};

use crate::format;
use crate::icon::{Icon, icon};
use crate::pages::{Effect, Load, in_background};
use crate::theme::{self, ButtonKind, Tint};
use crate::widgets::{
    badge, card, command_button, dialog, empty_state, hint, loading_state, output_log, page_header,
    program_icon, segmented, separated, small_button,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Traffic,
    Ports,
    Firewall,
}

#[derive(Debug, Clone)]
pub enum Message {
    SelectTab(Tab),
    Refresh,
    Read { ports: Result<Vec<OpenPort>>, firewall: Option<Firewall> },
    AskTurnOff,
    SetFirewall(FirewallKind, bool),
    FirewallChanged { is_active: bool, result: Result<()> },
    ShowRules(FirewallKind),
    RulesRead(Result<Vec<String>>),
    CloseDialog,
}

pub struct NetworkPage {
    environment: Arc<Environment>,
    tab: Tab,
    traffic: Arc<Vec<ProgramTraffic>>,
    ports: Load<Vec<OpenPort>>,
    firewall: Option<Firewall>,
    rules: Option<Vec<String>>,
    is_asking: bool,
}

impl NetworkPage {
    pub fn new(environment: &Arc<Environment>) -> Self {
        Self {
            environment: Arc::clone(environment),
            tab: Tab::Traffic,
            traffic: Arc::default(),
            ports: Load::Pending,
            firewall: None,
            rules: None,
            is_asking: false,
        }
    }

    pub fn enter(&mut self) -> Task<Message> {
        in_background(
            &self.environment,
            |_| (network::open_ports(), network::firewall()),
            |(ports, firewall)| Message::Read { ports, firewall },
        )
    }

    pub fn set_traffic(&mut self, traffic: Arc<Vec<ProgramTraffic>>) {
        self.traffic = traffic;
    }

    pub fn close_dialog(&mut self) {
        self.is_asking = false;
    }

    pub fn update(&mut self, message: Message) -> Effect<Message> {
        match message {
            Message::SelectTab(tab) => self.tab = tab,
            Message::Refresh => return self.enter().into(),
            Message::Read { ports, firewall } => {
                self.ports = ports.into();
                self.firewall = firewall;
            }
            Message::AskTurnOff => self.is_asking = true,
            Message::CloseDialog => self.is_asking = false,
            Message::SetFirewall(kind, is_active) => {
                self.is_asking = false;
                return in_background(
                    &self.environment,
                    move |_| network::set_firewall_active(kind, is_active),
                    move |result| Message::FirewallChanged { is_active, result },
                )
                .into();
            }
            Message::FirewallChanged { is_active, result } => {
                self.rules = None;
                let text =
                    if is_active { "Güvenlik duvarı açıldı." } else { "Güvenlik duvarı kapatıldı." };
                return Effect::of(&result, text).with_task(self.enter());
            }
            Message::ShowRules(kind) => {
                return in_background(
                    &self.environment,
                    move |_| network::firewall_rules(kind),
                    Message::RulesRead,
                )
                .into();
            }
            Message::RulesRead(Ok(rules)) => self.rules = Some(rules),
            Message::RulesRead(Err(error)) => return Effect::failure(&error),
        }
        Effect::none()
    }

    /// `programs` gives names and icons to the processes behind connections and ports.
    pub fn view<'a>(&'a self, programs: &'a [ProgramGroup]) -> Element<'a, Message> {
        let tabs = segmented(
            [
                (Tab::Traffic, "İnternet kullanımı".to_owned()),
                (Tab::Ports, "Açık kapılar".to_owned()),
                (Tab::Firewall, "Güvenlik duvarı".to_owned()),
            ],
            self.tab,
            Message::SelectTab,
        );
        let exposed_count = self
            .ports
            .ready()
            .map_or(0, |ports| ports.iter().filter(|port| port.exposure == Exposure::Everyone).count());
        let firewall = match self.firewall {
            Some(Firewall { is_active: true, .. }) => "güvenlik duvarı açık",
            Some(Firewall { is_active: false, .. }) => "güvenlik duvarı kapalı",
            None => "güvenlik duvarı kurulu değil",
        };
        let content = match self.tab {
            Tab::Traffic => self.traffic_view(programs),
            Tab::Ports => self.ports_view(programs),
            Tab::Firewall => self.firewall_view(),
        };
        column![
            page_header(
                "Ağ ve Güvenlik",
                format!("Ağa açık {exposed_count} kapı, {firewall}"),
                command_button(ButtonKind::Secondary, Icon::Refresh, "Yenile", Some(Message::Refresh)),
            ),
            tabs,
            content,
        ]
        .spacing(16)
        .padding(28)
        .into()
    }

    fn traffic_view<'a>(&'a self, programs: &'a [ProgramGroup]) -> Element<'a, Message> {
        // Several processes of one application share a line.
        let mut lines: Vec<(&str, Option<&Path>, ProgramTraffic)> = Vec::new();
        for traffic in self.traffic.iter() {
            let (name, path) = known_program(programs, traffic.process_id)
                .unwrap_or((if traffic.program.is_empty() { "Sistem" } else { &traffic.program }, None));
            match lines.iter_mut().find(|(known, _, _)| *known == name) {
                Some((_, _, sum)) => {
                    sum.connection_count += traffic.connection_count;
                    sum.traffic.incoming += traffic.traffic.incoming;
                    sum.traffic.outgoing += traffic.traffic.outgoing;
                    sum.total_received += traffic.total_received;
                    sum.total_sent += traffic.total_sent;
                }
                None => lines.push((name, path, traffic.clone())),
            }
        }
        if lines.is_empty() {
            return loading_state("Bağlantılar ölçülüyor…");
        }
        let cell =
            |content: String, width: f32| text(content).size(theme::TEXT_NORMAL).width(width).align_x(Right);
        let heading = |content: &'static str, width: f32| {
            text(content).size(theme::TEXT_SMALL).style(theme::secondary).width(width).align_x(Right)
        };
        let header = row![
            text("Uygulama").size(theme::TEXT_SMALL).style(theme::secondary).width(Fill),
            heading("Bağlantı", 70.0),
            heading("İndirme", 100.0),
            heading("Yükleme", 100.0),
            heading("Toplam inen", 100.0),
            heading("Toplam giden", 100.0),
        ]
        .spacing(12)
        .padding([10, 12]);
        let rows = lines.into_iter().map(|(name, path, traffic)| {
            let symbol = match path {
                Some(path) => program_icon(Some(path), 22.0),
                None => container(icon(Icon::Gear, 18.0, Tint::Muted)).center_x(22).into(),
            };
            row![
                symbol,
                text(name).size(theme::TEXT_NORMAL).width(Fill),
                cell(traffic.connection_count.to_string(), 70.0),
                cell(format::rate(traffic.traffic.incoming), 100.0),
                cell(format::rate(traffic.traffic.outgoing), 100.0),
                cell(format::bytes(traffic.total_received), 100.0),
                cell(format::bytes(traffic.total_sent), 100.0),
            ]
            .spacing(12)
            .padding([9, 12])
            .align_y(Center)
            .into()
        });
        column![
            container(
                scrollable(column![header, separated(rows)].padding(iced::Padding::ZERO.right(14))).style(theme::scrollable_style).height(Fill)
            )
            .style(theme::card)
            .padding(6)
            .height(Fill),
            hint(
                Icon::Information,
                Tint::Muted,
                "Toplamlar bu sayfa açıkken sayılır. Yalnızca TCP bağlantıları ölçülebilir; sesli görüşme ve bazı oyunların trafiği burada görünmez.",
            ),
        ]
        .spacing(12)
        .into()
    }

    fn ports_view<'a>(&'a self, programs: &'a [ProgramGroup]) -> Element<'a, Message> {
        let ports = match &self.ports {
            Load::Pending => return loading_state("Açık kapılar okunuyor…"),
            Load::Failed(reason) => return empty_state(Icon::Warning, reason.as_str()),
            Load::Ready(ports) => ports,
        };
        let group = |exposure: Exposure, title: &'static str, explanation: &'static str| {
            let rows: Vec<Element<'a, Message>> = ports
                .iter()
                .filter(|port| port.exposure == exposure)
                .map(|port| port_row(port, programs))
                .collect();
            (!rows.is_empty()).then(|| {
                card(
                    column![
                        text(format!("{title} ({})", rows.len())).size(theme::TEXT_HEADING).font(theme::BOLD),
                        text(explanation).size(theme::TEXT_SMALL).style(theme::secondary),
                        separated(rows),
                    ]
                    .spacing(8),
                )
            })
        };
        scrollable(
            column![
                group(
                    Exposure::Everyone,
                    "Ağdaki herkese açık",
                    "Aynı ağdaki aygıtlar bağlanmayı deneyebilir. Güvenlik duvarı açıksa izin verilmeyenler engellenir; Docker'ın açtığı kapılar ise duvarı atlar.",
                ),
                group(Exposure::PrivateNetwork, "Yalnızca özel ağına açık", "Tailscale gibi kendi kurduğun ağdan erişilir."),
                group(Exposure::ThisComputer, "Yalnızca bu bilgisayara açık", "Dışarıdan erişilemez."),
            ]
            .spacing(16)
            .padding(iced::Padding::ZERO.right(14)),
        )
        .style(theme::scrollable_style)
        .height(Fill)
        .into()
    }

    fn firewall_view(&self) -> Element<'_, Message> {
        let Some(firewall) = self.firewall else {
            return empty_state(
                Icon::Shield,
                "Güvenlik duvarı kurulu değil. Marketten “ufw” paketini kurabilirsin.",
            );
        };
        let (tint, title, explanation, action) = if firewall.is_active {
            (
                Tint::Good,
                "Güvenlik duvarı açık",
                "İzin verilmeyen bağlantılar engelleniyor.",
                small_button(ButtonKind::Secondary, "Kapat", Some(Message::AskTurnOff)),
            )
        } else {
            (
                Tint::Warning,
                "Güvenlik duvarı kapalı",
                "Ağa açık kapılara herkes bağlanabilir.",
                small_button(ButtonKind::Primary, "Aç", Some(Message::SetFirewall(firewall.kind, true))),
            )
        };
        let rules: Element<'_, Message> = match &self.rules {
            Some(rules) => output_log(rules),
            None => command_button(
                ButtonKind::Secondary,
                Icon::Eye,
                "Kuralları göster",
                Some(Message::ShowRules(firewall.kind)),
            )
            .into(),
        };
        column![
            card(
                row![
                    icon(Icon::Shield, 28.0, tint),
                    column![
                        text(title).size(theme::TEXT_HEADING).font(theme::BOLD),
                        text(explanation).size(theme::TEXT_NORMAL).style(theme::secondary),
                    ]
                    .spacing(4)
                    .width(Fill),
                    action,
                ]
                .spacing(16)
                .align_y(Center),
            ),
            rules,
        ]
        .spacing(16)
        .into()
    }

    pub fn dialog(&self) -> Option<Element<'_, Message>> {
        let firewall = self.firewall.filter(|_| self.is_asking)?;
        Some(dialog(
            "Güvenlik duvarı kapatılsın mı?",
            column![hint(
                Icon::Warning,
                Tint::Warning,
                "Aynı ağdaki aygıtlar açık kapılarının hepsine bağlanabilir. Halka açık bir ağdaysan kapatma.",
            )],
            vec![
                small_button(ButtonKind::Secondary, "Vazgeç", Some(Message::CloseDialog)).into(),
                small_button(ButtonKind::Danger, "Kapat", Some(Message::SetFirewall(firewall.kind, false)))
                    .into(),
            ],
        ))
    }
}

fn known_program(programs: &[ProgramGroup], process_id: Option<u32>) -> Option<(&str, Option<&Path>)> {
    let process_id = process_id?;
    let group =
        programs.iter().find(|group| group.processes().iter().any(|process| process.pid == process_id))?;
    Some((&group.program.name, group.program.icon.as_deref()))
}

fn port_row<'a>(port: &'a OpenPort, programs: &'a [ProgramGroup]) -> Element<'a, Message> {
    let known = known_program(programs, port.process_id);
    let name = match (known, &port.program, &port.container_address) {
        (Some((name, _)), _, _) => name.to_owned(),
        (None, Some(program), _) => program.clone(),
        (None, None, Some(address)) => format!("Docker kapsayıcısı ({address})"),
        (None, None, None) => {
            port_name(port.number).unwrap_or("Sistemin ya da başka bir kullanıcının programı").to_owned()
        }
    };
    let symbol = match known.and_then(|(_, path)| path) {
        Some(path) => program_icon(Some(path), 22.0),
        None => {
            let symbol = if port.container_address.is_some() { Icon::Layers } else { Icon::Gear };
            container(icon(symbol, 18.0, Tint::Muted)).center_x(22).into()
        }
    };
    row![
        symbol,
        text(name).size(theme::TEXT_NORMAL).width(Fill),
        badge(port.protocol.to_uppercase()),
        text(port.number.to_string()).size(theme::TEXT_NORMAL).font(theme::MEDIUM).width(64).align_x(Right),
    ]
    .spacing(12)
    .padding([7, 0])
    .align_y(Center)
    .into()
}

/// What usually waits on a port, for programs only root may look at.
fn port_name(number: u16) -> Option<&'static str> {
    Some(match number {
        22 => "Uzaktan bağlantı (SSH)",
        53 => "İnternet adreslerini çözen servis",
        67 | 68 | 546 => "Ağ adresi alma (DHCP)",
        80 | 443 => "Web sunucusu",
        123 => "Saat eşitleme",
        137..=139 | 445 => "Dosya paylaşımı (Samba)",
        631 => "Yazıcılar (CUPS)",
        3306 => "MySQL / MariaDB veritabanı",
        5353 => "Ağdaki aygıtları bulan servis",
        5355 => "Ağdaki bilgisayar adlarını bulan servis",
        5432 => "PostgreSQL veritabanı",
        6379 => "Redis veritabanı",
        41641 => "Tailscale",
        _ => return None,
    })
}
