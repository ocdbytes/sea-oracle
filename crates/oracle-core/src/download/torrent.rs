//! Fetching files from a torrent, and the folders of its data.

use std::path::{Path, PathBuf};

use crate::download::accept::{accept, prepare};
use crate::download::error::io;
use crate::download::transfer::safe_relative;
use crate::download::{DownloadError, Outcome, Progress, Transfer};
use crate::torrent;

/// The folder of a download location that holds the data of torrents that
/// are not complete.
const TORRENT_FOLDER: &str = ".torrents";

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::bytes_to_write;
    use crate::download::fixtures::transfer_of_abc;
    use crate::fixtures::ABC;
    use crate::part_of;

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
