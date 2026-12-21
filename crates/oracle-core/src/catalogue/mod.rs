//! The catalogue of models, builds and inference engines.
//!
//! The data lives in five CSV files in the `data` folder of the repository.
//! They are compiled into the crate, so a binary carries the catalogue it was
//! built with:
//!
//! - `data/models.csv` has one row per model repo.
//! - `data/builds.csv` has one row per downloadable build of a repo.
//! - `data/files.csv` has one row per file of a build.
//! - `data/engines.csv` has one row per inference engine.
//! - `data/support.csv` has one row per engine and model family, and says which
//!   files of that family the engine loads and which methods it offers.
//!
//! `models.md` sections 11 and 12 specify the columns.

mod build;
mod engine;
mod error;
mod model;
mod named;

use std::collections::HashMap;

use crate::csv;
use engine::Support;

pub(crate) use build::gguf_shard;
pub use build::{Build, File, Format};
pub use engine::{Engine, Method};
pub use error::CatalogueError;
pub use model::{Category, Credibility, Model};
pub use named::UnknownValueError;
pub(crate) use named::named;

const MODELS_FILE: &str = "data/models.csv";
const BUILDS_FILE: &str = "data/builds.csv";
const FILES_FILE: &str = "data/files.csv";
const ENGINES_FILE: &str = "data/engines.csv";
const SUPPORT_FILE: &str = "data/support.csv";

// ponytail: the files sit outside the crate directory, so the crate cannot be
// published to a registry as it is. Copy them into the crate when that is
// needed.
const MODELS_CSV: &str = include_str!("../../../../data/models.csv");
const BUILDS_CSV: &str = include_str!("../../../../data/builds.csv");
const FILES_CSV: &str = include_str!("../../../../data/files.csv");
const ENGINES_CSV: &str = include_str!("../../../../data/engines.csv");
const SUPPORT_CSV: &str = include_str!("../../../../data/support.csv");

/// Reads a flag column: `yes` is true, and `no` or an empty field is false.
///
/// # Errors
///
/// Returns an error when the file has no such column or the field holds
/// another text.
fn flag(row: &csv::Record, column: &str) -> Result<bool, CatalogueError> {
    match row.text(column)? {
        "yes" => Ok(true),
        "no" | "" => Ok(false),
        other => Err(row.invalid(column, UnknownValueError::new(other))),
    }
}

/// The models and engines that `sea-oracle` knows.
#[derive(Clone, Debug)]
pub struct Catalogue {
    models: Vec<Model>,
    engines: Vec<Engine>,
}

impl Catalogue {
    /// Loads the catalogue that was compiled into the crate.
    ///
    /// # Errors
    ///
    /// Returns an error when a file is malformed, a value cannot be parsed or
    /// a model has no build.
    pub fn load() -> Result<Self, CatalogueError> {
        Self::from_csv(MODELS_CSV, BUILDS_CSV, ENGINES_CSV, SUPPORT_CSV)?.with_files(FILES_CSV)
    }

    /// Adds the files of every build from the text of `data/files.csv`.
    ///
    /// A row for a model or build that the catalogue does not hold is
    /// ignored.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is malformed or a size cannot be parsed.
    pub fn with_files(mut self, files: &str) -> Result<Self, CatalogueError> {
        // The place of every build, so that a row finds its build without a
        // search through all models. The first build with a name is kept.
        let mut places: HashMap<(&str, &str), (usize, usize)> = HashMap::new();
        for (model_index, model) in self.models.iter().enumerate() {
            for (build_index, build) in model.builds.iter().enumerate() {
                places
                    .entry((model.id.as_str(), build.file.as_str()))
                    .or_insert((model_index, build_index));
            }
        }
        let mut found = Vec::new();
        for row in &csv::read(FILES_FILE, files)? {
            let sha256 = row.text("sha256")?;
            let file = File {
                path: row.text("path")?.to_owned(),
                bytes: row.parse("bytes")?,
                sha256: (!sha256.is_empty()).then(|| sha256.to_owned()),
            };
            if let Some(&place) = places.get(&(row.text("model")?, row.text("build_file")?)) {
                found.push((place, file));
            }
        }
        for ((model, build), file) in found {
            self.models[model].builds[build].files.push(file);
        }
        Ok(self)
    }

