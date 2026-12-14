//! The list of builds that `analyse` found for a device.
//!
//! `analyse` saves the list, and `download` reads it, so that a download
//! offers the builds that were shown without probing the machine again. The
//! file starts with comment lines that describe the device, followed by CSV:
//!
//! ```text
//! # sea-oracle saved list, version 2, sea-oracle 0.0.5
//! # device: Apple M4 Pro
//! # os: macos
//! # arch: aarch64
//! # ram_gib: 24.000
//! # vram_gib: 0.000
//! # shared_memory: yes
//! # reserve_gib: 8.000
//! # gpu_reserve_gib: 0.000
//! # context_gib: 2.000
//! # memory_detected: yes
//! list,model,build_file,fit,memory_gib,engines
//! essential,publisher/model,file.gguf,native,14.0,llama.cpp
//! supported,publisher/other,file.gguf,table-on-disk,11.9,llama.cpp;Strata
//! ```
//!
//! The device lines let `download` check that the list was made for the
//! machine it runs on. The file holds two lists. The `essential` rows come
//! first: they are the builds that run of the models that the catalogue
//! flags as essential. The `supported` rows are every other build that runs.
//! A build that does not run is not saved.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::Gib;
use crate::catalogue::CatalogueError;
use crate::csv;
use crate::fit::{Assessment, Fit};
use crate::hardware::Hardware;

/// The name of the saved list in the sea-oracle home.
pub const FILE: &str = "supported.csv";
/// The first line of the file. A list of another version of the program,
/// which can have another catalogue, is not read.
const VERSION: &str = concat!(
    "# sea-oracle saved list, version 2, sea-oracle ",
    env!("CARGO_PKG_VERSION")
);
const COLUMNS: [&str; 6] = [
    "list",
    "model",
    "build_file",
    "fit",
    "memory_gib",
    "engines",
];
/// Two memory sizes that differ by less than this are the same device.
const TOLERANCE: f64 = 0.05;

/// The error returned when the saved list cannot be written or read.
#[derive(Debug)]
pub enum StoreError {
    /// A file or folder operation failed.
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The reason.
        source: std::io::Error,
    },
    /// The file was written by another version and lacks the device lines.
    Outdated,
    /// The file is not a saved list.
    Malformed(CatalogueError),
    /// A device line is missing or holds a value that cannot be used.
    Device {
        /// The name of the device line.
        key: &'static str,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, .. } => write!(f, "cannot use {}", path.display()),
            Self::Outdated => f.write_str("the saved list was written by another version"),
            Self::Malformed(_) => f.write_str("the saved list is malformed"),
            Self::Device { key } => write!(f, "the saved list has no usable `{key}` line"),
        }
    }
}

impl Error for StoreError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Malformed(source) => Some(source),
            Self::Outdated | Self::Device { .. } => None,
        }
    }
}

/// The device that a saved list was made for.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    name: String,
    os: String,
    arch: String,
    ram: Gib,
    vram: Gib,
    shared: bool,
    reserve: Gib,
    gpu_reserve: Gib,
    context: Gib,
    detected: bool,
}

impl Device {
    /// Describes `hw` as the device of a saved list.
    ///
    /// `context` is the memory that was kept for the context cache.
    /// `detected` is false when an option replaced a detected memory value,
    /// so that the description may be of another machine.
    #[must_use]
    pub fn new(hw: &Hardware, context: Gib, detected: bool) -> Self {
        Self {
            name: hw.name().replace(['\n', '\r'], " "),
            os: std::env::consts::OS.to_owned(),
            arch: std::env::consts::ARCH.to_owned(),
            ram: hw.ram(),
            vram: hw.vram(),
            shared: hw.is_shared(),
            reserve: hw.reserve(),
            gpu_reserve: hw.gpu_reserve(),
            context,
            detected,
        }
    }

    /// Returns the system memory that was left to the operating system.
    pub fn reserve(&self) -> Gib {
        self.reserve
    }

    /// Returns the GPU memory that was left to the driver and the desktop.
    pub fn gpu_reserve(&self) -> Gib {
        self.gpu_reserve
    }

    /// Returns the memory that was kept for the context cache.
    pub fn context(&self) -> Gib {
        self.context
    }

    /// Returns false when an option replaced a detected memory value.
    pub fn was_detected(&self) -> bool {
        self.detected
    }

