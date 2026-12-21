//! The commands of `sea-oracle`.
//!
//! Each command has its own file or folder. It defines an `Args` struct with
//! its options, which `clap` parses, and a `run` function. To add a command,
//! add it here: its module, one variant of [`Command`] and one arm in [`run`].

pub(crate) mod analyse;
pub(crate) mod download;
pub(crate) mod seed;
pub(crate) mod serve;
pub(crate) mod update;
pub(crate) mod verify;

use std::error::Error;
use std::path::Path;

use oracle_core::Gib;
use oracle_core::download::{DownloadError, Obstacle, obstacles};
use oracle_core::hardware;
use oracle_core::hub::{self, Token};
use oracle_core::installed::Installed;

use crate::format::{gib, plural};
use crate::paths;
use crate::style::{Style, paint};
use crate::terminal::read_secret;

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
    /// Uses a saved analysis when present and detects this machine otherwise.
    /// Without --essential, --supported or --all, pick the builds and the
    /// download location on a screen. Review the plan before starting.
    /// A large file comes by BitTorrent first when a mirror holds it, and
    /// from Hugging Face otherwise. On a terminal, a screen shows progress.
    Download(download::Args),

    /// Check downloaded files against the sizes and SHA-256 of their record
    ///
    /// Checks every file that `download` or `update` recorded in the
    /// download location. `download` checks a file when it fetches it. Use
    /// this command to check the files again later. It only reads unless
    /// you pass --repair to fetch replacements for failed files.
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

    /// Serve a model already on disk, or configure local client harnesses
    Serve(Box<serve::Args>),
}

/// Runs `command`.
///
/// # Errors
///
/// Returns the error of the command.
pub(crate) fn run(
    command: &Command,
    cancellation: Option<&oracle_core::serve::Cancellation>,
) -> Result<()> {
    match command {
        Command::Analyse(args) => analyse::run(args),
        Command::Download(args) => download::run(args),
        Command::Verify(args) => verify::run(args),
        Command::Update(args) => update::run(args),
        Command::Seed(args) => seed::run(args),
        Command::Serve(args) => serve::run(args, cancellation),
    }
}

/// Returns the `sea-oracle` command `command` for the location `root`, for
/// advice: `sea-oracle download --dir LOCATION`, with the location as one
/// word of the shell.
pub(crate) fn command_for(command: &str, root: &Path) -> String {
    format!(
        "sea-oracle {command} --dir {}",
        shell_word(&paths::display(root))
    )
}

