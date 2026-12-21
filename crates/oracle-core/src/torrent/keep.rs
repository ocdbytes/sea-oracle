//! Keeping the torrent file of a repo beside its folder.

use std::path::Path;

use crate::download::Transfer;
use crate::installed::{self, Installed};
use crate::torrent::Seed;

/// Writes the torrent file `torrent` to `file`.
///
/// The data goes to a second file first, so that `file` is never half
/// written. An error is ignored: without the file, peers are asked for the
/// file list again.
pub(crate) fn keep(file: &Path, torrent: &[u8]) {
    let _ = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| crate::write_atomic(file, torrent));
}

/// Writes the torrent file of `seed` into the location `root`, under the
/// lock of the location, when its record still holds the files of `seed`
/// as they were checked.
///
/// `update` may have replaced a file meanwhile and removed the torrent
/// file, which then must not come back. Nothing is written while another
/// command holds the lock: the next `seed` asks peers again.
pub(super) fn keep_recorded(root: &Path, seed: &Seed, torrent: &[u8]) {
    let Ok(_lock) = installed::lock(root) else {
        return;
    };
    let Ok(record) = Installed::load(root) else {
        return;
    };
    let recorded = |file: &Transfer| {
        record.files().iter().any(|entry| {
            entry.bytes() == file.bytes()
                && entry.sha256() == file.sha256()
                && entry
                    .transfer(root)
                    .is_ok_and(|t| t.target() == file.target())
        })
    };
    if seed.files.iter().all(recorded) {
        keep(&seed.stored, torrent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_torrent_file_is_kept_only_for_the_files_that_the_record_still_holds() {
        let root = crate::fixtures::temp("keep-recorded");
        let file = Transfer::new("pub/model", "rev", "a.bin", 3, Some("aa"), &root).unwrap();
        let mut record = Installed::default();
        record
            .record("pub/model", "a.bin", std::slice::from_ref(&file))
            .unwrap();
        record.save(&root).unwrap();
        let stored = root.join("pub/model.torrent");
        let seed = Seed::new(stored.clone(), None, &[&file]);

        keep_recorded(&root, &seed, b"torrent");
        let kept = stored.exists();
        std::fs::remove_file(&stored).unwrap();
        // `update` replaced the file: the record has another SHA-256.
        let newer = Transfer::new("pub/model", "rev2", "a.bin", 3, Some("bb"), &root).unwrap();
        record.record("pub/model", "a.bin", &[newer]).unwrap();
        record.save(&root).unwrap();
        keep_recorded(&root, &seed, b"torrent");
        let stale = stored.exists();
        std::fs::remove_dir_all(&root).unwrap();

        assert!(kept);
        assert!(!stale);
    }

    #[test]
    fn a_torrent_file_is_kept_whole_or_not_at_all() {
        let root = crate::fixtures::temp("keep");
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join("pub/model-v1.5.torrent");
        keep(&file, b"first");
        keep(&file, b"second");
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert!(!root.join("pub/model-v1.5.torrent.part").exists());
        // A folder in the place of the file: nothing is written, nothing fails.
        let taken = root.join("pub/taken.torrent");
        std::fs::create_dir_all(&taken).unwrap();
        keep(&taken, b"third");
        assert!(taken.is_dir() && !root.join("pub/taken.torrent.part").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
