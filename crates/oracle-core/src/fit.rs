//! The rules that decide how a model fits on a machine.
//!
//! [`assess`] checks every build of every model against the memory of the
//! machine and against the engines that load that build. For one engine, a
//! build is tried in this order, and the first way that works is its [`Fit`]:
//!
//! 1. The whole build is in GPU memory.
//! 2. The lookup table of the build stays on disk and the rest is in GPU
//!    memory.
//! 3. GPU memory and system RAM hold the build together.
//! 4. The engine streams the expert weights from the SSD.
//!
//! Ways 2 to 4 need an engine that offers the matching [`Method`] for the
//! build. A build that no engine loads on the machine does not run at all.
//! The fit of a build is the best fit over all engines. The sizes are
//! estimates. `models.md` section 12 gives the source for each rule.
//!
//! A model can have several assessments. A small build may run natively while
//! a larger build of the same model needs one of the other ways, and the
//! caller should see both.

use std::fmt;
use std::str::FromStr;

use crate::Gib;
use crate::catalogue::{Build, Catalogue, Engine, Method, Model, UnknownValueError, named};
use crate::hardware::Hardware;

/// The default memory kept free for the context cache and compute buffers.
///
/// The real need grows with the context length. The engines document the
/// cache size per token, and 2 GiB covers a context of 32K tokens for the
/// models that fit one GPU. `models.md` section 12.4 gives the sources.
pub const DEFAULT_CONTEXT: Gib = Gib::new(2.0);

/// How a build fits into the memory of a machine, from best to worst.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fit {
    /// The whole build fits in GPU memory.
    Native,
    /// The build fits in GPU memory when its lookup table is read from disk.
    TableOnDisk,
    /// The build fits when GPU memory and system RAM hold it together.
    SplitWithRam,
    /// Part of the expert weights must be read from the SSD while running.
    SsdStreaming,
    /// No engine on this machine makes the build fit.
    None,
}

impl Fit {
    /// Every fit, from best to worst.
    pub const ALL: [Self; 5] = [
        Self::Native,
        Self::TableOnDisk,
        Self::SplitWithRam,
        Self::SsdStreaming,
        Self::None,
    ];

    /// The fits that hold the whole build in memory, from best to worst.
    const IN_MEMORY: [Self; 3] = [Self::Native, Self::TableOnDisk, Self::SplitWithRam];

    /// Returns the name of the fit, as written in the saved list.
    pub fn name(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::TableOnDisk => "table-on-disk",
            Self::SplitWithRam => "split-with-ram",
            Self::SsdStreaming => "ssd-streaming",
            Self::None => "none",
        }
    }
}

impl fmt::Display for Fit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Fit {
    type Err = UnknownValueError;

    /// Parses a name returned by [`Fit::name`].
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not the name of a fit.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        named(Self::ALL, Self::name, text)
    }
}

/// The result of checking one build of a model against one machine.
#[derive(Clone, Debug)]
pub struct Assessment<'a> {
    model: &'a Model,
    build: &'a Build,
    fit: Fit,
    memory: Option<Gib>,
    engines: Vec<&'a Engine>,
    loadable: bool,
    exceeds_disk: bool,
}

impl<'a> Assessment<'a> {
    /// Returns the model.
    pub fn model(&self) -> &'a Model {
        self.model
    }

    /// Returns the build that was checked.
    pub fn build(&self) -> &'a Build {
        self.build
    }

    /// Returns how the build fits.
    pub fn fit(&self) -> Fit {
        self.fit
    }

    /// Returns the engines that run the build with this fit on the machine.
    ///
    /// Empty for [`Fit::None`].
    pub fn engines(&self) -> &[&'a Engine] {
        &self.engines
    }

    /// Returns the memory the build occupies, when it fits in memory.
    ///
    /// `None` for [`Fit::SsdStreaming`] and [`Fit::None`].
    pub fn memory(&self) -> Option<Gib> {
        self.memory
    }

    /// Returns true when at least one engine loads the build on the machine.
    ///
    /// When this is false the fit is [`Fit::None`] because of the file
    /// format, the publisher or the platform, and not because of memory.
    pub fn is_loadable(&self) -> bool {
        self.loadable
    }

    /// Returns true when the build is larger than the free disk space.
    pub fn exceeds_disk(&self) -> bool {
        self.exceeds_disk
    }
}

