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
use std::time::Duration;

use oracle_core::catalogue::Catalogue;
use oracle_core::download::{self, Transfer};
use oracle_core::installed::Installed;
use oracle_core::mirror::{self, Mirror};
use oracle_core::torrent::{self, Seed, Seeding};

use super::download::{file_size, gib};
use super::verify::NO_RECORD;
use super::{Result, live, plural};
use crate::paths;
use crate::style::{Painter, Style};

#[derive(Debug, Default, PartialEq, clap::Args)]
pub struct Args {
    #[command(flatten)]
    location: paths::Location,

    /// Stop after this many minutes [default: run until Ctrl-C]
    #[arg(long, value_name = "N")]
    minutes: Option<u64>,

    /// Print lines, and show no screen while the files are seeded
    #[arg(long)]
    plain: bool,
}

/// Formats the state of the seeding session as one line.
fn status(state: Seeding) -> String {
    format!(
        "  seeding {}, {}, {} uploaded",
        plural(state.seeded, "torrent"),
        plural(state.peers as usize, "peer"),
        file_size(state.uploaded)
    )
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error when the location is not known, the record cannot be
/// read, a file to seed cannot be opened, or the torrent client cannot
/// start.
pub fn run(args: &Args, paint: Painter) -> Result<()> {
    let root = args.location.path()?;
    let installed = Installed::load(&root)?;
    let dim = |text: String| paint.paint(Style::DIM, text);
    outln!(
        "{}{}",
        dim("Location  ".to_owned()),
        paths::display(&root, paths::env)
    );
    if installed.files().is_empty() {
        outln!("{NO_RECORD}");
        return Ok(());
    }
    let catalogue = Catalogue::load()?;

    // The large files on disk of each recorded repo that allows a torrent.
    // A repo has one torrent, so the files of its builds are put together.
    let mut builds: Vec<(&str, Vec<Transfer>)> = Vec::new();
    let mut skipped = 0;
    for files in installed.builds() {
        let Some(&first) = files.first() else {
            continue;
        };
        let allowed = catalogue
            .model(first.model())
            .is_some_and(|model| model.allows_torrent());
        if !allowed {
            skipped += 1;
            continue;
        }
        let mut on_disk = Vec::new();
        for file in &files {
            let transfer = file.transfer(&root)?;
            if transfer.is_for_torrent() && transfer.is_present() {
                on_disk.push(transfer);
            }
        }
        match builds.iter_mut().find(|(repo, _)| *repo == first.model()) {
            Some((_, files)) => files.extend(on_disk),
            None if !on_disk.is_empty() => builds.push((first.model(), on_disk)),
            None => {}
        }
    }
    if skipped > 0 {
        let text = format!(
            "{} not seeded: the repo is gated, or its licence is not Apache-2.0 or MIT.",
            plural(skipped, "build")
        );
        outln!("{}", dim(text));
    }

    // The index is asked only for the repos without a torrent file in the
    // location.
    let mut stored = Vec::new();
    for (repo, _) in &builds {
        stored.push(download::torrent_file(&root, repo)?);
    }
    let asked: Vec<&str> = builds
        .iter()
        .zip(&stored)
        .filter(|(_, stored)| !stored.exists())
        .map(|((repo, _), _)| *repo)
        .collect();
    // On a terminal, a screen shows the state until the command stops.
    let screen = if args.plain {
        None
    } else {
        let info = vec![format!("Location  {}", paths::display(&root, paths::env))];
        live::start("sea-oracle seed", info, "", paint)
    };
    if !asked.is_empty() {
        live::stage(vec![format!(
            "Asking the torrent index about {}",
            plural(asked.len(), "repo")
        )]);
    }
    let found = mirror::lookup(&asked);
    let mut seeds = Vec::new();
    for ((repo, transfers), stored) in builds.iter().zip(stored) {
        let magnet = mirror::best(&found, repo).map(Mirror::magnet);
        let source = match (stored.exists(), magnet) {
            (true, _) => "torrent file of the location",
            (false, Some(_)) => "torrent of the index",
            (false, None) => {
                outln!(
                    "  {}  {}",
                    repo,
                    dim("the index gave no torrent of this repo".to_owned())
                );
                continue;
            }
        };
        let wanted: Vec<&Transfer> = transfers.iter().collect();
        let bytes: u64 = transfers.iter().map(Transfer::bytes).sum();
        outln!(
            "  {}  {}",
            paint.paint(Style::BOLD, repo),
            dim(format!(
                "{}, {}, {source}",
                plural(transfers.len(), "file"),
                gib(bytes)
            ))
        );
        seeds.push(Seed::new(stored, magnet, &wanted));
    }
    if seeds.is_empty() {
        outln!("No downloaded build can be seeded.");
        return Ok(());
    }

    let until = match args.minutes {
        Some(minutes) => format!("for {}", plural(minutes as usize, "minute")),
        None => "until Ctrl-C".to_owned(),
    };
    let who = if asked.is_empty() {
        "Peers and trackers"
    } else {
        "Peers, trackers and the torrent index"
    };
    let text = format!(
        "Checking the files against their torrents, then seeding {until}. {who} see your \
         address."
    );
    outln!("\n{}", dim(text));
    let limit = args
        .minutes
        .map(|minutes| Duration::from_secs(minutes * 60));
    let terminal = std::io::stdout().is_terminal();
    live::stage(vec!["Checking the files against their torrents".to_owned()]);
    let mut drawn = 0usize;
    let last = torrent::seed(&seeds, limit, |state| {
        // An open screen shows the state. Without one, the line is redrawn
        // in place on a terminal, and printed once at the end otherwise.
        let shown = live::stage(vec![
            format!("Seeding {}", plural(state.seeded, "torrent")),
            format!("{} connected", plural(state.peers as usize, "peer")),
            format!("{} uploaded", file_size(state.uploaded)),
        ]);
        if terminal && !shown {
            let line = status(state);
            out!(
                "\r{line}{:pad$}",
                "",
                pad = drawn.saturating_sub(line.len())
            );
            drawn = line.len();
        }
    })?;
    drop(screen);
    // The line that was redrawn in place is ended. Without such a line, the
    // last state is printed as a line of its own.
    if drawn > 0 {
        outln!();
    } else {
        outln!("{}", status(last));
    }
    if last.unlisted > 0 {
        let text = format!(
            "{} not seeded: the location has no torrent file of it, and no peer gave its \
             file list in {} seconds.",
            plural(last.unlisted, "torrent"),
            torrent::STALL.as_secs()
        );
        outln!("{}", paint.paint(Style::YELLOW, text));
    }
    if last.rejected > 0 {
        let text = format!(
            "{} not seeded: the files on disk are not the files of the torrent.",
            plural(last.rejected, "torrent")
        );
        outln!("{}", paint.paint(Style::YELLOW, text));
    }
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
        let mut state = Seeding::default();
        assert_eq!(
            status(state),
            "  seeding 0 torrents, 0 peers, 0 KiB uploaded"
        );
        state.seeded = 1;
        state.peers = 3;
        state.uploaded = 5 * 1024 * 1024;
        assert_eq!(
            status(state),
            "  seeding 1 torrent, 3 peers, 5.0 MiB uploaded"
        );
    }
}
