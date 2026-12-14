//! The `download` command: fetches model builds from Hugging Face.
//!
//! The command works from the list that `analyse` saved. With `--essential`,
//! `--supported` or `--all` it downloads that set. Without one of them it
//! opens the screen of [`screen`], where the user picks the builds and the
//! download location. The screen shows the likes and the credibility of a
//! model, so the current numbers are read from Hugging Face before it opens.
//!
//! Files go to `LOCATION/publisher/model/path`. A file that is already
//! there with the right size is skipped, and a partial file is continued,
//! so a download that was interrupted can be run again. The command writes
//! a record of the files into the location, which `verify` and `update`
//! read.

pub(super) mod screen;

use std::io::{self, IsTerminal};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use oracle_core::Gib;
use oracle_core::catalogue::Catalogue;
use oracle_core::curl;
use oracle_core::download::{self, Outcome, Progress, Transfer};
use oracle_core::hardware::{self, Hardware};
use oracle_core::hub::{self, Token};
use oracle_core::installed::{self, Installed};
use oracle_core::mirror::{self, Mirror};
use oracle_core::popularity;
use oracle_core::select::{self, Candidate, Preset, UseCase};
use oracle_core::store::{Device, SavedList, StoreError};

use super::{
    Result, failed_files, needs_login, not_a_folder, obstacle_text, obtain_token, refusal,
};
use crate::format::{file_size, gib, plural, with_causes};
use crate::progress::Meter;
use crate::style::{Painter, Style};
use crate::terminal::{Interrupted, confirm};
use crate::{live, paths};

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Args {
    /// The essential models of the saved list
    #[arg(long, group = "preset")]
    essential: bool,

    /// Every model of the saved list
    #[arg(long, group = "preset")]
    supported: bool,

    /// Every model of the catalogue, also those that do not run
    #[arg(long, group = "preset")]
    all: bool,

    /// Models for: all, security or coding
    #[arg(long, value_name = "WHAT", default_value = "all")]
    usecase: UseCase,

    #[command(flatten)]
    location: paths::Location,

    /// Send your Hugging Face token, which gated repos need
    ///
    /// The token is taken from `HF_TOKEN` or from your Hugging Face login.
    /// If neither is set, you are asked for it.
    #[arg(long)]
    with_hf_token: bool,

    /// Download also when the saved list was made for another device
    #[arg(long)]
    any_device: bool,

    /// Show what would be downloaded and stop
    #[arg(long)]
    dry_run: bool,

    /// Do not ask before the download starts
    #[arg(long)]
    yes: bool,

    /// Fetch every file from Hugging Face, and use no torrent
    ///
    /// Without this option, a large file is fetched by BitTorrent first when
    /// the torrent index lists a torrent of its repo that holds it.
    #[arg(long)]
    no_torrent: bool,

    /// Do not upload to other peers while a torrent downloads
    #[arg(long)]
    no_seed: bool,

    /// Print lines, and show no screen while the files are fetched
    ///
    /// Without this option, a download on a terminal shows a screen with the
    /// progress and the lines of the command.
    #[arg(long)]
    plain: bool,
}

impl Args {
    /// Returns the preset that the options name, or `None` without one.
    fn preset(&self) -> Option<Preset> {
        if self.essential {
            Some(Preset::Essential)
        } else if self.supported {
            Some(Preset::Supported)
        } else if self.all {
            Some(Preset::All)
        } else {
            None
        }
    }
}

/// Describes the device of a saved list, with a note when options set its
/// memory.
fn device_summary(device: &Device) -> String {
    let note = if device.was_detected() {
        ""
    } else {
        " (memory set by options)"
    };
    format!("{}{note}", device.summary())
}

/// Returns the text that names both devices when the saved list was made
/// for another device than `here`, or `None` when it was made for `here`.
fn device_mismatch(device: &Device, here: &Hardware) -> Option<String> {
    if device.is_same_as(here) {
        return None;
    }
    let current = Device::new(here, device.context(), true);
    Some(format!(
        "  the list is for: {}\n  this device is:  {}",
        device_summary(device),
        current.summary()
    ))
}

/// One build to download, with the transfers of its files.
struct Job<'a> {
    candidate: Candidate<'a>,
    transfers: Vec<Transfer>,
    /// The torrent of the repo of the build, when the index lists one with
    /// a seeder. Its file list is known only when the download starts.
    mirror: Option<Mirror>,
    /// False with `--no-torrent`: no torrent delivers the files.
    torrent: bool,
}

impl Job<'_> {
    /// Returns the size of the files of the build, as the record has them
    /// after an update, and as the catalogue has them otherwise.
    fn bytes(&self) -> u64 {
        self.transfers.iter().map(Transfer::bytes).sum()
    }

    /// Returns the files that are not on disk yet.
    fn missing(&self) -> impl Iterator<Item = &Transfer> {
        self.transfers
            .iter()
            .filter(|transfer| !transfer.is_present())
    }

    /// Returns the size of the files that are not on disk yet.
    fn remaining(&self) -> u64 {
        self.missing().map(Transfer::bytes).sum()
    }

    /// Returns the bytes that the download still writes into `root` for the
    /// build: the files that are not on disk, less the partial data and,
    /// when a torrent can deliver the build, the data of a torrent that an
    /// earlier run left. A file that comes over HTTPS starts again without
    /// the data of a torrent.
    fn to_write(&self, root: &Path) -> u64 {
        let staging = (self.torrent && self.asks_index()).then(|| self.staging(root));
        self.transfers
            .iter()
            .map(|transfer| match &staging {
                Some(staging) => download::bytes_to_write(transfer, staging),
                None if transfer.is_present() => 0,
                None => transfer.bytes() - transfer.partial_bytes(),
            })
            .sum()
    }

    /// Returns true when the torrent index is asked about the repo of the
    /// build: the repo allows a torrent, and a large file is to fetch.
    fn asks_index(&self) -> bool {
        self.candidate.model().allows_torrent() && !self.large().is_empty()
    }

    /// Returns the files that a torrent may deliver: the large files that
    /// are not on disk and have a SHA-256 to check the data with.
    fn large(&self) -> Vec<&Transfer> {
        self.transfers
            .iter()
            .filter(|transfer| transfer.is_for_torrent() && !transfer.is_present())
            .collect()
    }

    /// Returns the folder in `root` where the data of a torrent of the repo
    /// of the build is kept until its files are complete.
    fn staging(&self, root: &Path) -> PathBuf {
        // The id of a model of the catalogue is a safe path.
        download::staging(root, self.candidate.model().id()).unwrap_or_default()
    }
}

