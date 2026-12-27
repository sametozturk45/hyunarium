//! Software that can be installed: the catalogs of the distribution and of Flathub in the
//! AppStream format, plus plain packages and the AUR when the user searches.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

use flate2::read::MultiGzDecoder;
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::command::{self, Invocation};
use crate::download;
use crate::environment::Environment;
use crate::error::{Error, Refusal, Result};
use crate::icons::IconFinder;
use crate::identity::normalize;
use crate::launcher;
use crate::packages::{self, AvailablePackage, PackageManagerKind, parse_pacman_search};
use crate::updates;

const FLATHUB_CATALOG: &str = "https://dl.flathub.org/repo/appstream/x86_64/appstream.xml.gz";
const FLATHUB_CATALOG_AGE: Duration = Duration::from_secs(3 * 24 * 60 * 60);
/// Catalogs of Arch, Debian (and Fedora before it moved on).
const CATALOG_DIRECTORIES: [&str; 3] =
    ["/usr/share/swcatalog/xml", "/var/lib/swcatalog/xml", "/usr/share/app-info/xmls"];
/// Screenshots wider than this only waste traffic.
const SCREENSHOT_WIDTH: u32 = 800;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StoreSource {
    Packages(PackageManagerKind),
    /// Built on this computer from the Arch User Repository.
    UserRepository,
}

/// One way to install an application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub source: StoreSource,
    /// Package name, or the application id for Flatpak.
    pub package: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoreApplication {
    pub id: String,
    pub name: String,
    pub summary: String,
    /// Paragraphs separated by empty lines.
    pub description: String,
    pub developer: String,
    pub homepage: Option<String>,
    /// Names of the desktop entry specification, e.g. `Game`.
    pub categories: Vec<String>,
    pub screenshots: Vec<String>,
    pub offers: Vec<Offer>,
    /// Name in the icon theme.
    pub icon_name: Option<String>,
    pub icon_address: Option<String>,
    /// File of the catalog on this computer.
    pub icon_file: Option<PathBuf>,
}

impl StoreApplication {
    fn from_package(source: StoreSource, package: AvailablePackage) -> Self {
        Self {
            id: format!("{source:?}:{}", package.name),
            name: package.name.clone(),
            summary: package.description,
            icon_name: Some(package.name.clone()),
            offers: vec![Offer { source, package: package.name, version: package.version }],
            ..Self::default()
        }
    }
}

/// Graphical applications of all catalogs, sorted by name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Store {
    pub applications: Vec<StoreApplication>,
    /// Why Flathub is missing or old.
    pub warning: Option<Error>,
}

impl Store {
    /// Reads the catalogs; the one of Flathub is downloaded every few days.
    pub fn load(environment: &Environment, language: &str) -> Self {
        let kinds: Vec<PackageManagerKind> =
            packages::detect(environment).iter().map(|manager| manager.kind()).collect();
        let distribution = kinds.iter().copied().find(|kind| *kind != PackageManagerKind::Flatpak);
        let mut warning = None;
        let (native, flathub) = std::thread::scope(|scope| {
            let native = scope.spawn(|| {
                distribution.map(|kind| read_distribution_catalogs(kind, language)).unwrap_or_default()
            });
            let flathub = if kinds.contains(&PackageManagerKind::Flatpak) {
                let path = environment.cache_home.join("hyunarium/flathub.xml.gz");
                if download::is_older_than(&path, FLATHUB_CATALOG_AGE) {
                    // An old catalog is still better than none.
                    warning = download::fetch(FLATHUB_CATALOG, &path).err();
                }
                read_catalog(&path, StoreSource::Packages(PackageManagerKind::Flatpak), language)
            } else {
                Vec::new()
            };
            (native.join().unwrap_or_default(), flathub)
        });
        Self { applications: merge(native, flathub), warning }
    }

    /// Applications whose name, summary or category contains the words; best matches first.
    pub fn search(&self, words: &str) -> Vec<&StoreApplication> {
        let words = words.trim().to_lowercase();
        let mut found: Vec<(u8, &StoreApplication)> = self
            .applications
            .iter()
            .filter_map(|application| rank(application, &words).map(|rank| (rank, application)))
            .collect();
        found.sort_by_key(|(rank, application)| (*rank, application.name.to_lowercase()));
        found.into_iter().map(|(_, application)| application).collect()
    }
}

fn rank(application: &StoreApplication, words: &str) -> Option<u8> {
    let name = application.name.to_lowercase();
    if name == words {
        Some(0)
    } else if name.starts_with(words) {
        Some(1)
    } else if name.contains(words) {
        Some(2)
    } else if application.offers.iter().any(|offer| offer.package.to_lowercase().contains(words)) {
        Some(3)
    } else if application.summary.to_lowercase().contains(words) {
        Some(4)
    } else {
        None
    }
}

