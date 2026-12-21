//! Giving downloaded data the name of its file, after its checks.

use std::path::{Path, PathBuf};

use crate::download::error::io;
use crate::download::transfer::size_of;
use crate::download::{DownloadError, Progress, Transfer, git_blob_id, sha256_of_file};
use crate::part_of;

/// Gives the complete data in `part` the name of the file of `transfer`.
///
/// The data must have the size of the transfer, its SHA-256 if it has one,
/// and its Git blob id if it has one. Data with another hash is removed, so
/// that the next run downloads the file again.
pub(super) fn accept(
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
pub(super) fn prepare(transfer: &Transfer) -> Result<PathBuf, DownloadError> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::fixtures::transfer_of_abc;
    use crate::download::{Outcome, fetch};
    use crate::fixtures::ABC;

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
}
