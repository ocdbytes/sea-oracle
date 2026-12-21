//! One file to fetch: where it comes from and where it goes.

use std::path::{Component, Path, PathBuf};

use crate::catalogue::{Build, Model};
use crate::download::DownloadError;
use crate::hub;
use crate::part_of;

/// The size below which a file counts as small: 32 MiB.
///
/// The start of a transfer takes longer than the data of such a file, so a
/// caller fetches the small files of a build with [`fetch_all`]. Measured
/// on 2026-12-11 with 24 files of 313 KiB together: 0.67 s per file with one
/// `curl` process per file, and 0.05 s per file with one process that
/// fetches eight files at a time.
///
/// [`fetch_all`]: crate::download::fetch_all
pub const SMALL_FILE: u64 = 32 * 1024 * 1024;

/// One file to fetch: where it comes from and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub(super) url: String,
    pub(super) revision: String,
    pub(super) path: String,
    pub(super) target: PathBuf,
    pub(super) bytes: u64,
    pub(super) sha256: Option<String>,
    pub(super) git_blob: Option<String>,
}

impl Transfer {
    /// Returns the transfer of the file `path` of the repo `model`, at the
    /// commit `revision`, into the folder `root`.
    ///
    /// The file goes to `root/publisher/name/path`. `bytes` is its size and
    /// `sha256` the SHA-256 that it must have, when one is known.
    ///
    /// # Errors
    ///
    /// Returns [`DownloadError::UnsafePath`] when the repo id or the path
    /// could leave `root`.
    pub fn new(
        model: &str,
        revision: &str,
        path: &str,
        bytes: u64,
        sha256: Option<&str>,
        root: &Path,
    ) -> Result<Self, DownloadError> {
        let safe = |text: &str| {
            safe_relative(text).ok_or_else(|| DownloadError::UnsafePath {
                path: text.to_owned(),
            })
        };
        let target = root.join(safe(model)?).join(safe(path)?);
        let encoded: Vec<String> = path.split('/').map(hub::encode_segment).collect();
        Ok(Self {
            url: format!(
                "{}/resolve/{}/{}",
                hub::page(model),
                hub::encode_segment(revision),
                encoded.join("/")
            ),
            revision: revision.to_owned(),
            path: path.to_owned(),
            target,
            bytes,
            sha256: sha256.map(str::to_owned),
            git_blob: None,
        })
    }

    /// Sets the Git blob id that the fetched data must have.
    ///
    /// Hugging Face reports this id for every file, and a SHA-256 only for
    /// the files that it stores with Git LFS.
    #[must_use]
    pub fn with_git_blob(mut self, id: &str) -> Self {
        self.git_blob = Some(id.to_owned());
        self
    }

    /// Returns the address of the file, pinned to a commit.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Returns the commit of the repo that the file is fetched at.
    pub fn revision(&self) -> &str {
        &self.revision
    }

    /// Returns the path of the file inside its repo.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the path the file is written to.
    pub fn target(&self) -> &Path {
        &self.target
    }

    /// Returns the size of the file in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Returns the SHA-256 that the Hub publishes for the file, if any.
    pub fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }

    /// Returns true for a file that a torrent may deliver or seed: it has
    /// [`SMALL_FILE`] bytes or more, and a SHA-256 to check the data with.
    pub fn is_for_torrent(&self) -> bool {
        self.bytes >= SMALL_FILE && self.sha256.is_some()
    }

    /// Returns true when the target exists and has the recorded size.
    pub fn is_present(&self) -> bool {
        std::fs::metadata(&self.target).is_ok_and(|meta| meta.len() == self.bytes)
    }

    /// Returns the size of the file that is at the target now, or 0 when
    /// none is there. An update replaces this file.
    pub fn bytes_in_place(&self) -> u64 {
        size_of(&self.target)
    }

    /// Returns the bytes of partial data that an earlier run left for the
    /// file, which the next run continues. Partial data that is larger than
    /// the file is not continued, and counts as 0.
    pub fn partial_bytes(&self) -> u64 {
        let bytes = size_of(&part_of(&self.target));
        if bytes > self.bytes { 0 } else { bytes }
    }
}

/// Returns `path` as a relative path, or `None` when it could leave the
/// folder it is joined to.
///
/// The paths come from the file lists of other people's repos, so a path
/// with `..`, a root or a drive prefix is refused. A path with a control
/// character, such as a line break, is refused too: the path is written
/// into the config of `curl`, where a line break starts a new option, and
/// into the record, where it starts a new row.
pub(super) fn safe_relative(path: &str) -> Option<PathBuf> {
    let relative = Path::new(path);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)));
    let clean = !path.contains('\\') && !path.chars().any(char::is_control);
    (plain && clean && !path.is_empty()).then(|| relative.to_owned())
}