    /// Builds a catalogue from the text of the four CSV files.
    ///
    /// # Errors
    ///
    /// Returns an error when a text is malformed, a value cannot be parsed,
    /// a model has no build, `one_build_file` names no build of its model or
    /// a support entry names an unknown engine.
    pub fn from_csv(
        models: &str,
        builds: &str,
        engines: &str,
        support: &str,
    ) -> Result<Self, CatalogueError> {
        let builds = csv::read(BUILDS_FILE, builds)?
            .iter()
            .map(|row| {
                let build = Build::new(
                    row.text("build_file")?,
                    row.parse("format")?,
                    row.parse("build_gib")?,
                    row.parse("table_gib")?,
                );
                let revision = row.text("revision")?.to_owned();
                Ok((row.text("model")?.to_owned(), build, revision))
            })
            .collect::<Result<Vec<_>, CatalogueError>>()?;

        let models = csv::read(MODELS_FILE, models)?
            .iter()
            .map(|row| {
                let id = row.text("model")?;
                let mut rows = builds.iter().filter(|(model, ..)| model == id).peekable();
                let Some((_, _, revision)) = rows.peek() else {
                    return Err(CatalogueError::MissingBuilds {
                        model: id.to_owned(),
                    });
                };
                let revision = revision.clone();
                let builds: Vec<Build> = rows.map(|(_, build, _)| build.clone()).collect();
                // `one_build_file` can carry a folder. A build is named by
                // its file name alone.
                let one_build = row.text("one_build_file")?;
                let name = one_build.rsplit('/').next().unwrap_or(one_build);
                let default_build = match builds.iter().position(|build| build.file() == name) {
                    Some(index) => index,
                    // An empty field and `whole repo` name no file.
                    None if matches!(one_build, "" | "whole repo") => 0,
                    None => {
                        let unknown = UnknownValueError::new(one_build);
                        return Err(row.invalid("one_build_file", unknown));
                    }
                };
                let moe = match row.text("arch")? {
                    "moe" => true,
                    "dense" => false,
                    other => return Err(row.invalid("arch", UnknownValueError::new(other))),
                };
                let verified = match row.optional("verified") {
                    Some("verified") => true,
                    Some("non-verified") | None => false,
                    Some(other) => {
                        return Err(row.invalid("verified", UnknownValueError::new(other)));
                    }
                };
                Ok(Model {
                    id: id.to_owned(),
                    family: row.text("family")?.to_owned(),
                    moe,
                    essential: flag(row, "essential")?,
                    credibility: row.parse("credibility")?,
                    likes: row.parse("likes")?,
                    data_date: row.optional("data_date").unwrap_or_default().to_owned(),
                    category: row.parse("category")?,
                    gated: row
                        .text("notes")?
                        .split(';')
                        .any(|note| note.trim().eq_ignore_ascii_case("gated")),
                    verified,
                    license: row.optional("license").unwrap_or_default().to_owned(),
                    revision,
                    default_build,
                    builds,
                })
            })
            .collect::<Result<Vec<_>, CatalogueError>>()?;

        let mut engines = csv::read(ENGINES_FILE, engines)?
            .iter()
            .map(|row| {
                Ok(Engine {
                    name: row.text("engine")?.to_owned(),
                    support: Vec::new(),
                })
            })
            .collect::<Result<Vec<_>, CatalogueError>>()?;

        for row in &csv::read(SUPPORT_FILE, support)? {
            // An empty `methods` field means the engine loads the files and
            // offers no method for a build that is larger than GPU memory.
            let methods = row
                .text("methods")?
                .split(';')
                .filter(|name| !name.is_empty())
                .map(|name| name.parse().map_err(|e| row.invalid("methods", e)))
                .collect::<Result<Vec<Method>, CatalogueError>>()?;
            let formats = row
                .text("formats")?
                .split(';')
                .map(|name| name.parse().map_err(|e| row.invalid("formats", e)))
                .collect::<Result<Vec<Format>, CatalogueError>>()?;
            let name = row.text("engine")?;
            let engine = engines
                .iter_mut()
                .find(|engine| engine.name == name)
                .ok_or_else(|| row.invalid("engine", UnknownValueError::new(name)))?;
            engine.support.push(Support {
                family: row.text("family")?.to_owned(),
                formats,
                publishers: row
                    .text("publishers")?
                    .split(';')
                    .map(str::to_owned)
                    .collect(),
                apple: flag(row, "apple")?,
                cpu_only: flag(row, "cpu_only")?,
                methods,
            });
        }

        Ok(Self { models, engines })
    }

    /// Returns the models in the order of `data/models.csv`.
    pub fn models(&self) -> &[Model] {
        &self.models
    }

