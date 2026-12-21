//! Fetching the files of builds from Hugging Face or from a torrent, and
//! checking them.
//!
//! - [`transfers`] turns a build into the [`Transfer`]s of its files. Each
//!   one is pinned to the commit that the catalogue recorded.
//! - [`fetch`] runs one transfer with `curl`, which resumes a partial file,
//!   and compares the SHA-256 of the data with the catalogue. [`replace`]
//!   does the same for a file that is already there, for an update.
//!   [`fetch_all`] fetches several small files with one `curl` process.
//!   [`fetch_by_torrent`] takes the data of large files from a torrent, and
//!   checks it as the others do.
//!   `curl` runs silent: these functions report the bytes on disk as
//!   [`Progress`], and the caller draws the progress.
//! - [`check()`] compares a file that is already on disk with its transfer.
//!
//! Every transfer carries its own target path. A later version can spread
//! the files of one download over several disks by choosing these paths.

mod accept;
mod check;
mod error;
mod hash;
mod http;
mod pending;
mod space;
mod torrent;
mod transfer;

#[cfg(test)]
mod fixtures;

pub use check::{Check, check};
pub use error::DownloadError;
pub use hash::{git_blob_id, sha256_of_file};
pub use http::{fetch, fetch_all, replace, replace_fresh};
pub use pending::{clear_pending, pending, save_pending};
pub use space::{Obstacle, bytes_to_write, obstacles};
pub use torrent::{fetch_by_torrent, remove_staging, staged_bytes, staging, torrent_file};
pub use transfer::{SMALL_FILE, Transfer, small, transfers};

/// What [`fetch`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The file was downloaded, or a partial download was completed. Its
    /// SHA-256 was compared when the catalogue records one.
    Downloaded,
    /// The file was already there with the recorded size. It was not hashed.
    AlreadyPresent,
}

/// What happens while files are fetched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// The files that are being fetched have this many bytes on disk. The
    /// number includes the data of an earlier run that is continued.
    Received(u64),
    /// The data of a file is complete and its SHA-256 is being computed,
    /// which takes time for a large file.
    Checking,
    /// A torrent has this many peers connected.
    Peers(u32),
}
