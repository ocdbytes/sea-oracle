//! The catalogue of models, builds and inference engines.
//!
//! The data lives in five CSV files in the `data` folder of the repository.
//! They are compiled into the crate, so a binary carries the catalogue it was
//! built with:
//!
//! - `data/models.csv` has one row per model repo.
//! - `data/builds.csv` has one row per downloadable build of a repo.
//! - `data/files.csv` has one row per file of a build.
//! - `data/engines.csv` has one row per inference engine.
//! - `data/support.csv` has one row per engine and model family, and says which
//!   files of that family the engine loads and which methods it offers.
//!
//! `models.md` sections 11 and 12 specify the columns.

use std::error::Error;
use std::fmt;
use std::str::FromStr;

use crate::Gib;
use crate::csv;
use crate::hardware::Hardware;
use crate::popularity::Popularity;

const MODELS_FILE: &str = "data/models.csv";
const BUILDS_FILE: &str = "data/builds.csv";
const FILES_FILE: &str = "data/files.csv";
const ENGINES_FILE: &str = "data/engines.csv";
const SUPPORT_FILE: &str = "data/support.csv";

// ponytail: the files sit outside the crate directory, so the crate cannot be
// published to a registry as it is. Copy them into the crate when that is needed.
const MODELS_CSV: &str = include_str!("../../../data/models.csv");
const BUILDS_CSV: &str = include_str!("../../../data/builds.csv");
const FILES_CSV: &str = include_str!("../../../data/files.csv");
const ENGINES_CSV: &str = include_str!("../../../data/engines.csv");
const SUPPORT_CSV: &str = include_str!("../../../data/support.csv");

/// The error returned when the catalogue files cannot be used.
#[derive(Debug)]
#[non_exhaustive]
pub enum CatalogueError {
    /// A file is empty.
    MissingHeader {
        /// The name of the file.
        file: &'static str,
    },
    /// A record has a different number of fields than the header.
    FieldCount {
        /// The name of the file.
        file: &'static str,
        /// The line number of the record, starting at 1.
        line: usize,
        /// The number of fields in the record.
        found: usize,
        /// The number of fields in the header.
        expected: usize,
    },
    /// A file lacks a column that the catalogue needs.
    MissingColumn {
        /// The name of the file.
        file: &'static str,
        /// The name of the column.
        column: String,
    },
    /// A field holds a value that cannot be used.
    InvalidValue {
        /// The name of the file.
        file: &'static str,
        /// The line number of the record, starting at 1.
        line: usize,
        /// The name of the column.
        column: String,
        /// The reason the value was rejected.
        source: Box<dyn Error + Send + Sync>,
    },
    /// A model has no row in `data/builds.csv`.
    MissingBuilds {
        /// The repo id of the model.
        model: String,
    },
}

impl fmt::Display for CatalogueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHeader { file } => write!(f, "{file} is empty"),
            Self::FieldCount {
                file,
                line,
                found,
                expected,
            } => write!(
                f,
                "{file} line {line} has {found} fields, expected {expected}"
            ),
            Self::MissingColumn { file, column } => {
                write!(f, "{file} has no column `{column}`")
            }
            Self::InvalidValue {
                file, line, column, ..
            } => write!(f, "{file} line {line} has an invalid `{column}`"),
            Self::MissingBuilds { model } => {
                write!(f, "{BUILDS_FILE} has no build for {model}")
            }
        }
    }
}

impl Error for CatalogueError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidValue { source, .. } => Some(source.as_ref()),
            _ => None,
        }
    }
}

/// The error returned when text names no known value of a catalogue column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownValueError {
    text: String,
}

impl UnknownValueError {
    pub(crate) fn new(text: &str) -> Self {
        Self {
            text: text.to_owned(),
        }
    }
}

impl fmt::Display for UnknownValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown value `{}`", self.text)
    }
}

impl Error for UnknownValueError {}

/// A way to run a build that does not fit in GPU memory as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Method {
    /// The lookup table of the model stays on disk and rows are read on demand.
    TableOnDisk,
    /// The expert weights that do not fit in GPU memory stay in system RAM.
    ExpertsInRam,
    /// The layers that do not fit in GPU memory run from system RAM.
    LayersInRam,
    /// The expert weights that do not fit in memory are read from the SSD.
    SsdStreaming,
}