    /// Describes the device in one line.
    pub fn summary(&self) -> String {
        let memory = if self.shared {
            format!("{:.1} GiB shared by CPU and GPU", self.ram)
        } else if self.vram == Gib::ZERO {
            format!("{:.1} GiB RAM, no GPU", self.ram)
        } else {
            format!("{:.1} GiB GPU, {:.1} GiB RAM", self.vram, self.ram)
        };
        format!("{}, {memory}", self.name)
    }

    /// Returns true when `hw` is the device of the list.
    ///
    /// The name, the system, the memory sizes and the memory layout are
    /// compared. The reserves are settings and are not compared.
    #[must_use]
    pub fn is_same_as(&self, hw: &Hardware) -> bool {
        let close = |a: Gib, b: Gib| (a.get() - b.get()).abs() < TOLERANCE;
        self.name == hw.name()
            && self.os == std::env::consts::OS
            && self.arch == std::env::consts::ARCH
            && self.shared == hw.is_shared()
            && close(self.ram, hw.ram())
            && close(self.vram, hw.vram())
    }

    /// Formats the device as the comment lines of the file.
    fn to_lines(&self) -> String {
        let yes_no = |value: bool| if value { "yes" } else { "no" };
        format!(
            "{VERSION}\n# device: {}\n# os: {}\n# arch: {}\n# ram_gib: {:.3}\n# vram_gib: {:.3}\n\
             # shared_memory: {}\n# reserve_gib: {:.3}\n# gpu_reserve_gib: {:.3}\n\
             # context_gib: {:.3}\n# memory_detected: {}\n",
            self.name,
            self.os,
            self.arch,
            self.ram,
            self.vram,
            yes_no(self.shared),
            self.reserve,
            self.gpu_reserve,
            self.context,
            yes_no(self.detected),
        )
    }

    /// Reads the device from the comment lines of the file.
    fn parse(text: &str) -> Result<Self, StoreError> {
        let value = |key: &'static str| {
            let prefix = format!("# {key}: ");
            text.lines()
                .find_map(|line| line.strip_prefix(prefix.as_str()))
                .ok_or(StoreError::Device { key })
        };
        let size = |key: &'static str| -> Result<Gib, StoreError> {
            value(key)?.parse().map_err(|_| StoreError::Device { key })
        };
        let flag = |key: &'static str| match value(key)? {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => Err(StoreError::Device { key }),
        };
        Ok(Self {
            name: value("device")?.to_owned(),
            os: value("os")?.to_owned(),
            arch: value("arch")?.to_owned(),
            ram: size("ram_gib")?,
            vram: size("vram_gib")?,
            shared: flag("shared_memory")?,
            reserve: size("reserve_gib")?,
            gpu_reserve: size("gpu_reserve_gib")?,
            context: size("context_gib")?,
            detected: flag("memory_detected")?,
        })
    }
}

/// One build of the saved list.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedBuild {
    essential: bool,
    model: String,
    build_file: String,
    fit: Fit,
    memory: Option<Gib>,
    engines: Vec<String>,
}

impl SavedBuild {
    /// Returns the repo id of the model.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Returns the file name of the build, or `whole repo`.
    pub fn build_file(&self) -> &str {
        &self.build_file
    }

    /// Returns how the build fits on the device.
    pub fn fit(&self) -> Fit {
        self.fit
    }

    /// Returns the memory the build occupies, when it fits in memory.
    pub fn memory(&self) -> Option<Gib> {
        self.memory
    }

    /// Returns the names of the engines that run the build with this fit.
    pub fn engines(&self) -> &[String] {
        &self.engines
    }
}

/// The builds that run on one device: the essential list, then the rest.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedList {
    device: Device,
    builds: Vec<SavedBuild>,
}

