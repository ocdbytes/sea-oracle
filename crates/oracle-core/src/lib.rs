//! Core logic of `sea-oracle`.
//!
//! The crate answers two questions: which models of a catalogue can a given
//! machine run, and how are their files fetched. It has ten parts:
//!
//! - [`catalogue`] holds the models, their downloadable builds, the files of
//!   each build, the inference engines and the files each engine loads. The
//!   data comes from five CSV files that are compiled into the crate.
//! - [`hardware`] describes the memory and the disks of a machine and
//!   detects them.
//! - [`fit`] applies the memory rules and returns the [`fit::Assessment`]s of
//!   every model.
//! - [`store`] saves the builds that run on a machine, and reads them back.
//! - [`download`] chooses builds, fetches their files from Hugging Face or
//!   from a torrent, and checks them.
//! - [`mirror`] asks the torrent index for the torrents of repos.
//! - [`torrent`] is the BitTorrent client: it fetches the files of a torrent
//!   and seeds files where they are on disk.
//! - [`installed`] holds the record of the files that were downloaded to one
//!   location.
//! - [`update`] compares that record with the files on Hugging Face now.
//! - [`popularity`] fetches the current likes of the repos from Hugging Face,
//!   and falls back to the numbers of the catalogue.
//!
//! The crate prints nothing and reads no command line. `oracle-cli` does
//! both. A download runs `curl`, which draws nothing: the crate reports the
//! progress to its caller. `models.md` section 12 explains the memory rules
//! and section 13 the rules of the downloads, with the source for each one.

#![deny(missing_docs)]
#![forbid(unsafe_code)]
#![warn(missing_debug_implementations, rust_2018_idioms, unreachable_pub)]

pub mod catalogue;
mod csv;
pub mod download;
pub mod fit;
pub mod hardware;
pub mod installed;
pub mod mirror;
pub mod popularity;
pub mod store;
pub mod torrent;
mod units;
pub mod update;

pub use units::{Gib, ParseGibError};

/// Writes `data` to the file at `path`, so that the file is never half
/// written.
///
/// The data goes to a second file beside it, with `.part` after the name,
/// which then takes the name. A program that is stopped while it writes, or
/// a disk that is full, leaves the file as it was. The folder must exist.
///
/// # Errors
///
/// Returns the error of the operating system. The second file is then
/// removed.
pub(crate) fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    // Synced before the rename: after a power cut the name must not stand for an empty file.
    let written = std::fs::File::create(&part)
        .and_then(|mut file| file.write_all(data).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&part, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

#[cfg(test)]
pub(crate) mod fixtures {
    pub(crate) const MODELS: &str =
        "model,family,arch,essential,credibility,likes,category,notes,one_build_file\n";
    pub(crate) const BUILDS: &str = "model,build_file,format,build_gib,table_gib,revision\n";
    pub(crate) const FILES: &str = "model,build_file,path,bytes,sha256\n";
    pub(crate) const SUPPORT: &str = "engine,family,formats,publishers,apple,cpu_only,methods\n";

    pub(crate) fn catalogue(
        models: &str,
        builds: &str,
        engines: &str,
        support: &str,
    ) -> crate::catalogue::Catalogue {
        crate::catalogue::Catalogue::from_csv(
            &format!("{MODELS}{models}"),
            &format!("{BUILDS}{builds}"),
            &format!("engine\n{engines}"),
            &format!("{SUPPORT}{support}"),
        )
        .unwrap()
    }

    pub(crate) fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("oracle-{name}-{}", std::process::id()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_replaced_as_a_whole_or_not_at_all() {
        let folder = fixtures::temp("atomic");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("record.csv");
        let part = folder.join("record.csv.part");

        write_atomic(&file, b"first").unwrap();
        write_atomic(&file, b"second").unwrap();
        let replaced = (std::fs::read(&file).unwrap(), part.exists());

        // The second file cannot take the name of a folder: the write
        // fails, nothing is left of it, and what is there stays.
        let taken = folder.join("taken");
        std::fs::create_dir_all(taken.join("inside")).unwrap();
        let refused = write_atomic(&taken, b"third");
        let left = (
            taken.join("inside").exists(),
            folder.join("taken.part").exists(),
        );
        // A folder that is not there.
        let missing = write_atomic(&folder.join("none").join("record.csv"), b"x");
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(replaced, (b"second".to_vec(), false));
        assert!(refused.is_err() && missing.is_err());
        assert_eq!(left, (true, false));
    }
}
