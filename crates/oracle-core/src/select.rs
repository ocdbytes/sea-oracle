//! Choosing the builds to download.
//!
//! [`candidates`] joins the saved list of a machine with the catalogue.
//! Every model of the catalogue becomes at least one [`Candidate`]: a build
//! that runs on the machine, or the default build of a model that does not
//! run there. [`preselect`] marks the candidates of a [`Preset`].

use std::str::FromStr;

use crate::Gib;
use crate::catalogue::{Build, Catalogue, Category, Model, UnknownValueError, named};
use crate::fit::Fit;
use crate::store::{SavedBuild, SavedList};

/// What the user wants the models for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UseCase {
    /// Every model.
    #[default]
    All,
    /// Models edited or tuned for security work.
    Security,
    /// General models: uncensored builds and the unmodified lab models.
    Coding,
}

impl UseCase {
    /// Every use case, in the order a user cycles through them.
    pub const ALL: [Self; 3] = [Self::All, Self::Security, Self::Coding];

    /// Returns the name of the use case.
    pub fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Security => "security",
            Self::Coding => "coding",
        }
    }

    /// Returns true when models of `category` serve this use case.
    #[must_use]
    pub fn includes(self, category: Category) -> bool {
        match self {
            Self::All => true,
            Self::Security => category == Category::SecurityTuned,
            Self::Coding => category != Category::SecurityTuned,
        }
    }
}

impl FromStr for UseCase {
    type Err = UnknownValueError;

    /// Parses `all`, `security` or `coding`.
    ///
    /// # Errors
    ///
    /// Returns an error for any other text.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        named(Self::ALL, Self::name, text)
    }
}

/// A named set of candidates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    /// The essential models that run on the machine.
    Essential,
    /// Every model that runs on the machine.
    Supported,
    /// Every model of the catalogue.
    All,
}

/// One build that can be downloaded.
#[derive(Clone, Copy, Debug)]
pub struct Candidate<'a> {
    model: &'a Model,
    build: &'a Build,
    /// The entry of the saved list, when the build runs on the device.
    saved: Option<&'a SavedBuild>,
    /// True for the first candidate of its model. A model has several
    /// candidates when several of its builds run. The first one has the best
    /// fit, and a preset selects only that one.
    first: bool,
}

impl<'a> Candidate<'a> {
    /// Returns the model.
    pub fn model(&self) -> &'a Model {
        self.model
    }

    /// Returns the build.
    pub fn build(&self) -> &'a Build {
        self.build
    }

    /// Returns how the build fits on the device, or `None` when the model
    /// does not run there.
    pub fn fit(&self) -> Option<Fit> {
        self.saved.map(SavedBuild::fit)
    }

    /// Returns the memory the build occupies on the device, when it fits in
    /// memory.
    pub fn memory(&self) -> Option<Gib> {
        self.saved.and_then(SavedBuild::memory)
    }

    /// Returns the names of the engines that run the build on the device.
    pub fn engines(&self) -> &'a [String] {
        self.saved.map_or(&[], SavedBuild::engines)
    }

    /// Returns true when the build runs on the device.
    pub fn is_supported(&self) -> bool {
        self.saved.is_some()
    }

    /// Returns the size of all files of the build in bytes.
    pub fn bytes(&self) -> u64 {
        self.build.bytes()
    }
}

/// Returns the builds that can be downloaded, for the machine of `saved`.
///
/// The builds of the saved list come first, in the order of the list. A
/// saved build that the catalogue no longer holds is left out. Every model
/// without a saved build follows, with its default build.
#[must_use]
pub fn candidates<'a>(catalogue: &'a Catalogue, saved: &'a SavedList) -> Vec<Candidate<'a>> {
    let mut found: Vec<Candidate<'a>> = Vec::new();
    for entry in saved.builds() {
        let Some(model) = catalogue.model(entry.model()) else {
            continue;
        };
        let Some(build) = model.build(entry.build_file()) else {
            continue;
        };
        let first = !found.iter().any(|c| c.model.id() == model.id());
        found.push(Candidate {
            model,
            build,
            saved: Some(entry),
            first,
        });
    }
    for model in catalogue.models() {
        if !found.iter().any(|c| c.model.id() == model.id()) {
            found.push(Candidate {
                model,
                build: model.default_build(),
                saved: None,
                first: true,
            });
        }
    }
    found
}

