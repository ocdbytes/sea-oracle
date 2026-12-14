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
//! - [`check`] compares a file that is already on disk with its transfer.
//!
//! Every transfer carries its own target path. A later version can spread
//! the files of one download over several disks by choosing these paths.

use std::error::Error;
use std::fmt;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::catalogue::{Build, Model};
use crate::hub::{self, Token};
use crate::{Gib, csv, curl, part_of, torrent};

/// The size below which a file counts as small: 32 MiB.
///
/// The start of a transfer takes longer than the data of such a file, so a
/// caller fetches the small files of a build with [`fetch_all`]. Measured
/// on 2026-12-11 with 24 files of 313 KiB together: 0.67 s per file with one
/// `curl` process per file, and 0.05 s per file with one process that
/// fetches eight files at a time.
pub const SMALL_FILE: u64 = 32 * 1024 * 1024;

/// The number of files that [`fetch_all`] fetches at the same time.
const TOGETHER: usize = 8;

/// How long the files that `curl` fetches may get no byte before `curl` is
/// stopped. `curl` has no such limit of its own.
const HTTP_STALL: Duration = Duration::from_secs(120);

/// The folder of a download location that holds the data of torrents that
/// are not complete.
const TORRENT_FOLDER: &str = ".torrents";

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

/// One file to fetch: where it comes from and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    url: String,
    revision: String,
    path: String,
    target: PathBuf,
    bytes: u64,
    sha256: Option<String>,
    git_blob: Option<String>,
}

impl Transfer {
    /// Returns the transfer of the file `path` of the repo `model`, at the
    /// commit `revision`, into the folder `root`.
    ///
    /// The file goes to `root/publisher/name/path`. `bytes` is its size and
    /// `sha256` the SHA-256 that it must have, when one is known.
    ///
    /// # Errors
    ///
    /// Returns [`DownloadError::UnsafePath`] when the repo id or the path
    /// could leave `root`.
    pub fn new(
        model: &str,
        revision: &str,
        path: &str,
        bytes: u64,
        sha256: Option<&str>,
        root: &Path,
    ) -> Result<Self, DownloadError> {
        let safe = |text: &str| {
            safe_relative(text).ok_or_else(|| DownloadError::UnsafePath {
                path: text.to_owned(),
            })
        };
        let target = root.join(safe(model)?).join(safe(path)?);
        let encoded: Vec<String> = path.split('/').map(hub::encode_segment).collect();
        Ok(Self {
            url: format!(
                "{}/resolve/{}/{}",
                hub::page(model),
                hub::encode_segment(revision),
                encoded.join("/")
            ),
            revision: revision.to_owned(),
            path: path.to_owned(),
            target,
            bytes,
            sha256: sha256.map(str::to_owned),
            git_blob: None,
        })
    }

    /// Sets the Git blob id that the fetched data must have.
    ///
    /// Hugging Face reports this id for every file, and a SHA-256 only for
    /// the files that it stores with Git LFS.
    #[must_use]
    pub fn with_git_blob(mut self, id: &str) -> Self {
        self.git_blob = Some(id.to_owned());
        self
    }

    /// Returns the address of the file, pinned to a commit.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns the commit of the repo that the file is fetched at.
    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Returns the path of the file inside its repo.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the path the file is written to.
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Returns the size of the file in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Returns the SHA-256 that the Hub publishes for the file, if any.
    pub fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }

    /// Returns true for a file that a torrent may deliver or seed: it has
    /// [`SMALL_FILE`] bytes or more, and a SHA-256 to check the data with.
    pub fn is_for_torrent(&self) -> bool {
        self.bytes >= SMALL_FILE && self.sha256.is_some()
    }

    /// Returns true when the target exists and has the recorded size.
    pub fn is_present(&self) -> bool {
        std::fs::metadata(&self.target).is_ok_and(|meta| meta.len() == self.bytes)
    }

    /// Returns the size of the file that is at the target now, or 0 when
    /// none is there. An update replaces this file.
    pub fn bytes_in_place(&self) -> u64 {
        size_of(&self.target)
    }

    /// Returns the bytes of partial data that an earlier run left for the
    /// file, which the next run continues. Partial data that is larger than
    /// the file is not continued, and counts as 0.
    pub fn partial_bytes(&self) -> u64 {
        let bytes = size_of(&part_of(&self.target));
        if bytes > self.bytes { 0 } else { bytes }
    }
}

/// Returns `path` as a relative path, or `None` when it could leave the
/// folder it is joined to.
///
/// The paths come from the file lists of other people's repos, so a path
/// with `..`, a root or a drive prefix is refused. A path with a control
/// character, such as a line break, is refused too: the path is written
/// into the config of `curl`, where a line break starts a new option, and
/// into the record, where it starts a new row.
fn safe_relative(path: &str) -> Option<PathBuf> {
    let relative = Path::new(path);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    let clean = !path.contains('\\') && !path.chars().any(char::is_control);
    (plain && clean && !path.is_empty()).then(|| relative.to_owned())
}

/// Returns the torrent file of the repo `repo` in the download location
/// `root`: `root/publisher/name.torrent`.
///
/// [`fetch_by_torrent`] writes the file, and `seed` reads it in place of an
/// answer from peers.
///
/// # Errors
///
/// Returns [`DownloadError::UnsafePath`] when the repo id could leave
/// `root`.
pub fn torrent_file(root: &Path, repo: &str) -> Result<PathBuf, DownloadError> {
    match safe_relative(repo) {
        Some(_) => Ok(root.join(format!("{repo}.torrent"))),
        None => Err(DownloadError::UnsafePath {
            path: repo.to_owned(),
        }),
    }
}

/// Returns the transfers of the files of one build of `model` into the
/// folder `root`.
///
/// A file goes to `root/publisher/name/path`, where `path` is its path in
/// the repo.
///
/// # Errors
///
/// Returns [`DownloadError::UnsafePath`] when the repo id or a file path
/// could leave `root`.
pub fn transfers(
    model: &Model,
    build: &Build,
    root: &Path,
) -> Result<Vec<Transfer>, DownloadError> {
    build
        .files()
        .iter()
        .map(|file| {
            Transfer::new(
                model.id(),
                model.revision(),
                file.path(),
                file.bytes(),
                file.sha256(),
                root,
            )
        })
        .collect()
}

