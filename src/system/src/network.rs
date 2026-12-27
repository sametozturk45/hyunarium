//! Who uses the network: open ports, traffic per program and the firewall.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::time::Instant;

use crate::command::{self, Invocation};
use crate::error::{Error, Result};
use crate::monitor::Traffic;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Exposure {
    /// Every computer in the network, unless the firewall blocks it.
    Everyone,
    /// Only over a private network such as Tailscale.
    PrivateNetwork,
    /// Only programs on this computer.
    ThisComputer,
}

/// A port a program waits on for connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPort {
    pub number: u16,
    /// `tcp` or `udp`.
    pub protocol: String,
    pub exposure: Exposure,
    /// Unknown for programs of other users.
    pub program: Option<String>,
    pub process_id: Option<u32>,
    /// Address of the container a port is passed on to.
    pub container_address: Option<String>,
}

pub fn open_ports() -> Result<Vec<OpenPort>> {
    let output = command::run("ss", &["-Htulnp"])?;
    let mut ports = parse_open_ports(&output);
    let forwarded = container_ports();
    for port in ports.iter_mut().filter(|port| port.program.is_none()) {
        port.container_address = forwarded.get(&(port.protocol.clone(), port.number)).cloned();
    }
    Ok(ports)
}

/// Lines of `ss -Htulnp`. A port open on several addresses is listed once, as the most
/// exposed one. Open ports come before harmless ones.
pub fn parse_open_ports(output: &str) -> Vec<OpenPort> {
    let mut ports: BTreeMap<(Exposure, u16, String, Option<String>), OpenPort> = BTreeMap::new();
    for line in output.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [protocol, _state, _received, _sent, local, ..] = fields[..] else { continue };
        let Some((address, number)) = local.rsplit_once(':') else { continue };
        let Ok(number) = number.parse::<u16>() else { continue };
        let (program, process_id) = parse_program(line);
        let port = OpenPort {
            number,
            protocol: protocol.to_owned(),
            exposure: exposure(address),
            program: program.clone(),
            process_id,
            container_address: None,
        };
        let is_covered = ports.values().any(|known| {
            (known.number, &known.protocol, &known.program) == (number, &port.protocol, &program)
                && known.exposure <= port.exposure
        });
        if !is_covered {
            ports.retain(|_, known| {
                (known.number, &known.protocol, &known.program) != (number, &port.protocol, &program)
            });
            ports.insert((port.exposure, number, port.protocol.clone(), program), port);
        }
    }
    ports.into_values().collect()
}

fn exposure(address: &str) -> Exposure {
    let (address, device) = address.split_once('%').unwrap_or((address, ""));
    let address = address.trim_matches(['[', ']']);
    let is_loopback = device == "lo"
        || address.starts_with("127.")
        || address == "::1"
        || address.starts_with("::ffff:127.");
    if is_loopback {
        return Exposure::ThisComputer;
    }
    let is_private = ["tailscale", "wg", "tun"].iter().any(|prefix| device.starts_with(prefix))
        // Addresses of Tailscale.
        || address.starts_with("fd7a:115c:a1e0:")
        || is_carrier_grade(address);
    if is_private { Exposure::PrivateNetwork } else { Exposure::Everyone }
}

/// 100.64.0.0/10
fn is_carrier_grade(address: &str) -> bool {
    let mut parts = address.split('.').map(|part| part.parse::<u8>().ok());
    parts.next().flatten() == Some(100)
        && parts.next().flatten().is_some_and(|second| (64..128).contains(&second))
}

/// `users:(("steam",pid=527750,fd=88))`
fn parse_program(line: &str) -> (Option<String>, Option<u32>) {
    let Some((_, users)) = line.split_once("users:((\"") else { return (None, None) };
    let name = users.split('"').next().map(str::to_owned);
    let process_id = users
        .split_once("pid=")
        .and_then(|(_, rest)| rest.split(|character: char| !character.is_ascii_digit()).next())
        .and_then(|digits| digits.parse().ok());
    (name, process_id)
}

