//! The commands of `sea-oracle`.
//!
//! Each command has its own file or folder. It defines an `Args` struct with
//! its options, which `clap` parses, and a `run` function. To add a command,
//! add it here: its module, one variant of [`Command`] and one arm in [`run`].

pub mod analyse;
pub mod download;
pub mod live;
mod progress;
pub mod seed;
pub mod update;
pub mod verify;

use std::error::Error;

use crate::style::Painter;

pub type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Debug, clap::Subcommand)]
pub enum Command {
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

pub fn run(command: &Command, paint: Painter) -> Result<()> {
    match command {
        Command::Analyse(args) => analyse::run(args, paint),
        Command::Download(args) => download::run(args, paint),
        Command::Verify(args) => verify::run(args, paint),
        Command::Update(args) => update::run(args, paint),
        Command::Seed(args) => seed::run(args, paint),
    }
}

pub(crate) fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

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