impl SavedList {
    /// Creates the list from the assessments of `device`.
    ///
    /// Assessments with [`Fit::None`] are left out. The order inside each of
    /// the two lists is the order of `assessments`.
    #[must_use]
    pub fn from_assessments(device: Device, assessments: &[Assessment<'_>]) -> Self {
        let saved = |essential: bool| {
            assessments
                .iter()
                .filter(move |a| a.fit() != Fit::None && a.model().is_essential() == essential)
                .map(move |a| SavedBuild {
                    essential,
                    model: a.model().id().to_owned(),
                    build_file: a.build().file().to_owned(),
                    fit: a.fit(),
                    memory: a.memory(),
                    engines: a.engines().iter().map(|e| e.name().to_owned()).collect(),
                })
        };
        Self {
            device,
            builds: saved(true).chain(saved(false)).collect(),
        }
    }

    /// Returns the device the list was made for.
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// Returns the builds: the essential list first, then the supported list.
    pub fn builds(&self) -> &[SavedBuild] {
        &self.builds
    }

    /// Formats the list as the text of the file.
    pub fn to_csv(&self) -> String {
        let mut text = format!("{}{}\n", self.device.to_lines(), COLUMNS.join(","));
        for build in &self.builds {
            let list = if build.essential {
                "essential"
            } else {
                "supported"
            };
            let memory = build
                .memory
                .map_or_else(String::new, |memory| format!("{memory:.1}"));
            let engines = build.engines.join(";");
            let fields = [
                list,
                &build.model,
                &build.build_file,
                build.fit.name(),
                &memory,
                &engines,
            ];
            text.push_str(&csv::write_record(&fields));
            text.push('\n');
        }
        text
    }

    /// Parses the text of the file.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Outdated`] when the text lacks the version line,
    /// [`StoreError::Device`] for a bad device line and
    /// [`StoreError::Malformed`] when the rows are not a saved list.
    pub fn parse(text: &str) -> Result<Self, StoreError> {
        if text.lines().next() != Some(VERSION) {
            return Err(StoreError::Outdated);
        }
        let device = Device::parse(text)?;
        let rows: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        let builds = csv::read(FILE, &rows.join("\n"))
            .and_then(|records| {
                records
                    .iter()
                    .map(|row| {
                        let memory = row.text("memory_gib")?;
                        Ok(SavedBuild {
                            essential: row.text("list")? == "essential",
                            model: row.text("model")?.to_owned(),
                            build_file: row.text("build_file")?.to_owned(),
                            fit: row.parse("fit")?,
                            memory: if memory.is_empty() {
                                None
                            } else {
                                Some(row.parse("memory_gib")?)
                            },
                            engines: row
                                .text("engines")?
                                .split(';')
                                .filter(|name| !name.is_empty())
                                .map(str::to_owned)
                                .collect(),
                        })
                    })
                    .collect()
            })
            .map_err(StoreError::Malformed)?;
        Ok(Self { device, builds })
    }

    /// Writes the list to `path` and creates the folders above it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] when a folder or the file cannot be written.
    pub fn save(&self, path: &Path) -> Result<(), StoreError> {
        let io = |path: &Path| {
            let path = path.to_owned();
            move |source| StoreError::Io { path, source }
        };
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(io(folder))?;
        }
        crate::write_atomic(path, self.to_csv().as_bytes()).map_err(io(path))
    }