/// Returns the SHA-256 of the file at `path` as 64 lower-case hex digits.
///
/// # Errors
///
/// Returns the error of the operating system when the file cannot be read.
pub fn sha256_of_file(path: &Path) -> std::io::Result<String> {
    hash_of_file(Sha256::new(), path)
}

/// Returns the id that Git gives the content of the file at `path`, as 40
/// lower-case hex digits.
///
/// The id is the SHA-1 of the text `blob`, the size of the file and a zero
/// byte, followed by the content. Hugging Face reports it for every file of
/// a repo, so it shows whether a local file is the one in the repo.
///
/// # Errors
///
/// Returns the error of the operating system when the file cannot be read.
pub fn git_blob_id(path: &Path) -> std::io::Result<String> {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", std::fs::metadata(path)?.len()));
    hash_of_file(hash, path)
}

/// Adds the content of the file at `path` to `hash` and returns the result
/// as lower-case hex digits.
fn hash_of_file(mut hash: impl Digest, path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    // The file is read in pieces of 1 MiB, so a large file does not need
    // memory of its size.
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hash.update(&buffer[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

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

/// Returns the function that turns an error of the operating system into
/// the [`DownloadError::Io`] of `path`.
fn io(path: &Path) -> impl FnOnce(std::io::Error) -> DownloadError {
    let path = path.to_owned();
    move |source| DownloadError::Io { path, source }
}

/// Returns the size of the file at `path`, or 0 when it is not there.
fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Returns the `curl` config lines that every download shares.
///
/// `curl` is silent, continues a partial file and writes one line per file
/// to standard output when the file ends: the HTTP status, its exit code
/// for the file and the output file, separated by tabs.
fn fetch_options(token: Option<&Token>) -> String {
    format!(
        "location\nfail\ncontinue-at = -\nretry = 3\nsilent\n\
         write-out = \"%{{http_code}}\\t%{{exitcode}}\\t%{{filename_effective}}\\n\"\n{}",
        hub::auth(token)
    )
}

/// What `curl` reported for one file: the HTTP status and the exit code.
type Report = (Option<u16>, Option<i32>);

/// Parses the lines that `curl` wrote for the files of one run. Returns the
/// report of each output file.
fn reports(stdout: &str) -> Vec<(PathBuf, Report)> {
    stdout
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let status = fields.next()?.parse().ok();
            let exit = fields.next()?.parse().ok();
            Some((PathBuf::from(fields.next()?), (status, exit)))
        })
        .collect()
}

/// Turns the report of one file into the error that it stands for.
///
/// The HTTP status is looked at before the exit code: with several files
/// at a time, `curl` reports a refused file with an exit code that does not
/// name the HTTP error.
///
/// `stalled` says that `curl` was stopped because no byte arrived. A file
/// without a report was then still being fetched.
fn refusal(url: &str, (status, exit): Report, stalled: bool) -> Result<(), DownloadError> {
    let url = url.to_owned();
    match (status, exit) {
        (Some(status), _) if status >= 400 => Err(DownloadError::Http { url, status }),
        (_, Some(0)) => Ok(()),
        (None, None) if stalled => Err(DownloadError::Stalled {
            url,
            seconds: HTTP_STALL.as_secs(),
        }),
        (_, code) => Err(DownloadError::Curl { url, code }),
    }
}

/// Returns what `curl` reported for the output file `part`.
///
/// Without a line for the file, the exit code `exit` of `curl` is the
/// report.
fn report_of(reported: &[(PathBuf, Report)], part: &Path, exit: Option<i32>) -> Report {
    reported
        .iter()
        .find(|(path, _)| path == part)
        .map_or((None, exit), |(_, report)| *report)
}

/// Gives the complete data in `part` the name of the file of `transfer`.
///
/// The data must have the size of the transfer, its SHA-256 if it has one,
/// and its Git blob id if it has one. Data with another hash is removed, so
/// that the next run downloads the file again.
fn accept(
    transfer: &Transfer,
    part: &Path,
    on_progress: &mut impl FnMut(Progress),
) -> Result<(), DownloadError> {
    let target = transfer.target();
    let found = size_of(part);
    if found != transfer.bytes() {
        return Err(DownloadError::SizeMismatch {
            path: part.to_owned(),
            expected: transfer.bytes(),
            found,
        });
    }
    if let Some(expected) = transfer.sha256() {
        on_progress(Progress::Checking);
        verify_hash(part, expected, sha256_of_file, |found| {
            DownloadError::HashMismatch {
                path: target.to_owned(),
                expected: expected.to_owned(),
                found,
            }
        })?;
    }
    if let Some(expected) = transfer.git_blob.as_deref() {
        verify_hash(part, expected, git_blob_id, |found| {
            DownloadError::BlobMismatch {
                path: target.to_owned(),
                expected: expected.to_owned(),
                found,
            }
        })?;
    }
    // Synced before the rename: after a power cut the name must not stand for
    // missing data.
    std::fs::File::open(part)
        .and_then(|file| file.sync_all())
        .map_err(io(part))?;
    std::fs::rename(part, target).map_err(io(target))
}

/// Compares the hash of the data in `part` with `expected`.
///
/// `hash` computes the hash. Data with another hash is removed, because it
/// must not get the name of the file and cannot be continued. `mismatch`
/// then makes the error from the hash that was found.
fn verify_hash(
    part: &Path,
    expected: &str,
    hash: fn(&Path) -> std::io::Result<String>,
    mismatch: impl FnOnce(String) -> DownloadError,
) -> Result<(), DownloadError> {
    let found = hash(part).map_err(io(part))?;
    if found.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    std::fs::remove_file(part).map_err(io(part))?;
    Err(mismatch(found))
}

/// Creates the folder of the file of `transfer` and returns the path of its
/// partial file.
///
/// A file of 0 bytes has no data to fetch, so its partial file is created
/// here and is complete. `curl` is then not run for it.
///
/// A partial file that is larger than the file is removed. It is left from
/// a transfer of another version of the file, and it cannot be continued:
/// a request for the bytes after its end is refused, with HTTP 416.
fn prepare(transfer: &Transfer) -> Result<PathBuf, DownloadError> {
    let target = transfer.target();
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder).map_err(io(folder))?;
    }
    let part = part_of(target);
    if transfer.bytes() == 0 {
        std::fs::File::create(&part).map_err(io(&part))?;
    } else if size_of(&part) > transfer.bytes() {
        std::fs::remove_file(&part).map_err(io(&part))?;
    }
    Ok(part)
}