impl FromStr for Method {
    type Err = UnknownValueError;

    /// Parses a method name as written in the `methods` column of `data/engines.csv`.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not one of the four method names.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "table-on-disk" => Ok(Self::TableOnDisk),
            "experts-in-ram" => Ok(Self::ExpertsInRam),
            "layers-in-ram" => Ok(Self::LayersInRam),
            "ssd-streaming" => Ok(Self::SsdStreaming),
            _ => Err(UnknownValueError::new(text)),
        }
    }
}

/// The credibility tier of a model repo.
///
/// `models.md` section 11.6 gives the rule. The order is from most to least
/// credible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Credibility {
    /// At least 1,000 likes and 100,000 downloads.
    High,
    /// At least 100 likes and 10,000 downloads.
    Medium,
    /// Every other repo.
    Low,
}

impl Credibility {
    /// Returns the tier of a repo with `likes` likes and `downloads`
    /// all-time downloads.
    #[must_use]
    pub fn of(likes: u64, downloads: u64) -> Self {
        if likes >= 1_000 && downloads >= 100_000 {
            Self::High
        } else if likes >= 100 && downloads >= 10_000 {
            Self::Medium
        } else {
            Self::Low
        }
    }

    /// Returns the name of the tier, as written in the `credibility` column.
    pub fn name(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

impl FromStr for Credibility {
    type Err = UnknownValueError;

    /// Parses a tier name as written in the `credibility` column.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not `high`, `medium` or `low`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "high" => Ok(Self::High),
            "medium" => Ok(Self::Medium),
            "low" => Ok(Self::Low),
            _ => Err(UnknownValueError::new(text)),
        }
    }
}

/// The kind of a model repo, from the `category` column of `data/models.csv`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Category {
    /// Edited or tuned for security work.
    SecurityTuned,
    /// Refusals removed, without security training.
    Uncensored,
    /// The unmodified model of a lab, or a plain quantization of it.
    Stock,
}

impl Category {
    /// Returns the name of the category, as written in the `category` column.
    pub fn name(self) -> &'static str {
        match self {
            Self::SecurityTuned => "security-tuned",
            Self::Uncensored => "uncensored",
            Self::Stock => "stock",
        }
    }
}

impl FromStr for Category {
    type Err = UnknownValueError;

    /// Parses a category name as written in the `category` column.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not a known category.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "security-tuned" => Ok(Self::SecurityTuned),
            "uncensored" => Ok(Self::Uncensored),
            "stock" => Ok(Self::Stock),
            _ => Err(UnknownValueError::new(text)),
        }
    }
}

/// One file of a build, as stored in the repo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    path: String,
    bytes: u64,
    sha256: Option<String>,
}

impl File {
    /// Returns the path of the file inside the repo.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the size of the file in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Returns the SHA-256 of the file as hexadecimal text.
    ///
    /// `None` for a small file that the Hub stores without a SHA-256.
    pub fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }
}

/// The file format of a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Format {
    /// GGUF files, as read by llama.cpp and engines derived from it.
    Gguf,
    /// EXL3 files, as read by ExLlamaV3.
    Exl3,
    /// Safetensors files with full or quantized weights.
    Safetensors,
    /// Any other format.
    Other,
}

impl Format {
    /// Returns the name of the format, as written in `data/builds.csv`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Gguf => "gguf",
            Self::Exl3 => "exl3",
            Self::Safetensors => "safetensors",
            Self::Other => "other",
        }
    }
}

impl FromStr for Format {
    type Err = UnknownValueError;

    /// Parses a format name as written in `data/builds.csv` and `data/support.csv`.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not a known format.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "gguf" => Ok(Self::Gguf),
            "exl3" => Ok(Self::Exl3),
            "safetensors" => Ok(Self::Safetensors),
            "other" => Ok(Self::Other),
            _ => Err(UnknownValueError::new(text)),
        }
    }
}

