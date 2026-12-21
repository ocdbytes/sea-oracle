//! The `download` command: fetches model builds from Hugging Face.
//!
//! The command uses the list that `analyse` saved, or assesses this machine
//! if there is no list. With `--essential`, `--supported` or `--all` it
//! downloads that set. Otherwise the user picks builds and a location in
//! [`screen`]. The selection is reviewed before the download starts.
//!
//! Files go to `LOCATION/publisher/model/path`. A file that is already
//! there with the right size is skipped, and a partial file is continued,
//! so a download that was interrupted can be run again. The command writes
//! a record of the files into the location, which `verify` and `update`
//! read.

mod launch;
mod plain_pick;

use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use oracle_core::Gib;
use oracle_core::catalogue::Catalogue;
use oracle_core::curl;
use oracle_core::download::{self, Outcome, Progress, Transfer};
use oracle_core::fit;
use oracle_core::hardware::{self, Hardware};
use oracle_core::hub::{self, Token};
use oracle_core::installed::{self, Installed};
use oracle_core::mirror::{self, Mirror};
use oracle_core::popularity::{Popularity, Refresh};
use oracle_core::select::{self, Candidate, Preset, UseCase};
use oracle_core::store::{Device, SavedList, StoreError};
use oracle_tui::tui::{Screen, single_line};
use oracle_tui::{browse, review as review_screen};

use super::{Result, failed_files, needs_login, not_a_folder, obtain_token, refusal};
use crate::format::{file_size, gib, plural, with_causes};
use crate::progress::Meter;
use crate::style::{Style, paint};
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
        self.candidate.model().allows_torrent()
            && self
                .transfers
                .iter()
                .any(|file| file.is_for_torrent() && !file.is_present())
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

#[derive(Clone, Copy, Debug)]
struct Transport {
    torrent: bool,
    upload: bool,
    token: bool,
}

