//! Downloading files of a torrent into a staging folder.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use librqbit::{AddTorrentOptions, Session};

use crate::Watch;
use crate::download::{DownloadError, Progress};
use crate::torrent::session::{add, failed, indices, listed, options, runtime, session};
use crate::torrent::{POLL, STALL};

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
pub(super) async fn fetch_in(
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