/// Downloads the file of one transfer, unless it is already there.
///
/// A file that is there with the size of the transfer is left as it is.
/// Every other file is fetched with [`replace`].
///
/// # Errors
///
/// Returns the errors of [`replace`].
pub fn fetch(
    transfer: &Transfer,
    token: Option<&Token>,
    on_progress: impl FnMut(Progress),
) -> Result<Outcome, DownloadError> {
    if transfer.is_present() {
        return Ok(Outcome::AlreadyPresent);
    }
    replace(transfer, token, on_progress)?;
    Ok(Outcome::Downloaded)
}

/// Downloads the file of one transfer, also when a file is already there.
///
/// The data goes to a file with the extension `.part` next to the target. A
/// partial file from an earlier run is continued. `token` is sent when it is
/// given. The data gets the name of the file only when it has the size of
/// the transfer, its SHA-256 if it has one, and its Git blob id if it has
/// one. A file that is already there stays in place until then, so an
/// interrupted download leaves it usable.
///
/// `curl` draws nothing. `on_progress` is called about four times a second
/// with the bytes that are on disk, and once before the SHA-256 is
/// computed.
///
/// # Errors
///
/// Returns an error when a folder cannot be created, `curl` cannot run, the
/// server refuses the request, or the size or a hash does not match.
pub fn replace(
    transfer: &Transfer,
    token: Option<&Token>,
    mut on_progress: impl FnMut(Progress),
) -> Result<(), DownloadError> {
    let part = prepare(transfer)?;
    // curl cannot continue a file that is already complete.
    if size_of(&part) != transfer.bytes() {
        let config = format!(
            "{}{}",
            fetch_options(token),
            curl::request(transfer.url(), &part)
        );
        let run = curl::watched(&config, HTTP_STALL, || {
            let bytes = size_of(&part);
            on_progress(Progress::Received(bytes));
            bytes
        })?;
        let report = report_of(&reports(&run.stdout), &part, run.exit);
        refusal(transfer.url(), report, run.stalled)?;
    }
    accept(transfer, &part, &mut on_progress)
}

/// Downloads the files of several transfers with one `curl` process, which
/// fetches up to eight files at the same time.
///
/// It is meant for the small files of a build, see [`SMALL_FILE`]. Each
/// file is treated as [`fetch`] treats it: a file that is there with the
/// size of its transfer is left, a partial file is continued, and the data
/// gets the name of the file only when its size and hashes are right. The
/// results are in the order of `transfers`.
///
/// `on_progress` is called about four times a second with the bytes on disk
/// of the files that were not there, and once per file before its SHA-256
/// is computed.
///
/// # Errors
///
/// Returns [`DownloadError::CurlMissing`] when `curl` cannot run. An error
/// of one file is in the result of that file.
pub fn fetch_all(
    transfers: &[&Transfer],
    token: Option<&Token>,
    mut on_progress: impl FnMut(Progress),
) -> Result<Vec<Result<Outcome, DownloadError>>, DownloadError> {
    // For each transfer: its result when it is known, or its partial file.
    let mut slots: Vec<Result<Outcome, DownloadError>> = Vec::with_capacity(transfers.len());
    let mut parts: Vec<Option<PathBuf>> = Vec::with_capacity(transfers.len());
    for transfer in transfers {
        let part = if transfer.is_present() {
            None
        } else {
            match prepare(transfer) {
                Ok(part) => Some(part),
                Err(error) => {
                    slots.push(Err(error));
                    parts.push(None);
                    continue;
                }
            }
        };
        slots.push(Ok(if part.is_some() {
            Outcome::Downloaded
        } else {
            Outcome::AlreadyPresent
        }));
        parts.push(part);
    }

    // curl cannot continue a file that is already complete.
    let wanted: Vec<(&Transfer, &PathBuf)> = transfers
        .iter()
        .zip(&parts)
        .filter_map(|(transfer, part)| Some((*transfer, part.as_ref()?)))
        .filter(|(transfer, part)| size_of(part) != transfer.bytes())
        .collect();
    let mut reported = Vec::new();
    let (mut exit, mut stalled) = (Some(0), false);
    if !wanted.is_empty() {
        let mut config = format!(
            "{}parallel\nparallel-max = {TOGETHER}\n",
            fetch_options(token)
        );
        for (transfer, part) in &wanted {
            config.push_str(&curl::request(transfer.url(), part));
        }
        let run = curl::watched(&config, HTTP_STALL, || {
            let bytes = parts.iter().flatten().map(|part| size_of(part)).sum();
            on_progress(Progress::Received(bytes));
            bytes
        })?;
        reported = reports(&run.stdout);
        (exit, stalled) = (run.exit, run.stalled);
    }

    for ((transfer, part), slot) in transfers.iter().zip(&parts).zip(&mut slots) {
        let Some(part) = part else { continue };
        let fetched = wanted.iter().any(|(_, wanted)| *wanted == part);
        let refused = if fetched {
            refusal(transfer.url(), report_of(&reported, part, exit), stalled)
        } else {
            Ok(())
        };
        if let Err(error) = refused.and_then(|()| accept(transfer, part, &mut on_progress)) {
            *slot = Err(error);
        }
    }
    Ok(slots)
}

/// Gives the complete data that a torrent left in `staged` the name of the
/// file of `transfer`, after the checks of [`accept`].
///
/// The data takes the place of partial data that `curl` left. Data with a
/// wrong SHA-256 is removed.
fn accept_staged(
    transfer: &Transfer,
    staged: &Path,
    on_progress: &mut impl FnMut(Progress),
) -> Result<(), DownloadError> {
    let part = prepare(transfer)?;
    std::fs::rename(staged, &part).map_err(io(staged))?;
    accept(transfer, &part, on_progress)
}

