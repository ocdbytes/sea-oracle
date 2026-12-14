//! The record of the builds that were downloaded to one location.
//!
//! `download` writes the record into the download location, and `verify`
//! and `update` read it. It says for every file which repo and build it
//! belongs to, which commit it was fetched at, and the size and SHA-256 that
//! it must have:
//!
//! ```text
//! # sea-oracle installed builds, version 1
//! model,build_file,revision,path,bytes,sha256
//! publisher/model,file.gguf,45d0fc0a…,file.gguf,15082506720,21969928…
//! ```
//!
//! `path` is the path of the file inside its repo. The file is at
//! `LOCATION/model/path`. The record holds no path of the machine, so a
//! location on a disk that is moved to another machine still describes
//! itself. `models.md` section 13.5 specifies the file.

use std::error::Error;
use std::fmt;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};

use crate::catalogue::{Build, Catalogue, CatalogueError, Model};
use crate::csv;
use crate::download::{self, DownloadError, Transfer};

/// The name of the record inside a download location.
pub const FILE: &str = "installed.csv";
/// The name of the file inside a download location that a command locks
/// while it writes to the location.
const LOCK_FILE: &str = ".lock";
const VERSION: &str = "# sea-oracle installed builds, version 1";
const COLUMNS: [&str; 6] = ["model", "build_file", "revision", "path", "bytes", "sha256"];

/// The error returned when the record cannot be written or read.
#[derive(Debug)]
pub enum RecordError {
    /// A file or folder operation failed.
    Io {
        /// The file or folder.
        path: PathBuf,
        /// The reason.
        source: std::io::Error,
    },
    /// The file was written by another version.
    Outdated,
    /// The file is empty, or is not a record of this program.
    NotARecord,
    /// The file is not a record.
    Malformed(CatalogueError),
    /// Another command is writing to the location.
    Locked,
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, .. } => write!(f, "cannot use {}", path.display()),
            Self::Outdated => {
                f.write_str("the record of downloaded builds was written by another version")
            }
            Self::Malformed(_) => f.write_str("the record of downloaded builds is malformed"),
            Self::NotARecord => write!(
                f,
                "the file {FILE} of the location is not a record of sea-oracle; move it out \
                 of the location and run the same download command again: it records the \
                 files that are there"
            ),
            Self::Locked => f.write_str(
                "another sea-oracle command is writing to this location; run the command \
                 again when it ends",
            ),
        }
    }
}

impl Error for RecordError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Malformed(source) => Some(source),
            Self::Outdated | Self::NotARecord | Self::Locked => None,
        }
    }
}

/// One downloaded file of the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledFile {
    model: String,
    build_file: String,
    revision: String,
    path: String,
    bytes: u64,
    /// Empty while the file was not fetched and no SHA-256 is published.
    sha256: String,
}

impl InstalledFile {
    /// Returns the repo id.
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Returns the name of the build that the file belongs to.
    pub fn build_file(&self) -> &str {
        &self.build_file
    }

    /// Returns the path of the file inside its repo.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the size of the file in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Returns the SHA-256 of the file, when the record has one.
    pub fn sha256(&self) -> Option<&str> {
        (!self.sha256.is_empty()).then_some(self.sha256.as_str())
    }

    /// Returns the transfer of the file into the location `root`, at the
    /// commit of the record.
    ///
    /// # Errors
    ///
    /// Returns [`DownloadError::UnsafePath`] when the repo id or the path
    /// of the record could leave `root`.
    pub fn transfer(&self, root: &Path) -> Result<Transfer, DownloadError> {
        Transfer::new(
            &self.model,
            &self.revision,
            &self.path,
            self.bytes,
            self.sha256(),
            root,
        )
    }
}

/// The lock of a download location, held until the value is dropped.
#[derive(Debug)]
#[must_use = "the location is locked only while the value lives"]
pub struct Lock {
    _file: Option<File>,
}

