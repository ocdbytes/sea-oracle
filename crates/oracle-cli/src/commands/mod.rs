//! The commands of `sea-oracle`.
//!
//! Each command has its own file or folder. It defines an `Args` struct with
//! its options, which `clap` parses, and a `run` function. To add a command,
//! add it here: its module, one variant of [`Command`] and one arm in [`run`].

pub(crate) mod analyse;
pub(crate) mod download;
pub(crate) mod live;
mod progress;
pub(crate) mod seed;
pub(crate) mod update;
pub(crate) mod verify;

use std::error::Error;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

use crossterm::cursor::Show;
use crossterm::execute;
use crossterm::terminal::{self, LeaveAlternateScreen};

use oracle_core::installed::Installed;

use crate::paths;
use crate::style::{Painter, Style};

/// The result of a command. `main` prints the error with its causes.
pub(crate) type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Debug, clap::Subcommand)]
pub(crate) enum Command {
    /// List the catalogue models that this machine can run
    ///
    /// Detects the memory and disk of the machine and groups the model builds
    /// by how they run: natively, with one of three fixes, or not at all. It
    /// saves the builds that run, so that `sea-oracle download` can offer them.
    #[command(alias = "analyze")]
    Analyse(analyse::Args),

    /// Download model builds, by BitTorrent or from Hugging Face
    ///
    /// Run `sea-oracle analyse` first: it saves the builds that this machine
    /// runs. Without --essential, --supported or --all, a screen opens where
    /// you pick the builds and the download location. A large file comes by
    /// BitTorrent first when a torrent mirror holds it, and from Hugging
    /// Face otherwise. On a terminal, a screen shows the progress.
    Download(download::Args),

    /// Check downloaded files against the sizes and SHA-256 of their record
    ///
    /// Checks every file that `download` or `update` recorded in the
    /// download location. `download` checks a file when it fetches it. Use
    /// this command to check the files again later. It only reads.
    Verify(verify::Args),

    /// Fetch the files of downloaded builds that changed on Hugging Face
    ///
    /// Compares the hash of every downloaded file with the file that its
    /// repo holds now, and lists what changed. After you confirm, it fetches
    /// each changed file, checks it and puts it in place of the old one.
    Update(update::Args),

    /// Upload downloaded builds to other peers by BitTorrent
    ///
    /// Seeds the files of the download location that a torrent holds, until
    /// you stop it. It reads the files where they are and writes nothing to
    /// them. A repo is seeded only when its licence is Apache-2.0 or MIT
    /// and it is not gated.
    Seed(seed::Args),
}

/// Runs `command`, and styles its output with `paint`.
///
/// # Errors
///
/// Returns the error of the command.
pub(crate) fn run(command: &Command, paint: Painter) -> Result<()> {
    match command {
        Command::Analyse(args) => analyse::run(args, paint),
        Command::Download(args) => download::run(args, paint),
        Command::Verify(args) => verify::run(args, paint),
        Command::Update(args) => update::run(args, paint),
        Command::Seed(args) => seed::run(args, paint),
    }
}

/// Formats a count with its noun: `1 file`, `3 files`.
pub(crate) fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// The terminal is as the shell left it.
const NORMAL: u8 = 0;
/// Raw mode is on: keys are not shown, and Ctrl-C is a key and no signal.
pub(crate) const RAW: u8 = 1;
/// Raw mode is on, the alternate screen is shown, and the cursor is hidden.
pub(crate) const FULL_SCREEN: u8 = 2;

/// What a screen or a prompt changed on the terminal and has not put back.
/// `Relaxed` is enough: nothing else is read through the value.
static TERMINAL: AtomicU8 = AtomicU8::new(NORMAL);

/// Notes that the terminal is now in `state`: [`RAW`] or [`FULL_SCREEN`].
pub(crate) fn terminal_is(state: u8) {
    TERMINAL.store(state, Ordering::Relaxed);
}

/// Puts the terminal back as the shell left it, when a screen or a prompt
/// changed it.
pub(crate) fn restore_terminal() {
    let state = TERMINAL.swap(NORMAL, Ordering::Relaxed);
    // Nothing useful can be done when the terminal cannot be restored.
    if state == FULL_SCREEN {
        let _ = execute!(std::io::stdout(), Show, LeaveAlternateScreen);
    }
    if state != NORMAL {
        let _ = terminal::disable_raw_mode();
    }
}