/// Downloads the files of several transfers from one torrent.
///
/// `magnet` is the magnet link of the torrent. Peers give its file list,
/// and a file is found in it by its path and its size. The data goes to the
/// folder `staging`, where an interrupted run continues. A file that the
/// torrent completes is then treated as a file that `curl` completed: it
/// gets its name only when it has the size of its transfer and its SHA-256.
/// The torrent is only a transport, and its own piece hashes are not what a
/// file is accepted by. `upload` says whether pieces are sent to other peers
/// meanwhile.
///
/// The results are in the order of `transfers`. A file that the torrent
/// does not hold, or did not complete before it delivered no data for
/// [`torrent::STALL`], has an error, and the caller fetches it over HTTPS.
/// `staging` is removed when every file was accepted.
///
/// When at least one file was accepted, the torrent file that the peers
/// gave is written to `stored`, which is the path of [`torrent_file`]. A
/// torrent that delivered no accepted file is not kept.
///
/// # Errors
///
/// Returns [`DownloadError::Torrent`] when the client cannot start or no
/// peer gives the file list of the torrent. An error of one file is in its
/// result.
pub fn fetch_by_torrent(
    magnet: &str,
    transfers: &[&Transfer],
    staging: &Path,
    stored: &Path,
    upload: bool,
    mut on_progress: impl FnMut(Progress),
) -> Result<Vec<Result<Outcome, DownloadError>>, DownloadError> {
    let files: Vec<(&str, u64)> = transfers
        .iter()
        .map(|transfer| (transfer.path(), transfer.bytes()))
        .collect();
    std::fs::create_dir_all(staging).map_err(io(staging))?;
    let (complete, torrent) = torrent::fetch(magnet, &files, staging, upload, &mut on_progress)?;

    let results: Vec<Result<Outcome, DownloadError>> = transfers
        .iter()
        .zip(complete)
        .map(|(transfer, complete)| {
            let Some(complete) = complete else {
                return Err(DownloadError::Torrent {
                    reason: format!("it does not hold {}", transfer.path()),
                });
            };
            if complete != transfer.bytes() {
                return Err(DownloadError::TorrentStalled {
                    seconds: torrent::STALL.as_secs(),
                });
            }
            // The path was checked when the transfer was made.
            accept_staged(transfer, &staging.join(transfer.path()), &mut on_progress)?;
            Ok(Outcome::Downloaded)
        })
        .collect();
    if results.iter().all(Result::is_ok) {
        // What is left are the empty files that the client made for the
        // other files of the torrent.
        let _ = std::fs::remove_dir_all(staging);
    }
    if results.iter().any(Result::is_ok) {
        torrent::keep(stored, &torrent);
    }
    Ok(results)
}

/// What [`check`] found for one file on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    /// The file has the SHA-256 that the catalogue records.
    Verified,
    /// The file has the recorded size. The catalogue records no SHA-256 for
    /// it.
    SizeOnly,
    /// The file is not there.
    Missing,
    /// The file does not have the recorded size.
    WrongSize {
        /// The size on disk, in bytes.
        found: u64,
    },
    /// The file does not have the recorded SHA-256.
    WrongHash {
        /// The SHA-256 of the file on disk.
        found: String,
    },
}

/// Compares the file of `transfer` on disk with the catalogue.
///
/// The size is compared first. The file is hashed only when its size is
/// right and the catalogue records a SHA-256 for it.
///
/// # Errors
///
/// Returns [`DownloadError::Io`] when the file is there and cannot be read.
pub fn check(transfer: &Transfer) -> Result<Check, DownloadError> {
    let target = transfer.target();
    let found = match std::fs::metadata(target) {
        Ok(meta) => meta.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Check::Missing),
        Err(error) => return Err(io(target)(error)),
    };
    if found != transfer.bytes() {
        return Ok(Check::WrongSize { found });
    }
    let Some(expected) = transfer.sha256() else {
        return Ok(Check::SizeOnly);
    };
    let found = sha256_of_file(target).map_err(io(target))?;
    Ok(if found.eq_ignore_ascii_case(expected) {
        Check::Verified
    } else {
        Check::WrongHash { found }
    })
}

/// Returns the files of `transfers` that are fetched together with
/// [`fetch_all`]: the files below [`SMALL_FILE`], when there are two or
/// more. One small file is fetched like every other file.
#[must_use]
pub fn small(transfers: &[Transfer]) -> Vec<&Transfer> {
    let small: Vec<&Transfer> = transfers
        .iter()
        .filter(|transfer| transfer.bytes() < SMALL_FILE)
        .collect();
    if small.len() > 1 { small } else { Vec::new() }
}

/// Returns the folder in the location `root` that holds the data of a
/// torrent of the repo `repo` until its files are complete.
///
/// The folder is `root/.torrents/publisher/name`. Another torrent of the
/// repo continues the data that is there.
///
/// # Errors
///
/// Returns [`DownloadError::UnsafePath`] when the repo id could leave
/// `root`.
pub fn staging(root: &Path, repo: &str) -> Result<PathBuf, DownloadError> {
    match safe_relative(repo) {
        Some(repo) => Ok(root.join(TORRENT_FOLDER).join(repo)),
        None => Err(DownloadError::UnsafePath {
            path: repo.to_owned(),
        }),
    }
}

/// Removes the folder `staging` of a repo, and the folders above it in the
/// location `root` that are then empty.
pub fn remove_staging(root: &Path, staging: &Path) {
    let _ = std::fs::remove_dir_all(staging);
    if let Some(publisher) = staging.parent() {
        // `remove_dir` removes only an empty folder.
        let _ = std::fs::remove_dir(publisher);
    }
    let _ = std::fs::remove_dir(root.join(TORRENT_FOLDER));
}

