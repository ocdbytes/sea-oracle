//! The hashes of a file: its SHA-256 and its Git blob id.

use std::io::Read;
use std::path::Path;

use sha1::Sha1;
use sha2::{Digest, Sha256};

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
