//! The BitTorrent client: fetches files of a torrent, and seeds files that
//! are on disk.
//!
//! This is the only module that uses `librqbit` and `tokio`. Each public
//! function blocks: it builds a runtime, runs one session and returns.
//!
//! - `listed` asks peers for the file list of a torrent. A torrent is given
//!   as its magnet link, which holds the info-hash and the trackers only.
//! - `indices` finds the wanted files in that file list, by path and size.
//! - `fetch` downloads files of a torrent into a staging folder.
//!   `download::fetch_by_torrent` checks the SHA-256 of the result, so the
//!   torrent is only a transport.
//! - [`seed`] uploads files that are already on disk, until it is stopped.
//!   It reads them where they are, through the storage `InPlace`, and
//!   writes nothing to them.
//! - `keep` writes the file list of a torrent to a torrent file, which
//!   [`seed`] reads in place of an answer from peers.
//!
//! The session writes no state outside the folder it is given: the saved
//! state of the session and of the DHT is turned off.

use std::collections::HashMap;
use std::fs::File;
use std::net::SocketAddr;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use librqbit::storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage};
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListOnlyResponse,
    ListenerOptions, ManagedTorrent, ManagedTorrentShared, Session, SessionOptions,
    TorrentMetadata,
};
use tokio::task::block_in_place;

use crate::Watch;
use crate::download::{DownloadError, Progress, Transfer};
use crate::installed::{self, Installed};

/// How long a torrent may deliver no byte before the download of its files
/// gives up. Peers get the same time to give the file list of a torrent.
pub const STALL: Duration = Duration::from_secs(30);

/// The time between two looks at the state of a torrent.
const POLL: Duration = Duration::from_millis(250);

/// Turns an error of the library into a [`DownloadError::Torrent`]. The
/// text can hold what a peer sent, so its control characters are replaced.
fn failed(error: impl std::fmt::Display) -> DownloadError {
    DownloadError::Torrent {
        reason: format!("{error:#}").replace(char::is_control, " "),
    }
}

/// Builds the runtime that one session runs on.
///
/// The library checks files with blocking calls that need a runtime with
/// several threads.
fn runtime() -> Result<tokio::runtime::Runtime, DownloadError> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(failed)
}

/// Returns the options of a session.
///
/// `upload` says whether pieces are sent to other peers. `listen` opens a
/// port for peers that connect to this machine, which a seeding session
/// needs and a download does not.
fn options(upload: bool, listen: bool) -> SessionOptions {
    SessionOptions {
        // Nothing is saved between runs: the data on disk is checked again.
        persistence: None,
        fastresume: false,
        dht: Some(DhtSessionConfig {
            persistence: None,
            ..DhtSessionConfig::default()
        }),
        disable_local_service_discovery: true,
        disable_upload: !upload,
        listen: listen.then(ListenerOptions::default),
        client_name_and_version: Some(format!("sea-oracle {}", env!("CARGO_PKG_VERSION"))),
        ..SessionOptions::default()
    }
}

/// Starts a session with `options` that keeps its files in `folder`.
async fn session(folder: &Path, options: SessionOptions) -> Result<Arc<Session>, DownloadError> {
    Session::new_with_opts(folder.to_owned(), options)
        .await
        .map_err(failed)
}

/// Asks peers for the file list of the torrent of `magnet`. `peers` are
/// peers of the torrent that are known already, next to those that the
/// trackers and the DHT name.
///
/// The file list is the content of a `.torrent` file. A peer sends it
/// ([BEP 9](https://www.bittorrent.org/beps/bep_0009.html)), and the library
/// accepts it only when it has the info-hash of the magnet link.
///
/// # Errors
///
/// Returns [`DownloadError::Torrent`] when `magnet` is not a magnet link, or
/// no peer gave the file list within [`STALL`].
async fn listed(
    session: &Arc<Session>,
    magnet: &str,
    peers: Vec<SocketAddr>,
) -> Result<ListOnlyResponse, DownloadError> {
    let options = AddTorrentOptions {
        list_only: true,
        initial_peers: Some(peers),
        ..AddTorrentOptions::default()
    };
    let asked = session.add_torrent(AddTorrent::from_url(magnet), Some(options));
    match tokio::time::timeout(STALL, asked).await {
        Ok(Ok(AddTorrentResponse::ListOnly(listed))) => Ok(listed),
        Ok(Ok(_)) => Err(failed("the torrent was not listed")),
        Ok(Err(error)) => Err(failed(error)),
        Err(_) => Err(failed(format!(
            "no peer gave its file list in {} seconds",
            STALL.as_secs()
        ))),
    }
}