/// Decides how `engine` runs one build of `model` on `hw`.
///
/// `context` is the memory kept free for the context cache. Returns the fit
/// and, when the build fits in memory, the memory it occupies.
fn fit_with(
    hw: &Hardware,
    model: &Model,
    build: &Build,
    context: Gib,
    engine: &Engine,
) -> (Fit, Option<Gib>) {
    if !engine.loads(model, build, hw) {
        return (Fit::None, None);
    }
    // Without usable GPU memory the system RAM is the only pool, and it
    // takes the place of GPU memory in the rules.
    let (gpu, ram) = if hw.is_cpu_only() {
        (hw.ram_pool(), Gib::ZERO)
    } else {
        (hw.gpu_pool(), hw.ram_pool())
    };
    if build.size() + context <= gpu {
        return (Fit::Native, Some(build.size()));
    }
    let offers = |method| engine.offers(method, model, build, hw);
    let table_on_disk = build.table() > Gib::ZERO && offers(Method::TableOnDisk);
    let resident = if table_on_disk {
        build.resident()
    } else {
        build.size()
    };
    let split = if model.is_moe() {
        Method::ExpertsInRam
    } else {
        Method::LayersInRam
    };
    if table_on_disk && resident + context <= gpu {
        (Fit::TableOnDisk, Some(resident))
    } else if ram > Gib::ZERO && offers(split) && resident + context <= gpu + ram {
        (Fit::SplitWithRam, Some(resident))
    } else if model.is_moe() && offers(Method::SsdStreaming) {
        (Fit::SsdStreaming, None)
    } else {
        (Fit::None, None)
    }
}

/// Assesses one build of `model`: finds its best fit over `engines`.
fn candidate<'a>(
    hw: &Hardware,
    model: &'a Model,
    build: &'a Build,
    context: Gib,
    engines: &[&'a Engine],
) -> Assessment<'a> {
    let fits: Vec<_> = engines
        .iter()
        .map(|engine| (fit_with(hw, model, build, context, engine), *engine))
        .collect();
    let best = fits
        .iter()
        .map(|((fit, _), _)| *fit)
        .min()
        .unwrap_or(Fit::None);
    let reached = || fits.iter().filter(move |((fit, _), _)| *fit == best);
    Assessment {
        model,
        build,
        fit: best,
        // Engines with the same fit can differ in memory when only some of
        // them read the table from disk. The smallest need is reported.
        memory: reached()
            .filter_map(|((_, memory), _)| *memory)
            .min_by(Gib::total_cmp),
        engines: if best == Fit::None {
            Vec::new()
        } else {
            reached().map(|(_, engine)| *engine).collect()
        },
        loadable: engines.iter().any(|engine| engine.loads(model, build, hw)),
        exceeds_disk: hw.disk().is_some_and(|disk| build.size() > disk),
    }
}

/// Returns how `build` of `model` fits on `hw`: its best fit over the
/// engines of `catalogue`.
///
/// `build` need not be a build of the catalogue. `update` passes a copy of
/// a build with the size that its files have on Hugging Face now.
#[must_use]
pub fn fit_of(
    catalogue: &Catalogue,
    hw: &Hardware,
    model: &Model,
    build: &Build,
    context: Gib,
) -> Fit {
    let engines: Vec<&Engine> = catalogue.engines().iter().collect();
    candidate(hw, model, build, context, &engines).fit
}

/// Picks the builds of `model` to report for `hw`.
///
/// For every fit that holds the build in memory, the largest build with that
/// fit is reported, because a larger build of the same model keeps more
/// precision. When no build fits in memory, the smallest build that can be
/// streamed is reported, because every byte outside memory costs speed. When
/// that fails too, the smallest build is reported as not running.
fn picks<'a>(
    hw: &Hardware,
    model: &'a Model,
    context: Gib,
    engines: &[&'a Engine],
) -> Vec<Assessment<'a>> {
    let mut candidates: Vec<Assessment<'a>> = model
        .builds()
        .iter()
        .map(|build| candidate(hw, model, build, context, engines))
        .collect();
    // Smallest first, so that the last match of a fit is its largest build.
    candidates.sort_by(|a, b| a.build.size().total_cmp(&b.build.size()));

    let position = |fit: Fit, largest: bool| {
        let mut matches = candidates.iter().enumerate().filter(|(_, c)| c.fit == fit);
        let found = if largest {
            matches.next_back()
        } else {
            matches.next()
        };
        found.map(|(index, _)| index)
    };
    let mut keep: Vec<usize> = Fit::IN_MEMORY
        .into_iter()
        .filter_map(|fit| position(fit, true))
        .collect();
    if keep.is_empty() {
        keep.extend(position(Fit::SsdStreaming, false).or_else(|| position(Fit::None, false)));
    }
    let mut index = 0;
    candidates.retain(|_| {
        index += 1;
        keep.contains(&(index - 1))
    });
    candidates
}

