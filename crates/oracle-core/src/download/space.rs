//! Whether a location can take the files of a download.

use std::path::Path;

use crate::Gib;
use crate::download::{Transfer, staged_bytes};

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
    use super::*;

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
}