/// Returns the transfers of the files of one build of `model` into the
/// folder `root`.
///
/// A file goes to `root/publisher/name/path`, where `path` is its path in
/// the repo.
///
/// # Errors
///
/// Returns [`DownloadError::UnsafePath`] when the repo id or a file path
/// could leave `root`.
pub fn transfers(
    model: &Model,
    build: &Build,
    root: &Path,
) -> Result<Vec<Transfer>, DownloadError> {
    build
        .files()
        .iter()
        .map(|file| {
            Transfer::new(
                model.id(),
                model.revision(),
                file.path(),
                file.bytes(),
                file.sha256(),
                root,
            )
        })
        .collect()
}

/// Returns the size of the file at `path`, or 0 when it is not there.
pub(super) fn size_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.len())
}

/// Returns the files of `transfers` that are fetched together with
/// [`fetch_all`]: the files below [`SMALL_FILE`], when there are two or
/// more. One small file is fetched like every other file.
///
/// [`fetch_all`]: crate::download::fetch_all
#[must_use]
pub fn small(transfers: &[Transfer]) -> Vec<&Transfer> {
    let small: Vec<&Transfer> = transfers
        .iter()
        .filter(|transfer| transfer.bytes() < SMALL_FILE)
        .collect();
    if small.len() > 1 { small } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Catalogue;
    use crate::fixtures;

    /// Returns the transfers into `/models` of the build `large.gguf` of
    /// the repo `sec/cyber`, whose files are `files`, rows of
    /// `data/files.csv`.
    fn transfers_of(files: &str) -> Result<Vec<Transfer>, DownloadError> {
        let catalogue: Catalogue = fixtures::catalogue(
            "sec/cyber,f,moe,yes,high,9,security-tuned,,large.gguf\n",
            "sec/cyber,large.gguf,gguf,31,11,rev1\n",
            "loader\n",
            "loader,*,gguf,*,yes,yes,table-on-disk\n",
        )
        .with_files(&format!("{}{files}", fixtures::FILES))
        .unwrap();
        let model = catalogue.model("sec/cyber").unwrap();
        transfers(model, model.default_build(), Path::new("/models"))
    }

    #[test]
    fn transfers_are_pinned_to_the_commit_and_keep_the_repo_layout() {
        let files = transfers_of(
            "sec/cyber,large.gguf,sub dir/large-00001-of-00002.gguf,30,bb\n\
             sec/cyber,large.gguf,sub dir/large-00002-of-00002.gguf,5,\n",
        )
        .unwrap();
        assert_eq!(
            files[0].url(),
            "https://huggingface.co/sec/cyber/resolve/rev1/sub%20dir/large-00001-of-00002.gguf"
        );
        assert_eq!(
            files[0].target(),
            Path::new("/models/sec/cyber/sub dir/large-00001-of-00002.gguf")
        );
        assert_eq!((files[0].bytes(), files[0].sha256()), (30, Some("bb")));
        assert_eq!((files[1].bytes(), files[1].sha256()), (5, None));
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_refused() {
        for path in ["../escape.gguf", "/etc/passwd", "a/../../b", "a\\b"] {
            let result = transfers_of(&format!("sec/cyber,large.gguf,{path},7,\n"));
            assert!(
                matches!(result, Err(DownloadError::UnsafePath { .. })),
                "{path}"
            );
        }
        let root = Path::new("/models");
        let hostile = "a\noutput = /home/user/.bashrc\nurl = https://evil.invalid/x";
        for path in ["a\nb", "a\rb", "a\tb", "a\0b", "a\x7fb", hostile] {
            for (model, file) in [("gen/plain", path), (path, "plain.gguf")] {
                let result = Transfer::new(model, "rev", file, 7, None, root);
                assert!(
                    matches!(result, Err(DownloadError::UnsafePath { .. })),
                    "{model:?} {file:?}"
                );
            }
        }
        assert!(Transfer::new("gen/plain", "rev", "a b/c d.gguf", 7, None, root).is_ok());
    }

    #[test]
    fn small_files_are_fetched_together_when_there_are_two_or_more() {
        let root = Path::new("/models");
        let file =
            |path: &str, bytes| Transfer::new("p/m", "rev", path, bytes, None, root).unwrap();
        let one = [file("a.json", 10), file("big.gguf", SMALL_FILE)];
        let two = [
            file("a.json", 10),
            file("big.gguf", SMALL_FILE),
            file("b.json", 0),
        ];
        assert!(small(&one).is_empty());
        let paths: Vec<&str> = small(&two).iter().map(|transfer| transfer.path()).collect();
        assert_eq!(paths, ["a.json", "b.json"]);
    }
}