/// One downloadable build of a model: a quantization tier or the whole repo.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    file: String,
    format: Format,
    size: Gib,
    table: Gib,
    files: Vec<File>,
}

impl Build {
    /// Creates a build.
    ///
    /// `table` is the part of `size` that is a lookup table which an engine
    /// can read from disk. It is zero when the build has no such table.
    #[must_use]
    pub fn new(file: impl Into<String>, format: Format, size: Gib, table: Gib) -> Self {
        Self {
            file: file.into(),
            format,
            size,
            table,
            files: Vec::new(),
        }
    }

    /// Returns the files of the build.
    ///
    /// Empty when the catalogue was built without a file list.
    pub fn files(&self) -> &[File] {
        &self.files
    }

    /// Returns the size of all files of the build in bytes.
    ///
    /// Zero when the catalogue was built without a file list.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(File::bytes).sum()
    }

    /// Returns the file format of the build.
    pub fn format(&self) -> Format {
        self.format
    }

    /// Returns the file name of the build, or `whole repo`.
    pub fn file(&self) -> &str {
        &self.file
    }

    /// Returns the size of all files of the build.
    pub fn size(&self) -> Gib {
        self.size
    }

    /// Returns the size of the lookup table inside the build.
    pub fn table(&self) -> Gib {
        self.table
    }

    /// Returns the size that must be in memory when the table stays on disk.
    pub fn resident(&self) -> Gib {
        self.size.saturating_sub(self.table)
    }
}

/// One model repo of the catalogue with its builds.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    id: String,
    family: String,
    moe: bool,
    essential: bool,
    credibility: Credibility,
    likes: u64,
    /// True when `likes` and `credibility` were fetched from Hugging Face.
    live: bool,
    data_date: String,
    category: Category,
    gated: bool,
    verified: bool,
    license: String,
    revision: String,
    default_build: usize,
    builds: Vec<Build>,
}

impl Model {
    /// Returns the repo id, such as `Qwen/Qwen4-35B-A3B`.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Returns the base-model family, such as `qwen4-35b-a3b`.
    pub fn family(&self) -> &str {
        &self.family
    }

    /// Returns true when the model is a mixture of experts.
    pub fn is_moe(&self) -> bool {
        self.moe
    }

    /// Returns the publisher: the part of the repo id before the slash.
    pub fn publisher(&self) -> &str {
        self.id.split('/').next().unwrap_or_default()
    }

    /// Returns true when the model is flagged essential in `data/models.csv`.
    pub fn is_essential(&self) -> bool {
        self.essential
    }

    /// Returns the credibility tier of the repo.
    pub fn credibility(&self) -> Credibility {
        self.credibility
    }

    /// Returns the number of likes of the repo.
    pub fn likes(&self) -> u64 {
        self.likes
    }

    /// Returns true when the likes and the credibility were fetched from
    /// Hugging Face, and false when they are those of `data/models.csv`.
    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Returns the day on which the numbers of `data/models.csv` were
    /// fetched, such as `2026-12-11`. The text is empty when the file does
    /// not record the day.
    pub fn data_date(&self) -> &str {
        &self.data_date
    }

    /// Returns the kind of the repo.
    pub fn category(&self) -> Category {
        self.category
    }

    /// Returns true when the repo asks for a login before it serves files.
    pub fn is_gated(&self) -> bool {
        self.gated
    }

    /// Returns the licence tag of the repo, as in the `license` column, or
    /// an empty text when the catalogue has none.
    pub fn license(&self) -> &str {
        &self.license
    }

    /// Returns true when the files of the repo may be fetched and shared by
    /// BitTorrent: the licence is `apache-2.0` or `mit`, and the repo is not
    /// gated.
    ///
    /// Both licences allow redistribution. A torrent of a gated repo would
    /// go around the access request of its publisher.
    pub fn allows_torrent(&self) -> bool {
        !self.gated && matches!(self.license.as_str(), "apache-2.0" | "mit")
    }

    /// Returns true when the publisher is a well-known lab, as recorded in
    /// the `verified` column.
    ///
    /// This says who published the files. It does not say they are safe.
    pub fn is_verified(&self) -> bool {
        self.verified
    }