/// Locks the download location `root` for a command that writes to it, and
/// creates the folder. On a file system without locks, the location is used
/// without one.
///
/// # Errors
///
/// Returns [`RecordError::Locked`] when another command holds the lock, and
/// [`RecordError::Io`] when the lock file cannot be made.
pub fn lock(root: &Path) -> Result<Lock, RecordError> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| RecordError::Io { path, source }
    };
    std::fs::create_dir_all(root).map_err(io(root))?;
    let path = root.join(LOCK_FILE);
    let file = File::create(&path).map_err(io(&path))?;
    // A command that only looks, through `is_locked`, holds the lock for an
    // instant, so a held lock is asked for once more.
    for attempt in 0..2 {
        match file.try_lock() {
            Ok(()) => return Ok(Lock { _file: Some(file) }),
            Err(TryLockError::WouldBlock) if attempt == 0 => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(TryLockError::WouldBlock) => return Err(RecordError::Locked),
            Err(TryLockError::Error(_)) => return Ok(Lock { _file: None }),
        }
    }
    Err(RecordError::Locked)
}

/// Returns true when another command holds the lock of the location `root`
/// now, as `download` and `update` do while they write to it.
///
/// The lock is tried for reading and let go at once. A command that starts
/// in that moment asks for the lock once more, so it does not stop for it.
#[must_use]
pub fn is_locked(root: &Path) -> bool {
    // ponytail: a command that starts in that moment finds the lock held and
    // stops; ask only after a problem was found, as `verify` does.
    File::open(root.join(LOCK_FILE))
        .is_ok_and(|file| matches!(file.try_lock_shared(), Err(TryLockError::WouldBlock)))
}

/// The files of a location that can be seeded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seedable {
    repos: Vec<(String, Vec<Transfer>)>,
    refused: usize,
    unknown: usize,
    absent: usize,
    small: usize,
}

impl Seedable {
    /// Returns each repo with its files to seed. A repo has one torrent, so
    /// the files of its builds are put together.
    pub fn repos(&self) -> &[(String, Vec<Transfer>)] {
        &self.repos
    }

    /// Returns the number of recorded builds that are not seeded because
    /// their repo is gated, or its licence is not Apache-2.0 or MIT.
    pub fn refused(&self) -> usize {
        self.refused
    }

    /// Returns the number of recorded builds that are not seeded because
    /// the catalogue of this version does not hold their repo.
    pub fn unknown(&self) -> usize {
        self.unknown
    }

    /// Returns the number of recorded builds of repos that allow a torrent,
    /// that are not seeded because none of their files that a torrent may
    /// deliver is on disk.
    pub fn absent(&self) -> usize {
        self.absent
    }

    /// Returns the number of recorded builds of repos that allow a torrent,
    /// that are not seeded because none of their files is one that a
    /// torrent may deliver: of 32 MiB or more, with a SHA-256.
    pub fn small(&self) -> usize {
        self.small
    }
}

/// The downloaded files of one location.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Installed {
    files: Vec<InstalledFile>,
}

impl Installed {
    /// Returns the files in the order they were recorded.
    pub fn files(&self) -> &[InstalledFile] {
        &self.files
    }

    /// Returns the file `path` of the repo `model`, when it is recorded.
    #[must_use]
    pub fn file(&self, model: &str, path: &str) -> Option<&InstalledFile> {
        self.files
            .iter()
            .find(|file| file.model == model && file.path == path)
    }

    /// Returns the files grouped by build, in the order the builds were
    /// recorded.
    pub fn builds(&self) -> Vec<Vec<&InstalledFile>> {
        let mut builds: Vec<Vec<&InstalledFile>> = Vec::new();
        for file in &self.files {
            let same = |build: &&mut Vec<&InstalledFile>| {
                build[0].model == file.model && build[0].build_file == file.build_file
            };
            match builds.iter_mut().find(same) {
                Some(build) => build.push(file),
                None => builds.push(vec![file]),
            }
        }
        builds
    }

    /// Returns the files of the location `root` that `seed` uploads: the
    /// recorded files that are on disk and that a torrent may deliver
    /// ([`Transfer::is_for_torrent`]), of the repos of `catalogue` that
    /// allow a torrent.
    ///
    /// # Errors
    ///
    /// Returns [`DownloadError::UnsafePath`] when a path of the record
    /// could leave `root`.
    pub fn seedable(&self, catalogue: &Catalogue, root: &Path) -> Result<Seedable, DownloadError> {
        let mut found = Seedable::default();
        for files in self.builds() {
            // A build of the record is never empty.
            let Some(&first) = files.first() else {
                continue;
            };
            match catalogue.model(first.model()) {
                None => {
                    found.unknown += 1;
                    continue;
                }
                Some(model) if !model.allows_torrent() => {
                    found.refused += 1;
                    continue;
                }
                Some(_) => {}
            }
            let mut on_disk = Vec::new();
            let mut eligible = false;
            for file in files {
                let transfer = file.transfer(root)?;
                eligible |= transfer.is_for_torrent();
                if transfer.is_for_torrent() && transfer.is_present() {
                    on_disk.push(transfer);
                }
            }
            let repo = found
                .repos
                .iter_mut()
                .find(|(repo, _)| repo == first.model());
            if !eligible {
                found.small += 1;
                continue;
            }
            if on_disk.is_empty() {
                found.absent += 1;
                continue;
            }
            match repo {
                Some((_, files)) => files.extend(on_disk),
                None => found.repos.push((first.model().to_owned(), on_disk)),
            }
        }
        Ok(found)
    }

