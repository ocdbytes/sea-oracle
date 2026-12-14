//! The `update` command: fetches the files of downloaded builds that changed
//! on Hugging Face.
//!
//! `download` fetches every file at the commit that the catalogue records,
//! and writes a record of the files into the download location. This command
//! reads the record and asks Hugging Face for the files that each repo holds
//! now. It compares hashes and reports each build:
//!
//! - `up to date`: every file is the one on Hugging Face.
//! - `changed`: a file has another content, or the publisher added a file.
//! - `removed upstream`: a file is no longer in the repo. The local copy
//!   stays.
//! - `incomplete`: a file of the record is not on disk. `download` fetches
//!   it, and this command does not.
//! - `not reachable`: the files of the repo could not be listed.
//!
//! After the user confirms, each changed or new file is fetched, checked
//! against the hash that Hugging Face publishes, and only then put in place
//! of the old file. Nothing is updated without this command.

use std::cmp::Ordering;
use std::io::{self, IsTerminal};
use std::path::Path;

use oracle_core::Gib;
use oracle_core::catalogue::{Build, Catalogue};
use oracle_core::curl;
use oracle_core::download::{self, Transfer};
use oracle_core::fit;
use oracle_core::hardware::{self, Hardware};
use oracle_core::hub::Token;
use oracle_core::installed::{self, Installed};
use oracle_core::store::SavedList;
use oracle_core::update::{self, Change, Kind, Listing, Status, Unreachable};

use super::{Result, command_for, failed_files, load_record, needs_login, obtain_token, refusal};
use crate::format::{file_size, fit_status, gib, plural, with_causes};
use crate::paths;
use crate::progress::Meter;
use crate::style::{Painter, Style};
use crate::terminal::confirm;

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Args {
    #[command(flatten)]
    location: paths::Location,

    /// Send your Hugging Face token, which gated repos need
    ///
    /// The token is taken from `HF_TOKEN` or from your Hugging Face login.
    /// If neither is set, you are asked for it. It is sent only to fetch
    /// files.
    #[arg(long)]
    with_hf_token: bool,

    /// Show what changed and stop
    #[arg(long)]
    dry_run: bool,

    /// Do not ask before the files are replaced
    #[arg(long)]
    yes: bool,
}

/// The number of builds with each state.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    up_to_date: usize,
    changed: usize,
    incomplete: usize,
    removed: usize,
    unreachable: usize,
    /// The recorded files that are not on disk, over all builds.
    missing: usize,
}

impl Tally {
    /// Returns an error when a build could not be checked or a recorded
    /// file is not on disk.
    ///
    /// `update` does not repair either case, so the command fails for it
    /// after it has handled the builds that it could update.
    fn problems(&self, root: &Path) -> Result<()> {
        let mut problems = Vec::new();
        if self.unreachable > 0 {
            let builds = self.unreachable;
            problems.push(format!("{builds} of the builds could not be checked"));
        }
        if self.missing > 0 {
            problems.push(format!(
                "{} missing or cut short on disk: run `{}` to fetch {} again",
                plural(self.missing, "file"),
                command_for("download", root),
                if self.missing == 1 { "it" } else { "them" }
            ));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("; ").into())
        }
    }
}

/// The files to fetch for one changed build.
struct Plan {
    model: String,
    build_file: String,
    transfers: Vec<Transfer>,
}

/// Returns why the files of a repo could not be listed.
fn why(reason: Unreachable) -> String {
    match reason {
        // Measured: Hugging Face answers 401 for a repo that does not exist.
        Unreachable::Refused(status @ (401 | 403 | 404)) => format!(
            "Hugging Face does not show the repo (HTTP {status}); it was removed or made private"
        ),
        Unreachable::Refused(429) => "Hugging Face refused the request (HTTP 429); \
                                      this address sent too many requests, try again in 5 minutes"
            .to_owned(),
        Unreachable::Refused(status) => format!("Hugging Face answered HTTP {status}"),
        _ => "Hugging Face did not answer".to_owned(),
    }
}

