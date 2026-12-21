//! Uploading files that are on disk to other peers.

use std::collections::HashMap;
use std::fs::File;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use librqbit::storage::StorageFactoryExt;
use librqbit::{AddTorrentOptions, ManagedTorrent, Session};
use tokio::task::block_in_place;

use crate::download::{DownloadError, Transfer};
use crate::torrent::keep::keep_recorded;
use crate::torrent::session::{add, failed, indices, listed, options, runtime, session};
use crate::torrent::storage::InPlace;

/// One torrent to seed.
#[derive(Clone, Debug)]
pub struct Seed {
    pub(super) stored: PathBuf,
    magnet: Option<String>,
    pub(super) files: Vec<Transfer>,
}

impl Seed {
    /// Creates the seed of the files of `transfers`.
    ///
    /// `stored` is the torrent file of the repo in the download location.
    /// When it is there, the torrent is read from it. Otherwise peers are
    /// asked for the file list of the torrent of `magnet`, and their answer
    /// is written to `stored` when the files pass its check.
    pub fn new(stored: PathBuf, magnet: Option<&str>, transfers: &[&Transfer]) -> Self {
        Self {
            stored,
            magnet: magnet.map(str::to_owned),
            files: transfers.iter().copied().cloned().collect(),
        }
    }
}

/// The state of a seeding session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seeding {
    seeded: usize,
    unlisted: usize,
    rejected: usize,
    peers: u32,
    uploaded: u64,
}

impl Seeding {
    /// Returns the number of torrents that are being seeded.
    pub fn seeded(&self) -> usize {
        self.seeded
    }

    /// Returns the number of torrents that are not seeded, because they
    /// have no torrent file in the location and no peer gave their file
    /// list.
    pub fn unlisted(&self) -> usize {
        self.unlisted
    }

    /// Returns the number of torrents that are not seeded, because they
    /// hold none of the files, or a file on disk does not match its
    /// torrent.
    pub fn rejected(&self) -> usize {
        self.rejected
    }

    /// Returns the number of peers that are connected.
    pub fn peers(&self) -> u32 {
        self.peers
    }

    /// Returns the bytes uploaded since the start.
    pub fn uploaded(&self) -> u64 {
        self.uploaded
    }
}

/// Uploads the files of `seeds` to other peers, until Ctrl-C or until
/// `limit` has passed.
///
/// The torrent of a seed is read from its torrent file in the location
/// `root`, or asked from peers when that file is not there. The files are
/// read where they are, and nothing is written to them. A torrent is seeded
/// only when all of its files that are on disk pass the check of the
/// library. `on_status` is called once a second while the torrents are
/// seeded.
///
/// # Errors
///
/// Returns [`DownloadError::Io`] when a file to seed cannot be opened, and
/// [`DownloadError::Torrent`] when the session cannot start.
pub fn seed(
    root: &Path,
    seeds: &[Seed],
    limit: Option<Duration>,
    mut on_status: impl FnMut(Seeding),
) -> Result<Seeding, DownloadError> {
    runtime()?.block_on(async {
        // The session writes no file: every torrent has its own storage.
        let session = session(&std::env::temp_dir(), options(true, true)).await?;
        let result = seed_in(&session, root, seeds, limit, &mut on_status).await;
        session.stop().await;
        result
    })
}

/// Adds the torrent of the torrent file `torrent` for the files of `seed`,
/// and checks these files against it.
///
/// Returns the torrent, which then uploads, when the torrent holds at least
/// one of the files and each file that it holds passes the check. `peers`
/// are peers of the torrent that are already known.
async fn start(
    session: &Arc<Session>,
    seed: &Seed,
    torrent: &[u8],
    peers: Vec<SocketAddr>,
) -> Result<Option<Arc<ManagedTorrent>>, DownloadError> {
    let wanted: Vec<(&str, u64)> = seed
        .files
        .iter()
        .map(|file| (file.path(), file.bytes()))
        .collect();
    // A torrent file of the location that cannot be read holds no file.
    let found = indices(torrent, &wanted).unwrap_or_default();
    let mut files = HashMap::new();
    for (index, file) in found.into_iter().zip(&seed.files) {
        if let Some(index) = index {
            let opened = block_in_place(|| File::open(file.target())).map_err(|source| {
                DownloadError::Io {
                    path: file.target().to_owned(),
                    source,
                }
            })?;
            files.insert(index, opened);
        }
    }
    if files.is_empty() {
        return Ok(None);
    }
    let options = AddTorrentOptions {
        only_files: Some(files.keys().copied().collect()),
        initial_peers: Some(peers),
        storage_factory: Some(
            InPlace {
                files: Arc::new(files),
            }
            .boxed(),
        ),
        // The torrent starts paused: it is checked first, and it runs only
        // when it needs no data.
        paused: true,
        ..AddTorrentOptions::default()
    };
    let handle = add(session, torrent.to_vec(), options).await?;
    handle.wait_until_initialized().await.map_err(failed)?;
    if !handle.stats().finished {
        return Ok(None);
    }
    session.unpause(&handle).await.map_err(failed)?;
    Ok(Some(handle))
}