/// Packages without an entry in a catalog, from the repositories and the AUR. Needs the
/// network for the AUR.
pub fn search_packages(environment: &Environment, words: &str) -> Vec<StoreApplication> {
    if words.split_whitespace().any(|word| command::validate_name(word).is_err()) {
        return Vec::new();
    }
    let managers = packages::detect(environment);
    let mut found = Vec::new();
    for manager in managers.iter().filter(|manager| manager.kind() != PackageManagerKind::Flatpak) {
        let source = StoreSource::Packages(manager.kind());
        let packages = manager.search(words).unwrap_or_default();
        found.extend(packages.into_iter().map(|package| StoreApplication::from_package(source, package)));
    }
    if let Some(helper) = updates::build_helper() {
        let arguments: Vec<&str> =
            ["-Ss", "--aur", "--color=never", "--"].into_iter().chain(words.split_whitespace()).collect();
        let packages = command::run_accepting(helper, &arguments, &[1]).unwrap_or_default();
        found.extend(
            parse_pacman_search(&packages)
                .into_iter()
                .map(|package| StoreApplication::from_package(StoreSource::UserRepository, package)),
        );
    }
    let words = words.to_lowercase();
    found.sort_by_key(|package| rank(package, &words).unwrap_or(u8::MAX));
    found
}

/// Installs from a repository and reports every line of the output.
pub fn install(environment: &Environment, offer: &Offer, report: &mut dyn FnMut(&str)) -> Result<()> {
    match offer.source {
        StoreSource::Packages(kind) => {
            packages::install(environment, kind, std::slice::from_ref(&offer.package), report)
        }
        StoreSource::UserRepository => Err(Error::Refused(Refusal::InvalidName(offer.package.clone()))),
    }
}

/// AUR packages run build scripts strangers wrote, so the user reads and confirms them in a
/// terminal.
pub fn install_from_user_repository(
    environment: &Environment,
    package: &str,
    closing_text: &str,
) -> Result<()> {
    command::validate_name(package)?;
    let helper = updates::build_helper().ok_or_else(|| Error::MissingProgram("yay".to_owned()))?;
    launcher::run_in_terminal(environment, &Invocation::new(helper, ["-S", package]), closing_text)
}

/// The icon of an application as a file on this computer; downloads or converts it once.
pub fn icon(
    environment: &Environment,
    icons: &IconFinder,
    application: &StoreApplication,
) -> Option<PathBuf> {
    if let Some(path) = application.icon_name.as_deref().and_then(|name| icons.find(name)) {
        return Some(path);
    }
    let directory = environment.cache_home.join("hyunarium/icons");
    let target = directory.join(format!("{}.png", normalize(&application.id)));
    if target.is_file() {
        return Some(target);
    }
    if let Some(address) = &application.icon_address {
        return download::fetch(address, &target).ok().map(|()| target);
    }
    let source = application.icon_file.as_ref().filter(|path| path.is_file())?;
    if source.extension().is_some_and(|extension| extension == "jxl") {
        fs::create_dir_all(&directory).ok()?;
        command::run("djxl", &[&source.to_string_lossy(), &target.to_string_lossy()]).ok()?;
        return target.is_file().then_some(target);
    }
    Some(source.clone())
}

/// Screenshot number `index` as a file on this computer.
pub fn screenshot(
    environment: &Environment,
    application: &StoreApplication,
    index: usize,
) -> Result<PathBuf> {
    let address = application
        .screenshots
        .get(index)
        .ok_or_else(|| Error::Refused(Refusal::InvalidName(application.id.clone())))?;
    let name = format!("{}-{index}.png", normalize(&application.id));
    let target = environment.cache_home.join("hyunarium/screenshots").join(name);
    if !target.is_file() {
        download::fetch(address, &target)?;
    }
    Ok(target)
}

fn read_distribution_catalogs(kind: PackageManagerKind, language: &str) -> Vec<StoreApplication> {
    CATALOG_DIRECTORIES
        .iter()
        .filter_map(|directory| fs::read_dir(directory).ok())
        .flat_map(|files| files.flatten().map(|file| file.path()))
        .filter(|path| path.to_string_lossy().ends_with(".xml.gz"))
        .flat_map(|path| read_catalog(&path, StoreSource::Packages(kind), language))
        .collect()
}

fn read_catalog(path: &Path, source: StoreSource, language: &str) -> Vec<StoreApplication> {
    File::open(path)
        .map(|file| parse_catalog(BufReader::new(MultiGzDecoder::new(file)), source, language))
        .unwrap_or_default()
}

