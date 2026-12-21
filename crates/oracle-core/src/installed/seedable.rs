//! The recorded files of a location that `seed` uploads.

use std::path::Path;

use crate::catalogue::Catalogue;
use crate::download::{DownloadError, Transfer};
use crate::installed::Installed;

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

impl Installed {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::download;
    use crate::fixtures::{self, ABC};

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
