//! The error of a download.

use std::error::Error;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::curl;

/// The error returned when a download cannot be planned or run.
#[derive(Debug)]
pub enum DownloadError {
    /// A file path or a repo id would leave the download folder, or holds a
    /// control character.
    UnsafePath {
        /// The path as it was given.
        path: String,
    },
    /// A file or folder operation failed.
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The reason.
        source: std::io::Error,
    },
    /// `curl` could not be started.
    CurlMissing(std::io::Error),
    /// The server answered with an error status.
    Http {
        /// The address that was requested.
        url: String,
        /// The HTTP status code.
        status: u16,
    },
    /// `curl` failed without an HTTP error status.
    Curl {
        /// The address that was requested.
        url: String,
        /// The exit code of `curl`, when it exited by itself.
        code: Option<i32>,
    },
    /// The downloaded file does not have the size that the catalogue records.
    SizeMismatch {
        /// The downloaded file.
        path: PathBuf,
        /// The size in the catalogue, in bytes.
        expected: u64,
        /// The size on disk, in bytes.
        found: u64,
    },
    /// The downloaded data does not have the SHA-256 that the catalogue
    /// records. The data was removed.
    HashMismatch {
        /// The file that was being downloaded.
        path: PathBuf,
        /// The SHA-256 in the catalogue.
        expected: String,
        /// The SHA-256 of the downloaded data.
        found: String,
    },
    /// The downloaded data does not have the Git blob id that Hugging Face
    /// reports for the file. The data was removed.
    BlobMismatch {
        /// The file that was being downloaded.
        path: PathBuf,
        /// The Git blob id that Hugging Face reports.
        expected: String,
        /// The Git blob id of the downloaded data.
        found: String,
    },
    /// The BitTorrent client could not start, or a torrent could not be
    /// used.
    Torrent {
        /// What the client reported.
        reason: String,
    },
    /// A torrent delivered no new data for some time, and the file is not
    /// complete.
    TorrentStalled {
        /// The seconds without new data.
        seconds: u64,
    },
    /// The files that `curl` was fetching got no byte for some time, and
    /// `curl` was stopped. The partial data is kept.
    Stalled {
        /// The address that was requested.
        url: String,
        /// The seconds without new data.
        seconds: u64,
    },
    /// The `curl` of the machine is older than the downloads need.
    CurlTooOld {
        /// The version that was found, such as `7.68.0`.
        version: String,
    },
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafePath { path } => {
                write!(
                    f,
                    "the file path {path:?} cannot be used: it would leave the download \
                     folder, or it holds a control character"
                )
            }
            Self::Io { path, .. } => write!(f, "cannot use {}", path.display()),
            Self::CurlMissing(_) => f.write_str("cannot start `curl`; is it installed?"),
            // Measured on a gated repo: 401 without a token, and 403 with a
            // token that Hugging Face accepts for an account without access.
            // The address of a file starts with the page of its repo, which
            // is where a user requests access.
            Self::Http { url, status } => {
                let page = url.split("/resolve/").next().unwrap_or(url);
                match status {
                    401 => write!(
                        f,
                        "Hugging Face asks for a login (HTTP 401); the repo is gated: \
                         request access at {page} and pass a token"
                    ),
                    403 => write!(
                        f,
                        "the account of this token has no access to the repo (HTTP 403); \
                         request access at {page}"
                    ),
                    _ => write!(f, "HTTP {status} for {url}"),
                }
            }
            Self::Curl { url, code } => match code {
                Some(code) => {
                    let reason =
                        curl::reason(*code).map_or_else(String::new, |r| format!(" ({r})"));
                    write!(f, "curl failed with exit code {code}{reason} for {url}")
                }
                None => write!(f, "curl was interrupted for {url}"),
            },
            Self::SizeMismatch {
                path,
                expected,
                found,
            } => write!(
                f,
                "{} has {found} bytes, expected {expected}",
                path.display()
            ),
            Self::HashMismatch {
                path,
                expected,
                found,
            } => write!(
                f,
                "the data downloaded for {} has the SHA-256 {found}, expected {expected}; \
                 it was removed",
                path.display()
            ),
            Self::BlobMismatch {
                path,
                expected,
                found,
            } => write!(
                f,
                "the data downloaded for {} has the Git blob id {found}, expected {expected}; \
                 it was removed",
                path.display()
            ),
            Self::Torrent { reason } => write!(f, "the torrent could not be used: {reason}"),
            Self::Stalled { url, seconds } => write!(
                f,
                "no data arrived for {seconds} seconds for {url}; the transfer was stopped, \
                 and the next run continues it"
            ),
            Self::CurlTooOld { version } => write!(
                f,
                "curl {version} is too old: version {}.{} or newer is needed",
                curl::NEEDED.0,
                curl::NEEDED.1
            ),
            Self::TorrentStalled { seconds } => {
                write!(f, "the torrent delivered no data for {seconds} seconds")
            }
        }
    }
}

impl Error for DownloadError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } | Self::CurlMissing(source) => Some(source),
            _ => None,
        }
    }
}

/// Returns the function that turns an error of the operating system into
/// the [`DownloadError::Io`] of `path`.
pub(super) fn io(path: &Path) -> impl FnOnce(std::io::Error) -> DownloadError {
    let path = path.to_owned();
    move |source| DownloadError::Io { path, source }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_request_says_what_is_missing() {
        let error = |status| {
            let url = "https://huggingface.co/pub/model/resolve/rev/file".to_owned();
            DownloadError::Http { url, status }.to_string()
        };
        // The message names the page of the repo, where access is requested.
        assert!(
            error(401)
                .ends_with("request access at https://huggingface.co/pub/model and pass a token")
        );
        assert!(error(403).ends_with("request access at https://huggingface.co/pub/model"));
        assert_eq!(
            error(500),
            "HTTP 500 for https://huggingface.co/pub/model/resolve/rev/file"
        );
    }
}
