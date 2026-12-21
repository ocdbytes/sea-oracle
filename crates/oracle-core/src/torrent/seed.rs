//! Uploading files that are on disk to other peers.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use librqbit::storage::StorageFactoryExt;
use librqbit::{AddTorrentOptions, ManagedTorrent, Session};
use tokio::task::block_in_place;
use tokio::time::{self, Interval, MissedTickBehavior};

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
    interrupted: bool,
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

    /// Returns whether Ctrl-C stopped the session.
    pub fn interrupted(&self) -> bool {
        self.interrupted
    }
}

/// What a torrent is currently doing in the seeding session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeedPhase {
    /// The torrent is queued for preparation.
    Queued,
    /// The session is waiting for peers to give the torrent's file list.
    Waiting,
    /// The local files are being checked.
    Checking,
    /// The checked files are ready but not yet available to peers.
    Ready,
    /// The checked files are available to peers.
    Seeding,
    /// No file list was available.
    Unlisted,
    /// No local file matched, or the piece check failed.
    Rejected,
}

/// A local file matched by path and size and checked against its torrent.
#[derive(Debug, PartialEq, Eq)]
pub struct SeedFile {
    /// Path inside the repo.
    pub path: String,
    /// Size of the checked file.
    pub bytes: u64,
}

/// A connected peer of one torrent.
#[derive(Debug)]
pub struct SeedPeer {
    /// Numeric endpoint, intended for opt-in displays only.
    pub address: SocketAddr,
    /// Bytes uploaded to this endpoint according to the torrent client.
    pub uploaded: u64,
}

/// A detailed sample of one torrent.
#[derive(Debug)]
pub struct SeedTorrent {
    /// Index in the input slice of seeds.
    pub index: usize,
    /// Current lifecycle phase.
    pub phase: SeedPhase,
    /// Only the files actually matched and verified for upload.
    pub files: Arc<[SeedFile]>,
    /// Bytes uploaded by this torrent since it started.
    pub uploaded: u64,
    /// Connected peer details, ordered by numeric endpoint.
    pub peers: Vec<SeedPeer>,
}

struct Observer<'a> {
    active: &'a dyn Fn() -> bool,
    show: &'a mut dyn FnMut(Seeding, Vec<SeedTorrent>),
    torrents: Vec<(SeedPhase, Arc<[SeedFile]>)>,
}

/// Uploads the files of `seeds` to other peers, until Ctrl-C or until
/// `limit` has passed.
///
/// The torrent of a seed is read from its torrent file in the location
/// `root`, or asked from peers when that file is not there. The files are
/// read where they are, and nothing is written to them. A torrent is seeded
/// only when all of its files that are on disk pass the check of the
/// library. When a limit is given, preparation finishes before the upload
/// period starts. Without a limit, checked torrents can upload while the
/// rest are prepared. `on_status` receives aggregate samples throughout
/// the session.
///
/// # Errors
///
/// Returns [`DownloadError::Io`] when a file to seed cannot be opened, and
/// [`DownloadError::Torrent`] when the session cannot start.
pub fn seed(
    root: &Path,
    seeds: &[Seed],
    limit: Option<Duration>,
    on_status: impl FnMut(Seeding),
) -> Result<Seeding, DownloadError> {
    run(root, seeds, limit, on_status, None)
}

/// Like [`seed`], with a detailed view in addition to the plain status.
///
/// While `active` returns true, `show` receives the torrent states during
/// preparation and the torrent and peer counters while uploading. Return
/// false from `active` to stop collecting details without stopping uploads.
///
/// # Errors
///
/// Returns the same errors as [`seed`].
pub fn seed_with_details(
    root: &Path,
    seeds: &[Seed],
    limit: Option<Duration>,
    on_status: impl FnMut(Seeding),
    active: impl Fn() -> bool,
    mut show: impl FnMut(Seeding, Vec<SeedTorrent>),
) -> Result<Seeding, DownloadError> {
    let observer = active().then(|| Observer {
        active: &active,
        show: &mut show,
        torrents: Vec::new(),
    });
    run(root, seeds, limit, on_status, observer)
}

