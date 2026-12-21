//! The `verify` command: checks downloaded files against their record.
//!
//! `download` and `update` write a record into the download location. It
//! holds the size and the SHA-256 of every file that they put there. This
//! command checks every file of the record. `download` already checks a
//! file when it fetches it. This command checks the files again at any
//! later time, for example after a copy to another disk.
//!
//! By default the command only reads. With `--repair` it can fetch failed
//! files again at their recorded revisions.

use std::io::{self, IsTerminal};
use std::path::Path;

use oracle_core::download::{self, Check, Transfer};
use oracle_core::hub::Token;
use oracle_core::installed::{self, Installed};
use oracle_core::{curl, hardware, update};

use super::{Result, command_for, failed_files, load_record, needs_login, obtain_token, refusal};
use crate::format::{file_size, gib, plural, with_causes};
use crate::paths;
use crate::progress::Meter;
use crate::style::{Style, paint};
use crate::terminal::confirm;

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Args {
    #[command(flatten)]
    location: paths::Location,

    /// Offer to fetch missing or damaged files at their recorded revisions
    #[arg(long)]
    repair: bool,

    /// Repair without asking for confirmation
    #[arg(long, requires = "repair")]
    yes: bool,

    /// Send your Hugging Face token, which gated repos need
    ///
    /// The token is taken from `HF_TOKEN` or from your Hugging Face login.
    /// If neither is set, you are asked for it.
    #[arg(long, requires = "repair")]
    with_hf_token: bool,
}

/// The number of files with each result.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    verified: usize,
    size_only: usize,
    failed: usize,
    unreadable: usize,
}

struct RecordedBuild<'a> {
    model: &'a str,
    build_file: &'a str,
    transfers: Vec<Transfer>,
}

struct Repair<'a> {
    model: &'a str,
    build_file: &'a str,
    transfer: &'a Transfer,
}

impl Repair<'_> {
    fn bytes_to_write(&self) -> u64 {
        let transfer = self.transfer;
        if transfer.sha256().is_some() {
            transfer.bytes() - transfer.partial_bytes()
        } else {
            // A stage from another transfer cannot be trusted by size alone.
            transfer.bytes()
        }
    }
}

/// Returns the builds of the record and the transfers of their files into
/// `root`.
///
/// # Errors
///
/// Returns an error when a file path of the record is not safe.
fn recorded<'a>(installed: &'a Installed, root: &Path) -> Result<Vec<RecordedBuild<'a>>> {
    installed
        .builds()
        .iter()
        .map(|build| {
            let transfers = build
                .iter()
                .map(|file| file.transfer(root))
                .collect::<std::result::Result<_, _>>()?;
            // invariant: `Installed::builds` returns no empty build.
            Ok(RecordedBuild {
                model: build[0].model(),
                build_file: build[0].build_file(),
                transfers,
            })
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

fn actionable(check: &Check) -> bool {
    matches!(
        check,
        Check::Missing | Check::WrongSize { .. } | Check::WrongHash { .. }
    )
}

/// Checks every file, collecting only repairable failures when asked.
fn check_files<'a>(
    builds: &'a [RecordedBuild<'_>],
    mut repairs: Option<&mut Vec<Repair<'a>>>,
) -> Tally {
    let total: usize = builds.iter().map(|build| build.transfers.len()).sum();
    let mut tally = Tally::default();
    let mut number = 0;
    for build in builds {
        outln!("{}", paint(Style::BOLD, build.model));
        for transfer in &build.transfers {
            number += 1;
            // The line is shown before the file is hashed, which takes time
            // for a large file.
            out!(
                "  {} {}  {}  ",
                paint(Style::DIM, format!("[{number}/{total}]")),
                transfer.path(),
                paint(Style::DIM, file_size(transfer.bytes()))
            );
            let check = match download::check(transfer) {
                Ok(check) => check,
                Err(error) => {
                    tally.failed += 1;
                    tally.unreadable += 1;
                    let text = format!("cannot be read: {}", with_causes(&error));
                    outln!("{}", paint(Style::RED, text));
                    continue;
                }
            };
            match check {
                Check::Verified => tally.verified += 1,
                Check::SizeOnly => tally.size_only += 1,
                Check::Missing | Check::WrongSize { .. } | Check::WrongHash { .. } => {
                    tally.failed += 1;
                    if let Some(repairs) = &mut repairs {
                        repairs.push(Repair {
                            model: build.model,
                            build_file: build.build_file,
                            transfer,
                        });
                    }
                }
            }
            let (style, text) = describe(&check, transfer);
            outln!("{}", paint(style, text));
        }
    }
    tally
}

