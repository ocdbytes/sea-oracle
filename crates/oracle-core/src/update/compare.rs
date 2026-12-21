//! Comparing the recorded files of a build with the listing of its repo.

use std::path::Path;

use crate::download::{self, DownloadError, Transfer};
use crate::installed::InstalledFile;
use crate::update::Listing;
use crate::update::listing::RemoteFile;

/// The name of a build that holds every file of its repo.
const WHOLE_REPO: &str = "whole repo";

/// What an update does with one file of a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The file on Hugging Face is the downloaded one.
    Same,
    /// The file on Hugging Face has another content.
    Changed,
    /// The file belongs to the build and was not downloaded: the publisher
    /// added it.
    New,
    /// The file is no longer in the repo. The local copy stays.
    Removed,
    /// The file is recorded and is not on disk: its download did not
    /// finish, or it was deleted. `download` fetches it at the commit of the
    /// record, which still holds it when the repo no longer does.
    Missing,
}

/// One file of a build, compared with Hugging Face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    path: String,
    kind: Kind,
    old_bytes: Option<u64>,
    new_bytes: Option<u64>,
    transfer: Option<Transfer>,
}

impl Change {
    /// Returns the path of the file inside its repo.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns what an update does with the file.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Returns the size of the downloaded file, when there is one.
    pub fn old_bytes(&self) -> Option<u64> {
        self.old_bytes
    }

    /// Returns the size of the file on Hugging Face, when it is there.
    pub fn new_bytes(&self) -> Option<u64> {
        self.new_bytes
    }

    /// Returns the transfer that fetches the file, for a changed or a new
    /// file.
    pub fn transfer(&self) -> Option<&Transfer> {
        self.transfer.as_ref()
    }

    /// Returns the size the file has after an update: the new size, or the
    /// size of the local copy that stays.
    pub fn bytes_after(&self) -> u64 {
        self.new_bytes.or(self.old_bytes).unwrap_or(0)
    }
}

/// The state of one downloaded build, compared with Hugging Face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Every file is the one on Hugging Face.
    UpToDate,
    /// At least one file has to be fetched.
    Changed,
    /// Nothing has to be fetched, and at least one file is not on disk.
    Incomplete,
    /// Nothing has to be fetched, and at least one file left the repo.
    RemovedUpstream,
}

impl Status {
    /// Returns the state of the build whose files `changes` holds, as
    /// [`compare`] returned them.
    #[must_use]
    pub fn of(changes: &[Change]) -> Self {
        if changes.iter().any(|change| change.transfer().is_some()) {
            Self::Changed
        } else if changes.iter().any(|change| change.kind() == Kind::Missing) {
            Self::Incomplete
        } else if changes.iter().any(|change| change.kind() == Kind::Removed) {
            Self::RemovedUpstream
        } else {
            Self::UpToDate
        }
    }
}

/// Returns the free space that an update needs at most, in bytes.
///
/// `files` holds, for each file that is fetched and in the order of the
/// fetches, its new size and the size of the file that it replaces, which
/// is 0 for a new file. A new file is fetched next to the old one and then
/// takes its place, so the space of an old file is free again before the
/// next file is fetched.
#[must_use]
pub fn space_needed(files: impl IntoIterator<Item = (u64, u64)>) -> u64 {
    let (mut held, mut most) = (0i128, 0i128);
    for (new, old) in files {
        most = most.max(held + i128::from(new));
        held += i128::from(new) - i128::from(old);
    }
    u64::try_from(most).unwrap_or(u64::MAX)
}

/// Returns `path` without the shard suffix of a GGUF file, such as
/// `-00001-of-00003`.
///
/// The files of one sharded build differ only in this suffix. `models.md`
/// section 11.9 has the rule.
fn without_shard(path: &str) -> String {
    const SUFFIX: usize = "-00001-of-00003".len();
    let shard = path.strip_suffix(".gguf").and_then(|stem| {
        let start = stem.len().checked_sub(SUFFIX)?;
        let suffix = stem.get(start..)?.as_bytes();
        let digits = |range: std::ops::Range<usize>| suffix[range].iter().all(u8::is_ascii_digit);
        let matches =
            suffix[0] == b'-' && digits(1..6) && &suffix[6..10] == b"-of-" && digits(10..15);
        matches.then(|| format!("{}.gguf", &stem[..start]))
    });
    shard.unwrap_or_else(|| path.to_owned())
}

