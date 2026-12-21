//! The error of a record that cannot be written or read.

use std::error::Error;
use std::fmt;
use std::path::PathBuf;

use crate::catalogue::CatalogueError;
use crate::installed::FILE;

/// The error returned when the record cannot be written or read.
#[derive(Debug)]
pub enum RecordError {
    /// A file or folder operation failed.
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The reason.
        source: std::io::Error,
    },
    /// The file was written by another version.
    Outdated,
    /// The file is empty, or is not a record of this program.
    NotARecord,
    /// The file is not a record.
    Malformed(CatalogueError),
    /// Another command is writing to the location.
    Locked,
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, .. } => write!(f, "cannot use {}", path.display()),
            Self::Outdated => {
                f.write_str("the record of downloaded builds was written by another version")
            }
            Self::Malformed(_) => f.write_str("the record of downloaded builds is malformed"),
            Self::NotARecord => write!(
                f,
                "the file {FILE} of the location is not a record of sea-oracle; move it out \
                 of the location and run the same download command again: it records the \
                 files that are there"
            ),
            Self::Locked => f.write_str(
                "another sea-oracle command is writing to this location; run the command \
                 again when it ends",
            ),
        }
    }
}

impl Error for RecordError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Malformed(source) => Some(source),
            Self::Outdated | Self::NotARecord | Self::Locked => None,
        }
    }
}