/// Returns the bytes of the file of `transfer` that a torrent left in the
/// folder `staging`: the space that the file occupies, because the client
/// gives a file its full length before the data arrives.
#[must_use]
pub fn staged_bytes(staging: &Path, transfer: &Transfer) -> u64 {
    use std::os::unix::fs::MetadataExt;
    // `blocks` counts units of 512 bytes (POSIX, `stat`).
    std::fs::metadata(staging.join(transfer.path()))
        .map_or(0, |meta| (meta.blocks() * 512).min(transfer.bytes()))
}

/// The file of a download location that names the builds of a download that
/// was started and is not complete.
const PENDING_FILE: &str = "download.pending";

/// Notes in the location `root` that `builds` are being downloaded. A build
/// is given as its repo id and its name.
///
/// # Errors
///
/// Returns the error of the operating system when the file cannot be
/// written.
pub fn save_pending(root: &Path, builds: &[(&str, &str)]) -> std::io::Result<()> {
    let mut text = String::from("model,build_file\n");
    for (model, build) in builds {
        text.push_str(&csv::write_record(&[model, build]));
        text.push('\n');
    }
    std::fs::create_dir_all(root)?;
    crate::write_atomic(&root.join(PENDING_FILE), text.as_bytes())
}

/// Returns the builds of a download into `root` that was started and did
/// not complete.
///
/// A build is given as its repo id and its name. Returns `None` when the
/// location has no note, and no build when the note cannot be read.
#[must_use]
pub fn pending(root: &Path) -> Option<Vec<(String, String)>> {
    let text = std::fs::read_to_string(root.join(PENDING_FILE)).ok()?;
    let build = |row: &csv::Record| {
        Some((
            row.text("model").ok()?.to_owned(),
            row.text("build_file").ok()?.to_owned(),
        ))
    };
    let builds = csv::read(PENDING_FILE, &text)
        .ok()
        .and_then(|rows| rows.iter().map(build).collect());
    Some(builds.unwrap_or_default())
}

/// Removes the note of [`save_pending`] from the location `root`.
pub fn clear_pending(root: &Path) {
    let _ = std::fs::remove_file(root.join(PENDING_FILE));
}

/// Returns the bytes that a download still writes for the file of
/// `transfer`.
///
/// That is 0 when the file is present, and otherwise its size less the data
/// that an earlier run left, as partial data beside the file or as data of
/// a torrent in the folder `staging`.
#[must_use]
pub fn bytes_to_write(transfer: &Transfer, staging: &Path) -> u64 {
    if transfer.is_present() {
        return 0;
    }
    // Neither number is larger than the file.
    let there = transfer
        .partial_bytes()
        .max(staged_bytes(staging, transfer));
    transfer.bytes() - there
}

/// Why a location cannot take the files that a command is about to fetch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Obstacle {
    /// The location has less free space than the files need.
    TooLittleSpace {
        /// The bytes that the files need.
        needed: u64,
    },
    /// The file system of the location cannot hold some of the files,
    /// because they are larger than its largest file.
    FilesTooLarge {
        /// The number of these files.
        count: usize,
    },
}

