//! Docker and Podman: containers, images, volumes and the space they take.

use serde_json::Value;

use crate::command;
use crate::error::{Error, Refusal, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Docker,
    Podman,
}

impl Engine {
    pub fn program(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Container {
    pub id: String,
    pub name: String,
    pub image: String,
    /// Compose project the container belongs to.
    pub project: Option<String>,
    /// Sentence of the engine, e.g. `Up 17 hours`.
    pub status: String,
    pub is_running: bool,
    pub ports: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Image {
    pub id: String,
    /// `<none>` parts are left out; empty for images without a name.
    pub name: String,
    pub bytes: u64,
    /// What deleting the image frees; other images may share the rest.
    pub own_bytes: u64,
    pub container_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Volume {
    pub name: String,
    pub bytes: u64,
    pub is_used: bool,
    /// Created without a name; often left behind by a container that is gone.
    pub is_anonymous: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Containers {
    pub engine: Engine,
    pub containers: Vec<Container>,
    pub images: Vec<Image>,
    pub volumes: Vec<Volume>,
    /// Intermediate results of building images, which are recreated when needed.
    pub build_cache_bytes: u64,
    pub unused_build_cache_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContainerChange {
    Start(String),
    Stop(String),
    Restart(String),
    RemoveContainer(String),
    RemoveImage(String),
    RemoveVolume(String),
    ClearBuildCache,
}

pub fn engine() -> Option<Engine> {
    [Engine::Docker, Engine::Podman].into_iter().find(|engine| command::is_installed(engine.program()))
}

pub fn read(engine: Engine) -> Result<Containers> {
    let program = engine.program();
    let format = "{{json .}}";
    let (containers, usage) = std::thread::scope(|scope| {
        let usage = scope.spawn(|| command::run(program, &["system", "df", "-v", "--format", format]));
        let containers = command::run(program, &["ps", "--all", "--no-trunc", "--format", format]);
        (containers, usage.join())
    });
    let usage = usage.unwrap_or_else(|_| Ok(String::new())).unwrap_or_default();
    parse_containers(engine, &containers?, &usage)
}

/// `containers` holds one JSON object per line, `usage` the object of `system df -v`.
pub fn parse_containers(engine: Engine, containers: &str, usage: &str) -> Result<Containers> {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let containers = containers
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .map(|value| Container {
            id: text(&value, "ID"),
            name: text(&value, "Names"),
            image: text(&value, "Image"),
            project: text(&value, "Labels")
                .split(',')
                .find_map(|label| label.strip_prefix("com.docker.compose.project="))
                .map(str::to_owned),
            status: text(&value, "Status"),
            is_running: text(&value, "State") == "running",
            ports: published_ports(&text(&value, "Ports")),
        })
        .collect();

    let usage: Value = serde_json::from_str(usage).unwrap_or_default();
    let list = |key: &str| usage[key].as_array().cloned().unwrap_or_default();
    let count = |value: &Value, key: &str| text(value, key).parse().unwrap_or(0);
    let size = |value: &Value, key: &str| parse_size(&text(value, key));
    let mut images: Vec<Image> = list("Images")
        .iter()
        .map(|value| {
            let parts = [text(value, "Repository"), text(value, "Tag")];
            let parts: Vec<String> = parts.into_iter().filter(|part| part != "<none>").collect();
            Image {
                id: text(value, "ID"),
                name: parts.join(":"),
                bytes: size(value, "Size"),
                own_bytes: size(value, "UniqueSize"),
                container_count: count(value, "Containers"),
            }
        })
        .collect();
    images.sort_by_key(|image| std::cmp::Reverse(image.bytes));
    let mut volumes: Vec<Volume> = list("Volumes")
        .iter()
        .map(|value| Volume {
            name: text(value, "Name"),
            bytes: size(value, "Size"),
            is_used: count(value, "Links") > 0,
            is_anonymous: text(value, "Labels").contains("com.docker.volume.anonymous"),
        })
        .collect();
    volumes.sort_by_key(|volume| std::cmp::Reverse(volume.bytes));

    let cache = list("BuildCache");
    let cache_bytes = |only_unused: bool| -> u64 {
        cache
            .iter()
            // Shared parts belong to an image and stay.
            .filter(|value| !only_unused || text(value, "InUse") != "true" && text(value, "Shared") != "true")
            .map(|value| size(value, "Size"))
            .sum()
    };
    Ok(Containers {
        engine,
        containers,
        images,
        volumes,
        build_cache_bytes: cache_bytes(false),
        unused_build_cache_bytes: cache_bytes(true),
    })
}

/// `0.0.0.0:8080->80/tcp, [::]:8080->80/tcp` becomes `8080`.
fn published_ports(text: &str) -> Vec<String> {
    let mut ports: Vec<String> = Vec::new();
    for port in text.split(", ").filter_map(|mapping| mapping.split_once("->")) {
        let port = port.0.rsplit(':').next().unwrap_or_default().to_owned();
        if !port.is_empty() && !ports.contains(&port) {
            ports.push(port);
        }
    }
    ports
}

/// Sizes such as `15.04MB` or `8.192kB`, in powers of 1000.
pub fn parse_size(text: &str) -> u64 {
    let number_end = text.find(|character: char| !character.is_ascii_digit() && character != '.');
    let (number, unit) = text.split_at(number_end.unwrap_or(text.len()));
    let factor = match unit.trim().to_lowercase().as_str() {
        "kb" => 1e3,
        "mb" => 1e6,
        "gb" => 1e9,
        "tb" => 1e12,
        _ => 1.0,
    };
    (number.parse::<f64>().unwrap_or(0.0) * factor) as u64
}

/// The engine itself refuses to remove what is still in use.
pub fn change(engine: Engine, change: &ContainerChange) -> Result<()> {
    let (arguments, target): (&[&str], Option<&String>) = match change {
        ContainerChange::Start(id) => (&["start"], Some(id)),
        ContainerChange::Stop(id) => (&["stop"], Some(id)),
        ContainerChange::Restart(id) => (&["restart"], Some(id)),
        ContainerChange::RemoveContainer(id) => (&["rm"], Some(id)),
        ContainerChange::RemoveImage(id) => (&["image", "rm"], Some(id)),
        ContainerChange::RemoveVolume(name) => (&["volume", "rm"], Some(name)),
        ContainerChange::ClearBuildCache => (&["builder", "prune", "--all", "--force"], None),
    };
    if let Some(target) = target {
        command::validate_name(target)?;
    }
    let arguments: Vec<&str> = arguments.iter().copied().chain(target.map(String::as_str)).collect();
    if arguments.is_empty() {
        return Err(Error::Refused(Refusal::EmptyCommand));
    }
    command::run(engine.program(), &arguments).map(|_| ())
}
