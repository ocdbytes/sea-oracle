//! An inference engine, and the builds that it loads.

use std::str::FromStr;

use crate::catalogue::named::named;
use crate::catalogue::{Build, Format, Model, UnknownValueError};
use crate::hardware::Hardware;

/// A way to run a build that does not fit in GPU memory as a whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Method {
    /// The lookup table of the model stays on disk and rows are read on demand.
    TableOnDisk,
    /// The expert weights that do not fit in GPU memory stay in system RAM.
    ExpertsInRam,
    /// The layers that do not fit in GPU memory run from system RAM.
    LayersInRam,
    /// The expert weights that do not fit in memory are read from the SSD.
    SsdStreaming,
}

impl Method {
    /// Every method.
    const ALL: [Self; 4] = [
        Self::TableOnDisk,
        Self::ExpertsInRam,
        Self::LayersInRam,
        Self::SsdStreaming,
    ];

    /// Returns the name of the method, as written in the `methods` column
    /// of `data/support.csv`.
    fn name(self) -> &'static str {
        match self {
            Self::TableOnDisk => "table-on-disk",
            Self::ExpertsInRam => "experts-in-ram",
            Self::LayersInRam => "layers-in-ram",
            Self::SsdStreaming => "ssd-streaming",
        }
    }
}

impl FromStr for Method {
    type Err = UnknownValueError;

    /// Parses a method name as written in the `methods` column of
    /// `data/support.csv`.
    ///
    /// # Errors
    ///
    /// Returns an error when the name is not one of the four method names.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        named(Self::ALL, Self::name, text)
    }
}

/// What one engine documents for the files of one model family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Support {
    /// The model family, or `*` for every family.
    pub(super) family: String,
    pub(super) formats: Vec<Format>,
    /// The publishers whose files the engine loads, or `*` for every publisher.
    pub(super) publishers: Vec<String>,
    /// True when the engine runs these files on Apple Silicon.
    pub(super) apple: bool,
    /// True when the engine runs these files without a GPU.
    pub(super) cpu_only: bool,
    pub(super) methods: Vec<Method>,
}

impl Support {
    /// Returns true when this entry covers `build` of `model` on a machine
    /// like `hw`.
    fn covers(&self, model: &Model, build: &Build, hw: &Hardware) -> bool {
        (self.family == "*" || self.family == model.family())
            && self.formats.contains(&build.format())
            && self
                .publishers
                .iter()
                .any(|p| p == "*" || p == model.publisher())
            && (self.apple || !hw.is_apple())
            && (self.cpu_only || !hw.is_cpu_only())
    }
}

/// One inference engine, with the files it loads and the methods it offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
    pub(super) name: String,
    pub(super) support: Vec<Support>,
}

impl Engine {
    /// Returns the name of the engine.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns true when the engine's documentation says it loads `build` of
    /// `model` on a machine like `hw`.
    #[must_use]
    pub fn loads(&self, model: &Model, build: &Build, hw: &Hardware) -> bool {
        self.support.iter().any(|s| s.covers(model, build, hw))
    }

    /// Returns true when the engine loads `build` of `model` on a machine
    /// like `hw` and offers `method` for it.
    #[must_use]
    pub fn offers(&self, method: Method, model: &Model, build: &Build, hw: &Hardware) -> bool {
        self.support
            .iter()
            .any(|s| s.covers(model, build, hw) && s.methods.contains(&method))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gib;
    use crate::catalogue::Catalogue;
    use crate::fixtures::{BUILDS, ENGINES, MODELS, SUPPORT};

    #[test]
    fn an_engine_is_matched_by_family_format_publisher_and_platform() {
        let models = format!(
            "{MODELS}pub-a/m,fam-a,moe,,high,1,stock,,\npub-b/m,fam-a,moe,,high,1,stock,,\n"
        );
        let builds = format!(
            "{BUILDS}pub-a/m,a.gguf,gguf,10,0,r1\npub-a/m,whole repo,exl3,10,0,r1\npub-b/m,b.gguf,gguf,10,0,r2\n"
        );
        let engines = format!("{ENGINES}own-files\nany-gguf\n");
        let support = format!(
            "{SUPPORT}own-files,fam-a,gguf,pub-a,no,no,ssd-streaming\nany-gguf,*,gguf,*,yes,yes,\n"
        );
        let catalogue = Catalogue::from_csv(&models, &builds, &engines, &support).unwrap();
        let [own, any] = catalogue.engines() else {
            panic!("expected two engines");
        };
        let [a, b] = catalogue.models() else {
            panic!("expected two models");
        };
        let (a_gguf, a_exl3, b_gguf) = (&a.builds()[0], &a.builds()[1], &b.builds()[0]);
        let machine = |builder: crate::hardware::HardwareBuilder| {
            builder.ram(Gib::new(64.0)).build().unwrap()
        };
        let pc = machine(Hardware::builder().vram(Gib::new(24.0)));
        let mac = machine(Hardware::builder().apple_silicon(true));
        let no_gpu = machine(Hardware::builder());

        // `own-files` loads only the GGUF files of publisher `pub-a`.
        assert!(own.offers(Method::SsdStreaming, a, a_gguf, &pc));
        assert!(!own.loads(a, a_exl3, &pc));
        assert!(!own.loads(b, b_gguf, &pc));
        // It runs neither on Apple Silicon nor without a GPU.
        assert!(!own.loads(a, a_gguf, &mac));
        assert!(!own.loads(a, a_gguf, &no_gpu));
        // `any-gguf` loads every GGUF file on every machine and offers no
        // method.
        assert!(any.loads(a, a_gguf, &pc) && any.loads(b, b_gguf, &mac));
        assert!(any.loads(a, a_gguf, &no_gpu));
        assert!(!any.loads(a, a_exl3, &pc));
        assert!(!any.offers(Method::SsdStreaming, a, a_gguf, &pc));
        assert_eq!(a.publisher(), "pub-a");
    }
}