/// Returns why a location cannot take files of `sizes` bytes each.
///
/// `needed` is the space that the files take while they are fetched, which
/// is less than their sum when partial data is continued or old files are
/// replaced. `free` is the free space of the location, when it is known.
/// `limit` is the size of the largest file that its file system can hold,
/// when it has such a limit.
#[must_use]
pub fn obstacles(
    sizes: &[u64],
    needed: u64,
    free: Option<Gib>,
    limit: Option<u64>,
) -> Vec<Obstacle> {
    let mut found = Vec::new();
    if free.is_some_and(|free| Gib::from_bytes(needed as f64) > free) {
        found.push(Obstacle::TooLittleSpace { needed });
    }
    let count = limit.map_or(0, |limit| {
        sizes.iter().filter(|&&size| size > limit).count()
    });
    if count > 0 {
        found.push(Obstacle::FilesTooLarge { count });
    }
    found
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::catalogue::Catalogue;
    use crate::fixtures;

    /// Returns the transfers into `/models` of the build `large.gguf` of
    /// the repo `sec/cyber`, whose files are `files`, rows of
    /// `data/files.csv`.
    fn transfers_of(files: &str) -> Result<Vec<Transfer>, DownloadError> {
        let catalogue: Catalogue = fixtures::catalogue(
            "sec/cyber,f,moe,yes,high,9,security-tuned,,large.gguf\n",
            "sec/cyber,large.gguf,gguf,31,11,rev1\n",
            "loader\n",
            "loader,*,gguf,*,yes,yes,table-on-disk\n",
        )
        .with_files(&format!("{}{files}", fixtures::FILES))
        .unwrap();
        let model = catalogue.model("sec/cyber").unwrap();
        transfers(model, model.default_build(), Path::new("/models"))
    }

    #[test]
    fn transfers_are_pinned_to_the_commit_and_keep_the_repo_layout() {
        let files = transfers_of(
            "sec/cyber,large.gguf,sub dir/large-00001-of-00002.gguf,30,bb\n\
             sec/cyber,large.gguf,sub dir/large-00002-of-00002.gguf,5,\n",
        )
        .unwrap();
        assert_eq!(
            files[0].url(),
            "https://huggingface.co/sec/cyber/resolve/rev1/sub%20dir/large-00001-of-00002.gguf"
        );
        assert_eq!(
            files[0].target(),
            Path::new("/models/sec/cyber/sub dir/large-00001-of-00002.gguf")
        );
        assert_eq!((files[0].bytes(), files[0].sha256()), (30, Some("bb")));
        assert_eq!((files[1].bytes(), files[1].sha256()), (5, None));
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_refused() {
        for path in ["../escape.gguf", "/etc/passwd", "a/../../b", "a\\b"] {
            let result = transfers_of(&format!("sec/cyber,large.gguf,{path},7,\n"));
            assert!(
                matches!(result, Err(DownloadError::UnsafePath { .. })),
                "{path}"
            );
        }
        let root = Path::new("/models");
        let hostile = "a\noutput = /home/user/.bashrc\nurl = https://evil.invalid/x";
        for path in ["a\nb", "a\rb", "a\tb", "a\0b", "a\x7fb", hostile] {
            for (model, file) in [("gen/plain", path), (path, "plain.gguf")] {
                let result = Transfer::new(model, "rev", file, 7, None, root);
                assert!(
                    matches!(result, Err(DownloadError::UnsafePath { .. })),
                    "{model:?} {file:?}"
                );
            }
        }
        assert!(Transfer::new("gen/plain", "rev", "a b/c d.gguf", 7, None, root).is_ok());
    }

    #[test]
    fn a_partial_file_that_is_too_large_is_removed_before_the_download() {
        let (folder, transfer) = transfer_of_abc("oversized", Some(ABC));
        let part = part_of(transfer.target());
        std::fs::write(&part, b"abcd").unwrap();
        let prepared = prepare(&transfer);
        let oversized_left = part.exists();
        std::fs::write(&part, b"ab").unwrap();
        prepare(&transfer).unwrap();
        let smaller_left = part.exists();
        std::fs::write(&part, b"abc").unwrap();
        let fetched = fetch(&transfer, None, |_| {});
        let named = transfer.is_present();
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(prepared.unwrap(), part);
        assert!(!oversized_left && smaller_left);
        assert!(matches!(fetched, Ok(Outcome::Downloaded)) && named);
    }

    #[test]
    fn a_file_that_is_already_there_is_not_fetched() {
        let folder = fixtures::temp("fetch");
        std::fs::create_dir_all(&folder).unwrap();
        let target = folder.join("present.bin");
        std::fs::write(&target, b"12345").unwrap();
        let transfer = Transfer {
            // The address is never contacted, because the file is present.
            url: "https://invalid.invalid/present.bin".to_owned(),
            revision: "rev".to_owned(),
            path: "present.bin".to_owned(),
            target: target.clone(),
            bytes: 5,
            sha256: None,
            git_blob: None,
        };
        let outcome = fetch(&transfer, None, |_| {});

        // A complete `.part` file from an earlier run is renamed, not fetched.
        let resumed = Transfer {
            target: folder.join("resumed.bin"),
            ..transfer.clone()
        };
        std::fs::write(folder.join("resumed.bin.part"), b"12345").unwrap();
        let renamed = fetch(&resumed, None, |_| {});
        let exists = resumed.is_present();
        std::fs::remove_dir_all(&folder).unwrap();

        assert!(matches!(outcome, Ok(Outcome::AlreadyPresent)));
        assert!(matches!(renamed, Ok(Outcome::Downloaded)));
        assert!(exists);
    }

    /// The SHA-256 of `abc`.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    /// Returns a folder for one test and a transfer of 3 bytes into it.
    fn transfer_of_abc(test: &str, sha256: Option<&str>) -> (PathBuf, Transfer) {
        let folder = fixtures::temp(test);
        std::fs::create_dir_all(&folder).unwrap();
        let transfer = Transfer {
            // The address is never contacted: the tests put the data on disk.
            url: "https://invalid.invalid/abc.bin".to_owned(),
            revision: "rev".to_owned(),
            path: "abc.bin".to_owned(),
            target: folder.join("abc.bin"),
            bytes: 3,
            sha256: sha256.map(str::to_owned),
            git_blob: None,
        };
        (folder, transfer)
    }

    #[test]
    fn downloaded_data_gets_its_name_only_with_the_recorded_hash() {
        let (folder, good) = transfer_of_abc("hash", Some(&ABC.to_uppercase()));
        let part = folder.join("abc.bin.part");
        let mut announced = false;
        std::fs::write(&part, b"abc").unwrap();
        let accepted = fetch(&good, None, |progress| {
            announced |= progress == Progress::Checking
        });
        let named = good.is_present();
        std::fs::remove_file(good.target()).unwrap();

        // The same data with another recorded hash is refused and removed.
        let bad = Transfer {
            sha256: Some("00".repeat(32)),
            ..good.clone()
        };
        std::fs::write(&part, b"abc").unwrap();
        let refused = fetch(&bad, None, |_| {});
        let left = (part.exists(), bad.target().exists());
        std::fs::remove_dir_all(&folder).unwrap();

        assert!(matches!(accepted, Ok(Outcome::Downloaded)));
        assert!(announced && named);
        match refused {
            Err(DownloadError::HashMismatch {
                expected, found, ..
            }) => {
                assert_eq!((expected, found.as_str()), ("00".repeat(32), ABC));
            }
            other => panic!("expected a hash mismatch, got {other:?}"),
        }
        assert_eq!(left, (false, false));
    }

    #[test]
    fn a_present_file_is_replaced_only_by_data_that_passes_the_checks() {
        let (folder, transfer) = transfer_of_abc("replace", Some(ABC));
        // The Git blob id of `abc`.
        let transfer = transfer.with_git_blob("f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f");
        let part = folder.join("abc.bin.part");
        let content = || std::fs::read(transfer.target()).unwrap();

        // `fetch` leaves a file of the right size alone. `replace` does not.
        std::fs::write(transfer.target(), b"old").unwrap();
        std::fs::write(&part, b"abc").unwrap();
        let kept = fetch(&transfer, None, |_| {});
        let old = content();
        let replaced = replace(&transfer, None, |_| {});
        let new = content();
        let blob = git_blob_id(transfer.target());

        // Data with another Git blob id is removed, and the file stays.
        let bad = transfer.clone().with_git_blob(&"00".repeat(20));
        std::fs::write(&part, b"abc").unwrap();
        let refused = replace(&bad, None, |_| {});
        let left = (part.exists(), content());
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(kept.unwrap(), Outcome::AlreadyPresent);
        assert_eq!((old, new), (b"old".to_vec(), b"abc".to_vec()));
        replaced.unwrap();
        assert_eq!(blob.unwrap(), "f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f");
        assert!(matches!(refused, Err(DownloadError::BlobMismatch { .. })));
        assert_eq!(left, (false, b"abc".to_vec()));
    }

    #[test]
    fn the_torrent_file_of_a_repo_is_beside_its_folder() {
        let root = Path::new("/loc");
        assert_eq!(
            torrent_file(root, "pub/Model-v1.5").unwrap(),
            Path::new("/loc/pub/Model-v1.5.torrent")
        );
        for unsafe_id in ["../pub/model", "/pub/model", "pub\\model", ""] {
            assert!(matches!(
                torrent_file(root, unsafe_id),
                Err(DownloadError::UnsafePath { .. })
            ));
        }
    }

    #[test]
    fn a_file_on_disk_is_checked_against_the_catalogue() {
        let (folder, transfer) = transfer_of_abc("check", Some(ABC));
        let missing = check(&transfer);
        std::fs::write(transfer.target(), b"abcd").unwrap();
        let wrong_size = check(&transfer);
        std::fs::write(transfer.target(), b"abd").unwrap();
        let wrong_hash = check(&transfer);
        std::fs::write(transfer.target(), b"abc").unwrap();
        let verified = check(&transfer);
        let size_only = check(&Transfer {
            sha256: None,
            ..transfer.clone()
        });
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(missing.unwrap(), Check::Missing);
        assert_eq!(wrong_size.unwrap(), Check::WrongSize { found: 4 });
        let found = "a52d159f262b2c6ddb724a61840befc36eb30c88877a4030b65cbe86298449c9".to_owned();
        assert_eq!(wrong_hash.unwrap(), Check::WrongHash { found });
        assert_eq!(verified.unwrap(), Check::Verified);
        assert_eq!(size_only.unwrap(), Check::SizeOnly);
    }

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

    #[test]
    fn the_lines_of_curl_are_read_as_one_report_per_file() {
        let stdout = "200\t0\t/models/a b/one.part\n404\t92\t/models/two.part\n\
                      000\t6\t/models/three.part\nnot a report\n";
        let found = reports(stdout);
        let expected = [
            (PathBuf::from("/models/a b/one.part"), (Some(200), Some(0))),
            (PathBuf::from("/models/two.part"), (Some(404), Some(92))),
            (PathBuf::from("/models/three.part"), (Some(0), Some(6))),
        ];
        assert_eq!(found, expected);

        // A refused file is an HTTP error, whatever exit code curl gives.
        let url = "https://huggingface.co/pub/model/resolve/rev/file";
        assert!(refusal(url, (Some(200), Some(0)), false).is_ok());
        assert!(refusal(url, (Some(206), Some(0)), false).is_ok());
        assert!(matches!(
            refusal(url, (Some(404), Some(92)), false),
            Err(DownloadError::Http { status: 404, .. })
        ));
        assert!(matches!(
            refusal(url, (Some(0), Some(6)), false),
            Err(DownloadError::Curl { code: Some(6), .. })
        ));
        assert!(matches!(
            refusal(url, (None, None), false),
            Err(DownloadError::Curl { code: None, .. })
        ));
    }

    #[test]
    fn curl_is_stopped_when_no_byte_arrives() {
        // A server that takes the connection and never answers.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", server.local_addr().unwrap());
        let folder = fixtures::temp("stall");
        std::fs::create_dir_all(&folder).unwrap();
        let config = format!(
            "{}{}",
            fetch_options(None),
            curl::request(&url, &folder.join("file.part"))
        );
        let started = Instant::now();
        let run = curl::watched(&config, Duration::from_secs(1), || 0).unwrap();
        let waited = started.elapsed();
        std::fs::remove_dir_all(&folder).unwrap();

        assert!(run.stalled && run.exit.is_none());
        assert!(waited < Duration::from_secs(20), "{waited:?}");
        assert!(reports(&run.stdout).is_empty());
        assert!(matches!(
            refusal(&url, (None, run.exit), run.stalled),
            Err(DownloadError::Stalled { seconds: 120, .. })
        ));
        assert!(refusal(&url, (Some(200), Some(0)), true).is_ok());
    }

    #[test]
    fn a_location_is_refused_for_too_little_space_or_a_file_that_is_too_large() {
        const GIB: u64 = 1 << 30;
        let sizes = [5 * GIB, 3 * GIB, 100];
        let space = Obstacle::TooLittleSpace { needed: 8 * GIB };
        assert_eq!(obstacles(&sizes, 8 * GIB, None, None), []);
        assert_eq!(obstacles(&sizes, 8 * GIB, Some(Gib::new(8.5)), None), []);
        assert_eq!(
            obstacles(&sizes, 8 * GIB, Some(Gib::new(7.9)), None),
            [space]
        );
        // Partial data of 6 GiB is continued, so 2 GiB are needed.
        assert_eq!(obstacles(&sizes, 2 * GIB, Some(Gib::new(7.9)), None), []);
        // FAT holds a file of 4 GiB less one byte.
        let fat = Some(u64::from(u32::MAX));
        let large = Obstacle::FilesTooLarge { count: 1 };
        assert_eq!(
            obstacles(&sizes, 8 * GIB, Some(Gib::new(100.0)), fat),
            [large]
        );
        assert_eq!(
            obstacles(&sizes, 8 * GIB, Some(Gib::new(1.0)), fat),
            [space, large]
        );
        assert_eq!(obstacles(&[u64::from(u32::MAX)], 0, None, fat), []);
        assert_eq!(obstacles(&[], 0, Some(Gib::new(0.0)), fat), []);
    }

    #[test]
    fn partial_and_staged_data_is_counted_and_the_staging_folder_is_named_by_the_repo() {
        let (folder, transfer) = transfer_of_abc("partial", Some(ABC));
        let part = part_of(transfer.target());
        let none = transfer.partial_bytes();
        let nothing_there = bytes_to_write(&transfer, &folder);
        std::fs::write(&part, b"ab").unwrap();
        let some = transfer.partial_bytes();
        let continued = bytes_to_write(&transfer, &folder);
        std::fs::write(&part, b"abcd").unwrap();
        let oversized = transfer.partial_bytes();

        let staging = staging(&folder, "pub/model").unwrap();
        let before = staged_bytes(&staging, &transfer);
        let staged = staging.join(transfer.path());
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        // A file with its full length and no data, as the client makes it.
        std::fs::File::create(&staged).unwrap().set_len(3).unwrap();
        let empty = staged_bytes(&staging, &transfer);
        std::fs::write(&staged, b"abc").unwrap();
        let full = staged_bytes(&staging, &transfer);
        let from_torrent = bytes_to_write(&transfer, &staging);
        std::fs::write(transfer.target(), b"abc").unwrap();
        let present = bytes_to_write(&transfer, &folder);
        remove_staging(&folder, &staging);
        let removed = !folder.join(".torrents").exists();
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!((none, some, oversized), (0, 2, 0));
        assert_eq!(
            (nothing_there, continued, from_torrent, present),
            (3, 1, 0, 0)
        );
        assert_eq!(staging, folder.join(".torrents/pub/model"));
        assert_eq!((before, empty, full), (0, 0, 3));
        assert!(removed);
        assert!(super::staging(Path::new("/m"), "../x").is_err());
    }

    #[test]
    fn a_download_that_was_started_is_noted_in_its_location() {
        let root = fixtures::temp("pending").join("models");
        let none = pending(&root);
        save_pending(
            &root,
            &[("pub/one", "a, b.gguf"), ("pub/two", "whole repo")],
        )
        .unwrap();
        let noted = pending(&root);
        clear_pending(&root);
        let cleared = pending(&root);
        std::fs::write(root.join(PENDING_FILE), "model\npub/one\n").unwrap();
        let broken = pending(&root);
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();

        let expected = vec![
            ("pub/one".to_owned(), "a, b.gguf".to_owned()),
            ("pub/two".to_owned(), "whole repo".to_owned()),
        ];
        assert_eq!(noted, Some(expected));
        assert_eq!((none, cleared), (None, None));
        assert_eq!(broken, Some(Vec::new()));
    }

    #[test]
    fn small_files_are_fetched_together_when_there_are_two_or_more() {
        let root = Path::new("/models");
        let file =
            |path: &str, bytes| Transfer::new("p/m", "rev", path, bytes, None, root).unwrap();
        let one = [file("a.json", 10), file("big.gguf", SMALL_FILE)];
        let two = [
            file("a.json", 10),
            file("big.gguf", SMALL_FILE),
            file("b.json", 0),
        ];
        assert!(small(&one).is_empty());
        let paths: Vec<&str> = small(&two).iter().map(|transfer| transfer.path()).collect();
        assert_eq!(paths, ["a.json", "b.json"]);
    }

    #[test]
    fn several_files_are_accepted_each_by_its_own_checks() {
        let (folder, good) = transfer_of_abc("together", Some(ABC));
        let named = |name: &str, sha256: Option<&str>| Transfer {
            path: name.to_owned(),
            target: folder.join(name),
            sha256: sha256.map(str::to_owned),
            ..good.clone()
        };
        // The data of every file is on disk already, so curl is not run.
        let present = named("present.bin", None);
        let unhashed = named("unhashed.bin", None);
        let bad = named("bad.bin", Some(&"00".repeat(32)));
        std::fs::write(present.target(), b"abc").unwrap();
        for transfer in [&good, &unhashed, &bad] {
            std::fs::write(part_of(transfer.target()), b"abc").unwrap();
        }
        let mut checked = 0;
        let results = fetch_all(&[&present, &good, &bad, &unhashed], None, |progress| {
            checked += usize::from(progress == Progress::Checking);
        });
        let named_now = [&good, &bad, &unhashed].map(|t| t.target().exists());
        std::fs::remove_dir_all(&folder).unwrap();

        let results = results.unwrap();
        assert_eq!(results.len(), 4);
        assert!(matches!(results[0], Ok(Outcome::AlreadyPresent)));
        assert!(matches!(results[1], Ok(Outcome::Downloaded)));
        assert!(matches!(
            results[2],
            Err(DownloadError::HashMismatch { .. })
        ));
        assert!(matches!(results[3], Ok(Outcome::Downloaded)));
        assert_eq!(named_now, [true, false, true]);
        // Only the two files with a recorded SHA-256 are hashed.
        assert_eq!(checked, 2);
    }

    #[test]
    fn a_file_of_no_bytes_is_made_without_a_download() {
        // The SHA-256 and the Git blob id of no data.
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let (folder, transfer) = transfer_of_abc("empty", Some(empty));
        let transfer = Transfer {
            bytes: 0,
            ..transfer
        }
        .with_git_blob("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391");
        let other = Transfer {
            path: "other.py".to_owned(),
            target: folder.join("other.py"),
            ..transfer.clone()
        };
        // The address is not valid, so a call of curl would fail.
        let single = fetch(&transfer, None, |_| {});
        let batch = fetch_all(&[&other], None, |_| {});
        let sizes =
            [&transfer, &other].map(|t| std::fs::metadata(t.target()).map(|m| m.len()).ok());
        std::fs::remove_dir_all(&folder).unwrap();

        assert!(matches!(single, Ok(Outcome::Downloaded)));
        assert!(matches!(batch.unwrap()[0], Ok(Outcome::Downloaded)));
        assert_eq!(sizes, [Some(0), Some(0)]);
    }

    #[test]
    fn data_of_a_torrent_is_accepted_by_the_sha256_of_the_transfer() {
        let (folder, good) = transfer_of_abc("staged", Some(ABC));
        let staged = folder.join("staging").join("abc.bin");
        let part = part_of(good.target());
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();

        // Partial data of `curl` is replaced by the data of the torrent.
        std::fs::write(&part, b"a").unwrap();
        std::fs::write(&staged, b"abc").unwrap();
        let accepted = accept_staged(&good, &staged, &mut |_| {});
        let named = (good.is_present(), staged.exists(), part.exists());
        std::fs::remove_file(good.target()).unwrap();

        // A torrent with other data: the piece hashes of a torrent are not
        // what a file is accepted by.
        let bad = Transfer {
            sha256: Some("00".repeat(32)),
            ..good.clone()
        };
        std::fs::write(&staged, b"abc").unwrap();
        let refused = accept_staged(&bad, &staged, &mut |_| {});
        let left = (bad.target().exists(), staged.exists(), part.exists());
        std::fs::remove_dir_all(&folder).unwrap();

        accepted.unwrap();
        assert_eq!(named, (true, false, false));
        assert!(matches!(refused, Err(DownloadError::HashMismatch { .. })));
        assert_eq!(left, (false, false, false));
    }
}