fn unreadable_advice(unreadable: usize) -> String {
    if unreadable == 0 {
        String::new()
    } else {
        format!(
            " {} could not be read and cannot be repaired automatically. \
             Check the access or disk errors above, then run verify again.",
            plural(unreadable, "file")
        )
    }
}

fn repair(
    args: &Args,
    root: &Path,
    checked: &Installed,
    mut repairs: Vec<Repair<'_>>,
    mut unreadable: usize,
    files: usize,
) -> Result<()> {
    if repairs.is_empty() {
        return Err(unreadable_advice(unreadable).trim_start().into());
    }
    let total = repairs.len();
    let bytes = repairs.iter().map(|repair| repair.transfer.bytes()).sum();
    outln!(
        "\nTo repair: {}, {}.",
        plural(total, "file"),
        file_size(bytes)
    );
    for repair in &repairs {
        outln!(
            "  {}/{}  {}",
            repair.model,
            repair.transfer.path(),
            paint(Style::DIM, format!("at {}", repair.transfer.revision()))
        );
    }
    if !args.yes {
        if !io::stdin().is_terminal() {
            return Err("pass --yes to repair without a question".into());
        }
        if !confirm("Fetch these files and replace any damaged copies?", false)? {
            return Err(
                "Repair declined; nothing was changed. Verification failures remain.".into(),
            );
        }
    }

    let token = args.with_hf_token.then(obtain_token).transpose()?;
    let _lock = installed::lock(root)?;
    let mut installed = Installed::load(root)?;
    if &installed != checked {
        return Err(
            "the installation record changed while verify was waiting; run it again".into(),
        );
    }
    // A writer may have corrected some files without changing the record.
    // Do not fetch a file that now passes, or touch one that is unreadable.
    repairs.retain(|repair| match download::check(repair.transfer) {
        Ok(check) if actionable(&check) => true,
        Ok(_) => {
            outln!(
                "  {}/{}: now passes; left unchanged.",
                repair.model,
                repair.transfer.path()
            );
            false
        }
        Err(error) => {
            unreadable += 1;
            outln!(
                "  {}/{}: cannot be read: {}",
                repair.model,
                repair.transfer.path(),
                with_causes(&error)
            );
            false
        }
    });
    if repairs.is_empty() {
        if unreadable == 0 {
            return Ok(());
        }
        return Err(unreadable_advice(unreadable).trim_start().into());
    }

    let sizes: Vec<u64> = repairs
        .iter()
        .map(|repair| repair.transfer.bytes())
        .collect();
    let needed = update::space_needed(
        repairs
            .iter()
            .map(|repair| (repair.bytes_to_write(), repair.transfer.bytes_in_place())),
    );
    if let Some(problem) = refusal(
        root,
        &sizes,
        needed,
        hardware::free_disk(root),
        " Free space or move the installation to a suitable disk, then run verify --repair again.",
    ) {
        return Err(problem.into());
    }
    if repairs.iter().any(|repair| repair.bytes_to_write() > 0) {
        curl::check()?;
    }
    let (repaired, login) = execute(&repairs, token.as_ref(), root, &mut installed)?;
    let failed = repairs.len() - repaired + unreadable;
    outln!("\n{repaired} repaired, {failed} still failed.");
    if failed == 0 {
        Ok(())
    } else {
        let note = format!(
            "Existing copies were kept where fetching failed.{} ",
            unreadable_advice(unreadable)
        );
        Err(failed_files(failed, files, login && token.is_none(), &note))
    }
}