/// Checks every model of `catalogue` against `hw`.
///
/// `context` is the memory kept free for the context cache and compute
/// buffers. [`DEFAULT_CONTEXT`] suits a context of 32K tokens.
///
/// Returns at least one assessment per model, and one more for each further
/// fit that lets a larger build of the model run. The order is: best fit
/// first, then essential models, then the more credible repo, then the repo
/// with more likes.
#[must_use]
pub fn assess<'a>(catalogue: &'a Catalogue, hw: &Hardware, context: Gib) -> Vec<Assessment<'a>> {
    let engines: Vec<&'a Engine> = catalogue.engines().iter().collect();
    let mut assessments: Vec<Assessment<'a>> = catalogue
        .models()
        .iter()
        .flat_map(|model| picks(hw, model, context, &engines))
        .collect();
    assessments.sort_by(|a, b| {
        a.fit
            .cmp(&b.fit)
            .then(b.model.is_essential().cmp(&a.model.is_essential()))
            .then(a.model.credibility().cmp(&b.model.credibility()))
            .then(b.model.likes().cmp(&a.model.likes()))
    });
    assessments
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGINES: &str = "plain\nfull\npc-only\n";
    /// `plain` loads every GGUF file and offers no method. `full` loads the
    /// GGUF files of family `big` and offers every method except streaming.
    /// `pc-only` streams the GGUF files of family `big` from publisher `a`.
    const SUPPORT: &str = "plain,*,gguf,*,yes,yes,\n\
                           full,big,gguf,*,yes,no,table-on-disk;experts-in-ram;layers-in-ram\n\
                           pc-only,big,gguf,a,no,no,ssd-streaming\n";

    /// Builds a catalogue with one model `a/b` that has the given builds.
    fn catalogue(family: &str, arch: &str, format: &str, builds: &[(f64, f64)]) -> Catalogue {
        let models = format!("a/b,{family},{arch},,high,1,stock,,\n");
        let rows: String = builds
            .iter()
            .map(|(size, table)| format!("a/b,{size}.gguf,{format},{size},{table},r\n"))
            .collect();
        crate::fixtures::catalogue(&models, &rows, ENGINES, SUPPORT)
    }

    /// Returns a PC with a 24 GiB GPU (23 usable) and 32 GiB of RAM (26
    /// usable).
    fn pc() -> Hardware {
        Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap()
    }

    /// Returns the fit and build size of every assessment, in order.
    fn fits_on(hw: &Hardware, catalogue: &Catalogue) -> Vec<(Fit, f64)> {
        assess(catalogue, hw, DEFAULT_CONTEXT)
            .iter()
            .map(|a| (a.fit(), a.build().size().get()))
            .collect()
    }

    #[test]
    fn a_fit_is_parsed_from_its_name() {
        for fit in Fit::ALL {
            assert_eq!(fit.to_string().parse(), Ok(fit));
        }
        assert!("perfect".parse::<Fit>().is_err());
    }

    #[test]
    fn the_first_way_that_works_is_the_fit() {
        let hw = pc();
        let moe = |builds: &[(f64, f64)]| catalogue("big", "moe", "gguf", builds);
        assert_eq!(fits_on(&hw, &moe(&[(20.0, 0.0)])), [(Fit::Native, 20.0)]);
        assert_eq!(
            fits_on(&hw, &moe(&[(31.0, 11.0)])),
            [(Fit::TableOnDisk, 31.0)]
        );
        assert_eq!(
            fits_on(&hw, &moe(&[(45.0, 0.0)])),
            [(Fit::SplitWithRam, 45.0)]
        );
        assert_eq!(
            fits_on(&hw, &moe(&[(90.0, 0.0)])),
            [(Fit::SsdStreaming, 90.0)]
        );
    }

    #[test]
    fn a_method_needs_an_engine_that_offers_it_for_the_build() {
        let hw = pc();
        // Family `small` is loaded by `plain` only, which offers no method.
        let small = catalogue("small", "moe", "gguf", &[(31.0, 11.0)]);
        assert_eq!(fits_on(&hw, &small), [(Fit::None, 31.0)]);
        // A dense model has no experts to stream.
        let dense = catalogue("big", "dense", "gguf", &[(90.0, 0.0)]);
        assert_eq!(fits_on(&hw, &dense), [(Fit::None, 90.0)]);
    }

    #[test]
    fn a_build_that_no_engine_loads_does_not_run() {
        // No engine in the test data loads safetensors, even a small build.
        let safetensors = catalogue("big", "moe", "safetensors", &[(10.0, 0.0)]);
        let assessments = assess(&safetensors, &pc(), DEFAULT_CONTEXT);
        assert_eq!(assessments[0].fit(), Fit::None);
        assert!(assessments[0].engines().is_empty());
        assert!(!assessments[0].is_loadable());

        // A dense GGUF build that is too large is loadable and still does not
        // run.
        let large = catalogue("big", "dense", "gguf", &[(90.0, 0.0)]);
        let assessments = assess(&large, &pc(), DEFAULT_CONTEXT);
        assert_eq!(assessments[0].fit(), Fit::None);
        assert!(assessments[0].is_loadable());
    }

    #[test]
    fn shared_memory_has_no_second_pool() {
        // 24 GiB shared leaves 16 GiB. A 15 GiB build needs 17 GiB with
        // context.
        let mac = Hardware::builder()
            .ram(Gib::new(24.0))
            .shared(true)
            .build()
            .unwrap();
        let dense = |builds: &[(f64, f64)]| catalogue("big", "dense", "gguf", builds);
        assert_eq!(fits_on(&mac, &dense(&[(13.0, 0.0)])), [(Fit::Native, 13.0)]);
        assert_eq!(fits_on(&mac, &dense(&[(15.0, 0.0)])), [(Fit::None, 15.0)]);
    }

    #[test]
    fn each_fit_reports_its_largest_build() {
        // 10 and 20 run natively, 31 needs its table on disk, 40 and 45 need
        // RAM.
        let builds = [
            (10.0, 0.0),
            (20.0, 0.0),
            (31.0, 11.0),
            (40.0, 0.0),
            (45.0, 0.0),
        ];
        let found = fits_on(&pc(), &catalogue("big", "moe", "gguf", &builds));
        let expected = [
            (Fit::Native, 20.0),
            (Fit::TableOnDisk, 31.0),
            (Fit::SplitWithRam, 45.0),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn streaming_is_reported_only_when_nothing_fits_in_memory() {
        let both = [(20.0, 0.0), (90.0, 0.0)];
        let found = fits_on(&pc(), &catalogue("big", "moe", "gguf", &both));
        assert_eq!(found, [(Fit::Native, 20.0)]);

        let large = [(120.0, 0.0), (90.0, 0.0)];
        let found = fits_on(&pc(), &catalogue("big", "moe", "gguf", &large));
        assert_eq!(found, [(Fit::SsdStreaming, 90.0)]);
    }

    #[test]
    fn an_assessment_names_the_engines_and_reports_memory_and_disk() {
        let hw = Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .disk(Gib::new(50.0))
            .build()
            .unwrap();
        let names = |a: &Assessment<'_>| -> Vec<String> {
            a.engines().iter().map(|e| e.name().to_owned()).collect()
        };

        // Every engine loads a native build. Only `full` reads the table from
        // disk.
        let small = catalogue("big", "moe", "gguf", &[(20.0, 0.0), (31.0, 11.0)]);
        let found = assess(&small, &hw, DEFAULT_CONTEXT);
        assert_eq!(names(&found[0]), ["plain", "full", "pc-only"]);
        assert_eq!(found[0].memory(), Some(Gib::new(20.0)));
        assert_eq!(names(&found[1]), ["full"]);
        assert_eq!(found[1].memory(), Some(Gib::new(20.0)));
        assert!(!found[1].exceeds_disk());

        let large = catalogue("big", "moe", "gguf", &[(90.0, 0.0)]);
        let found = assess(&large, &hw, DEFAULT_CONTEXT);
        assert_eq!(names(&found[0]), ["pc-only"]);
        assert_eq!(found[0].memory(), None);
        assert!(found[0].exceeds_disk());
    }

    #[test]
    fn a_machine_without_a_gpu_runs_from_system_ram() {
        // 32 GiB of RAM leaves 26 GiB. Only `plain` runs without a GPU.
        let no_gpu = Hardware::builder().ram(Gib::new(32.0)).build().unwrap();
        let catalogue = catalogue("big", "moe", "gguf", &[(20.0, 0.0), (31.0, 11.0)]);
        let found = assess(&catalogue, &no_gpu, DEFAULT_CONTEXT);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].fit(), Fit::Native);
        assert_eq!(found[0].build().size(), Gib::new(20.0));
        assert_eq!(found[0].engines().len(), 1);
        assert_eq!(found[0].engines()[0].name(), "plain");
    }

    #[test]
    fn a_gpu_without_usable_memory_counts_as_no_gpu() {
        // The default reserve of 1.5 GiB leaves nothing of a 0.5 GiB card.
        let weak_gpu = Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(0.5))
            .build()
            .unwrap();
        let catalogue = catalogue("big", "moe", "gguf", &[(20.0, 0.0), (31.0, 11.0)]);
        let found = assess(&catalogue, &weak_gpu, DEFAULT_CONTEXT);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].fit(), Fit::Native);
        assert_eq!(found[0].build().size(), Gib::new(20.0));
        assert_eq!(found[0].engines().len(), 1);
        assert_eq!(found[0].engines()[0].name(), "plain");
    }

    #[test]
    fn a_machine_without_a_gpu_has_no_second_pool() {
        // `cpu` runs without a GPU and offers every method. 26 GiB are usable.
        let support = "cpu,*,gguf,*,yes,yes,table-on-disk;experts-in-ram;ssd-streaming\n";
        let no_gpu = Hardware::builder().ram(Gib::new(32.0)).build().unwrap();
        let fits = |size: f64, table: f64| {
            let rows = format!("a/b,file.gguf,gguf,{size},{table},r\n");
            let models = "a/b,big,moe,,high,1,stock,,\n";
            let catalogue = crate::fixtures::catalogue(models, &rows, "cpu\n", support);
            fits_on(&no_gpu, &catalogue)
        };
        assert_eq!(fits(31.0, 11.0), [(Fit::TableOnDisk, 31.0)]);
        // 30 GiB and the context do not fit, and no second pool takes a part.
        assert_eq!(fits(30.0, 0.0), [(Fit::SsdStreaming, 30.0)]);
    }

    #[test]
    fn a_split_leaves_the_table_out_when_the_engine_reads_it_from_disk() {
        // 60 GiB do not fit in the 49 GiB of both pools. 45 GiB without the
        // table do, and `full` offers both methods.
        let catalogue = catalogue("big", "moe", "gguf", &[(60.0, 15.0)]);
        let found = assess(&catalogue, &pc(), DEFAULT_CONTEXT);
        assert_eq!(found[0].fit(), Fit::SplitWithRam);
        assert_eq!(found[0].memory(), Some(Gib::new(45.0)));
    }

    #[test]
    fn engines_with_the_same_fit_report_the_smallest_memory() {
        // Both engines split 40 GiB with RAM. Only `both` leaves the table out.
        let support = "ram,*,gguf,*,yes,no,experts-in-ram\n\
                       both,*,gguf,*,yes,no,table-on-disk;experts-in-ram\n";
        let catalogue = crate::fixtures::catalogue(
            "a/b,big,moe,,high,1,stock,,\n",
            "a/b,file.gguf,gguf,40,10,r\n",
            "ram\nboth\n",
            support,
        );
        let found = assess(&catalogue, &pc(), DEFAULT_CONTEXT);
        assert_eq!(found[0].fit(), Fit::SplitWithRam);
        assert_eq!(found[0].engines().len(), 2);
        assert_eq!(found[0].memory(), Some(Gib::new(30.0)));
    }

    #[test]
    fn the_smallest_build_is_reported_when_no_build_runs() {
        // A dense model has no experts to stream.
        let builds = [(120.0, 0.0), (90.0, 0.0), (100.0, 0.0)];
        let found = fits_on(&pc(), &catalogue("big", "dense", "gguf", &builds));
        assert_eq!(found, [(Fit::None, 90.0)]);
    }

    #[test]
    fn a_longer_context_needs_more_memory() {
        // 20 GiB fits a 23 GiB pool with 2 GiB of context, not with 6 GiB.
        let catalogue = catalogue("big", "moe", "gguf", &[(20.0, 0.0)]);
        let found: Vec<_> = assess(&catalogue, &pc(), Gib::new(6.0))
            .iter()
            .map(|a| a.fit())
            .collect();
        assert_eq!(found, [Fit::SplitWithRam]);
    }

    #[test]
    fn an_engine_that_does_not_run_on_apple_is_not_counted_there() {
        // `pc-only` is the one engine that streams, and it does not run on a
        // Mac.
        let catalogue = catalogue("big", "moe", "gguf", &[(90.0, 0.0)]);
        let mac = Hardware::builder()
            .ram(Gib::new(24.0))
            .apple_silicon(true)
            .build()
            .unwrap();
        assert_eq!(fits_on(&mac, &catalogue), [(Fit::None, 90.0)]);
    }
}
