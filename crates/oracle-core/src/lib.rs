//! Core logic of `sea-oracle`.
//!
//! The crate answers two questions: which models of a catalogue can a given
//! machine run, and how are their files fetched. It has these parts:
//!
//! - [`catalogue`] holds the models, their downloadable builds, the files of
//!   each build, the inference engines and the files each engine loads. The
//!   data comes from five CSV files that are compiled into the crate.
//! - [`hardware`] describes the memory and the disks of a machine and
//!   detects them.
//! - [`fit`] applies the memory rules and returns the [`fit::Assessment`]s of
//!   every model.
//! - [`store`] saves the builds that run on a machine, and reads them back.
//! - [`select`] joins those builds with the catalogue into the candidates
//!   that a user picks from.
//! - [`download`] fetches the files of builds from Hugging Face or from a
//!   torrent, and checks them.
//! - [`hub`] holds the addresses of Hugging Face and the access token.
//! - [`curl`] runs `curl`, which makes every HTTP request.
//! - [`mirror`] asks the torrent index for the torrents of repos.
//! - [`torrent`] is the BitTorrent client: it fetches the files of a torrent
//!   and seeds files where they are on disk.
//! - [`installed`] holds the record of the files that were downloaded to one
//!   location.
//! - [`update`] compares that record with the files on Hugging Face now.
//! - [`popularity`] fetches the current likes of the repos from Hugging Face,
//!   and falls back to the numbers of the catalogue.
//! - [`serve`] validates local model launches, manages engine installations,
//!   and plans and applies client harness settings.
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
pub mod curl;
pub mod download;
pub mod fit;
pub mod hardware;
pub mod hub;
pub mod installed;
pub mod mirror;
pub mod popularity;
pub mod select;
pub mod serve;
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
pub fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let part = part_of(path);
    // Synced before the rename: after a power cut the name must not stand for
    // an empty file.
    let written = std::fs::File::create(&part)
        .and_then(|mut file| file.write_all(data).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&part, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// Returns the file beside `path` that holds its data until the data is
/// complete: the name of `path` with `.part` after it.
pub(crate) fn part_of(path: &std::path::Path) -> std::path::PathBuf {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    part.into()
}

/// Notes when a transfer last delivered new data.
///
/// The data is counted in bytes that arrived, and not in pieces or files
/// that are complete: a slow transfer that still delivers is not stalled.
#[derive(Debug)]
pub(crate) struct Watch {
    limit: std::time::Duration,
    most: u64,
    since: std::time::Instant,
}

impl Watch {
    /// Starts to watch at the time `now`. The transfer stalls when no byte
    /// arrives for `limit`.
    pub(crate) fn new(limit: std::time::Duration, now: std::time::Instant) -> Self {
        Self {
            limit,
            most: 0,
            since: now,
        }
    }

    /// Records that `bytes` are done at the time `now`, and returns true
    /// when no byte was added for the limit.
    pub(crate) fn is_stalled(&mut self, bytes: u64, now: std::time::Instant) -> bool {
        if bytes > self.most {
            self.most = bytes;
            self.since = now;
        }
        now.duration_since(self.since) >= self.limit
    }
}

#[cfg(any(test, feature = "fixtures"))]
#[doc(hidden)]
pub mod fixtures {
    //! Test data for the tests of this crate and, through the feature
    //! `fixtures`, of `oracle-cli`.

    /// The header of `data/models.csv`.
    pub const MODELS: &str =
        "model,family,arch,essential,credibility,likes,category,notes,one_build_file\n";
    /// The header of `data/builds.csv`.
    pub const BUILDS: &str = "model,build_file,format,build_gib,table_gib,revision\n";
    /// The header of `data/files.csv`.
    pub const FILES: &str = "model,build_file,path,bytes,sha256\n";
    /// The header of `data/engines.csv`.
    pub const ENGINES: &str = "engine\n";
    /// The header of `data/support.csv`.
    pub const SUPPORT: &str = "engine,family,formats,publishers,apple,cpu_only,methods\n";

    /// The SHA-256 of `abc`.
    pub const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    /// Returns the catalogue of the rows of the four files, each given
    /// without its header.
    ///
    /// # Panics
    ///
    /// Panics when the rows are not a catalogue.
    pub fn catalogue(
        models: &str,
        builds: &str,
        engines: &str,
        support: &str,
    ) -> crate::catalogue::Catalogue {
        crate::catalogue::Catalogue::from_csv(
            &format!("{MODELS}{models}"),
            &format!("{BUILDS}{builds}"),
            &format!("{ENGINES}{engines}"),
            &format!("{SUPPORT}{support}"),
        )
        .unwrap()
    }

    /// Returns a folder for the test `name` in the folder for temporary
    /// files.
    pub fn temp(name: &str) -> std::path::PathBuf {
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

    #[test]
    fn a_transfer_stalls_when_no_byte_arrives_for_the_limit() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let mut watch = Watch::new(Duration::from_secs(30), start);
        assert!(!watch.is_stalled(0, start + Duration::from_secs(29)));
        // New data starts the time again.
        assert!(!watch.is_stalled(10, start + Duration::from_secs(29)));
        assert!(!watch.is_stalled(10, start + Duration::from_secs(58)));
        assert!(watch.is_stalled(10, start + Duration::from_secs(59)));
        // Fewer bytes than before are not new data.
        assert!(watch.is_stalled(5, start + Duration::from_secs(60)));
    }
}