/// Does the work of [`seed`] in a session that is running.
async fn seed_in(
    session: &Arc<Session>,
    root: &Path,
    seeds: &[Seed],
    limit: Option<Duration>,
    on_status: &mut impl FnMut(Seeding),
) -> Result<Seeding, DownloadError> {
    // The file lists are asked for at the same time, so that torrents
    // without a peer cost one wait together, and not one wait each.
    let asked: Vec<_> = seeds
        .iter()
        .map(|seed| {
            let magnet = seed
                .magnet
                .clone()
                .filter(|_| !block_in_place(|| seed.stored.exists()))?;
            let session = Arc::clone(session);
            Some(tokio::spawn(async move {
                listed(&session, &magnet, Vec::new()).await
            }))
        })
        .collect();
    let mut handles = Vec::new();
    let mut state = Seeding::default();
    for (seed, asked) in seeds.iter().zip(asked) {
        let from_peers = asked.is_some();
        let (torrent, peers) = match asked {
            Some(asked) => match asked.await {
                Ok(Ok(listed)) => (listed.torrent_bytes.to_vec(), listed.seen_peers),
                _ => {
                    state.unlisted += 1;
                    continue;
                }
            },
            None => match block_in_place(|| std::fs::read(&seed.stored)) {
                Ok(torrent) => (torrent, Vec::new()),
                Err(_) => {
                    state.unlisted += 1;
                    continue;
                }
            },
        };
        match start(session, seed, &torrent, peers).await? {
            Some(handle) => {
                if from_peers {
                    block_in_place(|| keep_recorded(root, seed, &torrent));
                }
                handles.push(handle);
                state.seeded += 1;
            }
            None => state.rejected += 1,
        }
    }
    let started = Instant::now();
    let stop = tokio::signal::ctrl_c();
    tokio::pin!(stop);
    loop {
        state.peers = 0;
        state.uploaded = 0;
        for handle in &handles {
            let stats = handle.stats();
            state.uploaded += stats.uploaded_bytes;
            if let Some(live) = &stats.live {
                state.peers += live.snapshot.peer_stats.live;
            }
        }
        on_status(state);
        let over = limit.is_some_and(|limit| started.elapsed() >= limit);
        if over || handles.is_empty() {
            return Ok(state);
        }
        tokio::select! {
            _ = &mut stop => return Ok(state),
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use librqbit::SessionOptions;

    use crate::torrent::fetch::fetch_in;
    use crate::torrent::keep::keep;

    /// Returns the options of a session that uses no tracker and no DHT,
    /// and listens on this machine only.
    fn local(upload: bool, listen: bool) -> SessionOptions {
        let mut options = options(upload, listen);
        options.dht = None;
        options.disable_trackers = true;
        if let Some(listener) = &mut options.listen {
            listener.listen_addr = (std::net::Ipv4Addr::LOCALHOST, 0).into();
        }
        options
    }

    /// Writes the files `a.bin` and `sub/b.bin` of the repo `pub/model` into
    /// the location `root`, and returns their transfers.
    fn location(root: &Path, a: &[u8], b: &[u8]) -> Vec<Transfer> {
        let folder = root.join("pub/model");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a.bin"), a).unwrap();
        std::fs::write(folder.join("sub/b.bin"), b).unwrap();
        [("a.bin", a.len()), ("sub/b.bin", b.len())]
            .into_iter()
            .map(|(path, bytes)| {
                Transfer::new("pub/model", "rev", path, bytes as u64, None, root).unwrap()
            })
            .collect()
    }

    #[test]
    fn files_are_seeded_where_they_are_from_a_torrent_file() {
        let root = crate::fixtures::temp("seed-in-place");
        let _ = std::fs::remove_dir_all(&root);
        let a: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let b: Vec<u8> = (0..200_000u32).map(|i| (i % 241) as u8).collect();
        let good = root.join("good");
        let transfers = location(&good, &a, &b);
        // The same files with one changed byte in the second.
        let mut changed = b.clone();
        changed[100_000] ^= 1;
        let bad = root.join("bad");
        let bad_transfers = location(&bad, &a, &changed);
        let modified = |file: &Transfer| std::fs::metadata(file.target()).unwrap().modified();
        let before = modified(&transfers[1]).unwrap();

        runtime().unwrap().block_on(async {
            let made = librqbit::create_torrent(
                &good.join("pub/model"),
                librqbit::CreateTorrentOptions {
                    name: Some("model"),
                    trackers: Vec::new(),
                    piece_length: Some(32 * 1024),
                },
                &librqbit::spawn_utils::BlockingSpawner::new(1),
            )
            .await
            .unwrap();
            let torrent = made.as_bytes().unwrap().to_vec();
            let seed_of = |location: &Path, transfers: &[Transfer]| {
                let stored = location.join("pub/model.torrent");
                keep(&stored, &torrent);
                Seed::new(stored, None, &transfers.iter().collect::<Vec<_>>())
            };

            // Files with a changed byte do not pass the check.
            let state_folder = root.join("state");
            let refusing = session(&state_folder, local(true, true)).await.unwrap();
            let seeds = [seed_of(&bad, &bad_transfers)];
            let state = seed_in(&refusing, &bad, &seeds, Some(Duration::ZERO), &mut |_| {})
                .await
                .unwrap();
            refusing.stop().await;
            assert_eq!(
                (state.seeded(), state.rejected(), state.unlisted()),
                (0, 1, 0)
            );

            // The right files are seeded, with no peer asked for the list.
            let seeder = session(&state_folder, local(true, true)).await.unwrap();
            let seeds = [seed_of(&good, &transfers)];
            let state = seed_in(&seeder, &good, &seeds, Some(Duration::ZERO), &mut |_| {})
                .await
                .unwrap();
            assert_eq!(
                (state.seeded(), state.rejected(), state.unlisted()),
                (1, 0, 0)
            );

            // A download gets the file list and both files from this client.
            let peer = (
                std::net::Ipv4Addr::LOCALHOST,
                seeder.listen_addr().unwrap().port(),
            );
            let staging = root.join("staging");
            let client = session(&staging, local(false, false)).await.unwrap();
            let wanted = [("a.bin", 300_000), ("sub/b.bin", 200_000), ("other.bin", 5)];
            let magnet = made.as_magnet().to_string();
            let mut quiet = |_| {};
            let fetching = fetch_in(
                &client,
                &magnet,
                &wanted,
                &staging,
                vec![peer.into()],
                &mut quiet,
            );
            let (complete, from_peer) = tokio::time::timeout(Duration::from_secs(60), fetching)
                .await
                .unwrap()
                .unwrap();
            client.stop().await;
            seeder.stop().await;
            assert_eq!(complete, [Some(300_000), Some(200_000), None]);
            assert_eq!(std::fs::read(staging.join("a.bin")).unwrap(), a);
            assert_eq!(std::fs::read(staging.join("sub/b.bin")).unwrap(), b);

            // The file list that the peer gave works as the torrent file.
            keep(&good.join("pub/model.torrent"), &from_peer);
            let again = session(&state_folder, local(true, true)).await.unwrap();
            let state = seed_in(&again, &good, &seeds, Some(Duration::ZERO), &mut |_| {})
                .await
                .unwrap();
            again.stop().await;
            assert_eq!(
                (state.seeded(), state.rejected(), state.unlisted()),
                (1, 0, 0)
            );
        });

        // Seeding wrote nothing: not to the files, not beside them, and not
        // to the folder of the session.
        assert_eq!(modified(&transfers[1]).unwrap(), before);
        assert_eq!(std::fs::read(transfers[1].target()).unwrap(), b);
        let names = |folder: &Path| {
            let mut names: Vec<String> = std::fs::read_dir(folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(&good.join("pub")), ["model", "model.torrent"]);
        assert_eq!(names(&good.join("pub/model")), ["a.bin", "sub"]);
        assert!(!root.join("state").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
