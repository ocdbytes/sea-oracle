//! The `verify` command: checks downloaded files against their record.
//!
//! `download` and `update` write a record into the download location. It
//! holds the size and the SHA-256 of every file that they put there. This
//! command checks every file of the record. `download` already checks a
//! file when it fetches it. This command checks the files again at any
//! later time, for example after a copy to another disk.
//!
//! The command only reads. It does not change or remove a file.

use std::path::Path;

use oracle_core::download::{self, Check, Transfer};
use oracle_core::installed::{self, Installed};

use super::{Result, command_for, load_record};
use crate::format::{file_size, gib, plural, with_causes};
use crate::paths;
use crate::style::{Painter, Style};

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Args {
    #[command(flatten)]
    location: paths::Location,
}

/// The number of files with each result.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    verified: usize,
    size_only: usize,
    failed: usize,
}

/// Returns the builds of the record, each with its repo id and the
/// transfers of its files into `root`.
///
/// # Errors
///
/// Returns an error when a file path of the record is not safe.
pub(super) fn recorded(installed: &Installed, root: &Path) -> Result<Vec<(String, Vec<Transfer>)>> {
    installed
        .builds()
        .iter()
        .map(|build| {
            let transfers = build
                .iter()
                .map(|file| file.transfer(root))
                .collect::<std::result::Result<_, _>>()?;
            // invariant: `Installed::builds` returns no empty build.
            Ok((build[0].model().to_owned(), transfers))
        })
        .collect()
}

/// Returns the colour and the text for the result of one file.
fn describe(check: &Check, transfer: &Transfer) -> (Style, String) {
    match check {
        Check::Verified => (Style::GREEN, "verified".to_owned()),
        Check::SizeOnly => (Style::DIM, "size only".to_owned()),
        Check::Missing => (Style::RED, "missing".to_owned()),
        Check::WrongSize { found } => (
            Style::RED,
            format!("wrong size: {found} bytes, recorded {}", transfer.bytes()),
        ),
        Check::WrongHash { found } => (
            Style::RED,
            format!(
                "wrong SHA-256: {found}, recorded {}",
                transfer.sha256().unwrap_or_default()
            ),
        ),
    }
}