/// Returns the text of `error` followed by the text of each of its causes,
/// separated by `: `.
pub(crate) fn with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    text
}

/// Shortens `text` to `width` characters and marks the cut with `…`.
pub(crate) fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let kept: String = text.chars().take(width - 1).collect();
    format!("{kept}…")
}

/// What a command prints for a location without recorded builds.
const NO_RECORD: &str = "No downloaded build is recorded there. `sea-oracle download` writes the record. \
     For builds that an older version downloaded, run the same download command again: \
     it skips the files that are there and records them.";

/// Reads the record of the download location `root` and prints the
/// location, for `verify`, `update` and `seed`.
///
/// Returns `None` when the record holds no file. A line then says so, and
/// the command has nothing to do.
///
/// # Errors
///
/// Returns an error when the location is not a folder, and when the record
/// is there and cannot be read.
pub(crate) fn load_record(root: &Path, paint: Painter) -> Result<Option<Installed>> {
    if !root.is_dir() {
        return Err(format!(
            "the location {} is not there; `sea-oracle download` creates it",
            paths::display(root, paths::env)
        )
        .into());
    }
    let installed = Installed::load(root)?;
    outln!(
        "{}{}",
        paint.paint(Style::DIM, "Location  "),
        paths::display(root, paths::env)
    );
    if installed.files().is_empty() {
        outln!("{NO_RECORD}");
        return Ok(None);
    }
    Ok(Some(installed))
}

/// Returns the error of `download` or `update` after `failed` of `total`
/// files failed.
///
/// `token_sent` says whether a token was sent: without one, the text names
/// the option that a gated repo needs. `note` is a sentence about what the
/// failed files left behind, or empty.
pub(crate) fn failed_files(
    failed: usize,
    total: usize,
    token_sent: bool,
    note: &str,
) -> Box<dyn Error> {
    let hint = if token_sent {
        ""
    } else {
        " A gated repo needs --with-hf-token."
    };
    format!(
        "{failed} of {} failed.{hint} Each failed line above gives the reason. \
         {note}Run the command again when it is fixed.",
        plural(total, "file")
    )
    .into()
}

/// Parses the options of one command from `line`, for the tests.
#[cfg(test)]
pub(crate) fn parse<A: clap::Args>(line: &str) -> std::result::Result<A, clap::Error> {
    #[derive(clap::Parser)]
    struct Wrapper<A: clap::Args> {
        #[command(flatten)]
        args: A,
    }
    let words = std::iter::once("sea-oracle").chain(line.split_whitespace());
    <Wrapper<A> as clap::Parser>::try_parse_from(words).map(|wrapper| wrapper.args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_to_the_width_with_a_mark() {
        assert_eq!(clip("abcdef", 6), "abcdef");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abcdef", 1), "…");
        assert_eq!(clip("abcdef", 0), "");
    }

    #[test]
    fn an_error_is_printed_with_its_causes() {
        let cause = std::io::Error::other("No space left on device");
        let error = oracle_core::installed::RecordError::Io {
            path: "/models/installed.csv".into(),
            source: cause,
        };
        assert_eq!(
            with_causes(&error),
            "cannot use /models/installed.csv: No space left on device"
        );
        let plain = std::io::Error::other("no cause");
        assert_eq!(with_causes(&plain), "no cause");
    }

    #[test]
    fn a_location_that_is_not_a_folder_is_an_error_and_not_an_empty_record() {
        let paint = Painter::stdout(clap::ColorChoice::Never);
        let missing = crate::fixtures::temp("no-location");
        let error = load_record(&missing, paint).unwrap_err().to_string();
        assert!(error.contains("is not there"), "{error}");
    }

    #[test]
    fn failed_files_name_the_token_option_only_when_no_token_was_sent() {
        assert_eq!(
            failed_files(2, 9, false, "").to_string(),
            "2 of 9 files failed. A gated repo needs --with-hf-token. Each failed line above \
             gives the reason. Run the command again when it is fixed."
        );
        assert_eq!(
            failed_files(1, 3, true, "The old files are still in place. ").to_string(),
            "1 of 3 files failed. Each failed line above gives the reason. The old files are \
             still in place. Run the command again when it is fixed."
        );
        assert!(
            failed_files(1, 1, true, "")
                .to_string()
                .starts_with("1 of 1 file failed.")
        );
    }
}