fn execute(
    repairs: &[Repair<'_>],
    token: Option<&Token>,
    root: &Path,
    installed: &mut Installed,
) -> Result<(usize, bool)> {
    let total = repairs.len();
    let mut meter = Meter::new(repairs.iter().map(|repair| repair.transfer.bytes()).sum());
    let (mut repaired, mut login) = (0, false);
    for (index, repair) in repairs.iter().enumerate() {
        let transfer = repair.transfer;
        let known = transfer.sha256().is_some();
        outln!(
            "  {} {}/{}  {}",
            paint(Style::DIM, format!("[{}/{total}]", index + 1)),
            repair.model,
            transfer.path(),
            paint(Style::DIM, file_size(transfer.bytes()))
        );
        let report = |progress| meter.report(progress);
        let result = if known {
            download::replace(transfer, token, report)
        } else {
            download::replace_fresh(transfer, token, report)
        };
        meter.finish(if result.is_ok() { transfer.bytes() } else { 0 });
        match result {
            Ok(()) => {
                if !known {
                    installed.record(
                        repair.model,
                        repair.build_file,
                        std::slice::from_ref(transfer),
                    )?;
                    installed.save(root)?;
                }
                repaired += 1;
                let text = if known {
                    "repaired, SHA-256 verified"
                } else {
                    "repaired, size checked and SHA-256 recorded"
                };
                outln!("  {}", paint(Style::GREEN, text));
            }
            Err(error) => {
                login |= needs_login(&error);
                outln!("  {} {}", paint(Style::RED, "failed:"), with_causes(&error));
            }
        }
    }
    Ok((repaired, login))
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error when the location is not known, the record or a file
/// cannot be read, or a file is missing or differs from the record.
pub(crate) fn run(args: &Args) -> Result<()> {
    let root = args.location.path()?;
    let Some(installed) = load_record(&root)? else {
        return Ok(());
    };
    let builds = recorded(&installed, &root)?;
    let label = |text: &str| paint(Style::DIM, format!("{text:<9} "));
    let files = installed.files().len();
    let bytes: u64 = builds
        .iter()
        .flat_map(|build| &build.transfers)
        .map(Transfer::bytes)
        .sum();
    outln!(
        "{}{}\n",
        label("Checking"),
        paint(
            Style::BOLD,
            format!(
                "{}, {}, {}",
                plural(builds.len(), "build"),
                plural(files, "file"),
                gib(bytes)
            )
        )
    );

    let mut repairs = Vec::new();
    let tally = check_files(&builds, args.repair.then_some(&mut repairs));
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
        outln!("{}", paint(Style::DIM, text));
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
    if tally.failed == 0 {
        return Ok(());
    }
    if args.repair {
        return repair(args, &root, &installed, repairs, tally.unreadable, files);
    }
    let advice = if tally.failed > tally.unreadable {
        format!(
            " Run `{}` to fetch missing or damaged files again.",
            command_for("verify --repair", &root)
        )
    } else {
        String::new()
    };
    Err(format!(
        "{} of {} failed the check.{advice}{}",
        tally.failed,
        plural(files, "file"),
        unreadable_advice(tally.unreadable)
    )
    .into())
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
            ..Args::default()
        };
        assert_eq!(args, expected);
        let repair: Args = parse("--repair --yes --with-hf-token").unwrap();
        assert!(repair.repair && repair.yes && repair.with_hf_token);
        assert!(parse::<Args>("--yes").is_err());
        assert!(parse::<Args>("--with-hf-token").is_err());
        assert!(parse::<Args>("--frobnicate").is_err());
    }

    #[test]
    fn every_file_of_the_record_is_checked() {
        let root = fixtures::temp("verify");
        let folder = root.join("pub/model");
        std::fs::create_dir_all(folder.join("weights")).unwrap();
        let transfer = |path: &str, bytes: u64, sha256: Option<&str>| {
            Transfer::new("pub/model", "rev", path, bytes, sha256, &root).unwrap()
        };

        // A location without a record has no build to check.
        assert!(
            recorded(&Installed::load(&root).unwrap(), &root)
                .unwrap()
                .is_empty()
        );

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
        let mut repairs = Vec::new();
        let missing = check_files(&builds, Some(&mut repairs));
        assert_eq!(repairs.len(), 3);
        repairs.clear();

        // One file is good, one has no recorded SHA-256, one is damaged.
        std::fs::write(folder.join("weights/a.safetensors"), b"abc").unwrap();
        std::fs::write(folder.join("config.json"), b"{}").unwrap();
        std::fs::write(folder.join("small.gguf"), b"abd").unwrap();
        let mixed = check_files(&builds, Some(&mut repairs));
        assert_eq!(repairs.len(), 1);
        assert_eq!(repairs[0].transfer.path(), "small.gguf");
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(builds.len(), 2);
        assert_eq!(builds[0].model, "pub/model");
        assert_eq!(
            missing,
            Tally {
                verified: 0,
                size_only: 0,
                failed: 3,
                unreadable: 0,
            }
        );
        assert_eq!(
            mixed,
            Tally {
                verified: 1,
                size_only: 1,
                failed: 1,
                unreadable: 0,
            }
        );
    }

    #[test]
    fn repair_leaves_the_old_file_until_a_replacement_passes() {
        let root = fixtures::temp("verify-repair");
        let folder = root.join("pub/model");
        std::fs::create_dir_all(&folder).unwrap();
        let good = Transfer::new("pub/model", "rev1", "good", 3, Some(ABC), &root).unwrap();
        let bad = Transfer::new("pub/model", "rev2", "bad", 3, Some(ABC), &root).unwrap();
        let empty = Transfer::new("pub/model", "rev3", "empty", 0, None, &root).unwrap();
        let mut installed = Installed::default();
        installed.record("pub/model", "main", &[good, bad]).unwrap();
        installed.record("pub/model", "metadata", &[empty]).unwrap();
        installed.save(&root).unwrap();

        std::fs::write(folder.join("good"), b"x").unwrap();
        std::fs::write(folder.join("good.part"), b"abc").unwrap();
        std::fs::write(folder.join("bad"), b"bad").unwrap();
        std::fs::write(folder.join("bad.part"), b"bad").unwrap();
        std::fs::write(folder.join("empty.part"), b"unrelated").unwrap();

        let mut args = Args {
            location: paths::Location {
                dir: Some(root.to_str().unwrap().to_owned()),
                disk: None,
            },
            ..Args::default()
        };
        assert!(run(&args).is_err());
        assert_eq!(std::fs::read(folder.join("good")).unwrap(), b"x");
        assert!(!root.join(".lock").exists());
        assert_eq!(Installed::load(&root).unwrap(), installed);

        // Both hashed stages are already complete and the third file is
        // empty, so nothing in this run depends on Hugging Face or curl.
        args.repair = true;
        args.yes = true;
        let error = run(&args).unwrap_err().to_string();
        assert!(error.contains("1 of 3 files failed"), "{error}");
        assert_eq!(std::fs::read(folder.join("good")).unwrap(), b"abc");
        assert_eq!(std::fs::read(folder.join("bad")).unwrap(), b"bad");
        assert!(std::fs::read(folder.join("empty")).unwrap().is_empty());
        assert_eq!(
            std::fs::read(folder.join("empty.part")).unwrap(),
            b"unrelated"
        );
        let repaired = Installed::load(&root).unwrap();
        let empty = repaired.file("pub/model", "empty").unwrap();
        assert_eq!(empty.build_file(), "metadata");
        let transfer = empty.transfer(&root).unwrap();
        assert_eq!(transfer.revision(), "rev3");
        assert_eq!(download::check(&transfer).unwrap(), Check::Verified);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn repair_refuses_a_plan_for_a_changed_installation_record() {
        let root = fixtures::temp("verify-stale-plan");
        let folder = root.join("pub/model");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("model"), b"bad").unwrap();
        std::fs::write(folder.join("model.part"), b"abc").unwrap();

        let transfer =
            |revision| Transfer::new("pub/model", revision, "model", 3, Some(ABC), &root).unwrap();
        let mut checked = Installed::default();
        checked
            .record("pub/model", "main", &[transfer("old")])
            .unwrap();
        let builds = recorded(&checked, &root).unwrap();
        let mut repairs = Vec::new();
        check_files(&builds, Some(&mut repairs));

        let mut current = checked.clone();
        current
            .record("pub/model", "main", &[transfer("new")])
            .unwrap();
        current.save(&root).unwrap();
        let args = Args {
            repair: true,
            yes: true,
            ..Args::default()
        };
        let error = repair(&args, &root, &checked, repairs, 0, 1)
            .unwrap_err()
            .to_string();
        assert!(error.contains("record changed"), "{error}");
        assert_eq!(std::fs::read(folder.join("model")).unwrap(), b"bad");
        assert_eq!(Installed::load(&root).unwrap(), current);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn unreadable_files_are_not_planned_for_repair() {
        let root = fixtures::temp("verify-unreadable");
        let target = root.join("pub/model/unreadable");
        std::fs::create_dir_all(&target).unwrap();
        let bytes = std::fs::metadata(&target).unwrap().len();
        let transfer =
            Transfer::new("pub/model", "rev", "unreadable", bytes, Some(ABC), &root).unwrap();
        let mut installed = Installed::default();
        installed.record("pub/model", "main", &[transfer]).unwrap();
        let builds = recorded(&installed, &root).unwrap();

        let mut repairs = Vec::new();
        let tally = check_files(&builds, Some(&mut repairs));
        assert!(repairs.is_empty());
        assert_eq!(tally.failed, 1);
        assert_eq!(tally.unreadable, 1);
        std::fs::remove_dir_all(&root).unwrap();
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