/// Checks every file of `builds` and prints one line per file.
///
/// # Errors
///
/// Returns an error when a file cannot be read.
fn check_files(builds: &[(String, Vec<Transfer>)], paint: Painter) -> Result<Tally> {
    let total: usize = builds.iter().map(|(_, transfers)| transfers.len()).sum();
    let mut tally = Tally::default();
    let mut number = 0;
    for (model, transfers) in builds {
        outln!("{}", paint.paint(Style::BOLD, model));
        for transfer in transfers {
            number += 1;
            // The line is shown before the file is hashed, which takes time
            // for a large file.
            out!(
                "  {} {}  {}  ",
                paint.paint(Style::DIM, format!("[{number}/{total}]")),
                transfer.path(),
                paint.paint(Style::DIM, file_size(transfer.bytes()))
            );
            let check = match download::check(transfer) {
                Ok(check) => check,
                Err(error) => {
                    tally.failed += 1;
                    let text = format!("cannot be read: {}", with_causes(&error));
                    outln!("{}", paint.paint(Style::RED, text));
                    continue;
                }
            };
            match check {
                Check::Verified => tally.verified += 1,
                Check::SizeOnly => tally.size_only += 1,
                _ => tally.failed += 1,
            }
            let (style, text) = describe(&check, transfer);
            outln!("{}", paint.paint(style, text));
        }
    }
    Ok(tally)
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error when the location is not known, the record or a file
/// cannot be read, or a file is missing or differs from the record.
pub(crate) fn run(args: &Args, paint: Painter) -> Result<()> {
    let root = args.location.path()?;
    let Some(installed) = load_record(&root, paint)? else {
        return Ok(());
    };
    let builds = recorded(&installed, &root)?;
    let label = |text: &str| paint.paint(Style::DIM, format!("{text:<9} "));
    let files: usize = builds.iter().map(|(_, transfers)| transfers.len()).sum();
    let bytes: u64 = builds
        .iter()
        .flat_map(|(_, transfers)| transfers)
        .map(Transfer::bytes)
        .sum();
    outln!(
        "{}{}\n",
        label("Checking"),
        paint.paint(
            Style::BOLD,
            format!(
                "{}, {}, {}",
                plural(builds.len(), "build"),
                plural(files, "file"),
                gib(bytes)
            )
        )
    );

    let tally = check_files(&builds, paint)?;
    outln!(
        "\n{} verified by SHA-256, {} checked by size only, {} failed.",
        tally.verified,
        tally.size_only,
        tally.failed
    );
    if tally.size_only > 0 {
        let text = format!(
            "Size only: the record has no SHA-256 for these files, because their download \
             did not finish. Run `{}` to add it.",
            command_for("download", &root)
        );
        outln!("{}", paint.paint(Style::DIM, text));
    }
    if tally.failed > 0 && installed::is_locked(&root) {
        // `download` would refuse the location now.
        return Err(format!(
            "{} of {} failed the check while another sea-oracle command writes to this \
             location. Run `{}` again when it ends.",
            tally.failed,
            plural(files, "file"),
            command_for("verify", &root)
        )
        .into());
    }
    if tally.failed > 0 {
        return Err(format!(
            "{} of {} failed the check. Delete a file with a wrong size or SHA-256, \
             then run `{}` to fetch what is missing.",
            tally.failed,
            plural(files, "file"),
            command_for("download", &root)
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::parse;
    use crate::fixtures;

    /// The SHA-256 of `abc`.
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn parses_the_options() {
        let args: Args = parse("--dir /mnt/models").unwrap();
        let expected = Args {
            location: paths::Location {
                dir: Some("/mnt/models".to_owned()),
                disk: None,
            },
        };
        assert_eq!(args, expected);
        assert!(parse::<Args>("--frobnicate").is_err());
    }

    #[test]
    fn every_file_of_the_record_is_checked() {
        let root = fixtures::temp("verify");
        let folder = root.join("pub/model");
        std::fs::create_dir_all(folder.join("weights")).unwrap();
        let paint = fixtures::plain();
        let transfer = |path: &str, bytes: u64, sha256: Option<&str>| {
            Transfer::new("pub/model", "rev", path, bytes, sha256, &root).unwrap()
        };

        // A location without a record has no build to check.
        let none = recorded(&Installed::load(&root).unwrap(), &root).unwrap();

        // Two builds of one repo are recorded. Nothing is on disk yet, so
        // the record has no SHA-256 for the file that Hugging Face
        // publishes none for.
        let mut installed = Installed::default();
        let whole = [
            transfer("weights/a.safetensors", 3, Some(ABC)),
            transfer("config.json", 2, None),
        ];
        installed.record("pub/model", "whole repo", &whole).unwrap();
        let small = [transfer("small.gguf", 3, Some(ABC))];
        installed.record("pub/model", "small.gguf", &small).unwrap();
        let builds = recorded(&installed, &root).unwrap();
        let missing = check_files(&builds, paint).unwrap();

        // One file is good, one has no recorded SHA-256, one is damaged.
        std::fs::write(folder.join("weights/a.safetensors"), b"abc").unwrap();
        std::fs::write(folder.join("config.json"), b"{}").unwrap();
        std::fs::write(folder.join("small.gguf"), b"abd").unwrap();
        let mixed = check_files(&builds, paint).unwrap();
        std::fs::remove_dir_all(&root).unwrap();

        assert!(none.is_empty());
        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].0, "pub/model");
        assert_eq!(
            missing,
            Tally {
                verified: 0,
                size_only: 0,
                failed: 3
            }
        );
        assert_eq!(
            mixed,
            Tally {
                verified: 1,
                size_only: 1,
                failed: 1
            }
        );
    }

    #[test]
    fn each_result_has_its_text() {
        let root = Path::new("/models");
        let transfer = Transfer::new("pub/model", "rev", "small.gguf", 3, Some(ABC), root).unwrap();
        let text = |check: Check| describe(&check, &transfer).1;
        assert_eq!(text(Check::Verified), "verified");
        assert_eq!(text(Check::SizeOnly), "size only");
        assert_eq!(text(Check::Missing), "missing");
        assert_eq!(
            text(Check::WrongSize { found: 9 }),
            "wrong size: 9 bytes, recorded 3"
        );
        assert!(
            text(Check::WrongHash {
                found: "00".to_owned()
            })
            .starts_with("wrong SHA-256: 00, recorded ba7816bf")
        );
    }
}