    /// Returns the commit of the repo that the file list was read from.
    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Returns the build named in the `one_build_file` column: the
    /// 4-bit-class build, or the whole repo.
    pub fn default_build(&self) -> &Build {
        &self.builds[self.default_build]
    }

    /// Returns the build with this file name, when the model has one.
    #[must_use]
    pub fn build(&self, file: &str) -> Option<&Build> {
        self.builds.iter().find(|build| build.file() == file)
    }

    /// Returns the builds of the model. The slice is never empty.
    pub fn builds(&self) -> &[Build] {
        &self.builds
    }
}

/// What one engine documents for the files of one model family.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Support {
    /// The model family, or `*` for every family.
    family: String,
    formats: Vec<Format>,
    /// The publishers whose files the engine loads, or `*` for every publisher.
    publishers: Vec<String>,
    /// True when the engine runs these files on Apple Silicon.
    apple: bool,
    /// True when the engine runs these files without a GPU.
    cpu_only: bool,
    methods: Vec<Method>,
}

impl Support {
    fn covers(&self, model: &Model, build: &Build, hw: &Hardware) -> bool {
        (self.family == "*" || self.family == model.family())
            && self.formats.contains(&build.format())
            && self
                .publishers
                .iter()
                .any(|p| p == "*" || p == model.publisher())
            && (self.apple || !hw.is_apple())
            && (self.cpu_only || !hw.is_cpu_only())
    }
}

/// One inference engine, with the files it loads and the methods it offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    name: String,
    support: Vec<Support>,
}

impl Engine {
    /// Returns the name of the engine.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns true when the engine's documentation says it loads `build` of
    /// `model` on a machine like `hw`.
    #[must_use]
    pub fn loads(&self, model: &Model, build: &Build, hw: &Hardware) -> bool {
        self.support.iter().any(|s| s.covers(model, build, hw))
    }

    /// Returns true when the engine loads `build` of `model` on a machine
    /// like `hw` and offers `method` for it.
    #[must_use]
    pub fn offers(&self, method: Method, model: &Model, build: &Build, hw: &Hardware) -> bool {
        self.support
            .iter()
            .any(|s| s.covers(model, build, hw) && s.methods.contains(&method))
    }
}

/// The models and engines that `sea-oracle` knows.
#[derive(Clone, Debug)]
pub struct Catalogue {
    models: Vec<Model>,
    engines: Vec<Engine>,
}

impl Catalogue {
    /// Loads the catalogue that was compiled into the crate.
    ///
    /// # Errors
    ///
    /// Returns an error when a file is malformed, a value cannot be parsed or
    /// a model has no build.
    pub fn load() -> Result<Self, CatalogueError> {
        Self::from_csv(MODELS_CSV, BUILDS_CSV, ENGINES_CSV, SUPPORT_CSV)?.with_files(FILES_CSV)
    }

    /// Adds the files of every build from the text of `data/files.csv`.
    ///
    /// A row for a model or build that the catalogue does not hold is
    /// ignored.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is malformed or a size cannot be parsed.
    pub fn with_files(mut self, files: &str) -> Result<Self, CatalogueError> {
        for row in &csv::read(FILES_FILE, files)? {
            let (id, build_file) = (row.text("model")?, row.text("build_file")?);
            let sha256 = row.text("sha256")?;
            let file = File {
                path: row.text("path")?.to_owned(),
                bytes: row.parse("bytes")?,
                sha256: (!sha256.is_empty()).then(|| sha256.to_owned()),
            };
            let build = self
                .models
                .iter_mut()
                .find(|model| model.id == id)
                .and_then(|model| model.builds.iter_mut().find(|b| b.file == build_file));
            if let Some(build) = build {
                build.files.push(file);
            }
        }
        Ok(self)
    }

    /// Replaces the likes of every model that `live` has numbers for, and
    /// computes its credibility from those numbers.
    ///
    /// A model without numbers in `live` keeps those of `data/models.csv`.
    /// Nothing else changes: the files of a build, their commit and their
    /// SHA-256 always come from the catalogue.
    #[must_use]
    pub fn with_popularity(mut self, live: &Popularity) -> Self {
        for model in &mut self.models {
            if let Some((likes, downloads)) = live.numbers(&model.id) {
                model.likes = likes;
                model.credibility = Credibility::of(likes, downloads);
                model.live = true;
            }
        }
        self
    }

