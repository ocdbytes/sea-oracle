//! The error of a catalogue that cannot be read.

use std::error::Error;
use std::fmt;

use crate::catalogue::BUILDS_FILE;

/// The error returned when the catalogue files cannot be used.
#[derive(Debug)]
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