    /// Reads the list from `path`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] when the file cannot be read, and the
    /// errors of [`Self::parse`] when it is not a saved list.
    pub fn load(path: &Path) -> Result<Self, StoreError> {
        let text = std::fs::read_to_string(path).map_err(|source| StoreError::Io {
            path: path.to_owned(),
            source,
        })?;
        Self::parse(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Catalogue;
    use crate::fit::{self, DEFAULT_CONTEXT};
    use crate::fixtures;

    /// Returns a catalogue with an essential model, a plain model and a
    /// model that is too large for the test machine.
    fn catalogue() -> Catalogue {
        fixtures::catalogue(
            "pub/plain,f,moe,,high,9,stock,,\n\
             pub/star,f,moe,yes,low,1,stock,,\n\
             pub/huge,f,dense,yes,low,1,stock,,\n",
            "pub/plain,plain.gguf,gguf,10,0,r\n\
             pub/star,\"star, v2.gguf\",gguf,31,11,r\n\
             pub/huge,huge.gguf,gguf,900,0,r\n",
            "loader\nsecond\n",
            "loader,*,gguf,*,yes,yes,table-on-disk\n\
             second,*,gguf,*,yes,yes,table-on-disk\n",
        )
    }

    fn pc() -> Hardware {
        Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap()
    }

    fn list() -> SavedList {
        let hw = pc();
        let catalogue = catalogue();
        let assessments = fit::assess(&catalogue, &hw, DEFAULT_CONTEXT);
        SavedList::from_assessments(Device::new(&hw, DEFAULT_CONTEXT, true), &assessments)
    }

    #[test]
    fn the_essential_list_comes_first_and_builds_that_do_not_run_are_left_out() {
        let list = list();
        let found: Vec<_> = list
            .builds()
            .iter()
            .map(|b| (b.essential, b.model(), b.fit(), b.memory()))
            .collect();
        let expected = [
            (true, "pub/star", Fit::TableOnDisk, Some(Gib::new(20.0))),
            (false, "pub/plain", Fit::Native, Some(Gib::new(10.0))),
        ];
        assert_eq!(found, expected);
        assert_eq!(list.builds()[0].engines(), ["loader", "second"]);
    }

    #[test]
    fn the_text_is_parsed_back_to_the_same_list() {
        let list = list();
        let text = list.to_csv();
        let first = format!(
            "# sea-oracle saved list, version 2, sea-oracle {}\n# device: Test CPU\n",
            env!("CARGO_PKG_VERSION")
        );
        assert!(text.starts_with(&first));
        let other = text.replacen(env!("CARGO_PKG_VERSION"), "0.0.0", 1);
        assert!(matches!(
            SavedList::parse(&other),
            Err(StoreError::Outdated)
        ));
        assert!(text.contains("# ram_gib: 32.000\n# vram_gib: 24.000\n# shared_memory: no\n"));
        assert!(
            text.contains("# reserve_gib: 6.000\n# gpu_reserve_gib: 1.000\n# context_gib: 2.000\n")
        );
        assert!(
            text.contains(
                "essential,pub/star,\"star, v2.gguf\",table-on-disk,20.0,loader;second\n"
            )
        );
        assert_eq!(SavedList::parse(&text).unwrap(), list);
    }

    #[test]
    fn the_device_is_compared_with_a_machine() {
        let device = Device::new(&pc(), DEFAULT_CONTEXT, true);
        assert_eq!(device.summary(), "Test CPU, 24.0 GiB GPU, 32.0 GiB RAM");
        assert!(device.is_same_as(&pc()));
        // The reserves are settings and do not make another device.
        let other_reserve = Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .reserve(Gib::new(2.0))
            .build()
            .unwrap();
        assert!(device.is_same_as(&other_reserve));

        let more_ram = Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(64.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap();
        let shared = Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(32.0))
            .shared(true)
            .build()
            .unwrap();
        let renamed = Hardware::builder()
            .name("Other CPU")
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap();
        assert!(!device.is_same_as(&more_ram));
        assert!(!device.is_same_as(&shared));
        assert!(!device.is_same_as(&renamed));
        let mac = Device::new(&shared, DEFAULT_CONTEXT, false);
        assert_eq!(mac.summary(), "Test CPU, 32.0 GiB shared by CPU and GPU");
        assert!(!mac.was_detected());
    }

    #[test]
    fn save_creates_the_folder_and_load_reads_the_file() {
        let folder = fixtures::temp("store");
        let path = folder.join("nested").join("supported.csv");
        let list = list();
        list.save(&path).unwrap();
        let loaded = SavedList::load(&path).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(loaded, list);
    }

    #[test]
    fn a_missing_outdated_or_malformed_file_is_an_error() {
        let missing = SavedList::load(Path::new("/nonexistent/oracle/supported.csv"));
        assert!(matches!(missing, Err(StoreError::Io { .. })));

        let old = "# machine: Mac\nlist,model,build_file,fit\n";
        assert!(matches!(SavedList::parse(old), Err(StoreError::Outdated)));
        assert!(matches!(SavedList::parse(""), Err(StoreError::Outdated)));

        let good = list().to_csv();
        let no_ram = good.replace("# ram_gib: 32.000\n", "");
        assert!(matches!(
            SavedList::parse(&no_ram),
            Err(StoreError::Device { key: "ram_gib" })
        ));
        let bad_flag = good.replace("# shared_memory: no", "# shared_memory: maybe");
        assert!(matches!(
            SavedList::parse(&bad_flag),
            Err(StoreError::Device {
                key: "shared_memory"
            })
        ));
        let bad_fit = good.replace("table-on-disk", "perfect");
        assert!(matches!(
            SavedList::parse(&bad_fit),
            Err(StoreError::Malformed(_))
        ));
    }
}