    /// Builds a catalogue from the text of the four CSV files.
    ///
    /// # Errors
    ///
    /// Returns an error when a text is malformed, a value cannot be parsed,
    /// a model has no build or a support entry names an unknown engine.
    pub fn from_csv(
        models: &str,
        builds: &str,
        engines: &str,
        support: &str,
    ) -> Result<Self, CatalogueError> {
        let builds = csv::read(BUILDS_FILE, builds)?
            .iter()
            .map(|row| {
                let build = Build::new(
                    row.text("build_file")?,
                    row.parse("format")?,
                    row.parse("build_gib")?,
                    row.parse("table_gib")?,
                );
                let revision = row.text("revision")?.to_owned();
                Ok((row.text("model")?.to_owned(), build, revision))
            })
            .collect::<Result<Vec<_>, CatalogueError>>()?;

        let models = csv::read(MODELS_FILE, models)?
            .iter()
            .map(|row| {
                let id = row.text("model")?;
                let mut rows = builds.iter().filter(|(model, ..)| model == id).peekable();
                let Some((_, _, revision)) = rows.peek() else {
                    return Err(CatalogueError::MissingBuilds {
                        model: id.to_owned(),
                    });
                };
                let revision = revision.clone();
                let builds: Vec<Build> = rows.map(|(_, build, _)| build.clone()).collect();
                // `one_build_file` can carry a folder. A build is named by
                // its file name alone.
                let one_build = row.text("one_build_file")?;
                let one_build = one_build.rsplit('/').next().unwrap_or(one_build);
                let default_build = builds
                    .iter()
                    .position(|build| build.file() == one_build)
                    .unwrap_or(0);
                let moe = match row.text("arch")? {
                    "moe" => true,
                    "dense" => false,
                    other => return Err(row.invalid("arch", UnknownValueError::new(other))),
                };
                Ok(Model {
                    id: id.to_owned(),
                    family: row.text("family")?.to_owned(),
                    moe,
                    essential: row.text("essential")? == "yes",
                    credibility: row.parse("credibility")?,
                    likes: row.parse("likes")?,
                    live: false,
                    data_date: row.optional("data_date").unwrap_or_default().to_owned(),
                    category: row.parse("category")?,
                    gated: row.text("notes")?.split("; ").any(|note| note == "gated"),
                    verified: row.optional("verified") == Some("verified"),
                    license: row.optional("license").unwrap_or_default().to_owned(),
                    revision,
                    default_build,
                    builds,
                })
            })
            .collect::<Result<Vec<_>, CatalogueError>>()?;

        let mut engines = csv::read(ENGINES_FILE, engines)?
            .iter()
            .map(|row| {
                Ok(Engine {
                    name: row.text("engine")?.to_owned(),
                    support: Vec::new(),
                })
            })
            .collect::<Result<Vec<_>, CatalogueError>>()?;

        for row in &csv::read(SUPPORT_FILE, support)? {
            // An empty `methods` field means the engine loads the files and
            // offers no method for a build that is larger than GPU memory.
            let methods = row
                .text("methods")?
                .split(';')
                .filter(|name| !name.is_empty())
                .map(|name| name.parse().map_err(|e| row.invalid("methods", e)))
                .collect::<Result<Vec<Method>, CatalogueError>>()?;
            let formats = row
                .text("formats")?
                .split(';')
                .map(|name| name.parse().map_err(|e| row.invalid("formats", e)))
                .collect::<Result<Vec<Format>, CatalogueError>>()?;
            let name = row.text("engine")?;
            let engine = engines
                .iter_mut()
                .find(|engine| engine.name == name)
                .ok_or_else(|| row.invalid("engine", UnknownValueError::new(name)))?;
            engine.support.push(Support {
                family: row.text("family")?.to_owned(),
                formats,
                publishers: row
                    .text("publishers")?
                    .split(';')
                    .map(str::to_owned)
                    .collect(),
                apple: row.text("apple")? == "yes",
                cpu_only: row.text("cpu_only")? == "yes",
                methods,
            });
        }

        Ok(Self { models, engines })
    }