/// Adds the torrent of the torrent file `torrent` to `session`.
async fn add(
    session: &Arc<Session>,
    torrent: Vec<u8>,
    options: AddTorrentOptions,
) -> Result<Arc<ManagedTorrent>, DownloadError> {
    let added = session
        .add_torrent(AddTorrent::from_bytes(torrent), Some(options))
        .await
        .map_err(failed)?;
    match added {
        AddTorrentResponse::Added(_, handle) | AddTorrentResponse::AlreadyManaged(_, handle) => {
            Ok(handle)
        }
        AddTorrentResponse::ListOnly(_) => Err(failed("the torrent was only listed")),
    }
}

/// Returns, for each file of `files`, its index in the file list of
/// `torrent`, or `None` when the torrent has no file with that path and
/// size.
///
/// A file is given as its path in the repo and its size. The index counts
/// the padding entries of the torrent, as the library does.
///
/// # Errors
///
/// Returns [`DownloadError::Torrent`] when `torrent` is not a torrent file.
fn indices(torrent: &[u8], files: &[(&str, u64)]) -> Result<Vec<Option<usize>>, DownloadError> {
    let meta = librqbit::torrent_from_bytes(torrent).map_err(failed)?;
    let info = meta.info.data.validate().map_err(failed)?;
    let listed: Vec<(String, u64, bool)> = info
        .iter_file_details()
        .map(|file| {
            (
                file.filename.to_vec().join("/"),
                file.len,
                file.attrs().padding,
            )
        })
        .collect();
    Ok(files
        .iter()
        .map(|(path, bytes)| {
            listed
                .iter()
                .position(|(name, len, padding)| !padding && name == path && len == bytes)
        })
        .collect())
}

/// Downloads `files` from the torrent of `magnet` into the folder
/// `staging`.
///
/// A file is given as its path in the repo and its size, and is found in
/// the file list of the torrent by both. It is written to `staging/PATH`.
/// Data that an earlier run left there is checked and continued. `upload`
/// says whether pieces are sent to other peers meanwhile. `on_progress` is
/// called about four times a second with the bytes that arrived and the
/// connected peers.
///
/// Returns, for each file of `files`, `None` when the torrent does not hold
/// it, and otherwise the bytes of it that are complete and checked against
/// the torrent. The second value is the torrent file that the peers gave.
/// The function ends when every file is complete, and also when no byte
/// arrived for [`STALL`]: the caller compares the bytes with the size of
/// the file. A torrent that delivers slowly is not ended.
///
/// # Errors
///
/// Returns [`DownloadError::Torrent`] when the session cannot start, no peer
/// gives the file list of the torrent, or the torrent fails.
pub(crate) fn fetch(
    magnet: &str,
    files: &[(&str, u64)],
    staging: &Path,
    upload: bool,
    mut on_progress: impl FnMut(Progress),
) -> Result<(Vec<Option<u64>>, Vec<u8>), DownloadError> {
    runtime()?.block_on(async {
        let session = session(staging, options(upload, false)).await?;
        let result = fetch_in(
            &session,
            magnet,
            files,
            staging,
            Vec::new(),
            &mut on_progress,
        )
        .await;
        session.stop().await;
        result
    })
}