    /// Returns the transfers of the files of one build of `model` into the
    /// location `root`.
    ///
    /// A file that is recorded keeps the commit, the size and the SHA-256
    /// of the record. Every other file has those of the catalogue. A file
    /// that `update` moved to a newer commit is therefore not fetched again
    /// at the commit of the catalogue. The files that the record holds for
    /// the build and the catalogue does not, which `update` added, follow.
    ///
    /// # Errors
    ///
    /// Returns [`DownloadError::UnsafePath`] when a path could leave `root`.
    pub fn transfers(
        &self,
        model: &Model,
        build: &Build,
        root: &Path,
    ) -> Result<Vec<Transfer>, DownloadError> {
        let mut transfers = download::transfers(model, build, root)?
            .into_iter()
            .map(|transfer| match self.file(model.id(), transfer.path()) {
                Some(file) => file.transfer(root),
                None => Ok(transfer),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let added = self.files.iter().filter(|file| {
            file.model == model.id()
                && file.build_file == build.file()
                && !transfers
                    .iter()
                    .any(|transfer| transfer.path() == file.path)
        });
        for file in added.collect::<Vec<_>>() {
            transfers.push(file.transfer(root)?);
        }
        Ok(transfers)
    }

    /// Records the files of `transfers` as files of the build `build_file`
    /// of the repo `model`.
    ///
    /// A file that is already recorded is replaced. A file takes the SHA-256
    /// of its transfer. When the transfer has none, the file on disk is
    /// hashed, if it is there with the size of the transfer. Until then the
    /// record has no SHA-256 for it.
    ///
    /// # Errors
    ///
    /// Returns the error of the operating system when a file cannot be
    /// hashed.
    pub fn record(
        &mut self,
        model: &str,
        build_file: &str,
        transfers: &[Transfer],
    ) -> std::io::Result<()> {
        for transfer in transfers {
            let known = self.file(model, transfer.path()).filter(|file| {
                file.revision == transfer.revision() && file.bytes == transfer.bytes()
            });
            let sha256 = match (transfer.sha256(), known.and_then(InstalledFile::sha256)) {
                (Some(sha256), _) | (None, Some(sha256)) => sha256.to_owned(),
                (None, None) if transfer.is_present() => {
                    download::sha256_of_file(transfer.target())?
                }
                (None, None) => String::new(),
            };
            let file = InstalledFile {
                model: model.to_owned(),
                build_file: build_file.to_owned(),
                revision: transfer.revision().to_owned(),
                path: transfer.path().to_owned(),
                bytes: transfer.bytes(),
                sha256,
            };
            let old = self
                .files
                .iter_mut()
                .find(|old| old.model == model && old.path == file.path);
            match old {
                Some(old) => *old = file,
                None => self.files.push(file),
            }
        }
        Ok(())
    }

    /// Formats the record as the text of its file.
    pub fn to_csv(&self) -> String {
        let mut text = format!("{VERSION}\n{}\n", COLUMNS.join(","));
        for file in &self.files {
            let bytes = file.bytes.to_string();
            let record = [
                file.model.as_str(),
                &file.build_file,
                &file.revision,
                &file.path,
                &bytes,
                &file.sha256,
            ];
            text.push_str(&csv::write_record(&record));
            text.push('\n');
        }
        text
    }

    /// Parses the text of the file.
    ///
    /// # Errors
    ///
    /// Returns [`RecordError::Outdated`] when the text is a record of
    /// another version, [`RecordError::NotARecord`] when it is no record at
    /// all, and [`RecordError::Malformed`] when the rows are not a record.
    pub fn parse(text: &str) -> Result<Self, RecordError> {
        let first = text.lines().next().unwrap_or_default();
        if first != VERSION {
            return Err(if first.starts_with("# sea-oracle installed builds") {
                RecordError::Outdated
            } else {
                RecordError::NotARecord
            });
        }
        let rows: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
        let files = csv::read(FILE, &rows.join("\n"))
            .and_then(|records| {
                records
                    .iter()
                    .map(|row| {
                        Ok(InstalledFile {
                            model: row.text("model")?.to_owned(),
                            build_file: row.text("build_file")?.to_owned(),
                            revision: row.text("revision")?.to_owned(),
                            path: row.text("path")?.to_owned(),
                            bytes: row.parse("bytes")?,
                            sha256: row.text("sha256")?.to_owned(),
                        })
                    })
                    .collect()
            })
            .map_err(RecordError::Malformed)?;
        Ok(Self { files })
    }

    /// Writes the record into the location `root` and creates the folder.
    ///
    /// The record is written to a second file that then takes its name, so
    /// that a command that is stopped leaves the record as it was.
    ///
    /// # Errors
    ///
    /// Returns [`RecordError::Io`] when the folder or the file cannot be
    /// written.
    pub fn save(&self, root: &Path) -> Result<(), RecordError> {
        let io = |path: &Path| {
            let path = path.to_owned();
            move |source| RecordError::Io { path, source }
        };
        std::fs::create_dir_all(root).map_err(io(root))?;
        let path = root.join(FILE);
        crate::write_atomic(&path, self.to_csv().as_bytes()).map_err(io(&path))
    }

    /// Reads the record of the location `root`.
    ///
    /// A location without a record has no recorded file.
    ///
    /// # Errors
    ///
    /// Returns [`RecordError::Io`] when the file is there and cannot be
    /// read, and the errors of [`Self::parse`] when it is not a record.
    pub fn load(root: &Path) -> Result<Self, RecordError> {
        let path = root.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(RecordError::Io { path, source }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    /// The SHA-256 of `abc`.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn a_record_is_saved_into_its_location_and_read_back() {
        let root = fixtures::temp("record");
        let _ = std::fs::remove_dir_all(&root);
        // A location without a record has no recorded file.
        let mut installed = Installed::load(&root).unwrap();
        assert!(installed.files().is_empty());

        let transfer = |path: &str, bytes: u64, sha256: Option<&str>| {
            Transfer::new("pub/model", "rev1", path, bytes, sha256, &root).unwrap()
        };
        let large = transfer("sub dir/large, v2.gguf", 30, Some("aa"));
        let small = transfer("config.json", 3, None);
        let both = [large.clone(), small.clone()];
        // The small file is not there yet, so the record has no SHA-256.
        installed.record("pub/model", "whole repo", &both).unwrap();
        assert_eq!(
            installed.file("pub/model", "config.json").unwrap().sha256(),
            None
        );
        // Once it is there, the record gets the SHA-256 of the file.
        std::fs::create_dir_all(root.join("pub/model")).unwrap();
        std::fs::write(small.target(), b"abc").unwrap();
        installed.record("pub/model", "whole repo", &both).unwrap();
        installed.save(&root).unwrap();
        // A known SHA-256 is kept without reading the file again.
        std::fs::write(small.target(), b"abd").unwrap();
        installed.record("pub/model", "whole repo", &both).unwrap();

        let loaded = Installed::load(&root).unwrap();
        let text = std::fs::read_to_string(root.join(FILE)).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(loaded, installed);
        assert_eq!(
            text,
            format!(
                "# sea-oracle installed builds, version 1\n\
                 model,build_file,revision,path,bytes,sha256\n\
                 pub/model,whole repo,rev1,\"sub dir/large, v2.gguf\",30,aa\n\
                 pub/model,whole repo,rev1,config.json,3,{ABC}\n"
            )
        );
        let file = loaded.file("pub/model", "config.json").unwrap();
        // The transfer of a recorded file carries the recorded SHA-256.
        let again = file.transfer(&root).unwrap();
        assert_eq!(again.target(), small.target());
        assert_eq!((again.url(), again.sha256()), (small.url(), Some(ABC)));
        assert_eq!((file.revision.as_str(), file.bytes()), ("rev1", 3));
    }

    #[test]
    fn files_are_grouped_by_build_and_a_new_version_replaces_a_file() {
        let root = Path::new("/models");
        let transfer = |model: &str, revision: &str, path: &str, sha256: &str| {
            Transfer::new(model, revision, path, 1, Some(sha256), root).unwrap()
        };
        let mut installed = Installed::default();
        let shards = [
            transfer("pub/model", "rev1", "a-00001-of-00002.gguf", "aa"),
            transfer("pub/model", "rev1", "a-00002-of-00002.gguf", "bb"),
        ];
        installed.record("pub/model", "a.gguf", &shards).unwrap();
        let other = [transfer("pub/other", "rev9", "b.gguf", "cc")];
        installed.record("pub/other", "b.gguf", &other).unwrap();
        let second = [transfer("pub/model", "rev1", "c.gguf", "dd")];
        installed.record("pub/model", "c.gguf", &second).unwrap();
        // An update replaces one shard with the file of a newer commit.
        let newer = [transfer("pub/model", "rev2", "a-00002-of-00002.gguf", "ee")];
        installed.record("pub/model", "a.gguf", &newer).unwrap();

        let builds: Vec<Vec<(&str, &str, Option<&str>)>> = installed
            .builds()
            .iter()
            .map(|build| {
                build
                    .iter()
                    .map(|file| (file.build_file(), file.revision.as_str(), file.sha256()))
                    .collect()
            })
            .collect();
        assert_eq!(
            builds,
            [
                vec![
                    ("a.gguf", "rev1", Some("aa")),
                    ("a.gguf", "rev2", Some("ee"))
                ],
                vec![("b.gguf", "rev9", Some("cc"))],
                vec![("c.gguf", "rev1", Some("dd"))],
            ]
        );
        assert_eq!(installed.builds()[1][0].model(), "pub/other");
    }

    #[test]
    fn a_recorded_file_keeps_its_commit_when_its_build_is_downloaded_again() {
        let files = format!(
            "{}pub/model,whole repo,weights.safetensors,30,aa\n\
             pub/model,whole repo,config.json,3,\n",
            fixtures::FILES
        );
        let catalogue = fixtures::catalogue(
            "pub/model,f,moe,,high,1,stock,,\n",
            "pub/model,whole repo,safetensors,1,0,rev1\n",
            "",
            "",
        )
        .with_files(&files)
        .unwrap();
        let model = &catalogue.models()[0];
        let root = Path::new("/models");

        // `update` moved the weights to a newer commit with another size.
        let mut installed = Installed::default();
        let newer = Transfer::new(
            "pub/model",
            "rev2",
            "weights.safetensors",
            31,
            Some("bb"),
            root,
        );
        // It also added a file that the catalogue does not list.
        let added = Transfer::new("pub/model", "rev2", "extra.json", 4, None, root);
        installed
            .record("pub/model", "whole repo", &[newer.unwrap(), added.unwrap()])
            .unwrap();
        let transfers = installed
            .transfers(model, model.default_build(), root)
            .unwrap();
        let found: Vec<_> = transfers
            .iter()
            .map(|t| (t.path(), t.revision(), t.bytes(), t.sha256()))
            .collect();
        assert_eq!(
            found,
            [
                ("weights.safetensors", "rev2", 31, Some("bb")),
                ("config.json", "rev1", 3, None),
                ("extra.json", "rev2", 4, None),
            ]
        );
    }

    #[test]
    fn a_file_of_another_version_or_with_a_bad_row_is_an_error() {
        let later = Installed::parse("# sea-oracle installed builds, version 9\n");
        assert!(matches!(later, Err(RecordError::Outdated)));
        for text in ["", "garbage\n"] {
            assert!(matches!(
                Installed::parse(text),
                Err(RecordError::NotARecord)
            ));
        }
        let text =
            format!("{VERSION}\nmodel,build_file,revision,path,bytes,sha256\na/b,x,r,p,many,\n");
        let malformed = Installed::parse(&text).unwrap_err();
        assert!(matches!(malformed, RecordError::Malformed(_)));
        assert!(malformed.source().is_some());
        // A path of the record that leaves the location is refused.
        let text = format!(
            "{VERSION}\n{}\na/b,x,r,../../etc/passwd,1,\n",
            COLUMNS.join(",")
        );
        let escaping = Installed::parse(&text).unwrap();
        let transfer = escaping.files()[0].transfer(Path::new("/models"));
        assert!(matches!(transfer, Err(DownloadError::UnsafePath { .. })));
        let text = format!("{VERSION}\n{}\na/b,x,r,p\x1b[2K,1,\n", COLUMNS.join(","));
        assert!(matches!(
            Installed::parse(&text),
            Err(RecordError::Malformed(_))
        ));
    }

    #[test]
    fn a_location_is_locked_by_one_command_at_a_time() {
        let root = fixtures::temp("lock");
        let _ = std::fs::remove_dir_all(&root);
        let never = is_locked(&root);
        let first = lock(&root).unwrap();
        let second = lock(&root);
        let held = is_locked(&root);
        drop(first);
        // A program that another test starts at this moment holds a copy of
        // the lock file until it runs, so the lock is asked for again.
        let third = (0..200).any(|_| {
            let free = lock(&root).is_ok();
            if !free {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            free
        });

        assert!(matches!(second, Err(RecordError::Locked)));
        assert!(third);
        // A lock that is let go within an instant, as `is_locked` lets it
        // go, is taken on the second try.
        let brief = lock(&root).unwrap();
        let let_go = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(20));
            drop(brief);
        });
        let taken = lock(&root).is_ok();
        let_go.join().unwrap();
        assert!(taken);
        std::fs::remove_dir_all(&root).unwrap();
        assert!(!never && held);
    }

    #[test]
    fn the_large_files_on_disk_of_repos_that_allow_a_torrent_are_seeded() {
        const LARGE: u64 = download::SMALL_FILE;
        let models = "model,license,notes,family,arch,essential,credibility,likes,category,\
                      one_build_file\n\
                      open/one,apache-2.0,,f,moe,,high,1,stock,a.gguf\n\
                      shut/two,apache-2.0,gated,f,moe,,high,1,stock,a.gguf\n\
                      free/three,other,,f,moe,,high,1,stock,a.gguf\n\
                      open/five,mit,,f,moe,,high,1,stock,a.gguf\n";
        let builds = format!(
            "{}open/one,a.gguf,gguf,1,0,r\nopen/one,b.gguf,gguf,1,0,r\n\
             shut/two,a.gguf,gguf,1,0,r\nfree/three,a.gguf,gguf,1,0,r\n\
             open/five,a.gguf,gguf,1,0,r\nopen/five,b.gguf,gguf,1,0,r\n",
            fixtures::BUILDS
        );
        let catalogue =
            Catalogue::from_csv(models, &builds, "engine\n", fixtures::SUPPORT).unwrap();
        let root = fixtures::temp("seedable");
        let _ = std::fs::remove_dir_all(&root);
        let mut installed = Installed::default();
        let mut add = |repo: &str, build: &str, path: &str, bytes: u64, sha256, on_disk: bool| {
            let transfer = Transfer::new(repo, "r", path, bytes, sha256, &root).unwrap();
            if on_disk {
                std::fs::create_dir_all(transfer.target().parent().unwrap()).unwrap();
                let file = std::fs::File::create(transfer.target()).unwrap();
                file.set_len(bytes).unwrap();
            }
            installed.record(repo, build, &[transfer]).unwrap();
        };
        add("open/one", "a.gguf", "a.gguf", LARGE, Some(ABC), true);
        add("open/one", "a.gguf", "a.json", 3, Some(ABC), true);
        add("open/one", "a.gguf", "gone.gguf", LARGE, Some(ABC), false);
        add("open/one", "b.gguf", "b.gguf", LARGE + 1, Some(ABC), true);
        add("shut/two", "a.gguf", "a.gguf", LARGE, Some(ABC), true);
        add("free/three", "a.gguf", "a.gguf", LARGE, Some(ABC), true);
        add("left/four", "a.gguf", "a.gguf", LARGE, Some(ABC), true);
        // A build whose large file is not on disk has nothing to seed, and
        // neither has a build of small files.
        add("open/five", "a.gguf", "a.gguf", LARGE, Some(ABC), false);
        add("open/five", "b.gguf", "b.json", 3, Some(ABC), true);
        let found = installed.seedable(&catalogue, &root).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        let repos: Vec<(&str, Vec<&str>)> = found
            .repos()
            .iter()
            .map(|(repo, files)| (repo.as_str(), files.iter().map(Transfer::path).collect()))
            .collect();
        assert_eq!(repos, [("open/one", vec!["a.gguf", "b.gguf"])]);
        // A gated repo and a licence that is not Apache-2.0 or MIT, and a
        // repo that the catalogue does not hold.
        assert_eq!((found.refused(), found.unknown()), (2, 1));
        assert_eq!((found.absent(), found.small()), (1, 1));
    }
}