/// Returns the lines that describe one build: its state, then one line for
/// each file that is not the same as on Hugging Face.
///
/// The files that are not on disk with their recorded size are counted and
/// not listed, because an interrupted download can leave many. `verify`
/// lists them. `root` is the location, which the advice names.
fn describe(changes: &[Change], listing: &Listing, root: &Path, paint: Painter) -> Vec<String> {
    let missing = changes
        .iter()
        .filter(|change| change.kind() == Kind::Missing)
        .count();
    let absent = format!(
        "{} of {} missing or cut short on disk; run `{}` to fetch {} again",
        missing,
        plural(changes.len(), "file"),
        command_for("download", root),
        if missing == 1 { "it" } else { "them" }
    );
    let head = |style: Style, state: &str, rest: String| {
        format!(
            "  {}{}",
            paint.paint(style, state),
            paint.paint(Style::DIM, rest)
        )
    };
    let mut lines = vec![match Status::of(changes) {
        Status::UpToDate => head(Style::GREEN, "up to date", String::new()),
        Status::RemovedUpstream => head(Style::YELLOW, "removed upstream", String::new()),
        Status::Incomplete => head(Style::YELLOW, "incomplete", format!(": {absent}")),
        Status::Changed => {
            let fetch: Vec<&Transfer> = changes.iter().filter_map(Change::transfer).collect();
            let bytes: u64 = fetch.iter().map(|transfer| transfer.bytes()).sum();
            let before: u64 = changes.iter().filter_map(Change::old_bytes).sum();
            let after: u64 = changes.iter().map(Change::bytes_after).sum();
            let size = match after.cmp(&before) {
                Ordering::Greater => format!("gets {} larger", file_size(after - before)),
                Ordering::Less => format!("gets {} smaller", file_size(before - after)),
                Ordering::Equal => "keeps its size".to_owned(),
            };
            let rest = format!(
                ": {} to fetch, {}; the build {size}; the repo last changed on {}",
                plural(fetch.len(), "file"),
                file_size(bytes),
                listing.modified()
            );
            head(Style::YELLOW, "changed", rest)
        }
    }];
    for change in changes {
        let size = |bytes: Option<u64>| file_size(bytes.unwrap_or(0));
        let text = match change.kind() {
            Kind::Changed => format!(
                "changed  {}  {}, was {}",
                change.path(),
                size(change.new_bytes()),
                size(change.old_bytes())
            ),
            Kind::New => format!("new      {}  {}", change.path(), size(change.new_bytes())),
            Kind::Removed => format!(
                "removed  {}  no longer in the repo, the local copy stays",
                change.path()
            ),
            _ => continue,
        };
        lines.push(format!("    {text}"));
    }
    if missing > 0 && Status::of(changes) == Status::Changed {
        lines.push(format!("    missing  {absent}"));
    }
    lines
}

/// Returns this machine and the memory to keep for the context.
///
/// The reserves and the context are those of the saved list, when `analyse`
/// made the list for this machine. Returns `None` when the memory of the
/// machine cannot be detected.
fn machine() -> Option<(Hardware, Gib)> {
    let detected = Hardware::detect();
    let hw = detected.clone().build().ok()?;
    let saved = paths::oracle_home(paths::env)
        .and_then(|home| SavedList::load(&paths::saved_list(&home)).ok());
    match saved {
        Some(list) if list.device().is_same_as(&hw) => {
            let device = list.device();
            let hw = detected
                .reserve(device.reserve())
                .gpu_reserve(device.gpu_reserve())
                .build()
                .ok()?;
            Some((hw, device.context()))
        }
        _ => Some((hw, fit::DEFAULT_CONTEXT)),
    }
}

/// Returns a warning when a build fits worse on the machine with `after`
/// bytes than it did with `before` bytes.
///
/// The memory rules of `analyse` are applied to both sizes. Returns `None`
/// when the fit is the same or better, and when the catalogue does not hold
/// the build.
fn fit_warning(
    catalogue: &Catalogue,
    (hw, context): &(Hardware, Gib),
    (model, build_file): (&str, &str),
    (before, after): (u64, u64),
) -> Option<String> {
    let model = catalogue.model(model)?;
    let build = model.build(build_file)?;
    let fit_with = |bytes: u64| {
        // The size of the lookup table of the new files is not known. It
        // is taken to be the one of the catalogue.
        let size = Gib::from_bytes(bytes as f64);
        let sized = Build::new(build.file(), build.format(), size, build.table());
        fit::fit_of(catalogue, hw, model, &sized, *context)
    };
    let (old, new) = (fit_with(before), fit_with(after));
    let text = |fit| fit_status(Some(fit)).1;
    (new > old).then(|| {
        format!(
            "With {} the build fits worse on this machine. Before: {}. After the update: {}.",
            gib(after),
            text(old),
            text(new)
        )
    })
}

