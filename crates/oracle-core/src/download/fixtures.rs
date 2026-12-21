//! Test data that the tests of this folder share.

use std::path::PathBuf;

use crate::download::Transfer;
use crate::fixtures;

/// Returns a folder for one test and a transfer of 3 bytes into it.
pub(super) fn transfer_of_abc(test: &str, sha256: Option<&str>) -> (PathBuf, Transfer) {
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