/// The same application from the distribution and from Flathub becomes one entry with two
/// offers. Texts and pictures of Flathub are richer, so they win.
pub fn merge(native: Vec<StoreApplication>, flathub: Vec<StoreApplication>) -> Vec<StoreApplication> {
    let id_key = |id: &str| id.strip_suffix(".desktop").unwrap_or(id).to_lowercase();
    let mut merged: Vec<StoreApplication> = Vec::with_capacity(native.len() + flathub.len());
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    for application in flathub {
        by_id.insert(id_key(&application.id), merged.len());
        by_name.entry(normalize(&application.name)).or_insert(merged.len());
        merged.push(application);
    }
    for application in native {
        let known = by_id
            .get(&id_key(&application.id))
            .or_else(|| by_name.get(&normalize(&application.name)).filter(|_| !application.name.is_empty()));
        match known {
            Some(index) => {
                let target = &mut merged[*index];
                for offer in application.offers {
                    // The package of the distribution comes first: it starts faster and is smaller.
                    if !target.offers.iter().any(|known| known.source == offer.source) {
                        target.offers.insert(0, offer);
                    }
                }
                target.icon_name = target.icon_name.take().or(application.icon_name);
            }
            None => {
                by_id.insert(id_key(&application.id), merged.len());
                by_name.insert(normalize(&application.name), merged.len());
                merged.push(application);
            }
        }
    }
    merged.sort_by_cached_key(|application| application.name.to_lowercase());
    merged
}

/// Which text of the current component is being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Id,
    Name,
    Summary,
    Description,
    Developer,
    Homepage,
    Category,
    Screenshot,
    Package,
    Bundle,
    IconName,
    IconAddress,
    IconFile,
}

/// Reads graphical applications from an AppStream catalog. Texts in `language` win over the
/// untranslated ones.
pub fn parse_catalog(reader: impl BufRead, source: StoreSource, language: &str) -> Vec<StoreApplication> {
    let mut reader = Reader::from_reader(reader);
    let mut applications = Vec::new();
    let mut buffer = Vec::new();
    let mut origin = String::new();
    let mut component: Option<Component> = None;
    let mut path: Vec<String> = Vec::new();
    // Broken markup ends the catalog instead of the program.
    while let Ok(event) = reader.read_event_into(&mut buffer) {
        match event {
            Event::Eof => break,
            Event::Start(start) => {
                let name = String::from_utf8_lossy(start.name().as_ref()).into_owned();
                match name.as_str() {
                    "components" => origin = attribute(&start, "origin").unwrap_or_default(),
                    "component" => {
                        let kind = attribute(&start, "type").unwrap_or_default();
                        let is_graphical = kind == "desktop-application" || kind == "desktop";
                        component = is_graphical.then(Component::default);
                        path.clear();
                        path.push(name);
                        buffer.clear();
                        continue;
                    }
                    _ => {}
                }
                if let Some(component) = &mut component {
                    component.open(&path, &name, &start, language);
                }
                path.push(name);
            }
            Event::Text(text) => {
                if let Some(component) = &mut component {
                    component.text.push_str(&text.decode().unwrap_or_default());
                }
            }
            Event::GeneralRef(reference) => {
                if let Some(component) = &mut component {
                    let name = reference.decode().unwrap_or_default().into_owned();
                    component.text.push_str(&resolve_reference(&name));
                }
            }
            Event::End(end) => {
                path.pop();
                if end.name().as_ref() == b"component" {
                    if let Some(component) = component.take() {
                        applications.extend(component.finish(source, &origin));
                    }
                } else if let Some(component) = &mut component {
                    component.close(end.name().as_ref());
                }
            }
            _ => {}
        }
        buffer.clear();
    }
    applications
}

fn resolve_reference(name: &str) -> String {
    let number = name.strip_prefix('#').and_then(|number| match number.strip_prefix('x') {
        Some(digits) => u32::from_str_radix(digits, 16).ok(),
        None => number.parse().ok(),
    });
    match name {
        "amp" => "&".to_owned(),
        "lt" => "<".to_owned(),
        "gt" => ">".to_owned(),
        "quot" => "\"".to_owned(),
        "apos" => "'".to_owned(),
        _ => number.and_then(char::from_u32).map(String::from).unwrap_or_default(),
    }
}

fn attribute(start: &BytesStart, name: &str) -> Option<String> {
    let attribute =
        start.attributes().flatten().find(|attribute| attribute.key.as_ref() == name.as_bytes())?;
    Some(String::from_utf8_lossy(&attribute.value).into_owned())
}

/// A component while it is being read.
#[derive(Default)]
struct Component {
    application: StoreApplication,
    text: String,
    field: Option<Field>,
    /// Whether the current text is in the wanted language.
    is_translated: bool,
    has_translated_description: bool,
    /// Width of the best picture of the current screenshot.
    screenshot_width: u32,
    picture_width: u32,
    icon_size: u32,
    picture_size: u32,
    package: Option<String>,
}