/// Docker opens published ports as root, but its command line says where they lead.
fn container_ports() -> HashMap<(String, u16), String> {
    let Ok(processes) = fs::read_dir("/proc") else { return HashMap::new() };
    processes
        .flatten()
        .filter_map(|process| fs::read(process.path().join("cmdline")).ok())
        .filter_map(|bytes| parse_port_proxy(&String::from_utf8_lossy(&bytes)))
        .collect()
}

/// The command line of `docker-proxy`, separated by zero bytes.
pub fn parse_port_proxy(command_line: &str) -> Option<((String, u16), String)> {
    let words: Vec<&str> = command_line.split('\0').collect();
    if !words.first()?.ends_with("docker-proxy") {
        return None;
    }
    let value = |option: &str| {
        words.iter().position(|word| *word == option).and_then(|index| words.get(index + 1)).copied()
    };
    let target = format!("{}:{}", value("-container-ip")?, value("-container-port")?);
    Some(((value("-proto")?.to_owned(), value("-host-port")?.parse().ok()?), target))
}

/// Traffic of one program since the previous sample.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramTraffic {
    pub program: String,
    /// One of its processes, to find its name and icon.
    pub process_id: Option<u32>,
    pub connection_count: usize,
    pub traffic: Traffic,
    /// Bytes since Hyunarium watches.
    pub total_received: u64,
    pub total_sent: u64,
}

/// An established connection with the bytes it moved so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    /// Local and remote address, which together are unique.
    pub key: String,
    pub program: Option<String>,
    pub process_id: Option<u32>,
    pub is_local: bool,
    pub received: u64,
    pub sent: u64,
}

/// Measures traffic from the counters the kernel keeps per TCP connection. UDP has none, so
/// voice calls and some video streams are missing.
#[derive(Debug, Default)]
pub struct TrafficSampler {
    previous: HashMap<String, (u64, u64)>,
    totals: HashMap<String, (u64, u64)>,
    sampled_at: Option<Instant>,
}

impl TrafficSampler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn sample(&mut self) -> Vec<ProgramTraffic> {
        let output = command::run("ss", &["-Htinp", "state", "established"]).unwrap_or_default();
        let now = Instant::now();
        let seconds = self.sampled_at.replace(now).map(|before| now.duration_since(before).as_secs_f64());
        self.record(parse_connections(&output), seconds)
    }

    /// `seconds` passed since the previous call; `None` for the first one.
    pub fn record(&mut self, connections: Vec<Connection>, seconds: Option<f64>) -> Vec<ProgramTraffic> {
        let mut programs: HashMap<String, ProgramTraffic> = HashMap::new();
        let mut current = HashMap::new();
        for connection in connections.into_iter().filter(|connection| !connection.is_local) {
            // What an existing connection did before Hyunarium started does not count.
            let before = self.previous.get(&connection.key).copied();
            let before = before.unwrap_or(if seconds.is_none() {
                (connection.received, connection.sent)
            } else {
                (0, 0)
            });
            let received = connection.received.saturating_sub(before.0);
            let sent = connection.sent.saturating_sub(before.1);
            current.insert(connection.key, (connection.received, connection.sent));

            let name = connection.program.unwrap_or_default();
            let total = self.totals.entry(name.clone()).or_default();
            total.0 += received;
            total.1 += sent;
            let program = programs.entry(name.clone()).or_insert_with(|| ProgramTraffic {
                program: name,
                process_id: connection.process_id,
                connection_count: 0,
                traffic: Traffic::default(),
                total_received: 0,
                total_sent: 0,
            });
            program.connection_count += 1;
            if let Some(seconds) = seconds.filter(|seconds| *seconds > 0.0) {
                program.traffic.incoming += received as f64 / seconds;
                program.traffic.outgoing += sent as f64 / seconds;
            }
            (program.total_received, program.total_sent) = *total;
        }
        self.previous = current;
        let mut programs: Vec<ProgramTraffic> = programs.into_values().collect();
        programs.sort_by(|left, right| {
            let key = |program: &ProgramTraffic| program.total_received + program.total_sent;
            key(right).cmp(&key(left)).then_with(|| left.program.cmp(&right.program))
        });
        programs
    }
}