impl From<&Args> for Transport {
    fn from(args: &Args) -> Self {
        Self {
            torrent: !args.no_torrent,
            upload: !args.no_seed,
            token: args.with_hf_token,
        }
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

struct Plan<'a> {
    jobs: Vec<Job<'a>>,
    bytes: u64,
    needed: u64,
    free: Option<Gib>,
    refused: Option<String>,
    gated_missing: bool,
}

impl<'a> Plan<'a> {
    fn load(
        candidates: &[Candidate<'a>],
        selected: &[bool],
        root: &Path,
        torrent: bool,
    ) -> Result<Self> {
        if let Some(problem) = not_a_folder(root) {
            return Err(problem.into());
        }
        let installed = Installed::load(root)?;
        let jobs = jobs(candidates, selected, root, &installed, torrent)?;
        let bytes = jobs.iter().map(Job::bytes).sum();
        let needed = jobs.iter().map(|job| job.to_write(root)).sum();
        let free = hardware::free_disk(root);
        let mut sizes = Vec::new();
        let mut gated_missing = false;
        for job in &jobs {
            for file in job.missing() {
                sizes.push(file.bytes());
                gated_missing |= job.candidate.model().is_gated();
            }
        }
        let refused = refusal(root, &sizes, needed, free, "");
        Ok(Self {
            jobs,
            bytes,
            needed,
            free,
            refused,
            gated_missing,
        })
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

/// Prints the builds that will be downloaded, their size, the device they
/// were chosen for and the location.
fn print_plan(plan: &Plan<'_>, device: &Device, root: &Path) {
    let label = |text: &str| paint(Style::DIM, format!("{text:<9} "));
    outln!(
        "{}{}",
        label("Download"),
        paint(
            Style::BOLD,
            format!("{}, {}", plural(plan.jobs.len(), "build"), gib(plan.bytes))
        )
    );
    outln!(
        "{}{}",
        label("Remaining"),
        paint(Style::BOLD, file_size(plan.needed))
    );
    outln!("{}{}", label("For"), device_summary(device));
    let free = plan
        .free
        .map_or_else(String::new, |free| format!("  {free:.1} GiB free"));
    outln!(
        "{}{}{}",
        label("Location"),
        single_line(&paths::display(root)),
        paint(Style::DIM, free)
    );
    outln!();
    for job in &plan.jobs {
        let (model, build) = (job.candidate.model(), job.candidate.build());
        let mark = if model.is_essential() {
            paint(Style::YELLOW, "*")
        } else {
            " ".to_owned()
        };
        let mut first = format!("  {mark} {}", paint(Style::BOLD, model.id()));
        if !job.candidate.is_supported() {
            first.push_str(&paint(
                Style::DIM,
                "  does not run on the device of the list",
            ));
        }
        if model.is_gated() {
            first.push_str(&paint(Style::YELLOW, "  gated"));
        }
        let files = plural(job.transfers.len(), "file");
        outln!("{first}");
        outln!(
            "      {:>10}   {}",
            gib(job.bytes()),
            paint(Style::DIM, format!("{}, {files}", build.file()))
        );
        if model.is_gated() {
            // The address is not styled, so that a terminal can open it.
            outln!(
                "      {:>10}   {} {}",
                "",
                paint(Style::YELLOW, "request access:"),
                hub::page(model.id())
            );
        }
    }
    outln!();
}

/// Says, before the torrent index is asked, what it and the peers learn.
///
/// Says Hugging Face is the only transport when no job will ask the index.
fn print_transport(jobs: &[Job<'_>], transport: Transport, dry_run: bool) {
    let asking = if transport.torrent {
        jobs.iter().filter(|job| job.asks_index()).count()
    } else {
        0
    };
    if asking == 0 {
        outln!(
            "{}",
            paint(Style::DIM, "Transport: Hugging Face only. No peer uploads.")
        );
        return;
    }
    let when = if dry_run {
        "A download asks"
    } else {
        "When it starts, the download asks"
    };
    let upload = if transport.upload {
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
    outln!("{}", paint(Style::DIM, text));
}

/// Prints the builds of `jobs` that are fetched by torrent, after the index
/// was asked.
fn print_torrents(jobs: &[Job<'_>], answered: bool) {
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
            paint(Style::DIM, job.candidate.build().file()),
            paint(Style::CYAN, text)
        );
    }
    if !answered {
        let text = "The torrent index could not be asked, so the files come from Hugging Face.";
        outln!("{}", paint(Style::DIM, text));
    } else if jobs.iter().all(|job| job.mirror.is_none()) {
        let text = "The index lists no torrent with a seeder for these builds.";
        outln!("{}", paint(Style::DIM, text));
    }
    outln!();
}

/// Builds, each given as its repo id and its name.
type Builds = Vec<(String, String)>;

fn prompts_available() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Finds a download that was stopped before it was complete, and asks
/// whether to review it. Returns its location and builds for the review.
/// The download is confirmed separately after the plan is shown.
///
/// The location of the options is looked at, and without `--dir` and
/// `--disk` also the location of the last download. The builds come from
/// the note of the download. A download that the user does not continue is
/// not offered again.
///
/// # Errors
///
/// Returns an error when the location is not known, the answer cannot be
/// read, or confirmation is required but the prompts are unavailable.
fn stopped_download(
    args: &Args,
    home: &Path,
    location: &Path,
    can_prompt: bool,
) -> Result<Option<(PathBuf, Builds)>> {
    let mut places = vec![location.to_owned()];
    if args.location == paths::Location::default()
        && let Ok(last) = std::fs::read(paths::last_location(home))
    {
        // The bytes of the path, as they were written: also a name that is
        // not UTF-8, or that ends with a space.
        let last = PathBuf::from(OsString::from_vec(last));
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
            single_line(&paths::display(&place))
        );
        for (model, build) in &builds {
            outln!("  {model}  {build}");
        }
        if args.yes || (args.dry_run && !can_prompt) {
            return Ok(Some((place, builds)));
        }
        if !can_prompt {
            return Err("pass --yes to continue the download that was stopped".into());
        }
        if confirm("Review this download?", true)? {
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
    let dim = |text: String| paint(Style::DIM, text);
    let fallback = |reason: String| {
        outln!("  {}", dim(format!("{reason}; using Hugging Face")));
    };
    let bytes: u64 = wanted.iter().map(|transfer| transfer.bytes()).sum();
    outln!(
        "  {} {}",
        paint(Style::CYAN, "torrent"),
        dim(format!(
            "{}, {}, {} on the index{}",
            plural(wanted.len(), "file"),
            file_size(bytes),
            plural(mirror.seeders() as usize, "seeder"),
            if upload { "" } else { ", no upload" }
        ))
    );
    live::phase("Preparing BitTorrent");
    meter.note("preparing BitTorrent".to_owned());
    let results = download::fetch_by_torrent(
        mirror.magnet(),
        &wanted,
        &staging,
        &stored,
        upload,
        |progress| {
            match progress {
                Progress::Peers(0) => {
                    live::phase("Waiting for peers");
                }
                Progress::Peers(_) => {
                    live::phase("Downloading via BitTorrent");
                }
                _ => {}
            }
            meter.report(progress);
        },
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
            paint(Style::GREEN, "done, SHA-256 verified (torrent)")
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
) -> Result<[usize; 4]> {
    if together.is_empty() {
        return Ok([0; 4]);
    }
    let bytes: u64 = together.iter().map(|transfer| transfer.bytes()).sum();
    outln!(
        "  {} {} small files  {}",
        paint(
            Style::DIM,
            format!("[{}-{}/{total}]", number + 1, number + together.len())
        ),
        together.len(),
        paint(Style::DIM, file_size(bytes))
    );
    live::phase("Downloading small files via HTTPS");
    let results = download::fetch_all(together, token, |progress| match progress {
        Progress::Received(bytes) => {
            live::phase("Downloading small files via HTTPS");
            meter.received_small(bytes);
        }
        Progress::Checking => {
            live::phase("Verifying files");
        }
        _ => {}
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
    outln!("  {}", paint(Style::GREEN, text));
    let failed = errors.len();
    for line in failure_lines(errors) {
        outln!("  {} {line}", paint(Style::RED, "failed:"));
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
) -> Result<()> {
    let total: usize = jobs.iter().map(|job| job.transfers.len()).sum();
    let to_fetch: u64 = jobs.iter().map(Job::remaining).sum();
    let mut meter = Meter::new(to_fetch);
    let (mut number, mut fetched, mut present, mut failed) = (0, 0, 0, 0);
    // Whether Hugging Face refused a file for want of a login.
    let mut login = false;
    for (position, job) in jobs.iter().enumerate() {
        let (model, build) = (job.candidate.model().id(), job.candidate.build().file());
        live::phase("Preparing build");
        live::stage(vec![
            format!("Build {} of {}", position + 1, jobs.len()),
            model.to_owned(),
            build.to_owned(),
        ]);
        installed.record(model, build, &job.transfers)?;
        installed.save(root)?;
        outln!("{}", paint(Style::BOLD, model));

        // One small file is fetched like every other file.
        let together = download::small(&job.transfers);
        let [done, there, refused, asked] =
            fetch_small(&together, token, (number, total), &mut meter)?;
        login |= asked > 0;
        number += together.len();
        fetched += done;
        present += there;
        failed += refused;

        let by_torrent = fetch_from_torrent(job, root, upload, &mut meter);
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
                paint(Style::DIM, format!("[{number}/{total}]")),
                file_name(transfer),
                paint(Style::DIM, file_size(transfer.bytes()))
            );
            live::phase("Downloading via HTTPS");
            let result = download::fetch(transfer, token, |progress| meter.report(progress));
            match result {
                Ok(Outcome::AlreadyPresent) => {
                    present += 1;
                    outln!("  {}", paint(Style::DIM, "already there"));
                }
                Ok(_) => {
                    meter.finish(transfer.bytes());
                    fetched += 1;
                    let text = if transfer.sha256().is_some() {
                        "done, SHA-256 verified"
                    } else {
                        "done, size checked"
                    };
                    outln!("  {}", paint(Style::GREEN, text));
                }
                Err(error) => {
                    meter.finish(0);
                    failed += 1;
                    login |= needs_login(&error);
                    let reason = with_causes(&error);
                    outln!("  {} {reason}", paint(Style::RED, "failed:"));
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
        let command = super::command_for("verify", root);
        let text = format!(
            "The files that were already there were not checked again. Run `{command}` to check them."
        );
        outln!("{}", paint(Style::DIM, text));
    }
    if failed > 0 {
        return Err(failed_files(failed, total, login && token.is_none(), ""));
    }
    Ok(())
}

/// Reads the list that `analyse` saved in `home`, and checks that it was
/// made for this device. A list made for another device is refused unless
/// `any_device` is set.
///
/// With no saved list, assesses the detected hardware using the default
/// context. The result is only for this invocation; `analyse` manages the
/// saved list, including custom settings.
fn load_saved_list(home: &Path, catalogue: &Catalogue, any_device: bool) -> Result<SavedList> {
    let saved = match SavedList::load(&paths::saved_list(home)) {
        Ok(saved) => saved,
        Err(StoreError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            let hw = Hardware::detect().build().map_err(|error| {
                format!("{error}. Run `sea-oracle analyse --ram GIB` to set memory manually.")
            })?;
            let context = fit::DEFAULT_CONTEXT;
            let assessments = fit::assess(catalogue, &hw, context);
            return Ok(SavedList::from_assessments(
                Device::new(&hw, context, true),
                &assessments,
            ));
        }
        Err(StoreError::Outdated | StoreError::Device { .. }) => {
            return Err("the saved list is from another version of sea-oracle; \
                 run `sea-oracle analyse` again"
                .into());
        }
        Err(other) => return Err(other.into()),
    };
    let warn = |text: String| outln!("{}\n", paint(Style::YELLOW, text));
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
fn print_gated_notice(jobs: &[Job<'_>], with_token: bool) {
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
    outln!("{}", paint(Style::YELLOW, text));
}

/// Resolve a typed destination without trimming characters belonging to it.
fn edited_destination(text: &OsStr) -> PathBuf {
    let path = PathBuf::from(text);
    if let Some(text) = text.to_str() {
        if let Some(rest) = text.strip_prefix("~/") {
            return paths::expand("~").join(rest.trim_start_matches('/'));
        }
        if text == "~" {
            return paths::expand("~");
        }
    }
    std::path::absolute(&path).unwrap_or(path)
}

fn bypass_review(args: &Args, plan: &Result<Plan<'_>>) -> bool {
    args.dry_run || (args.yes && plan.as_ref().is_ok_and(|plan| plan.refused.is_none()))
}

/// Keep Browse and Review in the same alternate screen, returning to plain
/// output for the token prompt and the result.
fn pick_and_fetch<'a>(
    args: &Args,
    home: &Path,
    location: &Path,
    catalogue: &Catalogue,
    device: &Device,
    candidates: Vec<Candidate<'a>>,
    resumed: Option<Vec<bool>>,
) -> Result<()> {
    let cache = paths::likes(home);
    let popularity = Popularity::load(&cache);
    let mut refresh = None;
    let mut refresh_started = false;
    let editable = location.to_str().map_or_else(
        || location.as_os_str().to_owned(),
        |_| paths::display(location).into(),
    );
    let resolve = |text: &OsStr| {
        if text == editable.as_os_str() {
            location.to_owned()
        } else {
            edited_destination(text)
        }
    };
    let free = |text: &OsStr| hardware::free_disk(&resolve(text));
    let mut state = browse::State::new(
        candidates,
        args.usecase,
        &device_summary(device),
        &editable,
        popularity,
    );
    let mut on_review = resumed.is_some();
    if let Some(selected) = resumed {
        state.restore_selection(selected);
    }
    let mut terminal = Screen::open()?;
    let mut transport = Transport::from(args);
    loop {
        if !on_review {
            match browse::run(&mut terminal, &mut state, free, &mut refresh, |cached| {
                if args.dry_run || std::mem::replace(&mut refresh_started, true) {
                    None
                } else {
                    Refresh::start(catalogue, &cache, cached)
                }
            })? {
                browse::Flow::Quit => {
                    drop(terminal);
                    outln!("{}", paint(Style::DIM, "Nothing was downloaded."));
                    return Ok(());
                }
                browse::Flow::Interrupt => {
                    drop(terminal);
                    outln!("{}", paint(Style::DIM, "Nothing was downloaded."));
                    return Err(Interrupted.into());
                }
                _ => {}
            }
        }
        let root = resolve(state.location());
        let plan = Plan::load(
            state.candidates(),
            state.selected(),
            &root,
            transport.torrent,
        );
        if bypass_review(args, &plan) {
            drop(terminal);
            drop(refresh);
            if let Some(jobs) = review(args, plan?, &root, device, transport, true)? {
                return fetch(args, jobs, home, &root, device, transport);
            }
            return Ok(());
        }
        match review_interactively(&mut terminal, &mut state, &root, args, &mut transport, plan)? {
            Interactive::Start(jobs) => {
                drop(terminal);
                drop(refresh);
                return fetch(args, jobs, home, &root, device, transport);
            }
            Interactive::Back => {}
            Interactive::Folder => {
                state.apply(browse::Action::EditLocation, 1);
            }
            Interactive::Interrupted => {
                drop(terminal);
                outln!("{}", paint(Style::DIM, "Nothing was downloaded."));
                return Err(Interrupted.into());
            }
        }
        on_review = false;
    }
}

enum Interactive<'a> {
    Start(Vec<Job<'a>>),
    Back,
    Folder,
    Interrupted,
}

fn review_interactively<'a>(
    screen: &mut Screen,
    state: &mut browse::State<'a>,
    root: &Path,
    args: &Args,
    transport: &mut Transport,
    plan: Result<Plan<'a>>,
) -> Result<Interactive<'a>> {
    let prepare = |state: &browse::State<'a>, transport: Transport| {
        Plan::load(
            state.candidates(),
            state.selected(),
            root,
            transport.torrent,
        )
    };
    let mut plan = plan;
    let mut cursor = review_screen::Cursor::default();
    loop {
        let picks: Vec<_> = state
            .picks()
            .map(|(index, candidate, visible)| review_screen::Pick {
                index,
                repo: candidate.model().id(),
                build: candidate.build().file(),
                visible,
                gated: candidate.model().is_gated(),
            })
            .collect();
        let current = plan.as_ref().ok();
        let error = plan.as_ref().err().map(|error| with_causes(&**error));
        let location = state.location().to_string_lossy();
        let view = review_screen::View {
            picks: &picks,
            location: &location,
            sizes: current.map(|plan| (plan.bytes, plan.needed)),
            free: current.and_then(|plan| plan.free),
            problem: error
                .as_deref()
                .or_else(|| current.and_then(|plan| plan.refused.as_deref())),
            gated_missing: current.is_some_and(|plan| plan.gated_missing),
            torrent: transport.torrent
                && current.is_some_and(|plan| plan.jobs.iter().any(Job::asks_index)),
            upload: transport.upload,
            token: transport.token,
            can_toggle_torrent: !args.no_torrent,
            can_toggle_upload: transport.torrent && !args.no_seed,
        };
        match review_screen::run(screen, &view, &mut cursor)? {
            review_screen::Decision::Start => {
                return Ok(Interactive::Start(plan?.jobs));
            }
            review_screen::Decision::Back => return Ok(Interactive::Back),
            review_screen::Decision::Folder => return Ok(Interactive::Folder),
            review_screen::Decision::Interrupted => return Ok(Interactive::Interrupted),
            review_screen::Decision::Remove(index) => {
                state.remove_pick(index);
                plan = prepare(state, *transport);
            }
            review_screen::Decision::ToggleTorrent => {
                transport.torrent = !transport.torrent;
                plan = prepare(state, *transport);
            }
            review_screen::Decision::ToggleUpload => transport.upload = !transport.upload,
            review_screen::Decision::ToggleToken => transport.token = !transport.token,
        }
    }
}

/// Prints the plan before asking for consent. No token is requested and no
/// torrent or transfer is started until the user confirms.
fn review<'a>(
    args: &Args,
    plan: Plan<'a>,
    root: &Path,
    device: &Device,
    transport: Transport,
    can_prompt: bool,
) -> Result<Option<Vec<Job<'a>>>> {
    if plan.jobs.is_empty() {
        outln!(
            "{}",
            paint(Style::DIM, "No build matches. Nothing was downloaded.")
        );
        return Ok(None);
    }
    print_plan(&plan, device, root);
    print_transport(&plan.jobs, transport, args.dry_run);
    print_gated_notice(&plan.jobs, transport.token);

    if args.dry_run {
        outln!("{}", paint(Style::DIM, "Dry run: nothing was downloaded."));
    }
    if let Some(text) = plan.refused.as_deref() {
        return Err(format!("{text}{OTHER_LOCATION}").into());
    }
    if args.dry_run {
        return Ok(None);
    }
    if !args.yes {
        if !can_prompt {
            return Err("pass --yes to download without a question".into());
        }
        if !confirm("Start the download?", false)? {
            outln!("{}", paint(Style::DIM, "Nothing was downloaded."));
            return Ok(None);
        }
    }
    Ok(Some(plan.jobs))
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error for undetectable hardware without a saved list, an
/// unreadable or incompatible saved list, or an unsuccessful download.
pub(crate) fn run(args: &Args) -> Result<()> {
    let home =
        paths::oracle_home().ok_or("no home folder is known; set SEA_ORACLE_HOME to a folder")?;
    let location = args.location.path()?;
    let catalogue = Catalogue::load()?;
    let saved = load_saved_list(&home, &catalogue, args.any_device)?;
    let device = saved.device();
    let mut candidates = select::candidates(&catalogue, &saved);

    let use_tui = crate::interactive();
    let can_prompt = prompts_available();
    let (root, selected) = if let Some(preset) = args.preset() {
        (
            location,
            select::preselect(&candidates, preset, args.usecase),
        )
    } else if let Some((place, builds)) = stopped_download(args, &home, &location, can_prompt)? {
        select::add_builds(&mut candidates, &catalogue, &builds);
        let selected = selection_of(&candidates, &builds);
        let left_out = builds.len() - selected.iter().filter(|s| **s).count();
        if left_out > 0 {
            let text = format!(
                "{} no longer in the catalogue and left out of this download.",
                plural(left_out, "build")
            );
            outln!("{}", paint(Style::YELLOW, text));
        }
        if !selected.contains(&true) {
            forget_stopped(&place, args.dry_run);
        } else if use_tui && !args.dry_run && !args.yes {
            return pick_and_fetch(
                args,
                &home,
                &place,
                &catalogue,
                device,
                candidates,
                Some(selected),
            );
        }
        (place, selected)
    } else if use_tui {
        return pick_and_fetch(args, &home, &location, &catalogue, device, candidates, None);
    } else {
        let Some(selected) = plain_pick::pick(&candidates, args.usecase)? else {
            outln!("{}", paint(Style::DIM, "Nothing was downloaded."));
            return Ok(());
        };
        (location, selected)
    };
    let transport = Transport::from(args);
    let plan = Plan::load(&candidates, &selected, &root, transport.torrent)?;
    if let Some(jobs) = review(args, plan, &root, device, transport, can_prompt)? {
        fetch(args, jobs, &home, &root, device, transport)?;
    }
    Ok(())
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
    transport: Transport,
) -> Result<()> {
    curl::check()?;
    let token = transport.token.then(obtain_token).transpose()?;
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
    remember_location(home, root)?;
    download::save_pending(root, &[builds.as_slice(), &others].concat())?;
    let screen = if args.plain || !crate::interactive() {
        None
    } else {
        let info = vec![
            format!("for {}", device_summary(device)),
            format!("Location  {}", single_line(&paths::display(root))),
        ];
        live::start(
            "sea-oracle download",
            info,
            STOP_HINT,
            crate::terminal::interrupt_foreground,
        )
    };
    if transport.torrent && jobs.iter().any(Job::asks_index) {
        live::phase("Finding torrent sources");
        let text = "Asking the torrent index ...";
        outln!("{}", paint(Style::DIM, text));
        let answered = find_mirrors(&mut jobs);
        print_torrents(&jobs, answered);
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
    let result = execute(
        &jobs,
        token.as_ref(),
        root,
        &mut installed,
        transport.upload,
    );
    drop(screen);
    if result.is_ok() {
        if others.is_empty() {
            download::clear_pending(root);
        } else {
            download::save_pending(root, &others)?;
        }
        outln!(
            "{}",
            paint(
                Style::GREEN,
                format!(
                    "Download complete · {} at {}",
                    plural(jobs.len(), "build"),
                    single_line(&paths::display(root)),
                )
            )
        );
        launch::show(&jobs, root);
    }
    result
}

/// Keep the exact path, so the next run can find a stopped download even
/// when it began without a saved list or has a non-text destination.
fn remember_location(home: &Path, root: &Path) -> Result<()> {
    std::fs::create_dir_all(home)
        .and_then(|()| {
            oracle_core::write_atomic(&paths::last_location(home), root.as_os_str().as_bytes())
        })
        .map_err(|error| {
            format!(
                "could not remember the download location in {}: {error}",
                single_line(&paths::display(home)),
            )
            .into()
        })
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
    fn the_review_plan_refuses_an_unreadable_record_and_a_file_destination() {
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
        let fine = Plan::load(&candidates, &[true], &place, true).unwrap();
        std::fs::write(place.join("installed.csv"), b"garbage\n").unwrap();
        let record = Plan::load(&candidates, &[true], &place, true)
            .err()
            .unwrap();
        let file = place.join("installed.csv");
        let blocked = Plan::load(&candidates, &[true], &file, true);
        let yes = Args {
            yes: true,
            ..Args::default()
        };
        let dry_run = Args {
            dry_run: true,
            ..Args::default()
        };
        assert!(!bypass_review(&yes, &blocked));
        assert!(bypass_review(&dry_run, &blocked));
        assert!(bypass_review(&yes, &Ok(fine)));
        let not_a_folder = blocked.err().unwrap();
        std::fs::remove_dir_all(&place).unwrap();

        assert!(record.to_string().contains("installed.csv"), "{record}");
        assert!(
            not_a_folder
                .to_string()
                .contains("is a file and not a folder"),
            "{not_a_folder}"
        );
    }

    #[test]
    fn first_external_destination_is_remembered_exactly_and_found_without_prompts() {
        let temp = fixtures::temp("first-external");
        let home = temp.join("fresh-home");
        let root = temp.join("external\t ");
        let pending = [("pub/model", "a.gguf")];
        download::save_pending(&root, &pending).unwrap();
        remember_location(&home, &root).unwrap();
        let default = paths::models(&home);

        let refused = stopped_download(&Args::default(), &home, &default, false).unwrap_err();
        assert!(refused.to_string().contains("--yes"));

        let dry_run = Args {
            dry_run: true,
            ..Args::default()
        };
        let found = stopped_download(&dry_run, &home, &default, false)
            .unwrap()
            .unwrap();
        assert_eq!(found.0, root);
        assert_eq!(found.1, [("pub/model".to_owned(), "a.gguf".to_owned())]);

        let native = temp.join(OsStr::from_bytes(b"external-\xff"));
        remember_location(&home, &native).unwrap();
        assert_eq!(
            std::fs::read(paths::last_location(&home)).unwrap(),
            native.as_os_str().as_bytes()
        );

        let blocked = temp.join("blocked-home");
        std::fs::write(&blocked, b"not a directory").unwrap();
        assert!(
            remember_location(&blocked, &root)
                .unwrap_err()
                .to_string()
                .contains("could not remember the download location")
        );
        std::fs::remove_dir_all(&temp).unwrap();
    }

    #[test]
    fn edited_destination_does_not_trim_native_path_components() {
        let text = OsStr::new("/external/with\ttab /new folder ");
        assert_eq!(edited_destination(text), Path::new(text));
    }

    #[test]
    fn a_noninteractive_plan_requires_yes_only_for_a_write() {
        let catalogue = fixtures::catalogue(
            "pub/model,f,moe,,high,1,stock,,\npub/gated,f,moe,,high,1,stock,gated,\n",
            "pub/model,a.gguf,gguf,1,0,rev\npub/gated,b.gguf,gguf,1,0,rev\n",
            "",
            "",
        )
        .with_files(&format!(
            "{}pub/model,a.gguf,a.gguf,5,\npub/gated,b.gguf,b.gguf,7,\n",
            fixtures::FILES
        ))
        .unwrap();
        let saved = SavedList::from_assessments(Device::new(&pc(), Gib::new(2.0), true), &[]);
        let candidates = select::candidates(&catalogue, &saved);
        let root = fixtures::temp("write-consent");
        let assess = |args: Args| {
            let transport = Transport::from(&args);
            let plan = Plan::load(&candidates, &[true, true], &root, transport.torrent).unwrap();
            review(&args, plan, &root, saved.device(), transport, false)
        };

        let refused = assess(Args::default()).err().unwrap();
        assert!(refused.to_string().contains("--yes"));
        assert!(
            assess(Args {
                dry_run: true,
                ..Args::default()
            })
            .unwrap()
            .is_none()
        );
        let approved = assess(Args {
            yes: true,
            ..Args::default()
        })
        .unwrap()
        .unwrap();
        assert_eq!(approved.len(), 2);
        assert!(!root.exists());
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
        let offered = || {
            stopped_download(&args, &home, &place, false)
                .unwrap()
                .is_some()
        };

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
