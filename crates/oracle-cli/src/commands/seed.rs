//! The `seed` command: uploads downloaded builds to other peers.
//!
//! `download` takes a large file from a torrent when the torrent index lists
//! one. This command gives back: it uploads the files of the download
//! location that such a torrent holds, until it is stopped.
//!
//! It reads the record of the location. The torrent of a repo is read from
//! the torrent file that `download` or an earlier run put into the location.
//! Only for a repo without that file, the index is asked for a magnet link
//! and peers are asked for the file list. A file is seeded when the torrent
//! of its repo holds it and the file passes the piece check of the torrent.
//! The files are read where they are and are not changed. A repo is seeded
//! only when its licence is Apache-2.0 or MIT and it is not gated.

use std::io::IsTerminal;
use std::path::Path;
use std::time::Duration;

use oracle_core::catalogue::Catalogue;
use oracle_core::download::{self, Transfer};
use oracle_core::installed::Seedable;
use oracle_core::mirror::{self, Mirror};
use oracle_core::torrent::{self, Seed, Seeding};

use super::{Result, command_for, load_record};
use crate::format::{clip, file_size, gib, plural};
use crate::live;
use crate::paths;
use crate::style::{Style, paint};

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Args {
    #[command(flatten)]
    location: paths::Location,

    /// Seed for this many minutes after preparation [default: run until Ctrl-C]
    #[arg(long, value_name = "N")]
    minutes: Option<u64>,

    /// Print lines, and show no screen while the files are seeded
    #[arg(long)]
    plain: bool,
}

/// Formats the state of a seeding session as one line: the torrents that
/// are seeded, the connected peers and the bytes uploaded.
fn status(seeded: usize, peers: u32, uploaded: u64) -> String {
    format!(
        "  seeding {}, {}, {} uploaded",
        plural(seeded, "torrent"),
        plural(peers as usize, "peer"),
        file_size(uploaded)
    )
}

/// Prints why builds of the record are not seeded, and returns the seeds of
/// the other repos with the repos that the torrent index was asked about.
///
/// The index is asked only for the repos without a torrent file in the
/// location.
fn seeds_of<'a>(found: &'a Seedable, root: &Path, dashboard: bool) -> Result<Discovery<'a>> {
    let dim = |text: String| paint(Style::DIM, text);
    if found.refused() > 0 {
        let text = format!(
            "{} not seeded: the repo is gated, or its licence is not Apache-2.0 or MIT.",
            plural(found.refused(), "build")
        );
        outln!("{}", dim(text));
    }
    if found.unknown() > 0 {
        let text = format!(
            "{} not seeded: the catalogue of this version does not hold the repo.",
            plural(found.unknown(), "build")
        );
        outln!("{}", dim(text));
    }
    if found.small() > 0 {
        let text = format!(
            "{} not seeded: none of its files has 32 MiB or more and a SHA-256, which a \
             torrent needs.",
            plural(found.small(), "build")
        );
        outln!("{}", dim(text));
    }
    if found.absent() > 0 {
        let text = format!(
            "{} not seeded: no file of 32 MiB or more with a SHA-256 is on disk. \
             `{}` lists the files that are missing.",
            plural(found.absent(), "build"),
            command_for("verify", root)
        );
        outln!("{}", dim(text));
    }
    let mut stored = Vec::new();
    for (repo, _) in found.repos() {
        stored.push(download::torrent_file(root, repo)?);
    }
    let asked: Vec<&str> = found
        .repos()
        .iter()
        .zip(&stored)
        .filter(|(_, stored)| !stored.exists())
        .map(|((repo, _), _)| repo.as_str())
        .collect();
    if !asked.is_empty() {
        // Said before the index is asked, as `download` does.
        let text = format!(
            "Asking the torrent index about {}. The index sees your address.",
            plural(asked.len(), "repo")
        );
        outln!("{}", dim(text));
    }
    let listed = mirror::lookup(&asked);
    let mut discovery = Discovery {
        seeds: Vec::new(),
        names: Vec::new(),
        asked: asked.len(),
    };
    for ((repo, transfers), stored) in found.repos().iter().zip(stored) {
        let magnet = listed
            .as_deref()
            .and_then(|listed| mirror::best(listed, repo))
            .map(Mirror::magnet);
        let source = match (stored.exists(), magnet) {
            (true, _) => "torrent file of the location",
            (false, Some(_)) => "torrent of the index",
            (false, None) => {
                let why = if listed.is_some() {
                    "the index gave no torrent of this repo"
                } else {
                    "the torrent index could not be asked"
                };
                outln!("  {}  {}", repo, dim(why.to_owned()));
                continue;
            }
        };
        let wanted: Vec<&Transfer> = transfers.iter().collect();
        let bytes: u64 = transfers.iter().map(Transfer::bytes).sum();
        outln!(
            "  {}  {}",
            paint(Style::BOLD, repo),
            dim(format!(
                "{}, {}, {source}",
                plural(transfers.len(), "file"),
                gib(bytes)
            ))
        );
        if dashboard {
            discovery.names.push(repo);
        }
        discovery.seeds.push(Seed::new(stored, magnet, &wanted));
    }
    Ok(discovery)
}