/// Two lines per connection: addresses and program, then the indented counters.
pub fn parse_connections(output: &str) -> Vec<Connection> {
    let mut connections: Vec<Connection> = Vec::new();
    for line in output.lines() {
        if line.starts_with(char::is_whitespace) {
            let Some(connection) = connections.last_mut() else { continue };
            for word in line.split_whitespace() {
                if let Some(bytes) = word.strip_prefix("bytes_received:") {
                    connection.received = bytes.parse().unwrap_or(0);
                } else if let Some(bytes) = word.strip_prefix("bytes_sent:") {
                    connection.sent = bytes.parse().unwrap_or(0);
                }
            }
            continue;
        }
        let mut fields = line.split_whitespace().skip(2);
        let (Some(local), Some(remote)) = (fields.next(), fields.next()) else { continue };
        let (program, process_id) = parse_program(line);
        let remote_address = remote.rsplit_once(':').map_or(remote, |(address, _)| address);
        connections.push(Connection {
            key: format!("{local} {remote}"),
            program,
            process_id,
            is_local: exposure(remote_address) == Exposure::ThisComputer,
            received: 0,
            sent: 0,
        });
    }
    connections
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirewallKind {
    /// Ubuntu, Arch and relatives.
    Ufw,
    /// Fedora and openSUSE.
    Firewalld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Firewall {
    pub kind: FirewallKind,
    pub is_active: bool,
}

/// `None` when no known firewall is installed.
pub fn firewall() -> Option<Firewall> {
    if command::is_installed("ufw") {
        let configuration = fs::read_to_string("/etc/ufw/ufw.conf").unwrap_or_default();
        return Some(Firewall { kind: FirewallKind::Ufw, is_active: is_ufw_enabled(&configuration) });
    }
    command::is_installed("firewall-cmd").then(|| Firewall {
        kind: FirewallKind::Firewalld,
        is_active: command::run("systemctl", &["is-active", "firewalld"]).is_ok(),
    })
}

pub fn is_ufw_enabled(configuration: &str) -> bool {
    configuration
        .lines()
        .filter_map(|line| line.trim().strip_prefix("ENABLED="))
        .any(|value| value.trim_matches('"').eq_ignore_ascii_case("yes"))
}

pub fn set_firewall_active(kind: FirewallKind, is_active: bool) -> Result<()> {
    let arguments: &[&str] = match (kind, is_active) {
        // Without the option ufw waits for an answer.
        (FirewallKind::Ufw, true) => &["--force", "enable"],
        (FirewallKind::Ufw, false) => &["disable"],
        (FirewallKind::Firewalld, true) => &["enable", "--now", "firewalld"],
        (FirewallKind::Firewalld, false) => &["disable", "--now", "firewalld"],
    };
    let program = match kind {
        FirewallKind::Ufw => "ufw",
        FirewallKind::Firewalld => "systemctl",
    };
    command::run_as_root(&Invocation::new(program, arguments.iter().copied())).map(|_| ())
}

/// The rules as the firewall itself describes them. Reading them needs the root password.
pub fn firewall_rules(kind: FirewallKind) -> Result<Vec<String>> {
    let invocation = match kind {
        FirewallKind::Ufw => Invocation::new("ufw", ["status", "verbose"]),
        FirewallKind::Firewalld => Invocation::new("firewall-cmd", ["--list-all"]),
    };
    let output = command::run_as_root(&invocation)?;
    let lines: Vec<String> = output.lines().map(str::to_owned).collect();
    if lines.is_empty() { Err(Error::MissingProgram(invocation.program)) } else { Ok(lines) }
}