/// Compares every build of `installed` with Hugging Face and prints the
/// state of each one.
///
/// Returns the files to fetch for the changed builds, and the number of
/// builds with each state.
///
/// # Errors
///
/// Returns an error when the catalogue cannot be loaded, a file cannot be
/// read, or a path that Hugging Face lists is not safe.
fn check(installed: &Installed, root: &Path, paint: Painter) -> Result<(Vec<Plan>, Tally)> {
    let builds = installed.builds();
    let mut repos: Vec<&str> = Vec::new();
    for build in &builds {
        // invariant: `Installed::builds` returns no empty build.
        if !repos.contains(&build[0].model()) {
            repos.push(build[0].model());
        }
    }
    let text = format!(
        "{} of {} on Hugging Face",
        plural(builds.len(), "build"),
        plural(repos.len(), "repo")
    );
    outln!(
        "{}{}\n",
        paint.paint(Style::DIM, "Checking  "),
        paint.paint(Style::BOLD, text)
    );
    let listings = update::listings(&repos);
    let catalogue = Catalogue::load()?;
    let machine = machine();

    let (mut plans, mut tally) = (Vec::new(), Tally::default());
    for build in &builds {
        // invariant: as above, a build has a first file.
        let (model, build_file) = (build[0].model(), build[0].build_file());
        outln!(
            "{}  {}",
            paint.paint(Style::BOLD, model),
            paint.paint(Style::DIM, build_file)
        );
        let listing = repos
            .iter()
            .position(|repo| *repo == model)
            .and_then(|index| listings.get(index));
        let listing = match listing {
            Some(Ok(listing)) => listing,
            other => {
                tally.unreachable += 1;
                let reason = other.map_or(Unreachable::NoAnswer, |listing| {
                    listing
                        .as_ref()
                        .err()
                        .copied()
                        .unwrap_or(Unreachable::NoAnswer)
                });
                let text = format!("not reachable: {}", why(reason));
                outln!("  {}", paint.paint(Style::RED, text));
                continue;
            }
        };
        let changes = update::compare(build, listing, root)?;
        for line in describe(&changes, listing, root, paint) {
            outln!("{line}");
        }
        tally.missing += changes
            .iter()
            .filter(|change| change.kind() == Kind::Missing)
            .count();
        match Status::of(&changes) {
            Status::UpToDate => tally.up_to_date += 1,
            Status::Incomplete => tally.incomplete += 1,
            Status::RemovedUpstream => tally.removed += 1,
            Status::Changed => {
                tally.changed += 1;
                let before: u64 = changes.iter().filter_map(Change::old_bytes).sum();
                let after: u64 = changes.iter().map(Change::bytes_after).sum();
                let warning = machine.as_ref().and_then(|machine| {
                    fit_warning(&catalogue, machine, (model, build_file), (before, after))
                });
                if let Some(warning) = warning {
                    outln!("    {}", paint.paint(Style::YELLOW, warning));
                }
                plans.push(Plan {
                    model: model.to_owned(),
                    build_file: build_file.to_owned(),
                    transfers: changes
                        .iter()
                        .filter_map(Change::transfer)
                        .cloned()
                        .collect(),
                });
            }
        }
    }
    Ok((plans, tally))
}