/// Quotes a shell argument for a command we show but do not run.
fn shell_word(text: &str) -> String {
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._~-".contains(c))
    {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// Returns why the location `root` cannot be used when something other than
/// a folder, such as a file, is in its place.
pub(crate) fn not_a_folder(root: &Path) -> Option<String> {
    (root.exists() && !root.is_dir()).then(|| {
        format!(
            "the location {} is a file and not a folder; choose a folder with --dir or --disk",
            paths::display(root)
        )
    })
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
pub(crate) fn load_record(root: &Path) -> Result<Option<Installed>> {
    if let Some(problem) = not_a_folder(root) {
        return Err(problem.into());
    }
    if !root.is_dir() {
        return Err(format!(
            "the location {} is not there; `sea-oracle download` creates it",
            paths::display(root)
        )
        .into());
    }
    let installed = Installed::load(root)?;
    outln!(
        "{}{}",
        paint(Style::DIM, "Location  "),
        oracle_tui::tui::single_line(&paths::display(root))
    );
    if installed.files().is_empty() {
        outln!("{NO_RECORD}");
        return Ok(None);
    }
    Ok(Some(installed))
}

/// Returns true when Hugging Face refused a file for want of a login or of
/// access: the repo is gated.
pub(crate) fn needs_login(error: &DownloadError) -> bool {
    matches!(
        error,
        DownloadError::Http {
            status: 401 | 403,
            ..
        }
    )
}

/// Returns the error of `download` or `update` after `failed` of `total`
/// files failed.
///
/// `login` says that a file was refused for want of a login and no token
/// was sent: the text then names the option that a gated repo needs. `note`
/// is a sentence about what the failed files left behind, or empty.
pub(crate) fn failed_files(failed: usize, total: usize, login: bool, note: &str) -> Box<dyn Error> {
    let hint = if login {
        " A gated repo needs --with-hf-token."
    } else {
        ""
    };
    format!(
        "{failed} of {} failed.{hint} Each failed line above gives the reason. \
         {note}Run the command again when it is fixed.",
        plural(total, "file")
    )
    .into()
}

/// Finds the Hugging Face token of the user, or asks for it, and checks
/// that Hugging Face accepts it.
///
/// # Errors
///
/// Returns an error when no token is given or Hugging Face refuses it.
pub(crate) fn obtain_token() -> Result<Token> {
    let read = |path: &Path| std::fs::read_to_string(path).ok();
    let (token, source) = match Token::detect(paths::env, read) {
        Some(token) => (token, "Using your Hugging Face login."),
        None => {
            outln!("No Hugging Face login was found on this machine.");
            let text =
                read_secret("Hugging Face token (not shown): ")?.ok_or("no token was entered")?;
            let token = Token::new(&text).ok_or("that is not a valid token")?;
            (token, "Using the token you entered.")
        }
    };
    if !hub::token_is_accepted(&token)? {
        return Err("Hugging Face did not accept the token".into());
    }
    outln!("{}", paint(Style::DIM, source));
    Ok(token)
}

/// Says why a location cannot take the files of a command.
pub(crate) fn obstacle_text(obstacle: Obstacle) -> String {
    match obstacle {
        Obstacle::TooLittleSpace { needed } => format!(
            "The location has too little free space for {}.",
            gib(needed)
        ),
        Obstacle::FilesTooLarge { count } => format!(
            "The location is on a FAT file system, which cannot hold a file of 4 GiB or more \
             ({} of that size to fetch).",
            plural(count, "file")
        ),
    }
}

/// Returns why the location `root` cannot take the files that `download`
/// or `update` is about to fetch, ending with `advice`, or `None` when it
/// can. The real run stops with this text before it fetches, and a dry run
/// ends with it, after its plan.
///
/// `sizes` holds the bytes of each file to fetch, `needed` the space that
/// they take while they are fetched, and `free` the free space of the
/// location. A location refuses files that need more than the free space,
/// or a file that is larger than the largest file of its file system.
pub(crate) fn refusal(
    root: &Path,
    sizes: &[u64],
    needed: u64,
    free: Option<Gib>,
    advice: &str,
) -> Option<String> {
    let limit = hardware::mount_of(root).and_then(|mount| mount.file_limit());
    let problems: Vec<String> = obstacles(sizes, needed, free, limit)
        .into_iter()
        .map(obstacle_text)
        .collect();
    (!problems.is_empty()).then(|| format!("{}{advice}", problems.join(" ")))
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
    fn a_location_that_is_not_a_folder_is_an_error_and_not_an_empty_record() {
        let missing = crate::fixtures::temp("no-location");
        let error = load_record(&missing).unwrap_err().to_string();
        assert!(error.contains("is not there"), "{error}");
        // A file in its place is named as a file: `download` cannot create
        // the folder there.
        std::fs::write(&missing, b"").unwrap();
        let error = load_record(&missing).unwrap_err().to_string();
        std::fs::remove_file(&missing).unwrap();
        assert!(error.contains("is a file and not a folder"), "{error}");
    }

    #[test]
    fn a_location_without_room_is_refused_with_the_advice() {
        let root = std::env::temp_dir();
        let needed = 2 << 30;
        assert_eq!(
            refusal(&root, &[needed], needed, Some(Gib::new(8.0)), " Advice."),
            None
        );
        assert_eq!(
            refusal(&root, &[needed], needed, Some(Gib::new(1.0)), " Advice."),
            Some("The location has too little free space for 2.0 GiB. Advice.".to_owned())
        );
    }

    #[test]
    fn an_obstacle_of_a_location_is_said_in_one_sentence() {
        assert_eq!(
            obstacle_text(Obstacle::TooLittleSpace { needed: 8 << 30 }),
            "The location has too little free space for 8.0 GiB."
        );
        assert_eq!(
            obstacle_text(Obstacle::FilesTooLarge { count: 1 }),
            "The location is on a FAT file system, which cannot hold a file of 4 GiB or more \
             (1 file of that size to fetch)."
        );
    }

    #[test]
    fn the_advice_names_the_location_as_a_shell_word() {
        assert_eq!(
            command_for("download", Path::new("/mnt/models")),
            "sea-oracle download --dir /mnt/models"
        );
        assert_eq!(
            command_for("download", Path::new("/mnt/my models/it's")),
            r"sea-oracle download --dir '/mnt/my models/it'\''s'"
        );
    }

    #[test]
    fn only_a_refusal_for_want_of_a_login_asks_for_a_token() {
        let http = |status| DownloadError::Http {
            url: "https://huggingface.co/pub/model/resolve/rev/a".to_owned(),
            status,
        };
        assert!(needs_login(&http(401)) && needs_login(&http(403)));
        assert!(!needs_login(&http(404)));
        let curl = DownloadError::Curl {
            url: "u".to_owned(),
            code: Some(7),
        };
        assert!(!needs_login(&curl));
    }

    #[test]
    fn failed_files_name_the_token_option_only_when_a_login_was_asked_for() {
        assert_eq!(
            failed_files(2, 9, true, "").to_string(),
            "2 of 9 files failed. A gated repo needs --with-hf-token. Each failed line above \
             gives the reason. Run the command again when it is fixed."
        );
        assert_eq!(
            failed_files(1, 3, false, "The old files are still in place. ").to_string(),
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