struct Discovery<'a> {
    seeds: Vec<Seed>,
    names: Vec<&'a str>,
    asked: usize,
}

/// Prints the last state of a seeding session, and the torrents that were
/// not seeded. `drawn` is true when a status line was redrawn in place.
fn report(last: Seeding, drawn: bool, root: &Path) {
    if drawn {
        outln!();
    } else {
        outln!("{}", status(last.seeded(), last.peers(), last.uploaded()));
    }
    if last.unlisted() > 0 {
        let text = format!(
            "{} not seeded: the location has no torrent file of it, and no peer gave its \
             file list in {} seconds.",
            plural(last.unlisted(), "torrent"),
            torrent::STALL.as_secs()
        );
        outln!("{}", paint(Style::YELLOW, text));
    }
    if last.rejected() > 0 {
        let text = format!(
            "{} not seeded: a file on disk failed the check of the torrent, and a torrent is \
             seeded only when all of its files on disk pass. `{}` checks the files against \
             the record.",
            plural(last.rejected(), "torrent"),
            command_for("verify", root)
        );
        outln!("{}", paint(Style::YELLOW, text));
    }
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error when the location is not known, the record cannot be
/// read, a file to seed cannot be opened, or the torrent client cannot
/// start.
pub(crate) fn run(args: &Args) -> Result<()> {
    let root = args.location.path()?;
    let Some(installed) = load_record(&root)? else {
        return Ok(());
    };
    let found = installed.seedable(&Catalogue::load()?, &root)?;
    let dashboard = !args.plain && crate::interactive();
    // Discovery prints the address disclosure before making the request.
    let Discovery {
        seeds,
        names,
        asked,
    } = seeds_of(&found, &root, dashboard)?;
    if seeds.is_empty() {
        outln!("No downloaded build can be seeded.");
        return Ok(());
    }

    let until = match args.minutes {
        Some(minutes) => format!("for {}", plural(minutes as usize, "minute")),
        None => "until Ctrl-C".to_owned(),
    };
    let who = if asked == 0 {
        "Peers and trackers"
    } else {
        "Peers, trackers and the torrent index"
    };
    let text = format!(
        "Checking the files against their torrents, then seeding {until}. {who} see your \
         address."
    );
    outln!("\n{}", paint(Style::DIM, text));
    let screen = if dashboard {
        let info = vec![format!("Location  {}", paths::display(&root))];
        live::start_seed(info, names, crate::terminal::interrupt_foreground)
    } else {
        None
    };
    let limit = args
        .minutes
        .map(|minutes| Duration::from_secs(minutes.saturating_mul(60)));
    let terminal = std::io::stdout().is_terminal();
    let mut drawn = 0usize;
    let active = || screen.is_some() && live::seed_active();
    let on_status = |state: Seeding| {
        // An open screen uses detailed samples. Otherwise redraw the plain
        // line on a terminal, or print it once at the end when redirected.
        if terminal && state.seeded() > 0 && !active() {
            // A line wider than the window would wrap, and each redraw would
            // add a row.
            let width = crossterm::terminal::size().map_or(80, |(columns, _)| usize::from(columns));
            let line = clip(
                &status(state.seeded(), state.peers(), state.uploaded()),
                width.saturating_sub(1),
            );
            let length = line.chars().count();
            out!("\r{line}{:pad$}", "", pad = drawn.saturating_sub(length));
            drawn = length;
        }
    };
    let last =
        torrent::seed_with_details(&root, &seeds, limit, on_status, active, live::seed_status)?;
    drop(screen);
    if last.interrupted() && last.seeded() == 0 {
        return Err(crate::terminal::Interrupted.into());
    }
    report(last, drawn > 0, &root);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::parse;

    #[test]
    fn parses_the_options() {
        let args: Args = parse("--dir /mnt/models --minutes 5 --plain").unwrap();
        let expected = Args {
            location: paths::Location {
                dir: Some("/mnt/models".to_owned()),
                disk: None,
            },
            minutes: Some(5),
            plain: true,
        };
        assert_eq!(args, expected);
        assert_eq!(parse::<Args>("").unwrap(), Args::default());
        assert!(parse::<Args>("--minutes soon").is_err());
    }

    #[test]
    fn the_status_line_counts_torrents_peers_and_bytes() {
        assert_eq!(
            status(0, 0, 0),
            "  seeding 0 torrents, 0 peers, 0 KiB uploaded"
        );
        assert_eq!(
            status(1, 3, 5 * 1024 * 1024),
            "  seeding 1 torrent, 3 peers, 5.0 MiB uploaded"
        );
    }
}