/// The advice of a refusal of the location.
const OTHER_LOCATION: &str = " Choose another one with --dir or --disk.";

/// What the live screen says about a download that the user stops.
const STOP_HINT: &str = "Run the same command again to continue a download that was stopped.";

/// Asks the torrent index for the repos of `jobs`, and gives each job the
/// torrent of its repo. Returns false when the index could not be asked.
///
/// Only the repos that allow a torrent are named to the index. A torrent
/// without a seeder is not used, because it cannot deliver data. A request
/// that fails leaves a job without a torrent.
fn find_mirrors(jobs: &mut [Job<'_>]) -> bool {
    let asked: Vec<usize> = (0..jobs.len()).filter(|&i| jobs[i].asks_index()).collect();
    let mut repos: Vec<&str> = asked
        .iter()
        .map(|&i| jobs[i].candidate.model().id())
        .collect();
    repos.sort_unstable();
    repos.dedup();
    let Some(found) = mirror::lookup(&repos) else {
        return false;
    };
    for i in asked {
        let repo = jobs[i].candidate.model().id();
        jobs[i].mirror = mirror::best(&found, repo)
            .filter(|mirror| mirror.seeders() > 0)
            .cloned();
    }
    true
}

/// Returns why the plan of the builds of `candidates` that `selected` marks
/// would stop at the location `root`, as sentences. Enter in the selection
/// screen makes this check, so that the screen stays open with the reason.
fn plan_problems(
    candidates: &[Candidate<'_>],
    selected: &[bool],
    root: &Path,
    torrent: bool,
) -> Vec<String> {
    let planned = match not_a_folder(root) {
        Some(problem) => Err(problem.into()),
        None => Installed::load(root)
            .map_err(Into::into)
            .and_then(|installed| jobs(candidates, selected, root, &installed, torrent)),
    };
    match planned {
        Ok(jobs) => job_problems(&jobs, root),
        Err(error) => {
            // An error as a sentence: with a capital letter and a full stop.
            let text = with_causes(&*error);
            let mut chars = text.chars();
            let first = chars.next().map(|c| c.to_uppercase().to_string());
            vec![format!("{}{}.", first.unwrap_or_default(), chars.as_str())]
        }
    }
}

/// Replaces the files of each of `jobs` by those of `installed`, the record
/// that was read again under the lock: another command may have moved a
/// file to a newer commit since the plan was made.
fn reread(jobs: &mut [Job<'_>], installed: &Installed, root: &Path) -> Result<()> {
    for job in jobs {
        job.transfers = installed.transfers(job.candidate.model(), job.candidate.build(), root)?;
    }
    Ok(())
}

/// Returns a job for each candidate that `selected` marks, with the files
/// that [`Installed::transfers`] gives for its build.
fn jobs<'a>(
    candidates: &[Candidate<'a>],
    selected: &[bool],
    root: &Path,
    installed: &Installed,
    torrent: bool,
) -> Result<Vec<Job<'a>>> {
    candidates
        .iter()
        .zip(selected)
        .filter(|(_, selected)| **selected)
        .map(|(candidate, _)| {
            Ok(Job {
                candidate: *candidate,
                transfers: installed.transfers(candidate.model(), candidate.build(), root)?,
                mirror: None,
                torrent,
            })
        })
        .collect()
}

/// Returns why the location `root` cannot take the files that `jobs` still
/// fetch, as sentences. The selection screen and the plan use it.
fn job_problems(jobs: &[Job<'_>], root: &Path) -> Vec<String> {
    let sizes: Vec<u64> = jobs
        .iter()
        .flat_map(Job::missing)
        .map(Transfer::bytes)
        .collect();
    let needed = jobs.iter().map(|job| job.to_write(root)).sum();
    let limit = hardware::mount_of(root).and_then(|mount| mount.file_limit());
    download::obstacles(&sizes, needed, hardware::free_disk(root), limit)
        .into_iter()
        .map(obstacle_text)
        .collect()
}

/// Formats `age` as a rough time in the past, such as `5 min ago`.
fn ago(age: Duration) -> String {
    match age.as_secs() {
        0..60 => "just now".to_owned(),
        seconds @ 60..3_600 => format!("{} min ago", seconds / 60),
        seconds @ 3_600..172_800 => format!("{} h ago", seconds / 3_600),
        seconds => format!("{} days ago", seconds / 86_400),
    }
}

/// Prints the builds that will be downloaded, their size, the device they
/// were chosen for and the location.
fn print_plan(jobs: &[Job<'_>], device: &Device, root: &Path, free: Option<Gib>, paint: Painter) {
    let total: u64 = jobs.iter().map(Job::bytes).sum();
    let remaining: u64 = jobs.iter().map(|job| job.to_write(root)).sum();
    let label = |text: &str| paint.paint(Style::DIM, format!("{text:<9} "));
    outln!(
        "{}{}",
        label("Download"),
        paint.paint(
            Style::BOLD,
            format!("{}, {}", plural(jobs.len(), "build"), gib(total))
        )
    );
    if remaining == 0 {
        outln!("{}every file is already there", label(""));
    } else if remaining != total {
        // In the unit that suits it: a few KiB are not "0.0 GiB".
        outln!("{}{} still to fetch", label(""), file_size(remaining));
    }
    outln!("{}{}", label("For"), device_summary(device));
    let free = free.map_or_else(String::new, |free| format!("  {free:.1} GiB free"));
    outln!(
        "{}{}{}",
        label("Location"),
        paths::display(root, paths::env),
        paint.paint(Style::DIM, free)
    );
    outln!();
    for job in jobs {
        let (model, build) = (job.candidate.model(), job.candidate.build());
        let mark = if model.is_essential() {
            paint.paint(Style::YELLOW, "*")
        } else {
            " ".to_owned()
        };
        let mut first = format!("  {mark} {}", paint.paint(Style::BOLD, model.id()));
        if !job.candidate.is_supported() {
            first.push_str(&paint.paint(Style::DIM, "  does not run on the device of the list"));
        }
        if model.is_gated() {
            first.push_str(&paint.paint(Style::YELLOW, "  gated"));
        }
        let files = plural(job.transfers.len(), "file");
        outln!("{first}");
        outln!(
            "      {:>10}   {}",
            gib(job.bytes()),
            paint.paint(Style::DIM, format!("{}, {files}", build.file()))
        );
        if model.is_gated() {
            // The address is not styled, so that a terminal can open it.
            outln!(
                "      {:>10}   {} {}",
                "",
                paint.paint(Style::YELLOW, "request access:"),
                hub::page(model.id())
            );
        }
    }
    outln!();
}

/// Says, before the torrent index is asked, what it and the peers learn.
///
/// Prints nothing when no build of `jobs` asks the index.
fn print_torrent_notice(jobs: &[Job<'_>], upload: bool, dry_run: bool, paint: Painter) {
    let asking = jobs.iter().filter(|job| job.asks_index()).count();
    if asking == 0 {
        return;
    }
    let when = if dry_run {
        "A download asks"
    } else {
        "When it starts, the download asks"
    };
    let upload = if upload {
        "While a torrent runs, this machine also uploads to the peers; --no-seed turns that \
         off."
    } else {
        "Nothing is uploaded."
    };
    let text = format!(
        "{when} the torrent index {} for torrents of {}, and fetches the large files from \
         other peers first. The index sees your address and the names of these repos, and \
         the peers see your address. Hugging Face delivers what a torrent does not. {upload} \
         --no-torrent uses Hugging Face only.",
        mirror::INDEX,
        plural(asking, "build")
    );
    outln!("{}", paint.paint(Style::DIM, text));
}

/// Prints the builds of `jobs` that are fetched by torrent, after the index
/// was asked.
fn print_torrents(jobs: &[Job<'_>], answered: bool, paint: Painter) {
    for job in jobs {
        let Some(mirror) = &job.mirror else {
            continue;
        };
        let copy = if mirror.listed_as() == mirror.repo() {
            String::new()
        } else {
            format!(" of the copy {}", mirror.listed_as())
        };
        let text = format!(
            "by torrent{copy}, {}",
            plural(mirror.seeders() as usize, "seeder")
        );
        outln!(
            "  {}  {}  {}",
            job.candidate.model().id(),
            paint.paint(Style::DIM, job.candidate.build().file()),
            paint.paint(Style::CYAN, text)
        );
    }
    if !answered {
        let text = "The torrent index could not be asked, so the files come from Hugging Face.";
        outln!("{}", paint.paint(Style::DIM, text));
    } else if jobs.iter().all(|job| job.mirror.is_none()) {
        let text = "The index lists no torrent with a seeder for these builds.";
        outln!("{}", paint.paint(Style::DIM, text));
    }
    outln!();
}

/// Builds, each given as its repo id and its name.
type Builds = Vec<(String, String)>;

/// Finds a download that was stopped before it was complete, and asks
/// whether to continue it. Returns its location and its builds when the
/// user agrees, or passed `--yes`.
///
/// The location of the options is looked at, and without `--dir` and
/// `--disk` also the location of the last download. The builds come from
/// the note of the download. A download that the user does not continue is
/// not offered again.
///
/// # Errors
///
/// Returns an error when the location is not known, the answer cannot be
/// read, or the input is not a terminal and `--yes` is not given.
fn stopped_download(args: &Args, home: &Path) -> Result<Option<(PathBuf, Builds)>> {
    let mut places = vec![args.location.path()?];
    if args.location == paths::Location::default()
        && let Ok(last) = std::fs::read(paths::last_location(home))
    {
        // The bytes of the path, as they were written: also a name that is
        // not UTF-8, or that ends with a space.
        let last = PathBuf::from(std::ffi::OsString::from_vec(last));
        if !last.as_os_str().is_empty() && !places.contains(&last) {
            places.push(last);
        }
    }
    for place in places {
        // A download that holds the lock runs now, and is not stopped.
        if installed::is_locked(&place) {
            continue;
        }
        let builds = download::pending(&place).unwrap_or_default();
        if builds.is_empty() {
            continue;
        }
        outln!(
            "A download of {} to {} was stopped before it was complete:",
            plural(builds.len(), "build"),
            paths::display(&place, paths::env)
        );
        for (model, build) in &builds {
            outln!("  {model}  {build}");
        }
        if !args.yes && !io::stdin().is_terminal() {
            return Err("pass --yes to continue the download that was stopped".into());
        }
        if args.yes || confirm("Continue it?", true)? {
            return Ok(Some((place, builds)));
        }
        forget_stopped(&place, args.dry_run);
    }
    Ok(None)
}

/// Writes an empty note into the location `place`, so that its stopped
/// download is not offered again. A dry run writes nothing.
fn forget_stopped(place: &Path, dry_run: bool) {
    // A download that started meanwhile keeps its note.
    if !dry_run && let Ok(_lock) = installed::lock(place) {
        let _ = download::save_pending(place, &[]);
    }
}

/// Returns, for each candidate, whether it is one of `builds`, each given
/// as its repo id and its name.
fn selection_of(candidates: &[Candidate<'_>], builds: &[(String, String)]) -> Vec<bool> {
    candidates
        .iter()
        .map(|candidate| {
            builds.iter().any(|(model, build)| {
                candidate.model().id() == model && candidate.build().file() == build
            })
        })
        .collect()
}

/// Formats the files that failed and their reasons as one line per reason.
///
/// `failures` holds the name and the reason of each file. A repo that
/// refuses access gives the same reason for every file, and that reason is
/// printed once with the number of files.
fn failure_lines(failures: Vec<(String, String)>) -> Vec<String> {
    let mut reasons: Vec<(String, Vec<String>)> = Vec::new();
    for (name, reason) in failures {
        match reasons.iter_mut().find(|(known, _)| *known == reason) {
            Some((_, names)) => names.push(name),
            None => reasons.push((reason, vec![name])),
        }
    }
    reasons
        .into_iter()
        .map(|(reason, names)| match names.as_slice() {
            [name] => format!("{name}: {reason}"),
            names => format!("{} files: {reason}", names.len()),
        })
        .collect()
}

/// Returns the name of the file of `transfer`, without its folder.
fn file_name(transfer: &Transfer) -> String {
    transfer
        .target()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Fetches the large files of `job` from its torrent, and returns the files
/// that were accepted.
///
/// A file that the torrent does not hold or does not complete is left to
/// the caller, which fetches it from Hugging Face. One line says why.
fn fetch_from_torrent<'a>(
    job: &'a Job<'_>,
    root: &Path,
    upload: bool,
    meter: &mut Meter,
    paint: Painter,
) -> Vec<&'a Transfer> {
    let Some(mirror) = &job.mirror else {
        return Vec::new();
    };
    let staging = job.staging(root);
    // The id of a model of the catalogue is a safe path.
    let Ok(stored) = download::torrent_file(root, job.candidate.model().id()) else {
        return Vec::new();
    };
    let wanted = job.large();
    if wanted.is_empty() {
        return Vec::new();
    }
    let dim = |text: String| paint.paint(Style::DIM, text);
    let fallback = |reason: String| {
        outln!("  {}", dim(format!("{reason}; using Hugging Face")));
    };
    let bytes: u64 = wanted.iter().map(|transfer| transfer.bytes()).sum();
    outln!(
        "  {} {}",
        paint.paint(Style::CYAN, "torrent"),
        dim(format!(
            "{}, {}, {} on the index{}",
            plural(wanted.len(), "file"),
            file_size(bytes),
            plural(mirror.seeders() as usize, "seeder"),
            if upload { "" } else { ", no upload" }
        ))
    );
    // Until peers are connected, the line says what the client waits for.
    meter.note("asking peers for the file list".to_owned());
    let results = download::fetch_by_torrent(
        mirror.magnet(),
        &wanted,
        &staging,
        &stored,
        upload,
        |progress| meter.report(progress, paint),
    );
    let results = match results {
        Ok(results) => results,
        Err(error) => {
            meter.finish(0);
            fallback(with_causes(&error));
            return Vec::new();
        }
    };
    let mut accepted = Vec::new();
    let mut reasons: Vec<String> = Vec::new();
    for (transfer, result) in wanted.into_iter().zip(results) {
        match result {
            Ok(_) => accepted.push(transfer),
            Err(error) => {
                let reason = with_causes(&error);
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            }
        }
    }
    meter.finish(accepted.iter().map(|transfer| transfer.bytes()).sum());
    for transfer in &accepted {
        outln!(
            "  {} {}",
            file_name(transfer),
            paint.paint(Style::GREEN, "done, SHA-256 verified (torrent)")
        );
    }
    for reason in reasons {
        fallback(reason);
    }
    accepted
}

/// Fetches the small files `together` of one build with one `curl`, and
/// prints what happened to them.
///
/// `numbers` holds the number of files that came before them and the number
/// of all files, for the line that counts them. Returns the numbers of
/// files that were fetched, were already there and failed.
///
/// # Errors
///
/// Returns an error when `curl` cannot run.
fn fetch_small(
    together: &[&Transfer],
    token: Option<&Token>,
    (number, total): (usize, usize),
    meter: &mut Meter,
    paint: Painter,
) -> Result<[usize; 4]> {
    if together.is_empty() {
        return Ok([0; 4]);
    }
    let bytes: u64 = together.iter().map(|transfer| transfer.bytes()).sum();
    outln!(
        "  {} {} small files  {}",
        paint.paint(
            Style::DIM,
            format!("[{}-{}/{total}]", number + 1, number + together.len())
        ),
        together.len(),
        paint.paint(Style::DIM, file_size(bytes))
    );
    let results = download::fetch_all(together, token, |progress| {
        if let Progress::Received(bytes) = progress {
            meter.received_small(bytes);
        }
    })?;
    let (mut done, mut there, mut done_bytes, mut login) = (0, 0, 0, 0);
    let mut errors = Vec::new();
    for (transfer, result) in together.iter().zip(results) {
        match result {
            Ok(Outcome::AlreadyPresent) => there += 1,
            Ok(_) => {
                done += 1;
                done_bytes += transfer.bytes();
            }
            Err(error) => {
                login += usize::from(needs_login(&error));
                errors.push((file_name(transfer), with_causes(&error)));
            }
        }
    }
    meter.finish(done_bytes);
    let mut text = format!("{done} downloaded and checked");
    if there > 0 {
        text.push_str(&format!(", {there} already there"));
    }
    outln!("  {}", paint.paint(Style::GREEN, text));
    let failed = errors.len();
    for line in failure_lines(errors) {
        outln!("  {} {line}", paint.paint(Style::RED, "failed:"));
    }
    Ok([done, there, failed, login])
}

/// Downloads the files of `jobs` into `root`.
///
/// The small files of a build are fetched first, several at a time. The
/// large files of a build with a torrent come from the torrent, and
/// `upload` says whether this machine uploads to other peers meanwhile. The
/// other files follow one after the other. A line that is redrawn in place
/// shows the progress of the whole download. Each file is checked against
/// the SHA-256 of the catalogue when it has been fetched. A file that fails
/// is reported, and the download goes on with the next file. The files of
/// each build are written to the record `installed` before the build is
/// fetched and again after it, when every fetched file has a SHA-256.
///
/// # Errors
///
/// Returns an error when the record cannot be written or `curl` cannot run,
/// and after the last file when at least one file failed.
fn execute(
    jobs: &[Job<'_>],
    token: Option<&Token>,
    root: &Path,
    installed: &mut Installed,
    upload: bool,
    paint: Painter,
) -> Result<()> {
    let total: usize = jobs.iter().map(|job| job.transfers.len()).sum();
    let to_fetch: u64 = jobs.iter().map(Job::remaining).sum();
    let mut meter = Meter::new(to_fetch);
    let (mut number, mut fetched, mut present, mut failed) = (0, 0, 0, 0);
    // Whether Hugging Face refused a file for want of a login.
    let mut login = false;
    for (position, job) in jobs.iter().enumerate() {
        let (model, build) = (job.candidate.model().id(), job.candidate.build().file());
        live::stage(vec![
            format!("Build {} of {}", position + 1, jobs.len()),
            model.to_owned(),
            build.to_owned(),
        ]);
        installed.record(model, build, &job.transfers)?;
        installed.save(root)?;
        outln!("{}", paint.paint(Style::BOLD, model));

        // One small file is fetched like every other file.
        let together = download::small(&job.transfers);
        let [done, there, refused, asked] =
            fetch_small(&together, token, (number, total), &mut meter, paint)?;
        login |= asked > 0;
        number += together.len();
        fetched += done;
        present += there;
        failed += refused;

        let by_torrent = fetch_from_torrent(job, root, upload, &mut meter, paint);
        number += by_torrent.len();
        fetched += by_torrent.len();

        let singles = job.transfers.iter().filter(|transfer| {
            !together
                .iter()
                .chain(&by_torrent)
                .any(|done| std::ptr::eq(*done, *transfer))
        });
        for transfer in singles {
            number += 1;
            outln!(
                "  {} {}  {}",
                paint.paint(Style::DIM, format!("[{number}/{total}]")),
                file_name(transfer),
                paint.paint(Style::DIM, file_size(transfer.bytes()))
            );
            let result = download::fetch(transfer, token, |progress| meter.report(progress, paint));
            match result {
                Ok(Outcome::AlreadyPresent) => {
                    present += 1;
                    outln!("  {}", paint.paint(Style::DIM, "already there"));
                }
                Ok(_) => {
                    meter.finish(transfer.bytes());
                    fetched += 1;
                    let text = if transfer.sha256().is_some() {
                        "done, SHA-256 verified"
                    } else {
                        "done, size checked"
                    };
                    outln!("  {}", paint.paint(Style::GREEN, text));
                }
                Err(error) => {
                    meter.finish(0);
                    failed += 1;
                    login |= needs_login(&error);
                    let reason = with_causes(&error);
                    outln!("  {} {reason}", paint.paint(Style::RED, "failed:"));
                }
            }
        }
        installed.record(model, build, &job.transfers)?;
        installed.save(root)?;
        // Data of the torrent that is left when every file is there was
        // fetched again from Hugging Face, and is of no use any more.
        if job.transfers.iter().all(Transfer::is_present) {
            download::remove_staging(root, &job.staging(root));
        }
    }
    outln!("\n{fetched} downloaded and checked, {present} already there, {failed} failed.");
    if present > 0 {
        let text = "The files that were already there were not checked again. \
                    Run `sea-oracle verify` to check them.";
        outln!("{}", paint.paint(Style::DIM, text));
    }
    if failed > 0 {
        return Err(failed_files(failed, total, login && token.is_none(), ""));
    }
    Ok(())
}

/// Reads the list that `analyse` saved in `home`, and checks that it was
/// made for this device.
///
/// The list holds the builds that one device runs. On another device the
/// same builds may not run, so the command stops, unless `any_device` is
/// set: a warning is then printed. A device that cannot be detected gets a
/// warning too.
///
/// # Errors
///
/// Returns an error when the list is missing or cannot be read, or was made
/// for another device and `any_device` is not set.
fn load_saved_list(home: &Path, any_device: bool, paint: Painter) -> Result<SavedList> {
    let saved = SavedList::load(&paths::saved_list(home)).map_err(
        |error| -> Box<dyn std::error::Error> {
            match error {
                StoreError::Io { ref source, .. } if source.kind() == io::ErrorKind::NotFound => {
                    "no saved list was found; run `sea-oracle analyse` first".into()
                }
                StoreError::Outdated | StoreError::Device { .. } => {
                    "the saved list is from another version of sea-oracle; \
                     run `sea-oracle analyse` again"
                        .into()
                }
                other => other.into(),
            }
        },
    )?;
    let warn = |text: String| outln!("{}\n", paint.paint(Style::YELLOW, text));
    match Hardware::detect().build() {
        Ok(here) => {
            if let Some(devices) = device_mismatch(saved.device(), &here) {
                if !any_device {
                    return Err(format!(
                        "the saved list was made for another device\n{devices}\n\
                         Run `sea-oracle analyse` to make the list for this device, or pass \
                         --any-device to download for the other one."
                    )
                    .into());
                }
                warn(format!(
                    "The saved list was made for another device.\n{devices}"
                ));
            }
        }
        Err(_) => warn(
            "This device could not be detected, so the saved list was not checked against it."
                .to_owned(),
        ),
    }
    Ok(saved)
}

/// Says that repos of `jobs` are gated, and how to get access to them.
///
/// `with_token` says whether the token of the user is sent.
fn print_gated_notice(jobs: &[Job<'_>], with_token: bool, paint: Painter) {
    let mut gated: Vec<&str> = jobs
        .iter()
        .map(|job| job.candidate.model())
        .filter(|model| model.is_gated())
        .map(|model| model.id())
        .collect();
    gated.sort_unstable();
    gated.dedup();
    let (repos, link) = match gated.len() {
        0 => return,
        1 => (
            "1 of these repos is gated".to_owned(),
            "the link under its name",
        ),
        count => (
            format!("{count} of these repos are gated"),
            "the links under their names",
        ),
    };
    let text = if with_token {
        format!("{repos}. Your account needs access to download: request it at {link}.")
    } else {
        format!("{repos}. Request access at {link}, then pass --with-hf-token.")
    };
    outln!("{}", paint.paint(Style::YELLOW, text));
}

/// Returns the catalogue for the selection screen, with the current likes
/// from Hugging Face, and how long ago these were read.
///
/// A model that Hugging Face gives no answer for keeps the numbers of the
/// catalogue.
///
/// # Errors
///
/// Returns an error when the screen cannot open: the input or the output is
/// not a terminal, or the terminal is a dumb one.
fn catalogue_for_the_screen(home: &Path, paint: Painter) -> Result<(Catalogue, Option<String>)> {
    let dumb = std::env::var("TERM").is_ok_and(|term| term == "dumb");
    if dumb || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("the selection screen needs a terminal; \
                    pass --essential, --supported or --all"
            .into());
    }
    let catalogue = Catalogue::load()?;
    let on_fetch = || {
        let text = "Reading the current likes from Hugging Face ...";
        outln!("{}", paint.paint(Style::DIM, text));
    };
    Ok(
        match popularity::current(&catalogue, &paths::likes(home), on_fetch) {
            Some(live) => {
                let age = ago(live.age());
                (catalogue.with_popularity(&live), Some(age))
            }
            None => (catalogue, None),
        },
    )
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error for a missing saved list, a list made for another
/// device, a download location without enough space, a refused token or a
/// failed file.
pub(crate) fn run(args: &Args, paint: Painter) -> Result<()> {
    let home = paths::oracle_home(paths::env)
        .ok_or("no home folder is known; set SEA_ORACLE_HOME to a folder")?;
    let mut location = paths::display(&args.location.path()?, paths::env);
    let saved = load_saved_list(&home, args.any_device, paint)?;

    let preset = args.preset();
    // Without a preset, a download that was stopped is offered before the
    // selection screen.
    let stopped = match preset {
        Some(_) => None,
        None => stopped_download(args, &home)?,
    };
    // Only the selection screen shows likes and credibility, so the current
    // numbers are read only when it opens.
    let (catalogue, fetched) = match (&preset, &stopped) {
        (None, None) => catalogue_for_the_screen(&home, paint)?,
        _ => (Catalogue::load()?, None),
    };
    let mut candidates = select::candidates(&catalogue, &saved);
    // A stopped download continues with its builds, also those that the
    // saved list no longer holds.
    if let Some((_, builds)) = &stopped {
        select::add_builds(&mut candidates, &catalogue, builds);
    }
    let free = |location: &str| hardware::free_disk(&paths::expand(location, paths::env));

    let (selected, confirmed) = match (preset, stopped) {
        (Some(preset), _) => (select::preselect(&candidates, preset, args.usecase), false),
        (None, Some((place, builds))) => {
            let selected = selection_of(&candidates, &builds);
            // Builds that this version no longer has cannot be continued.
            let left_out = builds.len() - selected.iter().filter(|s| **s).count();
            if left_out > 0 {
                outln!(
                    "{} of it {} not in the catalogue of this version, and {} left out.",
                    plural(left_out, "build"),
                    if left_out == 1 { "is" } else { "are" },
                    if left_out == 1 { "is" } else { "are" },
                );
            }
            if !selected.contains(&true) {
                forget_stopped(&place, args.dry_run);
            }
            location = paths::display(&place, paths::env);
            (selected, true)
        }
        (None, None) => {
            let mut state = screen::State::new(
                candidates.clone(),
                Preset::Essential,
                args.usecase,
                &device_summary(saved.device()),
                &location,
                fetched.as_deref(),
            );
            // Enter in the screen makes the check that the plan makes, so
            // that a selection that does not fit stays on the screen.
            let problems = |location: &str, selected: &[bool]| {
                let root = paths::expand(location, paths::env);
                plan_problems(&candidates, selected, &root, !args.no_torrent)
            };
            match screen::run(&mut state, paint, free, problems)? {
                screen::Flow::Quit => {
                    outln!("Nothing was downloaded.");
                    return Ok(());
                }
                screen::Flow::Interrupt => {
                    outln!("Nothing was downloaded.");
                    return Err(Interrupted.into());
                }
                _ => {}
            }
            location = state.location().to_owned();
            (state.selected().to_vec(), true)
        }
    };

    let root: PathBuf = paths::expand(&location, paths::env);
    if let Some(problem) = not_a_folder(&root) {
        return Err(problem.into());
    }
    let installed = Installed::load(&root)?;
    let jobs = jobs(&candidates, &selected, &root, &installed, !args.no_torrent)?;
    if jobs.is_empty() {
        outln!("No build matches. Nothing was downloaded.");
        return Ok(());
    }
    let free_space = hardware::free_disk(&root);
    print_plan(&jobs, saved.device(), &root, free_space, paint);
    // The index is asked only after this notice and the question. A dry run
    // does not ask it.
    if !args.no_torrent {
        print_torrent_notice(&jobs, !args.no_seed, args.dry_run, paint);
    }

    let to_fetch: Vec<u64> = jobs
        .iter()
        .flat_map(Job::missing)
        .map(Transfer::bytes)
        .collect();
    let needed = jobs.iter().map(|job| job.to_write(&root)).sum();
    let advice = OTHER_LOCATION;
    let refused = refusal(&root, &to_fetch, needed, free_space, advice);
    if let (Some(text), false) = (&refused, args.dry_run) {
        return Err(text.clone().into());
    }
    print_gated_notice(&jobs, args.with_hf_token, paint);
    if args.dry_run {
        outln!("Dry run: nothing was downloaded.");
        // A dry run ends as the real run would: with the refusal.
        return refused.map_or(Ok(()), |text| Err(text.into()));
    }
    if !confirmed && !args.yes {
        if !io::stdin().is_terminal() {
            return Err("pass --yes to download without a question".into());
        }
        if !confirm("Start the download?", false)? {
            outln!("Nothing was downloaded.");
            return Ok(());
        }
    }
    fetch(args, jobs, &home, &root, saved.device(), paint)
}

/// Fetches the builds of `jobs` into `root`, after the user agreed to the
/// plan: asks for the token, locks the location, asks the torrent index and
/// downloads the files.
///
/// # Errors
///
/// Returns an error when `curl` is too old, the token is refused, another
/// command writes to the location, or a file failed.
fn fetch(
    args: &Args,
    mut jobs: Vec<Job<'_>>,
    home: &Path,
    root: &Path,
    device: &Device,
    paint: Painter,
) -> Result<()> {
    curl::check()?;
    let token = args
        .with_hf_token
        .then(|| obtain_token(paint))
        .transpose()?;
    // The record is read again under the lock: another command may have changed
    // it.
    let _lock = installed::lock(root)?;
    let mut installed = Installed::load(root)?;
    reread(&mut jobs, &installed, root)?;
    // The builds and the location are noted, so that the next run can offer
    // to continue this download when it is stopped.
    let builds: Vec<(&str, &str)> = jobs
        .iter()
        .map(|job| (job.candidate.model().id(), job.candidate.build().file()))
        .collect();
    // A preset does not look for another stopped download, so its builds
    // stay noted beside these, and after them.
    let others = if args.preset().is_some() {
        other_stopped(root, &builds)
    } else {
        Vec::new()
    };
    let others: Vec<(&str, &str)> = others
        .iter()
        .map(|(m, b)| (m.as_str(), b.as_str()))
        .collect();
    download::save_pending(root, &[builds.as_slice(), &others].concat())?;
    // The root is absolute, so the next run finds it from any folder.
    let last = root.as_os_str().as_bytes();
    let _ = oracle_core::write_atomic(&paths::last_location(home), last);
    if !args.no_torrent && jobs.iter().any(Job::asks_index) {
        let text = "Asking the torrent index ...";
        outln!("{}", paint.paint(Style::DIM, text));
        let answered = find_mirrors(&mut jobs);
        print_torrents(&jobs, answered, paint);
        // The data of a torrent counts only for a build that a torrent
        // delivers now, so the check of the space is made again.
        for job in &mut jobs {
            job.torrent = job.mirror.is_some();
        }
        let sizes: Vec<u64> = jobs
            .iter()
            .flat_map(Job::missing)
            .map(Transfer::bytes)
            .collect();
        let needed = jobs.iter().map(|job| job.to_write(root)).sum();
        if let Some(text) = refusal(
            root,
            &sizes,
            needed,
            hardware::free_disk(root),
            OTHER_LOCATION,
        ) {
            return Err(text.into());
        }
    }
    // On a terminal, a screen shows the progress until the last file.
    let screen = if args.plain {
        None
    } else {
        let info = vec![
            format!("for {}", device_summary(device)),
            format!("Location  {}", paths::display(root, paths::env)),
        ];
        live::start("sea-oracle download", info, STOP_HINT, paint)
    };
    let result = execute(
        &jobs,
        token.as_ref(),
        root,
        &mut installed,
        !args.no_seed,
        paint,
    );
    drop(screen);
    if result.is_ok() {
        if others.is_empty() {
            download::clear_pending(root);
        } else {
            download::save_pending(root, &others)?;
        }
    }
    result
}

/// Returns the builds of the stopped download noted in the location `root`
/// that are not among `builds`, each as its repo id and its name.
fn other_stopped(root: &Path, builds: &[(&str, &str)]) -> Vec<(String, String)> {
    download::pending(root)
        .unwrap_or_default()
        .into_iter()
        .filter(|(model, build)| !builds.contains(&(model.as_str(), build.as_str())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::commands::parse;
    use crate::fixtures;

    fn pc() -> Hardware {
        Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap()
    }

    #[test]
    fn parses_the_options() {
        let line = "--supported --usecase security --dir /mnt/models --with-hf-token \
                    --any-device --dry-run --yes --no-torrent --no-seed --plain";
        let args: Args = parse(line).unwrap();
        let expected = Args {
            supported: true,
            usecase: UseCase::Security,
            location: paths::Location {
                dir: Some("/mnt/models".to_owned()),
                disk: None,
            },
            with_hf_token: true,
            any_device: true,
            dry_run: true,
            yes: true,
            no_torrent: true,
            no_seed: true,
            plain: true,
            ..Args::default()
        };
        assert_eq!(args, expected);
        assert_eq!(args.preset(), Some(Preset::Supported));
        let none: Args = parse("").unwrap();
        assert_eq!((none.preset(), &none), (None, &Args::default()));
        assert_eq!(parse::<Args>("--all").unwrap().preset(), Some(Preset::All));
    }

    #[test]
    fn rejects_bad_options() {
        assert!(parse::<Args>("--essential --all").is_err());
        assert!(parse::<Args>("--supported --essential").is_err());
        assert!(parse::<Args>("--usecase gaming").is_err());
        assert!(parse::<Args>("--dir").is_err());
        assert!(parse::<Args>("--dir /mnt/models --disk").is_err());
        assert!(parse::<Args>("--token abc").is_err());
    }

    #[test]
    fn a_list_for_another_device_is_named_with_both_devices() {
        let device = Device::new(&pc(), Gib::new(2.0), true);
        assert_eq!(device_mismatch(&device, &pc()), None);

        let laptop = Hardware::builder()
            .name("Laptop CPU")
            .ram(Gib::new(16.0))
            .build()
            .unwrap();
        let text = device_mismatch(&device, &laptop).unwrap();
        assert_eq!(
            text,
            "  the list is for: Test CPU, 24.0 GiB GPU, 32.0 GiB RAM\n  \
             this device is:  Laptop CPU, 16.0 GiB RAM, no GPU"
        );
        // A list made with memory options says so.
        let planned = Device::new(&pc(), Gib::new(2.0), false);
        assert!(
            device_mismatch(&planned, &laptop)
                .unwrap()
                .contains("32.0 GiB RAM (memory set by options)\n")
        );
    }

    #[test]
    fn a_job_counts_only_the_files_that_are_missing() {
        let files = format!(
            "{}pub/model,whole repo,here.bin,5,\n\
             pub/model,whole repo,missing.bin,7,\n",
            fixtures::FILES
        );
        let catalogue = fixtures::catalogue(
            "pub/model,f,moe,,high,1,stock,,\n",
            "pub/model,whole repo,gguf,1,0,rev\n",
            "",
            "",
        )
        .with_files(&files)
        .unwrap();
        let saved = SavedList::from_assessments(Device::new(&pc(), Gib::new(2.0), true), &[]);
        let candidates = select::candidates(&catalogue, &saved);

        let root = fixtures::temp("jobs");
        std::fs::create_dir_all(root.join("pub/model")).unwrap();
        std::fs::write(root.join("pub/model/here.bin"), b"12345").unwrap();
        let none = Installed::default();
        let found = jobs(&candidates, &[true], &root, &none, true).unwrap();
        let remaining = found[0].remaining();
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(found[0].transfers.len(), 2);
        assert_eq!((found[0].bytes(), remaining), (12, 7));
        // The root is removed, so both files are still to fetch.
        let sizes: Vec<u64> = found[0].missing().map(Transfer::bytes).collect();
        assert_eq!(sizes, [5, 7]);
        assert!(
            jobs(&candidates, &[false], &root, &none, true)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn enter_in_the_screen_names_a_location_that_the_plan_refuses() {
        let catalogue = fixtures::catalogue(
            "pub/model,f,moe,,high,1,stock,,\n",
            "pub/model,a.gguf,gguf,1,0,rev\n",
            "",
            "",
        );
        let saved = SavedList::from_assessments(Device::new(&pc(), Gib::new(2.0), true), &[]);
        let candidates = select::candidates(&catalogue, &saved);
        let place = fixtures::temp("plan-problems");
        std::fs::create_dir_all(&place).unwrap();
        let fine = plan_problems(&candidates, &[true], &place, true);
        std::fs::write(place.join("installed.csv"), b"garbage\n").unwrap();
        let record = plan_problems(&candidates, &[true], &place, true);
        let file = place.join("installed.csv");
        let not_a_folder = plan_problems(&candidates, &[true], &file, true);
        std::fs::remove_dir_all(&place).unwrap();

        assert_eq!(fine, Vec::<String>::new());
        assert!(
            record[0].starts_with("The file installed.csv"),
            "{record:?}"
        );
        assert!(
            not_a_folder[0].contains("is a file and not a folder"),
            "{not_a_folder:?}"
        );
    }

    #[test]
    fn the_builds_of_another_stopped_download_stay_noted() {
        let root = fixtures::temp("other-stopped");
        let none = other_stopped(&root, &[("pub/a", "a.gguf")]);
        download::save_pending(&root, &[("pub/a", "a.gguf"), ("pub/b", "b.gguf")]).unwrap();
        let others = other_stopped(&root, &[("pub/a", "a.gguf")]);
        std::fs::remove_dir_all(&root).unwrap();

        assert!(none.is_empty());
        assert_eq!(others, [("pub/b".to_owned(), "b.gguf".to_owned())]);
    }

    #[test]
    fn the_files_of_a_job_follow_the_record_that_is_read_under_the_lock() {
        let files = format!("{}pub/model,whole repo,a.bin,5,\n", fixtures::FILES);
        let catalogue = fixtures::catalogue(
            "pub/model,f,moe,,high,1,stock,,\n",
            "pub/model,whole repo,gguf,1,0,rev\n",
            "",
            "",
        )
        .with_files(&files)
        .unwrap();
        let saved = SavedList::from_assessments(Device::new(&pc(), Gib::new(2.0), true), &[]);
        let candidates = select::candidates(&catalogue, &saved);
        let root = Path::new("/models");
        let mut found = jobs(&candidates, &[true], root, &Installed::default(), true).unwrap();

        // Meanwhile `update` moved the file to a newer commit.
        let newer = Transfer::new("pub/model", "newer", "a.bin", 9, Some("ff"), root).unwrap();
        let mut updated = Installed::default();
        updated.record("pub/model", "whole repo", &[newer]).unwrap();
        reread(&mut found, &updated, root).unwrap();

        let file = &found[0].transfers[0];
        assert_eq!((file.revision(), file.bytes()), ("newer", 9));
    }

    #[test]
    fn a_stopped_download_that_is_not_continued_is_not_offered_again() {
        let home = fixtures::temp("forget-home");
        let place = fixtures::temp("forget");
        std::fs::create_dir_all(&place).unwrap();
        download::save_pending(&place, &[("gone/model", "x.gguf")]).unwrap();
        let args: Args = parse(&format!("--dir {} --yes", place.display())).unwrap();
        let offered = || stopped_download(&args, &home).unwrap().is_some();

        // A download that holds the lock runs now, and is not offered.
        let running = installed::lock(&place).unwrap();
        let while_running = offered();
        drop(running);
        let before = offered();
        forget_stopped(&place, true);
        let after_dry_run = offered();
        forget_stopped(&place, false);
        let after = offered();
        std::fs::remove_dir_all(&place).unwrap();

        assert!(!while_running);
        assert!(before && after_dry_run);
        assert!(!after);
    }

    #[test]
    fn the_builds_of_a_stopped_download_are_selected_again() {
        let catalogue = fixtures::catalogue(
            "pub/one,f,moe,,high,1,stock,,\npub/two,f,moe,,high,1,stock,,\n",
            "pub/one,one.gguf,gguf,1,0,rev\npub/two,two.gguf,gguf,1,0,rev\n",
            "",
            "",
        );
        let saved = SavedList::from_assessments(Device::new(&pc(), Gib::new(2.0), true), &[]);
        let candidates = select::candidates(&catalogue, &saved);
        let build = |model: &str, file: &str| (model.to_owned(), file.to_owned());
        // A build that this version no longer has is left out.
        let builds = [build("pub/two", "two.gguf"), build("gone/model", "x.gguf")];
        assert_eq!(selection_of(&candidates, &builds), [false, true]);
        assert_eq!(selection_of(&candidates, &[]), [false, false]);
    }

    #[test]
    fn an_age_is_given_in_the_unit_that_suits_it() {
        let ages = [
            (59, "just now"),
            (60, "1 min ago"),
            (3_599, "59 min ago"),
            (3_600, "1 h ago"),
            (172_799, "47 h ago"),
            (172_800, "2 days ago"),
        ];
        for (seconds, text) in ages {
            assert_eq!(ago(Duration::from_secs(seconds)), text);
        }
    }

    #[test]
    fn files_that_fail_for_one_reason_share_a_line() {
        let failure = |name: &str, reason: &str| (name.to_owned(), reason.to_owned());
        let lines = failure_lines(vec![
            failure("a.json", "no access"),
            failure("b.json", "HTTP 404 for b"),
            failure("c.json", "no access"),
        ]);
        assert_eq!(lines, ["2 files: no access", "b.json: HTTP 404 for b"]);
        assert!(failure_lines(Vec::new()).is_empty());
    }
}