/// Does the work of [`fetch`] in a session that is running.
async fn fetch_in(
    session: &Arc<Session>,
    magnet: &str,
    files: &[(&str, u64)],
    staging: &Path,
    peers: Vec<SocketAddr>,
    on_progress: &mut impl FnMut(Progress),
) -> Result<(Vec<Option<u64>>, Vec<u8>), DownloadError> {
    let listed = listed(session, magnet, peers).await?;
    let torrent = listed.torrent_bytes.to_vec();
    let found = indices(&torrent, files)?;
    let wanted: Vec<usize> = found.iter().flatten().copied().collect();
    if wanted.is_empty() {
        return Ok((found.iter().map(|_| None).collect(), torrent));
    }
    let options = AddTorrentOptions {
        only_files: Some(wanted),
        // The peers that were found while the file list was asked for.
        initial_peers: Some(listed.seen_peers),
        // With a folder given, the library writes `folder/PATH` and adds no
        // folder with the name of the torrent.
        output_folder: Some(staging.to_string_lossy().into_owned()),
        // Data of an earlier run is checked and continued.
        overwrite: true,
        ..AddTorrentOptions::default()
    };
    let handle = add(session, torrent.clone(), options).await?;
    let mut watch = Watch::new(STALL, Instant::now());
    // The checked bytes that were on disk when the torrent started.
    let mut on_disk = None;
    loop {
        let stats = handle.stats();
        if let Some(error) = stats.error {
            return Err(failed(error));
        }
        let stalled = match &stats.live {
            Some(live) => {
                // A piece counts as done only when it is complete, and a
                // piece of 16 MiB can take longer than the stall limit. The
                // bytes that arrived are therefore what is reported and
                // what the stall is measured with.
                let fetched = live.snapshot.fetched_bytes;
                let before = *on_disk.get_or_insert(stats.progress_bytes);
                let received = (before + fetched).min(stats.total_bytes);
                on_progress(Progress::Received(received.max(stats.progress_bytes)));
                on_progress(Progress::Peers(live.snapshot.peer_stats.live));
                watch.is_stalled(fetched, Instant::now())
            }
            // The data on disk is still being checked. That is not a stall
            // however long it takes.
            None => {
                watch = Watch::new(STALL, Instant::now());
                false
            }
        };
        if stats.finished || stalled {
            let done = |index: usize| stats.file_progress.get(index).copied().unwrap_or(0);
            return Ok((found.iter().map(|index| index.map(done)).collect(), torrent));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Writes the torrent file `torrent` to `file`.
///
/// The data goes to a second file first, so that `file` is never half
/// written. An error is ignored: without the file, peers are asked for the
/// file list again.
pub(crate) fn keep(file: &Path, torrent: &[u8]) {
    let _ = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| crate::write_atomic(file, torrent));
}

/// Writes the torrent file of `seed` into the location `root`, under the
/// lock of the location, when its record still holds the files of `seed`
/// as they were checked.
///
/// `update` may have replaced a file meanwhile and removed the torrent
/// file, which then must not come back. Nothing is written while another
/// command holds the lock: the next `seed` asks peers again.
fn keep_recorded(root: &Path, seed: &Seed, torrent: &[u8]) {
    let Ok(_lock) = installed::lock(root) else {
        return;
    };
    let Ok(record) = Installed::load(root) else {
        return;
    };
    let recorded = |file: &Transfer| {
        record.files().iter().any(|entry| {
            entry.bytes() == file.bytes()
                && entry.sha256() == file.sha256()
                && entry
                    .transfer(root)
                    .is_ok_and(|t| t.target() == file.target())
        })
    };
    if seed.files.iter().all(recorded) {
        keep(&seed.stored, torrent);
    }
}

/// A storage that reads the files of a torrent where they are on disk, and
/// writes nothing.
///
/// A file is known by its index in the file list of the torrent. A read of
/// a file that is not in `files` fails, and the check of the library then
/// counts its data as missing.
#[derive(Clone)]
struct InPlace {
    files: Arc<HashMap<usize, File>>,
}

impl StorageFactory for InPlace {
    type Storage = Self;

    fn create(&self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<Self> {
        Ok(self.clone())
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

impl TorrentStorage for InPlace {
    fn init(&mut self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> anyhow::Result<()> {
        Ok(())
    }

    fn pread_exact(&self, file_id: usize, offset: u64, buf: &mut [u8]) -> anyhow::Result<()> {
        let Some(file) = self.files.get(&file_id) else {
            anyhow::bail!("file {file_id} of the torrent is not on disk");
        };
        // A read at an offset needs no lock: it moves no position of the file.
        Ok(file.read_exact_at(buf, offset)?)
    }

    fn pwrite_all(&self, _: usize, _: u64, _: &[u8]) -> anyhow::Result<()> {
        anyhow::bail!("a seeded file is not written to")
    }

    fn remove_file(&self, _: usize, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn remove_directory_if_empty(&self, _: &Path) -> anyhow::Result<()> {
        Ok(())
    }

    fn ensure_file_length(&self, _: usize, _: u64) -> anyhow::Result<()> {
        Ok(())
    }

    fn take(&self) -> anyhow::Result<Box<dyn TorrentStorage>> {
        Ok(Box::new(self.clone()))
    }
}

/// One torrent to seed.
#[derive(Clone, Debug)]
pub struct Seed {
    stored: PathBuf,
    magnet: Option<String>,
    files: Vec<Transfer>,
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

    /// Returns a torrent file with the files `a/one.gguf` (5 bytes), a
    /// padding entry (3 bytes) and `two.bin` (4 bytes), in pieces of 4 bytes.
    fn torrent() -> Vec<u8> {
        let files = "l\
            d6:lengthi5e4:pathl1:a8:one.ggufee\
            d4:attr1:p6:lengthi3e4:pathl4:.pad1:3ee\
            d6:lengthi4e4:pathl7:two.bineee";
        // Three pieces, each with a SHA-1 of 20 bytes.
        let pieces = "x".repeat(60);
        format!("d4:infod5:files{files}4:name4:repo12:piece lengthi4e6:pieces60:{pieces}ee")
            .into_bytes()
    }

    #[test]
    fn a_file_is_found_by_its_path_and_size() {
        let torrent = torrent();
        let wanted = [
            ("a/one.gguf", 5),
            ("two.bin", 4),
            // Another size, another path, and the padding entry itself.
            ("two.bin", 9),
            ("one.gguf", 5),
            (".pad/3", 3),
        ];
        assert_eq!(
            indices(&torrent, &wanted).unwrap(),
            [Some(0), Some(2), None, None, None]
        );
        assert!(matches!(
            indices(b"not a torrent", &wanted),
            Err(DownloadError::Torrent { .. })
        ));
    }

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

    #[test]
    fn a_torrent_file_is_kept_only_for_the_files_that_the_record_still_holds() {
        let root = crate::fixtures::temp("keep-recorded");
        let file = Transfer::new("pub/model", "rev", "a.bin", 3, Some("aa"), &root).unwrap();
        let mut record = Installed::default();
        record
            .record("pub/model", "a.bin", std::slice::from_ref(&file))
            .unwrap();
        record.save(&root).unwrap();
        let stored = root.join("pub/model.torrent");
        let seed = Seed::new(stored.clone(), None, &[&file]);

        keep_recorded(&root, &seed, b"torrent");
        let kept = stored.exists();
        std::fs::remove_file(&stored).unwrap();
        // `update` replaced the file: the record has another SHA-256.
        let newer = Transfer::new("pub/model", "rev2", "a.bin", 3, Some("bb"), &root).unwrap();
        record.record("pub/model", "a.bin", &[newer]).unwrap();
        record.save(&root).unwrap();
        keep_recorded(&root, &seed, b"torrent");
        let stale = stored.exists();
        std::fs::remove_dir_all(&root).unwrap();

        assert!(kept);
        assert!(!stale);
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

    #[test]
    fn a_torrent_file_is_kept_whole_or_not_at_all() {
        let root = crate::fixtures::temp("keep");
        let _ = std::fs::remove_dir_all(&root);
        let file = root.join("pub/model-v1.5.torrent");
        keep(&file, b"first");
        keep(&file, b"second");
        assert_eq!(std::fs::read(&file).unwrap(), b"second");
        assert!(!root.join("pub/model-v1.5.torrent.part").exists());
        // A folder in the place of the file: nothing is written, nothing fails.
        let taken = root.join("pub/taken.torrent");
        std::fs::create_dir_all(&taken).unwrap();
        keep(&taken, b"third");
        assert!(taken.is_dir() && !root.join("pub/taken.torrent.part").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