    /// Returns the model with this repo id, when the catalogue has it.
    #[must_use]
    pub fn model(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.id() == id)
    }

    /// Returns the engines in the order of `data/engines.csv`.
    pub fn engines(&self) -> &[Engine] {
        &self.engines
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;
    use crate::Gib;
    use crate::fixtures::{BUILDS, ENGINES, FILES, MODELS, SUPPORT};

    #[test]
    fn embedded_catalogue_loads() {
        let catalogue = Catalogue::load().unwrap();
        assert!(!catalogue.models().is_empty());
        assert!(!catalogue.engines().is_empty());
        assert!(catalogue.models().iter().all(|m| !m.builds().is_empty()));
    }

    #[test]
    fn embedded_catalogue_has_files_and_revisions() {
        let catalogue = Catalogue::load().unwrap();
        for model in catalogue.models() {
            assert_eq!(model.revision().len(), 40, "revision of {}", model.id());
            for build in model.builds() {
                assert!(!build.files().is_empty(), "files of {}", model.id());
                // The sizes in the two files agree to the rounding of
                // `build_gib`.
                let gib = Gib::from_bytes(build.bytes() as f64).get();
                assert!(
                    (gib - build.size().get()).abs() < 0.06,
                    "size of {}",
                    model.id()
                );
            }
        }
        let gated = catalogue.models().iter().filter(|m| m.is_gated()).count();
        let verified = catalogue
            .models()
            .iter()
            .filter(|m| m.is_verified())
            .count();
        assert!(gated > 0 && verified > 0 && verified < catalogue.models().len());
        // The licence decides whether a torrent may be used. No gated repo
        // allows one, whatever its licence.
        let torrent = catalogue.models().iter().filter(|m| m.allows_torrent());
        assert_eq!(torrent.clone().count(), 73);
        assert!(torrent.clone().all(|m| !m.is_gated()));
        assert!(
            torrent
                .into_iter()
                .all(|m| ["apache-2.0", "mit"].contains(&m.license()))
        );
    }

    #[test]
    fn a_model_reads_its_category_default_build_and_files() {
        let models = format!(
            "{MODELS}a/b,f,moe,yes,high,5,security-tuned,few likes; gated,folder/q4.gguf\n"
        );
        let builds = format!("{BUILDS}a/b,q2.gguf,gguf,5,0,abc\na/b,q4.gguf,gguf,9,0,abc\n");
        let files = format!(
            "{FILES}a/b,q4.gguf,sub/q4-00001-of-00002.gguf,6000,aa\n\
             a/b,q4.gguf,sub/q4-00002-of-00002.gguf,3000,\n\
             a/b,missing.gguf,x.gguf,1,\n\
             other/model,q4.gguf,x.gguf,1,\n"
        );
        let catalogue = Catalogue::from_csv(&models, &builds, ENGINES, SUPPORT)
            .unwrap()
            .with_files(&files)
            .unwrap();
        let model = &catalogue.models()[0];
        assert_eq!(model.category(), Category::SecurityTuned);
        assert!(model.is_gated());
        assert_eq!(model.revision(), "abc");
        assert_eq!(model.default_build().file(), "q4.gguf");
        assert!(model.build("q2.gguf").unwrap().files().is_empty());
        let q4 = model.build("q4.gguf").unwrap();
        assert_eq!(q4.bytes(), 9000);
        assert_eq!(q4.files()[0].sha256(), Some("aa"));
        assert_eq!(q4.files()[1].sha256(), None);
    }

    /// Returns `(N, M)` for a path that ends in `-N-of-M.gguf`, each of
    /// five digits.
    fn shard(path: &str) -> Option<(u32, u32)> {
        let (rest, count) = path.strip_suffix(".gguf")?.rsplit_once("-of-")?;
        let (_, number) = rest.rsplit_once('-')?;
        if number.len() != 5 || count.len() != 5 {
            return None;
        }
        Some((number.parse().ok()?, count.parse().ok()?))
    }

    #[test]
    fn every_split_build_of_the_embedded_catalogue_has_all_its_shards() {
        let catalogue = Catalogue::load().unwrap();
        let mut split = 0;
        for model in catalogue.models() {
            let builds = model.builds().iter().filter(|b| b.file() != "whole repo");
            for build in builds {
                let mut shards: Vec<_> = build
                    .files()
                    .iter()
                    .filter_map(|f| shard(f.path()))
                    .collect();
                shards.sort_unstable();
                let Some(&(_, count)) = shards.first() else {
                    continue;
                };
                let all: Vec<_> = (1..=count).map(|number| (number, count)).collect();
                assert_eq!(shards, all, "shards of {} {}", model.id(), build.file());
                split += 1;
            }
        }
        assert!(split > 0);
    }

    #[test]
    fn every_default_build_of_the_embedded_catalogue_is_named() {
        let catalogue = Catalogue::load().unwrap();
        for row in &csv::read(MODELS_FILE, MODELS_CSV).unwrap() {
            let id = row.text("model").unwrap();
            let one_build = row.text("one_build_file").unwrap();
            let name = one_build.rsplit('/').next().unwrap();
            let build = catalogue.model(id).unwrap().default_build();
            assert_eq!(build.file(), name, "default build of {id}");
        }
    }

    #[test]
    fn an_unknown_default_build_is_an_error() {
        let builds = format!("{BUILDS}a/b,q2.gguf,gguf,5,0,abc\n");
        let load = |one_build: &str| {
            let models = format!("{MODELS}a/b,f,moe,,high,5,stock,,{one_build}\n");
            Catalogue::from_csv(&models, &builds, ENGINES, SUPPORT)
        };
        for known in ["q2.gguf", "folder/q2.gguf", "whole repo", ""] {
            assert_eq!(
                load(known).unwrap().models()[0].default_build().file(),
                "q2.gguf"
            );
        }
        for unknown in ["q4.gguf", "folder/q4.gguf", "Whole repo"] {
            assert!(matches!(
                load(unknown).unwrap_err(),
                CatalogueError::InvalidValue { line: 2, column, .. } if column == "one_build_file"
            ));
        }
    }

    #[test]
    fn a_flag_is_yes_no_or_empty_and_the_gated_note_has_several_spellings() {
        let builds = format!("{BUILDS}a/b,q2.gguf,gguf,5,0,abc\n");
        let load = |essential: &str, notes: &str| {
            let models = format!("{MODELS}a/b,f,moe,{essential},high,5,stock,{notes},\n");
            Catalogue::from_csv(&models, &builds, ENGINES, SUPPORT)
        };
        let essential = |text: &str| load(text, "").map(|c| c.models()[0].is_essential());
        assert!(essential("yes").unwrap());
        assert!(!essential("no").unwrap() && !essential("").unwrap());
        for text in ["Yes", "true", "y", " yes"] {
            assert!(matches!(
                essential(text).unwrap_err(),
                CatalogueError::InvalidValue { line: 2, column, .. } if column == "essential"
            ));
        }

        let gated = |notes: &str| load("", notes).unwrap().models()[0].is_gated();
        for notes in [
            "gated",
            "few likes; gated",
            "few likes;gated",
            "Gated; new",
            "a ;GATED ",
        ] {
            assert!(gated(notes), "{notes}");
        }
        for notes in ["", "not gated", "gated repo", "ungated"] {
            assert!(!gated(notes), "{notes}");
        }

        let engines = format!("{ENGINES}x\n");
        let support = |apple: &str, cpu_only: &str| {
            let support = format!("{SUPPORT}x,*,gguf,*,{apple},{cpu_only},\n");
            Catalogue::from_csv(MODELS, BUILDS, &engines, &support)
        };
        assert!(support("yes", "no").is_ok() && support("", "").is_ok());
        assert!(matches!(
            support("maybe", "no").unwrap_err(),
            CatalogueError::InvalidValue { column, .. } if column == "apple"
        ));
        assert!(matches!(
            support("yes", "1").unwrap_err(),
            CatalogueError::InvalidValue { column, .. } if column == "cpu_only"
        ));

        let models = "model,family,arch,essential,credibility,likes,category,notes,\
                      one_build_file,verified\n";
        let verified = |text: &str| {
            let models = format!("{models}a/b,f,moe,,high,5,stock,,,{text}\n");
            Catalogue::from_csv(&models, &builds, ENGINES, SUPPORT)
                .map(|c| c.models()[0].is_verified())
        };
        assert!(verified("verified").unwrap() && !verified("non-verified").unwrap());
        assert!(verified("yes").is_err() && verified("").is_err());
    }

    #[test]
    fn a_model_without_builds_is_an_error() {
        let models = format!("{MODELS}a/b,f,moe,yes,high,5,stock,,\n");
        let error = Catalogue::from_csv(&models, BUILDS, ENGINES, SUPPORT).unwrap_err();
        assert!(matches!(error, CatalogueError::MissingBuilds { .. }));
    }

    #[test]
    fn an_unknown_method_or_engine_is_an_error() {
        let engines = format!("{ENGINES}x\n");
        let support = format!("{SUPPORT}x,*,gguf,*,yes,yes,teleport\n");
        let error = Catalogue::from_csv(MODELS, BUILDS, &engines, &support).unwrap_err();
        assert!(matches!(
            error,
            CatalogueError::InvalidValue { line: 2, .. }
        ));
        assert!(error.source().is_some());

        let support = format!("{SUPPORT}y,*,gguf,*,yes,yes,ssd-streaming\n");
        let error = Catalogue::from_csv(MODELS, BUILDS, &engines, &support).unwrap_err();
        assert!(matches!(
            error,
            CatalogueError::InvalidValue { line: 2, .. }
        ));
    }
}
