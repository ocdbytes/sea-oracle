//! Comparing a file on disk with its transfer.

use crate::download::error::io;
use crate::download::{DownloadError, Transfer, sha256_of_file};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::fixtures::transfer_of_abc;
    use crate::fixtures::ABC;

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
}