/// Compares the recorded files of one build with the files that Hugging
/// Face lists now.
///
/// `build` holds the files of one build of the record, and `root` is the
/// location they are in. A file with a published SHA-256 is compared with
/// the SHA-256 of the record. Any other file is compared by the Git blob id
/// of the file on disk, so it counts as changed when it was edited. A
/// recorded file that is not on disk with its recorded size is missing and
/// not changed, unless its published SHA-256 differs from the record. A
/// file of the listing that is not recorded is new when it is another shard
/// of a GGUF of the build, or, for a build of the whole repo, when it is no
/// GGUF: a GGUF of another name is another quantisation, and so another
/// build.
///
/// # Errors
///
/// Returns [`DownloadError::UnsafePath`] when a path of the listing could
/// leave `root`, and [`DownloadError::Io`] when a file cannot be read.
pub fn compare(
    build: &[&InstalledFile],
    listing: &Listing,
    root: &Path,
) -> Result<Vec<Change>, DownloadError> {
    let Some(first) = build.first() else {
        return Ok(Vec::new());
    };
    let transfer = |remote: &RemoteFile| {
        let transfer = Transfer::new(
            first.model(),
            &listing.commit,
            &remote.path,
            remote.bytes,
            remote.sha256.as_deref(),
            root,
        )?;
        // A file without a SHA-256 is checked by its Git blob id.
        Ok::<_, DownloadError>(match remote.sha256 {
            Some(_) => transfer,
            None => transfer.with_git_blob(&remote.git_blob),
        })
    };
    // A file is on disk as `download` and `verify` count it: with the
    // recorded size.
    let present = |file: &InstalledFile| {
        Ok::<_, DownloadError>(
            std::fs::metadata(file.transfer(root)?.target()).is_ok_and(|m| m.len() == file.bytes()),
        )
    };
    let mut changes = Vec::new();
    for file in build {
        let remote = listing.files.iter().find(|r| r.path == file.path());
        let (kind, transfer) = match remote {
            None if present(file)? => (Kind::Removed, None),
            None => (Kind::Missing, None),
            Some(remote) => {
                let transfer = transfer(remote)?;
                let target = transfer.target();
                let kind = match &remote.sha256 {
                    Some(sha256) => {
                        let recorded = file
                            .sha256()
                            .is_some_and(|old| old.eq_ignore_ascii_case(sha256));
                        match (recorded, present(file)?) {
                            (true, true) => Kind::Same,
                            (true, false) => Kind::Missing,
                            (false, _) => Kind::Changed,
                        }
                    }
                    None => match download::git_blob_id(target) {
                        Ok(id) if id.eq_ignore_ascii_case(&remote.git_blob) => Kind::Same,
                        Ok(_) => Kind::Changed,
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Kind::Missing,
                        Err(source) => {
                            return Err(DownloadError::Io {
                                path: target.to_owned(),
                                source,
                            });
                        }
                    },
                };
                let fetch = (kind == Kind::Changed).then_some(transfer);
                (kind, fetch)
            }
        };
        changes.push(Change {
            path: file.path().to_owned(),
            kind,
            old_bytes: Some(file.bytes()),
            new_bytes: remote.map(|remote| remote.bytes),
            transfer,
        });
    }
    let shards: Vec<String> = build
        .iter()
        .map(|file| without_shard(file.path()))
        .collect();
    for remote in &listing.files {
        let shard_of_build = shards.contains(&without_shard(&remote.path));
        let member =
            shard_of_build || (first.build_file() == WHOLE_REPO && !remote.path.ends_with(".gguf"));
        if member && !build.iter().any(|file| file.path() == remote.path) {
            changes.push(Change {
                path: remote.path.clone(),
                kind: Kind::New,
                old_bytes: None,
                new_bytes: Some(remote.bytes),
                transfer: Some(transfer(remote)?),
            });
        }
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installed::Installed;
    use crate::update::fixtures::{ABC_BLOB, answer};

    /// Returns the record of the build `build_file` of `pub/model` with the
    /// files `files`: the path, the size and the SHA-256 of each.
    fn record(root: &Path, build_file: &str, files: &[(&str, u64, Option<&str>)]) -> Installed {
        let transfers: Vec<Transfer> = files
            .iter()
            .map(|(path, bytes, sha256)| {
                Transfer::new("pub/model", "rev1", path, *bytes, *sha256, root).unwrap()
            })
            .collect();
        let mut installed = Installed::default();
        installed
            .record("pub/model", build_file, &transfers)
            .unwrap();
        installed
    }

    fn kinds(changes: &[Change]) -> Vec<(&str, Kind)> {
        changes.iter().map(|c| (c.path(), c.kind())).collect()
    }

    #[test]
    fn an_update_needs_room_for_one_new_file_beside_the_old_ones() {
        assert_eq!(space_needed([]), 0);
        // Each new file is fetched beside its old file, which it replaces.
        assert_eq!(space_needed([(20, 20), (20, 20), (20, 20)]), 20);
        // The first file grows by 5, which the second file finds taken.
        assert_eq!(space_needed([(25, 20), (20, 20)]), 25);
        // The first file shrinks by 15, which the second file can use.
        assert_eq!(space_needed([(5, 20), (30, 0)]), 15);
        // New files replace nothing.
        assert_eq!(space_needed([(10, 0), (10, 0)]), 20);
        assert_eq!(space_needed([(u64::MAX, 0), (u64::MAX, 0)]), u64::MAX);
    }

    #[test]
    fn a_shard_suffix_is_removed_only_from_a_gguf_file() {
        assert_eq!(without_shard("dir/a-00001-of-00003.gguf"), "dir/a.gguf");
        assert_eq!(without_shard("a.gguf"), "a.gguf");
        assert_eq!(
            without_shard("model-00001-of-00003.safetensors"),
            "model-00001-of-00003.safetensors"
        );
        assert_eq!(
            without_shard("a-0001-of-00003.gguf"),
            "a-0001-of-00003.gguf"
        );
        assert_eq!(without_shard("é.gguf"), "é.gguf");
    }

    #[test]
    fn the_files_of_a_whole_repo_are_compared_by_their_hashes() {
        let root = crate::fixtures::temp("update");
        let folder = root.join("pub/model");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("same.json"), b"abc").unwrap();
        std::fs::write(folder.join("edited.json"), b"abd").unwrap();
        std::fs::write(folder.join("gone.json"), b"abc").unwrap();
        // A file with a published SHA-256 is not read: it only has to be
        // there with its recorded size.
        std::fs::write(folder.join("weights.safetensors"), [0; 30]).unwrap();
        // One that lost data counts as missing, as in `verify`.
        std::fs::write(folder.join("absent.safetensors"), [0; 10]).unwrap();
        let installed = record(
            &root,
            "whole repo",
            &[
                ("weights.safetensors", 30, Some("aa")),
                ("absent.safetensors", 30, Some("dd")),
                ("old.safetensors", 30, Some("bb")),
                ("same.json", 3, None),
                ("edited.json", 3, None),
                ("missing.json", 3, None),
                ("gone.json", 3, None),
                ("vanished.json", 3, None),
            ],
        );
        let listing = Listing::parse(&answer(&[
            ("weights.safetensors", 30, "b1", Some("AA")),
            ("absent.safetensors", 30, "b0", Some("dd")),
            ("old.safetensors", 31, "b2", Some("cc")),
            ("same.json", 3, ABC_BLOB, None),
            ("edited.json", 3, ABC_BLOB, None),
            ("missing.json", 3, ABC_BLOB, None),
            ("added.json", 4, "b3", None),
            // Another quantisation is another build, and not a new file.
            ("model-Q8_0.gguf", 50, "b9", Some("ee")),
        ]))
        .unwrap();
        let build = &installed.builds()[0];
        let changes = compare(build, &listing, &root);
        std::fs::remove_dir_all(&root).unwrap();
        let changes = changes.unwrap();

        assert_eq!(
            kinds(&changes),
            [
                ("weights.safetensors", Kind::Same),
                ("absent.safetensors", Kind::Missing),
                ("old.safetensors", Kind::Changed),
                ("same.json", Kind::Same),
                ("edited.json", Kind::Changed),
                ("missing.json", Kind::Missing),
                ("gone.json", Kind::Removed),
                // Left the repo and is not on disk: `download` fetches it at
                // the commit of the record.
                ("vanished.json", Kind::Missing),
                ("added.json", Kind::New),
            ]
        );
        // A changed file is fetched at the new commit, with the hash that
        // Hugging Face publishes for it.
        let large = changes[2].transfer().unwrap();
        assert_eq!(
            large.url(),
            "https://huggingface.co/pub/model/resolve/rev2/old.safetensors"
        );
        assert_eq!((large.bytes(), large.sha256()), (31, Some("cc")));
        assert_eq!(
            (changes[2].old_bytes(), changes[2].new_bytes()),
            (Some(30), Some(31))
        );
        let small = changes[4].transfer().unwrap();
        assert_eq!((small.sha256(), small.revision()), (None, "rev2"));
        // Only a changed or a new file is fetched. A missing file is left
        // to `download`.
        let fetched: Vec<&str> = changes
            .iter()
            .filter(|change| change.transfer().is_some())
            .map(Change::path)
            .collect();
        assert_eq!(fetched, ["old.safetensors", "edited.json", "added.json"]);
        // A removed file keeps its local copy, so it still counts.
        let after: u64 = changes.iter().map(Change::bytes_after).sum();
        assert_eq!(after, 30 + 30 + 31 + 3 + 3 + 3 + 3 + 3 + 4);
    }

    #[test]
    fn only_shards_of_the_same_build_are_new_files_of_a_gguf_build() {
        let folder = crate::fixtures::temp("shards");
        let root = folder.as_path();
        // The old shards are on disk, so they stay as local copies.
        std::fs::create_dir_all(root.join("pub/model")).unwrap();
        for shard in ["a-00001-of-00002.gguf", "a-00002-of-00002.gguf"] {
            std::fs::write(root.join("pub/model").join(shard), [0; 30]).unwrap();
        }
        let installed = record(
            root,
            "a.gguf",
            &[
                ("a-00001-of-00002.gguf", 30, Some("aa")),
                ("a-00002-of-00002.gguf", 30, Some("bb")),
            ],
        );
        // The publisher split the build into three shards and added
        // another build to the repo.
        let listing = Listing::parse(&answer(&[
            ("a-00001-of-00003.gguf", 20, "b1", Some("cc")),
            ("a-00002-of-00003.gguf", 20, "b2", Some("dd")),
            ("a-00003-of-00003.gguf", 20, "b3", Some("ee")),
            ("b.gguf", 50, "b4", Some("ff")),
            ("README.md", 3, "b5", None),
        ]))
        .unwrap();
        let changes = compare(&installed.builds()[0], &listing, root).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(
            kinds(&changes),
            [
                ("a-00001-of-00002.gguf", Kind::Removed),
                ("a-00002-of-00002.gguf", Kind::Removed),
                ("a-00001-of-00003.gguf", Kind::New),
                ("a-00002-of-00003.gguf", Kind::New),
                ("a-00003-of-00003.gguf", Kind::New),
            ]
        );
        // A path of the listing that leaves the location is refused.
        let hostile = Listing::parse(&answer(&[("../../a.json", 1, "b1", Some("aa"))])).unwrap();
        let whole = record(root, "whole repo", &[("config.json", 3, Some("aa"))]);
        let refused = compare(&whole.builds()[0], &hostile, root);
        assert!(matches!(refused, Err(DownloadError::UnsafePath { .. })));
    }
}
