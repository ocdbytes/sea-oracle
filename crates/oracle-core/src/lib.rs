//! Core logic of `sea-oracle`.
//!
//! The crate answers two questions: which models of a catalogue can a given
//! machine run, and how are their files fetched. It has eight parts:
//!
//! - [`catalogue`] holds the models, their downloadable builds, the inference
//!   engines and the files each engine loads. The data comes from four CSV
//!   files that are compiled into the crate.
//! - [`hardware`] describes the memory and disk of a machine and detects them.
//! - [`fit`] applies the memory rules and returns the [`fit::Assessment`]s of
//!   every model.
//! - [`store`] saves the builds that run on a machine, and reads them back.
//! - [`download`] chooses builds and fetches their files from Hugging Face.
//! - [`installed`] holds the record of the files that were downloaded to one
//!   location.
//! - [`update`] compares that record with the files on Hugging Face now.
//! - [`popularity`] fetches the current likes of the repos from Hugging Face,
//!   and falls back to the numbers of the catalogue.
//!
//! The crate prints nothing and reads no command line. `oracle-cli` does
//! both. A download runs `curl`, which draws its own progress. `models.md`
//! section 12 explains the memory rules and gives the source for each one.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod catalogue;
mod csv;
pub mod download;
pub mod fit;
pub mod hardware;
pub mod installed;
pub mod mirror;
pub mod popularity;
pub mod store;
pub mod torrent;
mod units;
pub mod update;

pub use units::{Gib, ParseGibError};

#[cfg(test)]
pub(crate) mod fixtures {
    pub(crate) const MODELS: &str =
        "model,family,arch,essential,credibility,likes,category,notes,one_build_file\n";
    pub(crate) const BUILDS: &str = "model,build_file,format,build_gib,table_gib,revision\n";
    pub(crate) const FILES: &str = "model,build_file,path,bytes,sha256\n";
    pub(crate) const SUPPORT: &str = "engine,family,formats,publishers,apple,cpu_only,methods\n";

    pub(crate) fn catalogue(
        models: &str,
        builds: &str,
        engines: &str,
        support: &str,
    ) -> crate::catalogue::Catalogue {
        crate::catalogue::Catalogue::from_csv(
            &format!("{MODELS}{models}"),
            &format!("{BUILDS}{builds}"),
            &format!("engine\n{engines}"),
            &format!("{SUPPORT}{support}"),
        )
        .unwrap()
    }

    pub(crate) fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("oracle-{name}-{}", std::process::id()))
    }
}
