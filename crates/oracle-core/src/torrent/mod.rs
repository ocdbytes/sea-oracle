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
//! - [`seed()`] uploads files that are already on disk, until it is stopped.
//!   It reads them where they are, through the storage `InPlace`, and
//!   writes nothing to them. A timed session uploads only after preparation.
//! - `keep` writes the file list of a torrent to a torrent file, which
//!   [`seed()`] reads in place of an answer from peers.
//!
//! The session writes no state outside the folder it is given: the saved
//! state of the session and of the DHT is turned off.

mod fetch;
mod keep;
mod seed;
mod session;
mod storage;

use std::time::Duration;

pub(crate) use fetch::fetch;
pub(crate) use keep::keep;
pub use seed::{
    Seed, SeedFile, SeedPeer, SeedPhase, SeedTorrent, Seeding, seed, seed_with_details,
};

/// How long a torrent may deliver no byte before the download of its files
/// gives up. Peers get the same time to give the file list of a torrent.
pub const STALL: Duration = Duration::from_secs(30);

/// The time between two looks at the state of a torrent.
const POLL: Duration = Duration::from_millis(250);