fn run(
    root: &Path,
    seeds: &[Seed],
    limit: Option<Duration>,
    mut on_status: impl FnMut(Seeding),
    observer: Option<Observer<'_>>,
) -> Result<Seeding, DownloadError> {
    runtime()?.block_on(async {
        // The session writes no file: every torrent has its own storage.
        let folder = std::env::temp_dir();
        let stop = tokio::signal::ctrl_c();
        tokio::pin!(stop);
        let session = tokio::select! {
            biased;
            _ = &mut stop => return Ok(Seeding { interrupted: true, ..Seeding::default() }),
            result = session(&folder, options(true, true)) => result?,
        };
        let mut progress = Progress::new(&mut on_status, observer);
        let result = seed_in(&session, root, seeds, limit, &mut progress, stop).await;
        session.stop().await;
        result
    })
}

struct Checked {
    handle: Arc<ManagedTorrent>,
    files: Option<Arc<[SeedFile]>>,
}

/// Adds a paused torrent and checks its wanted files on disk.
async fn check(
    session: &Arc<Session>,
    seed: &Seed,
    torrent: &[u8],
    peers: Vec<SocketAddr>,
    details: Option<&dyn Fn() -> bool>,
) -> Result<Option<Checked>, DownloadError> {
    let wanted: Vec<(&str, u64)> = seed
        .files
        .iter()
        .map(|file| (file.path(), file.bytes()))
        .collect();
    // A torrent file of the location that cannot be read holds no file.
    let found = indices(torrent, &wanted).unwrap_or_default();
    let mut files = HashMap::new();
    for (index, file) in found.iter().copied().zip(&seed.files) {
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
    let matched = files.len();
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
    let files = details.filter(|active| active()).map(|_| {
        let mut seen = HashSet::with_capacity(matched);
        found
            .into_iter()
            .zip(&seed.files)
            .filter(|(index, _)| index.is_some_and(|index| seen.insert(index)))
            .map(|(_, file)| SeedFile {
                path: file.path().to_owned(),
                bytes: file.bytes(),
            })
            .collect()
    });
    Ok(Some(Checked { handle, files }))
}

struct Progress<'status, 'view> {
    state: Seeding,
    // Checked torrents in activation order; the first `state.seeded` are live.
    handles: Vec<(usize, Arc<ManagedTorrent>)>,
    ticks: Interval,
    on_status: &'status mut dyn FnMut(Seeding),
    observer: Option<Observer<'view>>,
}

impl<'status, 'view> Progress<'status, 'view> {
    fn new(on_status: &'status mut dyn FnMut(Seeding), observer: Option<Observer<'view>>) -> Self {
        let mut ticks = time::interval(Duration::from_secs(1));
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            state: Seeding::default(),
            handles: Vec::new(),
            ticks,
            on_status,
            observer,
        }
    }

    fn phase(&mut self, index: usize, phase: SeedPhase) {
        if let Some(view) = &mut self.observer {
            view.torrents[index].0 = phase;
            if (view.active)() {
                self.publish();
            }
        }
    }

    async fn activate(&mut self, session: &Arc<Session>) -> Result<(), DownloadError> {
        let (index, handle) = &self.handles[self.state.seeded];
        let index = *index;
        session.unpause(handle).await.map_err(failed)?;
        self.state.seeded += 1;
        self.phase(index, SeedPhase::Seeding);
        // Poll the outer stop and budget before activating or checking more.
        tokio::task::yield_now().await;
        Ok(())
    }

    /// Publishes aggregate counters independently of optional per-peer details.
    fn publish(&mut self) {
        self.state.peers = 0;
        self.state.uploaded = 0;
        let observer = self
            .observer
            .as_mut()
            .filter(|observer| (observer.active)());
        let mut details: Option<Vec<SeedTorrent>> = observer.as_ref().map(|observer| {
            observer
                .torrents
                .iter()
                .enumerate()
                .map(|(index, (phase, files))| SeedTorrent {
                    index,
                    phase: *phase,
                    files: Arc::clone(files),
                    uploaded: 0,
                    peers: Vec::new(),
                })
                .collect()
        });
        for (index, handle) in self.handles.iter().take(self.state.seeded) {
            let stats = handle.stats();
            self.state.peers += stats
                .live
                .as_ref()
                .map_or(0, |live| live.snapshot.peer_stats.live);
            self.state.uploaded += stats.uploaded_bytes;
            if let Some(details) = &mut details {
                let torrent = &mut details[*index];
                torrent.uploaded = stats.uploaded_bytes;
                if let Some(live) = handle.live() {
                    torrent.peers = live
                        .per_peer_stats_snapshot(Default::default())
                        .peers
                        .into_iter()
                        .filter_map(|(address, peer)| {
                            Some(SeedPeer {
                                address: address.parse().ok()?,
                                uploaded: peer.counters.uploaded_bytes,
                            })
                        })
                        .collect();
                    torrent.peers.sort_unstable_by_key(|peer| peer.address);
                }
            }
        }
        (self.on_status)(self.state);
        if let (Some(observer), Some(details)) = (observer, details) {
            (observer.show)(self.state, details);
        }
    }

    async fn preparing<T>(&mut self, future: impl Future<Output = T>) -> T {
        tokio::pin!(future);
        loop {
            tokio::select! {
                biased;
                _ = self.ticks.tick() => self.publish(),
                result = &mut future => return result,
            }
        }
    }
}