impl Component {
    fn open(&mut self, path: &[String], name: &str, start: &BytesStart, language: &str) {
        self.text.clear();
        self.field = None;
        let text_language = attribute(start, "xml:lang");
        let is_wanted = text_language.as_deref().is_none_or(|text| text == language);
        let parent = path.last().map(String::as_str).unwrap_or_default();
        let kind = attribute(start, "type").unwrap_or_default();
        let width =
            |name: &str| attribute(start, name).and_then(|width| width.parse::<u32>().ok()).unwrap_or(0);
        if name == "screenshot" {
            self.screenshot_width = 0;
        }
        self.field = match (parent, name) {
            _ if !is_wanted => None,
            ("component", "id") => Some(Field::Id),
            ("component", "name") => Some(Field::Name),
            ("component", "summary") => Some(Field::Summary),
            ("developer", "name") | ("component", "developer_name") => Some(Field::Developer),
            ("component", "url") if kind == "homepage" => Some(Field::Homepage),
            ("categories", "category") => Some(Field::Category),
            ("component", "pkgname") => Some(Field::Package),
            ("component", "bundle") if kind == "flatpak" => Some(Field::Bundle),
            ("component", "icon") => {
                self.picture_size = width("width");
                match kind.as_str() {
                    "stock" => Some(Field::IconName),
                    "remote" => Some(Field::IconAddress),
                    "cached" => Some(Field::IconFile),
                    _ => None,
                }
            }
            ("screenshot", "image") => {
                self.picture_width = width("width");
                Some(Field::Screenshot)
            }
            (_, "p" | "li")
                if path.iter().any(|parent| parent == "description")
                // Release notes have descriptions too.
                && !path.iter().any(|parent| parent == "releases") =>
            {
                Some(Field::Description)
            }
            _ => None,
        };
        // Paragraphs carry the language themselves or inherit it from the description.
        self.is_translated = text_language.is_some();
    }

    fn close(&mut self, _name: &[u8]) {
        let Some(field) = self.field.take() else { return };
        let text = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.text.clear();
        if text.is_empty() {
            return;
        }
        let is_translated = self.is_translated;
        let replace = |target: &mut String, text: String| {
            if target.is_empty() || is_translated {
                *target = text;
            }
        };
        let application = &mut self.application;
        match field {
            Field::Id => application.id = text,
            Field::Name => replace(&mut application.name, text),
            Field::Summary => replace(&mut application.summary, text),
            Field::Developer => replace(&mut application.developer, text),
            Field::Description => {
                if is_translated && !self.has_translated_description {
                    self.has_translated_description = true;
                    application.description.clear();
                }
                if is_translated == self.has_translated_description {
                    if !application.description.is_empty() {
                        application.description.push_str("\n\n");
                    }
                    application.description.push_str(&text);
                }
            }
            Field::Homepage => application.homepage = Some(text),
            Field::Category => application.categories.push(text),
            Field::Package => self.package = Some(text),
            // `app/org.videolan.VLC/x86_64/stable`
            Field::Bundle => self.package = text.split('/').nth(1).map(str::to_owned),
            Field::IconName => application.icon_name = Some(text),
            Field::IconAddress
                if self.picture_size > self.icon_size || application.icon_address.is_none() =>
            {
                self.icon_size = self.picture_size;
                application.icon_address = Some(text);
            }
            Field::IconFile if self.picture_size > self.icon_size || application.icon_file.is_none() => {
                self.icon_size = self.picture_size;
                application.icon_file = Some(PathBuf::from(format!("{0}x{0}", self.picture_size)).join(text));
            }
            Field::Screenshot => {
                // The largest picture that is not larger than needed.
                let width = self.picture_width;
                let is_first = self.screenshot_width == 0;
                let is_better = width <= SCREENSHOT_WIDTH && width > self.screenshot_width
                    || width < self.screenshot_width && self.screenshot_width > SCREENSHOT_WIDTH;
                if is_first {
                    application.screenshots.push(text);
                } else if is_better && let Some(last) = application.screenshots.last_mut() {
                    *last = text;
                } else {
                    return;
                }
                self.screenshot_width = width.max(1);
            }
            Field::IconAddress | Field::IconFile => {}
        }
    }

    fn finish(self, source: StoreSource, origin: &str) -> Option<StoreApplication> {
        const ICON_DIRECTORY: &str = "/usr/share/swcatalog/icons";
        let mut application = self.application;
        let package = self.package?;
        if application.name.is_empty() {
            return None;
        }
        application.icon_file =
            application.icon_file.map(|file| Path::new(ICON_DIRECTORY).join(origin).join(file));
        application.offers.push(Offer { source, package, version: String::new() });
        Some(application)
    }
}
