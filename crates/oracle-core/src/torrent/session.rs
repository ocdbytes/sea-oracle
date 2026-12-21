//! The session of the BitTorrent client, and the file list of a torrent.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListOnlyResponse,
    ListenerOptions, ManagedTorrent, Session, SessionOptions,
};

use crate::download::DownloadError;
use crate::torrent::STALL;

/// Turns an error of the library into a [`DownloadError::Torrent`]. The
/// text can hold what a peer sent, so its control characters are replaced.
pub(super) fn failed(error: impl std::fmt::Display) -> DownloadError {
    DownloadError::Torrent {
        reason: format!("{error:#}").replace(char::is_control, " "),
    }
}

/// Builds the runtime that one session runs on.
///
/// The library checks files with blocking calls that need a runtime with
/// several threads.
pub(super) fn runtime() -> Result<tokio::runtime::Runtime, DownloadError> {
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
pub(super) fn options(upload: bool, listen: bool) -> SessionOptions {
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
pub(super) async fn session(
    folder: &Path,
    options: SessionOptions,
) -> Result<Arc<Session>, DownloadError> {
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
pub(super) async fn listed(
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
pub(super) async fn add(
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
pub(super) fn indices(
    torrent: &[u8],
    files: &[(&str, u64)],
) -> Result<Vec<Option<usize>>, DownloadError> {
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
}