    /// Returns the models in the order of `data/models.csv`.
    pub fn models(&self) -> &[Model] {
        &self.models
    }

    /// Returns the model with this repo id, when the catalogue has it.
    #[must_use]
    pub fn model(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.id() == id)
    }

    /// Returns the engines in the order of `data/engines.csv`.
    pub fn engines(&self) -> &[Engine] {
        &self.engines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{BUILDS, FILES, MODELS, SUPPORT};

    const ENGINES: &str = "engine\n";

    #[test]
    fn embedded_catalogue_loads() {
        let catalogue = Catalogue::load().unwrap();
        assert!(!catalogue.models().is_empty());
        assert!(!catalogue.engines().is_empty());
        assert!(catalogue.models().iter().all(|m| !m.builds().is_empty()));
    }

    #[test]
    fn embedded_catalogue_has_files_and_revisions() {
        let catalogue = Catalogue::load().unwrap();
        for model in catalogue.models() {
            assert_eq!(model.revision().len(), 40, "revision of {}", model.id());
            for build in model.builds() {
                assert!(!build.files().is_empty(), "files of {}", model.id());
                // The sizes in the two files agree to the rounding of `build_gib`.
                let gib = Gib::from_bytes(build.bytes() as f64).get();
                assert!(
                    (gib - build.size().get()).abs() < 0.06,
                    "size of {}",
                    model.id()
                );
            }
        }
        let gated = catalogue.models().iter().filter(|m| m.is_gated()).count();
        let verified = catalogue
            .models()
            .iter()
            .filter(|m| m.is_verified())
            .count();
        assert!(gated > 0 && verified > 0 && verified < catalogue.models().len());
        // The licence decides whether a torrent may be used. No gated repo
        // allows one, whatever its licence.
        let torrent = catalogue.models().iter().filter(|m| m.allows_torrent());
        assert_eq!(torrent.clone().count(), 73);
        assert!(torrent.clone().all(|m| !m.is_gated()));
        assert!(
            torrent
                .into_iter()
                .all(|m| ["apache-2.0", "mit"].contains(&m.license()))
        );
    }

    #[test]
    fn the_credibility_column_follows_the_rule() {
        assert_eq!(Credibility::of(1_000, 100_000), Credibility::High);
        assert_eq!(Credibility::of(999, 9_000_000), Credibility::Medium);
        assert_eq!(Credibility::of(100, 10_000), Credibility::Medium);
        assert_eq!(Credibility::of(5_000, 9_999), Credibility::Low);
        // The program computes the tier from live numbers with the same rule.
        for row in &csv::read(MODELS_FILE, MODELS_CSV).unwrap() {
            let tier = Credibility::of(
                row.parse("likes").unwrap(),
                row.parse("downloads_all_time").unwrap(),
            );
            let model = row.text("model").unwrap();
            assert_eq!(tier, row.parse("credibility").unwrap(), "tier of {model}");
            assert_eq!(row.text("data_date").unwrap().len(), 10, "date of {model}");
        }
    }

    #[test]
    fn a_model_reads_its_category_default_build_and_files() {
        let models = format!(
            "{MODELS}a/b,f,moe,yes,high,5,security-tuned,few likes; gated,folder/q4.gguf\n"
        );
        let builds = format!("{BUILDS}a/b,q2.gguf,gguf,5,0,abc\na/b,q4.gguf,gguf,9,0,abc\n");
        let files = format!(
            "{FILES}a/b,q4.gguf,sub/q4-00001-of-00002.gguf,6000,aa\n\
             a/b,q4.gguf,sub/q4-00002-of-00002.gguf,3000,\n\
             a/b,missing.gguf,x.gguf,1,\n\
             other/model,q4.gguf,x.gguf,1,\n"
        );
        let catalogue = Catalogue::from_csv(&models, &builds, ENGINES, SUPPORT)
            .unwrap()
            .with_files(&files)
            .unwrap();
        let model = &catalogue.models()[0];
        assert_eq!(model.category(), Category::SecurityTuned);
        assert!(model.is_gated());
        assert_eq!(model.revision(), "abc");
        assert_eq!(model.default_build().file(), "q4.gguf");
        assert!(model.build("q2.gguf").unwrap().files().is_empty());
        let q4 = model.build("q4.gguf").unwrap();
        assert_eq!(q4.bytes(), 9000);
        assert_eq!(q4.files()[0].sha256(), Some("aa"));
        assert_eq!(q4.files()[1].sha256(), None);
    }

    #[test]
    fn a_model_without_builds_is_an_error() {
        let models = format!("{MODELS}a/b,f,moe,yes,high,5,stock,,\n");
        let error = Catalogue::from_csv(&models, BUILDS, ENGINES, SUPPORT).unwrap_err();
        assert!(matches!(error, CatalogueError::MissingBuilds { .. }));
    }

    #[test]
    fn an_unknown_method_or_engine_is_an_error() {
        let engines = format!("{ENGINES}x\n");
        let support = format!("{SUPPORT}x,*,gguf,*,yes,yes,teleport\n");
        let error = Catalogue::from_csv(MODELS, BUILDS, &engines, &support).unwrap_err();
        assert!(matches!(
            error,
            CatalogueError::InvalidValue { line: 2, .. }
        ));
        assert!(error.source().is_some());

        let support = format!("{SUPPORT}y,*,gguf,*,yes,yes,ssd-streaming\n");
        let error = Catalogue::from_csv(MODELS, BUILDS, &engines, &support).unwrap_err();
        assert!(matches!(
            error,
            CatalogueError::InvalidValue { line: 2, .. }
        ));
    }

    #[test]
    fn an_engine_is_matched_by_family_format_publisher_and_platform() {
        let models = format!(
            "{MODELS}pub-a/m,fam-a,moe,,high,1,stock,,\npub-b/m,fam-a,moe,,high,1,stock,,\n"
        );
        let builds = format!(
            "{BUILDS}pub-a/m,a.gguf,gguf,10,0,r1\npub-a/m,whole repo,exl3,10,0,r1\npub-b/m,b.gguf,gguf,10,0,r2\n"
        );
        let engines = format!("{ENGINES}own-files\nany-gguf\n");
        let support = format!(
            "{SUPPORT}own-files,fam-a,gguf,pub-a,no,no,ssd-streaming\nany-gguf,*,gguf,*,yes,yes,\n"
        );
        let catalogue = Catalogue::from_csv(&models, &builds, &engines, &support).unwrap();
        let [own, any] = catalogue.engines() else {
            panic!("expected two engines");
        };
        let [a, b] = catalogue.models() else {
            panic!("expected two models");
        };
        let (a_gguf, a_exl3, b_gguf) = (&a.builds()[0], &a.builds()[1], &b.builds()[0]);
        let machine = |builder: crate::hardware::HardwareBuilder| {
            builder.ram(Gib::new(64.0)).build().unwrap()
        };
        let pc = machine(Hardware::builder().vram(Gib::new(24.0)));
        let mac = machine(Hardware::builder().apple_silicon(true));
        let no_gpu = machine(Hardware::builder());

        // `own-files` loads only the GGUF files of publisher `pub-a`.
        assert!(own.offers(Method::SsdStreaming, a, a_gguf, &pc));
        assert!(!own.loads(a, a_exl3, &pc));
        assert!(!own.loads(b, b_gguf, &pc));
        // It runs neither on Apple Silicon nor without a GPU.
        assert!(!own.loads(a, a_gguf, &mac));
        assert!(!own.loads(a, a_gguf, &no_gpu));
        // `any-gguf` loads every GGUF file on every machine and offers no method.
        assert!(any.loads(a, a_gguf, &pc) && any.loads(b, b_gguf, &mac));
        assert!(any.loads(a, a_gguf, &no_gpu));
        assert!(!any.loads(a, a_exl3, &pc));
        assert!(!any.offers(Method::SsdStreaming, a, a_gguf, &pc));
        assert_eq!(a.publisher(), "pub-a");
    }
}