/// Resolves file lists and checks local files. Untimed sessions can already
/// upload checked torrents while other torrents are preparing.
async fn prepare(
    session: &Arc<Session>,
    root: &Path,
    seeds: &[Seed],
    upload_early: bool,
    progress: &mut Progress<'_, '_>,
) -> Result<(), DownloadError> {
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
    if let Some(observer) = &mut progress.observer {
        observer
            .torrents
            .resize(seeds.len(), (SeedPhase::Queued, Arc::default()));
    }
    for (index, (seed, asked)) in seeds.iter().zip(asked).enumerate() {
        let from_peers = asked.is_some();
        let listed = match asked {
            Some(asked) => {
                if !asked.is_finished() {
                    progress.phase(index, SeedPhase::Waiting);
                }
                progress
                    .preparing(asked)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .map(|listed| (listed.torrent_bytes.to_vec(), listed.seen_peers))
            }
            None => block_in_place(|| std::fs::read(&seed.stored))
                .ok()
                .map(|torrent| (torrent, Vec::new())),
        };
        let Some((torrent, peers)) = listed else {
            progress.state.unlisted += 1;
            progress.phase(index, SeedPhase::Unlisted);
            continue;
        };
        progress.phase(index, SeedPhase::Checking);
        let active = progress.observer.as_ref().map(|observer| observer.active);
        let checked = progress
            .preparing(check(session, seed, &torrent, peers, active))
            .await?;
        match checked {
            Some(checked) => {
                if from_peers {
                    block_in_place(|| keep_recorded(root, seed, &torrent));
                }
                progress.handles.push((index, checked.handle));
                if let (Some(observer), Some(files)) = (&mut progress.observer, checked.files) {
                    observer.torrents[index].1 = files;
                }
                if upload_early {
                    progress.activate(session).await?;
                } else {
                    progress.phase(index, SeedPhase::Ready);
                }
            }
            None => {
                progress.state.rejected += 1;
                progress.phase(index, SeedPhase::Rejected);
            }
        }
    }
    Ok(())
}