/// Adds to `candidates` each of `builds` that the catalogue holds and that is
/// not a candidate yet. A build is given as its repo id and its name.
///
/// A download that was stopped is continued with these builds, also when
/// the saved list no longer holds them: they were chosen before.
pub fn add_builds<'a>(
    candidates: &mut Vec<Candidate<'a>>,
    catalogue: &'a Catalogue,
    builds: &[(String, String)],
) {
    for (model, build) in builds {
        let Some(model) = catalogue.model(model) else {
            continue;
        };
        let Some(build) = model.build(build) else {
            continue;
        };
        let known = candidates
            .iter()
            .any(|c| c.model.id() == model.id() && c.build.file() == build.file());
        if !known {
            // Every model has a candidate already, so this one is not first.
            candidates.push(Candidate {
                model,
                build,
                saved: None,
                first: false,
            });
        }
    }
}

/// Returns, for each candidate, whether `preset` selects it.
///
/// A preset selects one build per model, the first candidate, and only
/// models of `usecase`.
#[must_use]
pub fn preselect(candidates: &[Candidate<'_>], preset: Preset, usecase: UseCase) -> Vec<bool> {
    candidates
        .iter()
        .map(|c| {
            c.first
                && usecase.includes(c.model.category())
                && match preset {
                    Preset::Essential => c.is_supported() && c.model.is_essential(),
                    Preset::Supported => c.is_supported(),
                    Preset::All => true,
                }
        })
        .collect()
}

/// Returns the total size of `candidates` whose entry in `selected` is true.
#[must_use]
pub fn selected_size(candidates: &[Candidate<'_>], selected: &[bool]) -> Gib {
    let bytes: u64 = candidates
        .iter()
        .zip(selected)
        .filter(|(_, selected)| **selected)
        .map(|(candidate, _)| candidate.bytes())
        .sum();
    Gib::from_bytes(bytes as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::{self, DEFAULT_CONTEXT};
    use crate::fixtures;
    use crate::hardware::Hardware;
    use crate::store::Device;

    const FILE_ROWS: &str = "sec/cyber,small.gguf,small.gguf,10,aa\n\
                             sec/cyber,large.gguf,sub dir/large-00001-of-00002.gguf,30,bb\n\
                             sec/cyber,large.gguf,sub dir/large-00002-of-00002.gguf,5,\n\
                             gen/plain,plain.gguf,plain.gguf,7,cc\n\
                             lab/huge,whole repo,config.json,1,\n\
                             lab/huge,whole repo,model.safetensors,900,dd\n";

    /// Returns a catalogue with an essential security model that has two
    /// builds, a plain general model, and a lab model that no engine loads.
    /// `files` holds the rows of `data/files.csv`.
    fn catalogue(files: &str) -> Catalogue {
        fixtures::catalogue(
            "sec/cyber,f,moe,yes,high,9,security-tuned,,small.gguf\n\
             gen/plain,f,moe,,high,5,uncensored,,plain.gguf\n\
             lab/huge,f,moe,yes,high,1,stock,gated,whole repo\n",
            "sec/cyber,small.gguf,gguf,10,0,rev1\n\
             sec/cyber,large.gguf,gguf,31,11,rev1\n\
             gen/plain,plain.gguf,gguf,12,0,rev2\n\
             lab/huge,whole repo,safetensors,900,0,rev3\n",
            "loader\n",
            "loader,*,gguf,*,yes,yes,table-on-disk\n",
        )
        .with_files(&format!("{}{files}", fixtures::FILES))
        .unwrap()
    }

    /// Returns the saved list of a PC with a 24 GiB GPU for `catalogue`.
    fn saved(catalogue: &Catalogue) -> SavedList {
        let hw = Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap();
        let device = Device::new(&hw, DEFAULT_CONTEXT, true);
        SavedList::from_assessments(device, &fit::assess(catalogue, &hw, DEFAULT_CONTEXT))
    }

    /// Returns `model id / build file` of the candidates that are selected.
    fn names(candidates: &[Candidate<'_>], selected: &[bool]) -> Vec<String> {
        candidates
            .iter()
            .zip(selected)
            .filter(|(_, selected)| **selected)
            .map(|(c, _)| format!("{}/{}", c.model().id(), c.build().file()))
            .collect()
    }

    #[test]
    fn candidates_hold_the_saved_builds_then_the_models_that_do_not_run() {
        let catalogue = catalogue(FILE_ROWS);
        let list = saved(&catalogue);
        let found = candidates(&catalogue, &list);
        let rows: Vec<_> = found
            .iter()
            .map(|c| (c.model().id(), c.build().file(), c.fit(), c.first))
            .collect();
        let expected = [
            ("sec/cyber", "small.gguf", Some(Fit::Native), true),
            ("sec/cyber", "large.gguf", Some(Fit::TableOnDisk), false),
            ("gen/plain", "plain.gguf", Some(Fit::Native), true),
            ("lab/huge", "whole repo", None, true),
        ];
        assert_eq!(rows, expected);
        assert_eq!(found[1].bytes(), 35);
        assert_eq!(found[1].memory(), Some(Gib::new(20.0)));
        assert_eq!(found[1].engines(), ["loader"]);
        assert_eq!((found[3].memory(), found[3].engines().len()), (None, 0));
    }

    #[test]
    fn a_saved_build_that_left_the_catalogue_is_skipped() {
        let catalogue = catalogue(FILE_ROWS);
        let text = saved(&catalogue)
            .to_csv()
            .replace("sec/cyber", "gone/model")
            .replace("plain.gguf", "renamed.gguf");
        let stale = SavedList::parse(&text).unwrap();
        let found = candidates(&catalogue, &stale);
        assert!(found.iter().all(|c| !c.is_supported()));
        assert_eq!(found.len(), 3);
    }

    #[test]
    fn the_builds_of_a_stopped_download_are_added_when_the_catalogue_has_them() {
        let catalogue = catalogue(FILE_ROWS);
        // A list without builds: every model has only its default build.
        let empty = SavedList::from_assessments(saved(&catalogue).device().clone(), &[]);
        let mut found = candidates(&catalogue, &empty);
        let build = |model: &str, file: &str| (model.to_owned(), file.to_owned());
        let stopped = [
            build("sec/cyber", "large.gguf"),
            build("sec/cyber", "small.gguf"),
            build("gone/model", "x.gguf"),
            build("sec/cyber", "gone.gguf"),
        ];
        add_builds(&mut found, &catalogue, &stopped);

        let names: Vec<_> = found
            .iter()
            .map(|c| (c.model().id(), c.build().file(), c.first))
            .collect();
        assert_eq!(names.len(), 4);
        assert_eq!(names[3], ("sec/cyber", "large.gguf", false));
        assert!(!found[3].is_supported());
    }

    #[test]
    fn a_preset_selects_one_build_per_model_of_the_use_case() {
        let catalogue = catalogue(FILE_ROWS);
        let list = saved(&catalogue);
        let found = candidates(&catalogue, &list);
        let pick = |preset, usecase| names(&found, &preselect(&found, preset, usecase));

        assert_eq!(
            pick(Preset::Essential, UseCase::All),
            ["sec/cyber/small.gguf"]
        );
        assert_eq!(
            pick(Preset::Supported, UseCase::All),
            ["sec/cyber/small.gguf", "gen/plain/plain.gguf"]
        );
        assert_eq!(pick(Preset::All, UseCase::All).len(), 3);
        assert_eq!(
            pick(Preset::Supported, UseCase::Security),
            ["sec/cyber/small.gguf"]
        );
        assert_eq!(
            pick(Preset::Supported, UseCase::Coding),
            ["gen/plain/plain.gguf"]
        );
        assert_eq!(
            pick(Preset::Essential, UseCase::Coding),
            Vec::<String>::new()
        );

        let all = preselect(&found, Preset::All, UseCase::All);
        assert_eq!(selected_size(&found, &all), Gib::from_bytes(918.0));
        assert_eq!("security".parse(), Ok(UseCase::Security));
        assert!("gaming".parse::<UseCase>().is_err());
    }
}
