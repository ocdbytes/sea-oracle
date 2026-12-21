//! Fetching files from Hugging Face with `curl`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::curl;
use crate::download::accept::{accept, prepare};
use crate::download::transfer::size_of;
use crate::download::{DownloadError, Outcome, Progress, Transfer};
use crate::hub::{self, Token};

/// The number of files that [`fetch_all`] fetches at the same time.
const TOGETHER: usize = 8;

/// How long the files that `curl` fetches may get no byte before `curl` is
/// stopped. `curl` has no such limit of its own.
const HTTP_STALL: Duration = Duration::from_secs(120);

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
    on_progress: impl FnMut(Progress),
) -> Result<(), DownloadError> {
    let part = prepare(transfer)?;
    replace_from(transfer, token, &part, on_progress)
}

/// Downloads a replacement without reusing partial data. Use this when
/// there is no digest to authenticate bytes already on disk.
///
/// # Errors
///
/// Returns the errors of [`replace`].
pub fn replace_fresh(
    transfer: &Transfer,
    token: Option<&Token>,
    on_progress: impl FnMut(Progress),
) -> Result<(), DownloadError> {
    use std::fs::{self, OpenOptions};
    use std::io::ErrorKind;

    use crate::download::error::io;

    let target = transfer.target();
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder).map_err(io(folder))?;
    }
    // The stage is next to the target so accepting it still uses an atomic
    // rename. Never truncate or reuse a stage left by another run.
    let pid = std::process::id();
    let mut sequence = 0_u64;
    let part = loop {
        let path = target.with_file_name(format!(".sea-oracle-repair-{pid}-{sequence}"));
        if path != target {
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => break path,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(io(&path)(error)),
            }
        }
        sequence += 1;
    };
    let result = replace_from(transfer, token, &part, on_progress);
    if result.is_err() {
        let _ = fs::remove_file(part);
    }
    result
}

fn replace_from(
    transfer: &Transfer,
    token: Option<&Token>,
    part: &Path,
    mut on_progress: impl FnMut(Progress),
) -> Result<(), DownloadError> {
    // curl cannot continue a file that is already complete.
    if size_of(part) != transfer.bytes() {
        let config = format!(
            "{}{}",
            fetch_options(token),
            curl::request(transfer.url(), part)
        );
        let run = curl::watched(&config, HTTP_STALL, || {
            let bytes = size_of(part);
            on_progress(Progress::Received(bytes));
            bytes
        })?;
        let report = report_of(&reports(&run.stdout), part, run.exit);
        refusal(transfer.url(), report, run.stalled)?;
    }
    accept(transfer, part, &mut on_progress)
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
///
/// [`SMALL_FILE`]: crate::download::SMALL_FILE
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    use crate::download::fixtures::transfer_of_abc;
    use crate::download::git_blob_id;
    use crate::fixtures::ABC;
    use crate::{fixtures, part_of};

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
}