async fn upload(
    session: &Arc<Session>,
    limit: Option<Duration>,
    progress: &mut Progress<'_, '_>,
) -> Result<(), DownloadError> {
    if progress.handles.is_empty() || limit == Some(Duration::ZERO) {
        return Ok(());
    }
    // A stop received during the last check must win before the first upload.
    tokio::task::yield_now().await;
    let budget = async {
        match limit {
            Some(limit) => time::sleep(limit).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        biased;
        () = budget => Ok(()),
        result = async {
            while progress.state.seeded < progress.handles.len() {
                progress.activate(session).await?;
            }
            progress.preparing(std::future::pending()).await
        } => result,
    }
}

/// Ctrl-C and the aggregate tick cover preparation as well as uploading.
async fn seed_in(
    session: &Arc<Session>,
    root: &Path,
    seeds: &[Seed],
    limit: Option<Duration>,
    progress: &mut Progress<'_, '_>,
    stop: impl Future,
) -> Result<Seeding, DownloadError> {
    let interrupted = tokio::select! {
        biased;
        _ = stop => true,
        result = async {
            prepare(session, root, seeds, limit.is_none(), progress).await?;
            upload(session, limit, progress).await
        } => {
            result?;
            false
        }
    };
    progress.state.interrupted = interrupted;
    if !interrupted || progress.state.seeded > 0 {
        progress.publish();
    }
    Ok(progress.state)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::future::pending;

    use librqbit::SessionOptions;
    use tokio::sync::oneshot;

    use super::*;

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
    fn preparation_reports_aggregate_status_after_the_view_detaches() {
        runtime().unwrap().block_on(async {
            let active = Cell::new(true);
            let (send, ready) = oneshot::channel();
            let mut send = Some(send);
            let mut status = |state: Seeding| {
                if !active.get()
                    && let Some(send) = send.take()
                {
                    send.send(state).unwrap();
                }
            };
            let mut details = |_, _| assert!(active.replace(false));
            let observer = Observer {
                active: &|| active.get(),
                show: &mut details,
                torrents: Vec::new(),
            };
            let mut progress = Progress::new(&mut status, Some(observer));
            progress.publish();
            time::timeout(Duration::from_secs(2), progress.preparing(ready))
                .await
                .expect("aggregate status did not arrive after detaching")
                .unwrap();
        });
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
            let mut quiet = |_| {};
            let mut progress = Progress::new(&mut quiet, None);
            let state = seed_in(
                &refusing,
                &bad,
                &seeds,
                Some(Duration::ZERO),
                &mut progress,
                pending::<()>(),
            )
            .await
            .unwrap();
            refusing.stop().await;
            assert_eq!(
                (state.seeded(), state.rejected(), state.unlisted()),
                (0, 1, 0)
            );

            // The right files are seeded, with no peer asked for the list.
            let seeder = session(&state_folder, local(true, true)).await.unwrap();
            let mut wanted_files = transfers.clone();
            wanted_files
                .push(Transfer::new("pub/model", "rev", "unmatched.bin", 5, None, &good).unwrap());
            // The same file can be recorded by more than one build.
            wanted_files.push(transfers[1].clone());
            let seeds = [
                seed_of(&good, &wanted_files),
                Seed::new(good.join("pub/unlisted.torrent"), None, &[]),
            ];
            let mut snapshots = Vec::new();
            let (stop, stopped) = oneshot::channel();
            let mut stop = Some(stop);
            let mut show = |state: Seeding, torrents| {
                if state.seeded() == 1
                    && let Some(stop) = stop.take()
                {
                    stop.send(()).unwrap();
                }
                snapshots.push(torrents);
            };
            let observer = Observer {
                active: &|| true,
                show: &mut show,
                torrents: Vec::new(),
            };
            let mut progress = Progress::new(&mut quiet, Some(observer));
            let state = time::timeout(
                Duration::from_secs(5),
                seed_in(&seeder, &good, &seeds, None, &mut progress, stopped),
            )
            .await
            .expect("seeding did not stop during preparation")
            .unwrap();
            assert_eq!(
                (state.seeded(), state.rejected(), state.unlisted()),
                (1, 0, 0)
            );
            assert!(state.interrupted());
            let checking = snapshots
                .iter()
                .find(|t| t[0].phase == SeedPhase::Checking)
                .unwrap();
            assert!(checking[0].files.is_empty());
            let seeded = &snapshots.last().unwrap()[0];
            assert_eq!(seeded.phase, SeedPhase::Seeding);
            assert_eq!(
                seeded
                    .files
                    .iter()
                    .map(|file| (file.path.as_str(), file.bytes))
                    .collect::<Vec<_>>(),
                [("a.bin", 300_000), ("sub/b.bin", 200_000)]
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

            // The returned torrent works as a local torrent file, but a zero
            // budget checks the files without making them available to peers.
            keep(&good.join("pub/model.torrent"), &from_peer);
            let again = session(&state_folder, local(true, true)).await.unwrap();
            let mut quiet = |_| {};
            let mut progress = Progress::new(&mut quiet, None);
            let state = seed_in(
                &again,
                &good,
                &seeds[..1],
                Some(Duration::ZERO),
                &mut progress,
                pending::<()>(),
            )
            .await
            .unwrap();
            let [(_, checked)] = progress.handles.as_slice() else {
                panic!("the files did not pass the check");
            };
            assert!(checked.live().is_none());
            again.stop().await;
            assert_eq!(
                (state.seeded(), state.rejected(), state.unlisted()),
                (0, 0, 0)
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
