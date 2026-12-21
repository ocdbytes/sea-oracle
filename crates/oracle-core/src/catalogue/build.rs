//! A downloadable build of a model, and its files.

use std::str::FromStr;

use crate::Gib;
use crate::catalogue::UnknownValueError;
use crate::catalogue::named::named;

/// One file of a build, as stored in the repo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub(super) path: String,
    pub(super) bytes: u64,
    pub(super) sha256: Option<String>,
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
    /// Every format.
    const ALL: [Self; 4] = [Self::Gguf, Self::Exl3, Self::Safetensors, Self::Other];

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

    /// Parses a format name as written in `data/builds.csv` and
    /// `data/support.csv`.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not a known format.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        named(Self::ALL, Self::name, text)
    }
}

/// One downloadable build of a model: a quantization tier or the whole repo.
#[derive(Clone, Debug, PartialEq)]
pub struct Build {
    pub(super) file: String,
    format: Format,
    size: Gib,
    table: Gib,
    pub(super) files: Vec<File>,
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