/// Fetches the files of `plans` into `root` one after the other.
///
/// A fetched file takes the place of the old one only when it has the hash
/// that Hugging Face publishes. It is then written to the record
/// `installed`, so an update that is interrupted leaves a record that is
/// right for every file. A file that fails is reported, and the update goes
/// on with the next file.
///
/// Returns the number of files that were fetched and that failed, and
/// whether Hugging Face refused one for want of a login.
///
/// # Errors
///
/// Returns an error when the record cannot be written.
fn execute(
    plans: &[Plan],
    token: Option<&Token>,
    root: &Path,
    installed: &mut Installed,
    paint: Painter,
) -> Result<(usize, usize, bool)> {
    let total: usize = plans.iter().map(|plan| plan.transfers.len()).sum();
    let bytes: u64 = plans
        .iter()
        .flat_map(|plan| &plan.transfers)
        .map(Transfer::bytes)
        .sum();
    let mut meter = Meter::new(bytes);
    let (mut number, mut fetched, mut failed, mut login) = (0, 0, 0, false);
    for plan in plans {
        outln!("{}", paint.paint(Style::BOLD, &plan.model));
        for transfer in &plan.transfers {
            number += 1;
            outln!(
                "  {} {}  {}",
                paint.paint(Style::DIM, format!("[{number}/{total}]")),
                transfer.path(),
                paint.paint(Style::DIM, file_size(transfer.bytes()))
            );
            let result =
                download::replace(transfer, token, |progress| meter.report(progress, paint));
            // A file that failed counts with 0 bytes.
            meter.finish(if result.is_ok() { transfer.bytes() } else { 0 });
            match result {
                Ok(()) => {
                    fetched += 1;
                    let text = if transfer.sha256().is_some() {
                        "done, SHA-256 verified"
                    } else {
                        "done, Git blob id verified"
                    };
                    outln!("  {}", paint.paint(Style::GREEN, text));
                    installed.record(
                        &plan.model,
                        &plan.build_file,
                        std::slice::from_ref(transfer),
                    )?;
                    installed.save(root)?;
                    // The torrent file of the repo describes the file that
                    // was replaced, so `seed` must ask for the torrent again.
                    if transfer.is_for_torrent() {
                        let _ = std::fs::remove_file(download::torrent_file(root, &plan.model)?);
                    }
                }
                Err(error) => {
                    failed += 1;
                    login |= needs_login(&error);
                    let reason = with_causes(&error);
                    outln!("  {} {reason}", paint.paint(Style::RED, "failed:"));
                }
            }
        }
    }
    Ok((fetched, failed, login))
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error when the location is not known, the record cannot be
/// read or written, a build could not be checked, the location has too
/// little free space or cannot hold a file of the size of a new file, the
/// token is refused or a file failed.
pub(crate) fn run(args: &Args, paint: Painter) -> Result<()> {
    let root = args.location.path()?;
    let Some(installed) = load_record(&root, paint)? else {
        return Ok(());
    };
    curl::check()?;
    let (plans, tally) = check(&installed, &root, paint)?;
    outln!(
        "\n{} changed, {} up to date, {} incomplete, {} removed upstream, {} not reachable.",
        tally.changed,
        tally.up_to_date,
        tally.incomplete,
        tally.removed,
        tally.unreachable
    );
    if plans.is_empty() {
        return tally.problems(&root);
    }

    let sizes: Vec<u64> = plans
        .iter()
        .flat_map(|plan| &plan.transfers)
        .map(Transfer::bytes)
        .collect();
    let (count, bytes) = (sizes.len(), sizes.iter().sum());
    outln!("To fetch: {}, {}.", plural(count, "file"), file_size(bytes));
    let needed = update::space_needed(
        plans
            .iter()
            .flat_map(|plan| &plan.transfers)
            .map(|transfer| (transfer.bytes(), transfer.bytes_in_place())),
    );
    let free = hardware::free_disk(&root);
    let refused = refusal(&root, &sizes, needed, free, "");
    if let (Some(text), false) = (&refused, args.dry_run) {
        return Err(text.clone().into());
    }
    if args.dry_run {
        outln!("Dry run: nothing was changed.");
        // A dry run ends as the real run would: with the refusal first.
        return refused.map_or_else(|| tally.problems(&root), |text| Err(text.into()));
    }
    if !args.yes {
        if !io::stdin().is_terminal() {
            return Err("pass --yes to update without a question".into());
        }
        if !confirm("Fetch these files and replace the old ones?", false)? {
            outln!("Nothing was changed.");
            return tally.problems(&root);
        }
    }
    let token = args
        .with_hf_token
        .then(|| obtain_token(paint))
        .transpose()?;
    // The record is read again under the lock: another command may have changed
    // it.
    let _lock = installed::lock(&root)?;
    let checked = installed;
    let mut installed = Installed::load(&root)?;
    // The plans come from the record that was checked. Another command may
    // have changed it while this one waited for its question or its token.
    if installed != checked {
        return Err(
            "the record of the location changed while this command waited; \
                    run it again to compare the files that are there now"
                .into(),
        );
    }
    let (fetched, failed, login) = execute(&plans, token.as_ref(), &root, &mut installed, paint)?;
    outln!("\n{fetched} fetched and checked, {failed} failed.");
    if failed > 0 {
        let note = "The old files of the failed lines are still in place. ";
        return Err(failed_files(failed, count, login && token.is_none(), note));
    }
    tally.problems(&root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::parse;
    use crate::fixtures;

    /// The Git blob id of `abc`.
    const ABC_BLOB: &str = "f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f";

    fn listing(files: &[&str]) -> Listing {
        let text = format!(
            "{{\"sha\":\"rev2\",\"lastModified\":\"2026-12-10T04:18:18.000Z\",\"siblings\":[{}]}}",
            files.join(",")
        );
        Listing::parse(&text).unwrap()
    }

    /// Returns the JSON of a file that Hugging Face stores with Git LFS.
    fn large(path: &str, bytes: u64, sha256: &str) -> String {
        format!(
            "{{\"rfilename\":\"{path}\",\"blobId\":\"b\",\"size\":{bytes},\
             \"lfs\":{{\"sha256\":\"{sha256}\"}}}}"
        )
    }

    /// Returns the JSON of a file without a published SHA-256.
    fn small(path: &str, bytes: u64, blob: &str) -> String {
        format!("{{\"rfilename\":\"{path}\",\"blobId\":\"{blob}\",\"size\":{bytes}}}")
    }

    #[test]
    fn parses_the_options() {
        let line = "--dir /mnt/models --with-hf-token --dry-run --yes";
        let args: Args = parse(line).unwrap();
        let expected = Args {
            location: paths::Location {
                dir: Some("/mnt/models".to_owned()),
                disk: None,
            },
            with_hf_token: true,
            dry_run: true,
            yes: true,
        };
        assert_eq!(args, expected);
        assert_eq!(parse::<Args>("").unwrap(), Args::default());
        assert!(parse::<Args>("--all").is_err());
    }

    #[test]
    fn each_state_of_a_build_has_its_lines() {
        let root = fixtures::temp("update-cli");
        std::fs::create_dir_all(root.join("pub/model")).unwrap();
        std::fs::write(root.join("pub/model/config.json"), b"abc").unwrap();
        // A file with a published SHA-256 is not read: it only has to be
        // there with its recorded size. `set_len` makes no data.
        for (file, bytes) in [("model.safetensors", 3 << 30), ("old.json", 2048)] {
            let file = std::fs::File::create(root.join("pub/model").join(file)).unwrap();
            file.set_len(bytes).unwrap();
        }
        let transfer = |path: &str, bytes: u64, sha256: Option<&str>| {
            Transfer::new("pub/model", "rev1", path, bytes, sha256, &root).unwrap()
        };
        let mut installed = Installed::default();
        let recorded = [
            transfer("model.safetensors", 3 << 30, Some("aa")),
            transfer("config.json", 3, None),
            transfer("old.json", 2048, Some("bb")),
        ];
        installed
            .record("pub/model", "whole repo", &recorded)
            .unwrap();
        let build = &installed.builds()[0];
        let paint = fixtures::plain();
        let lines = |files: &[&str]| {
            let listing = listing(files);
            let changes = update::compare(build, &listing, &root).unwrap();
            (
                Status::of(&changes),
                describe(&changes, &listing, &root, paint),
            )
        };

        let weights = large("model.safetensors", 3 << 30, "aa");
        let config = small("config.json", 3, ABC_BLOB);
        let old = large("old.json", 2048, "bb");
        let same = lines(&[&weights, &config, &old]);
        let removed = lines(&[&weights, &config]);
        let changed = lines(&[
            &large("model.safetensors", 4 << 30, "cc"),
            &config,
            &small("added.json", 1024, "b3"),
        ]);
        // Two files leave the disk, as after an interrupted download. They
        // are missing and not changed.
        std::fs::remove_file(root.join("pub/model/config.json")).unwrap();
        std::fs::remove_file(root.join("pub/model/model.safetensors")).unwrap();
        let incomplete = lines(&[&weights, &config, &old]);
        let both = lines(&[&weights, &config, &large("old.json", 4096, "ee")]);
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(same, (Status::UpToDate, vec!["  up to date".to_owned()]));
        assert_eq!(removed.0, Status::RemovedUpstream);
        assert_eq!(
            removed.1,
            [
                "  removed upstream",
                "    removed  old.json  no longer in the repo, the local copy stays"
            ]
        );
        assert_eq!(changed.0, Status::Changed);
        assert_eq!(
            changed.1,
            [
                "  changed: 2 files to fetch, 4.0 GiB; the build gets 1.0 GiB larger; \
                 the repo last changed on 2026-12-10",
                "    changed  model.safetensors  4.0 GiB, was 3.0 GiB",
                "    removed  old.json  no longer in the repo, the local copy stays",
                "    new      added.json  1 KiB",
            ]
        );
        assert_eq!(incomplete.0, Status::Incomplete);
        assert_eq!(
            incomplete.1,
            [format!(
                "  incomplete: 2 of 3 files missing or cut short on disk; \
                 run `sea-oracle download --dir {}` to fetch them again",
                root.display()
            )]
        );
        assert_eq!(both.0, Status::Changed);
        assert_eq!(
            both.1[1..],
            [
                "    changed  old.json  4 KiB, was 2 KiB",
                &format!(
                    "    missing  2 of 3 files missing or cut short on disk; \
                     run `sea-oracle download --dir {}` to fetch them again",
                    root.display()
                )
            ]
        );
    }

    #[test]
    fn the_command_fails_for_a_build_it_cannot_check_or_that_lacks_a_file() {
        let problems = |unreachable: usize, missing: usize| {
            let tally = Tally {
                unreachable,
                missing,
                ..Tally::default()
            };
            tally
                .problems(Path::new("/models"))
                .map_err(|error| error.to_string())
        };
        assert_eq!(problems(0, 0), Ok(()));
        assert_eq!(
            problems(0, 1).unwrap_err(),
            "1 file missing or cut short on disk: run `sea-oracle download --dir /models` to \
             fetch it again"
        );
        assert_eq!(
            problems(2, 5).unwrap_err(),
            "2 of the builds could not be checked; 5 files missing or cut short on disk: \
             run `sea-oracle download --dir /models` to fetch them again"
        );
    }

    #[test]
    fn a_reason_is_given_for_a_repo_that_cannot_be_listed() {
        assert!(why(Unreachable::Refused(401)).contains("removed or made private"));
        assert!(why(Unreachable::Refused(429)).contains("too many requests"));
        assert_eq!(
            why(Unreachable::Refused(500)),
            "Hugging Face answered HTTP 500"
        );
        assert_eq!(why(Unreachable::NoAnswer), "Hugging Face did not answer");
    }

    #[test]
    fn a_build_that_grows_out_of_memory_gets_a_warning() {
        let catalogue = fixtures::catalogue(
            "pub/model,f,dense,,high,1,stock,,\n",
            "pub/model,a.gguf,gguf,10,0,rev\n",
            "loader\n",
            "loader,*,gguf,*,yes,yes,\n",
        );
        let hw = Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(16.0))
            .build()
            .unwrap();
        let machine = (hw, Gib::new(2.0));
        let warning = |before: u64, after: u64| {
            let sizes = (before << 30, after << 30);
            fit_warning(&catalogue, &machine, ("pub/model", "a.gguf"), sizes)
        };
        // The card keeps 1.5 GiB, so 12.5 GiB are free for a build.
        assert_eq!(warning(10, 12), None);
        assert_eq!(warning(12, 10), None);
        assert_eq!(
            warning(10, 14).unwrap(),
            "With 14.0 GiB the build fits worse on this machine. Before: runs natively. \
             After the update: does not run."
        );
        // A build that the catalogue does not hold is not checked.
        let unknown = (10 << 30, 14 << 30);
        assert_eq!(
            fit_warning(&catalogue, &machine, ("pub/model", "b.gguf"), unknown),
            None
        );
    }
}
