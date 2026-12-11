//! The `analyse` command: lists the catalogue models that this machine can run.
//!
//! The command detects the hardware, lets the options replace detected
//! values, asks `oracle-core` for the assessments of every model and prints
//! them in groups, one group per kind of fit. It then saves the builds that
//! run, so that `sea-oracle download` can offer them.
//!
//! Each model takes two lines, so that long names are never cut and the
//! report does not depend on the width of the terminal:
//!
//! ```text
//!   * publisher/model-name  [engines]
//!       14.0 GiB file    14.0 GiB in memory   build-file-name.gguf
//! ```
//!
//! A model that does not run shows the reason in place of the engines:
//!
//! ```text
//!   * publisher/model-name  no engine loads this file on this machine
//!      105.9 GiB file   whole repo
//! ```

use oracle_core::Gib;
use oracle_core::catalogue::Catalogue;
use oracle_core::fit::{self, Assessment, Fit};
use oracle_core::hardware::{Hardware, HardwareError};
use oracle_core::store::{Device, SavedList};

use super::{Result, plural, with_causes};
use crate::paths;
use crate::style::{Painter, Style};

#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Args {
    /// System memory in GiB [default: detected]
    #[arg(long, value_name = "GIB")]
    ram: Option<Gib>,

    /// Memory of all GPUs together in GiB [default: detected]
    #[arg(long, value_name = "GIB")]
    vram: Option<Gib>,

    /// Free disk space in GiB [default: detected]
    #[arg(long, value_name = "GIB")]
    free_disk: Option<Gib>,

    /// CPU and GPU share one memory pool [default on Apple Silicon]
    #[arg(long)]
    shared: bool,

    /// System memory left to the operating system, in GiB
    /// [default: 8 on shared memory, 6 otherwise]
    #[arg(long, value_name = "GIB")]
    reserve: Option<Gib>,

    /// GPU memory left to the driver and the desktop, in GiB
    /// [default: 1.5 for a card of up to 16 GiB, 1 for a larger card]
    #[arg(long, value_name = "GIB")]
    gpu_reserve: Option<Gib>,

    /// Memory kept for the context cache, in GiB
    /// [default: 2, which suits a context of 32K tokens]
    #[arg(long, value_name = "GIB")]
    context: Option<Gib>,

    /// Also list the models that do not run
    #[arg(long)]
    all: bool,
}

impl Args {
    /// Returns true when an option replaces a detected memory size, so that
    /// the report may describe another machine than this one.
    ///
    /// The reserves are settings of this machine and do not count.
    fn overrides_memory(&self) -> bool {
        self.ram.is_some() || self.vram.is_some() || self.shared
    }

    /// Detects the hardware and replaces detected values with given ones.
    ///
    /// # Errors
    ///
    /// Returns an error when the system memory is neither detected nor given.
    fn hardware(&self) -> Result<Hardware> {
        let mut builder = Hardware::detect();
        if let Some(ram) = self.ram {
            builder = builder.ram(ram);
        }
        if let Some(vram) = self.vram {
            builder = builder.vram(vram);
        }
        if let Some(disk) = self.free_disk {
            builder = builder.disk(disk);
        }
        if let Some(reserve) = self.reserve {
            builder = builder.reserve(reserve);
        }
        if let Some(reserve) = self.gpu_reserve {
            builder = builder.gpu_reserve(reserve);
        }
        if self.shared {
            builder = builder.shared(true);
        }
        builder.build().map_err(|error| match error {
            HardwareError::UnknownMemory => {
                "cannot detect the system memory; pass --ram GIB".into()
            }
            other => other.into(),
        })
    }
}

/// The heading, the colour and the explanation of one group of the report.
struct Group {
    heading: &'static str,
    style: Style,
    note: &'static str,
}

fn group(fit: Fit) -> Group {
    match fit {
        Fit::Native => Group {
            heading: "Runs natively",
            style: Style::GREEN,
            note: "The whole build fits in memory.",
        },
        Fit::TableOnDisk => Group {
            heading: "Runs with the lookup table on disk",
            style: Style::CYAN,
            note: "The engine reads the model's lookup table from the SSD. The rest fits in memory.",
        },
        Fit::SplitWithRam => Group {
            heading: "Runs with experts or layers in system RAM",
            style: Style::YELLOW,
            note: "The GPU holds part of the build and system RAM holds the rest. Slower.",
        },
        Fit::SsdStreaming => Group {
            heading: "Runs with experts streamed from the SSD",
            style: Style::MAGENTA,
            note: "The engine reads expert weights from the SSD while it runs. Slow.",
        },
        _ => Group {
            heading: "Does not run",
            style: Style::RED,
            note: "The smallest build is too large, or no engine loads it on this machine.",
        },
    }
}

/// Saves the builds that run and tells the user how to download them.
///
/// `detected` is false when an option replaced a detected memory size. A
/// failure to save is reported and does not fail the command, because the
/// report itself was already printed.
fn save_list(
    hw: &Hardware,
    context: Gib,
    assessments: &[Assessment<'_>],
    detected: bool,
    paint: Painter,
) {
    let Some(home) = paths::oracle_home(paths::env) else {
        let text = "The list was not saved: no home folder is known. Set SEA_ORACLE_HOME.";
        outln!("{}", paint.paint(Style::YELLOW, text));
        return;
    };
    let path = paths::saved_list(&home);
    let list = SavedList::from_assessments(Device::new(hw, context, detected), assessments);
    if let Err(error) = list.save(&path) {
        let text = format!("The list was not saved: {}.", with_causes(&error));
        outln!("{}", paint.paint(Style::YELLOW, text));
        return;
    }
    let place = if detected { "here" } else { "with this memory" };
    let count = list.builds().len();
    let saved = format!(
        "Saved the {} that {} {place} to {}.",
        plural(count, "build"),
        if count == 1 { "runs" } else { "run" },
        paths::display(&path, paths::env)
    );
    outln!("{}", paint.paint(Style::DIM, saved));
    if !detected {
        let text = "Options set the memory. If it is not the memory of this machine, \
                    `sea-oracle download` needs --any-device.";
        outln!("{}", paint.paint(Style::DIM, text));
    }
    if list.builds().is_empty() {
        return;
    }
    outln!();
    outln!(
        "{}",
        paint.paint(Style::BOLD, "Next step: download the models")
    );
    let commands = [
        ("sea-oracle download", "pick the builds on a screen"),
        (
            "sea-oracle download --essential",
            "the essential models that run",
        ),
        ("sea-oracle download --supported", "every model that runs"),
    ];
    for (command, effect) in commands {
        outln!(
            "  {}  {}",
            paint.paint(Style::CYAN, format!("{command:<32}")),
            paint.paint(Style::DIM, effect)
        );
    }
}

/// Formats the description of the machine as lines of label and value.
///
/// `overridden` says that an option replaced a detected memory value, so the
/// memory shown is not that of the detected machine.
fn hardware_lines(hw: &Hardware, context: Gib, overridden: bool, paint: Painter) -> Vec<String> {
    let usable = |size: Gib| paint.paint(Style::BOLD, format!("{size:.1} GiB usable"));
    let memory = if hw.is_shared() {
        format!(
            "{:.1} GiB shared by CPU and GPU, {} by a model",
            hw.ram(),
            usable(hw.gpu_pool())
        )
    } else if hw.is_cpu_only() {
        let gpu = if hw.vram() > Gib::ZERO {
            format!("The {:.1} GiB GPU has no usable memory", hw.vram())
        } else {
            "No GPU found".to_owned()
        };
        format!(
            "{:.1} GiB RAM, {}. {gpu}: models run on the CPU",
            hw.ram(),
            usable(hw.ram_pool())
        )
    } else {
        format!(
            "{:.1} GiB GPU, {}. {:.1} GiB RAM, {}",
            hw.vram(),
            usable(hw.gpu_pool()),
            hw.ram(),
            usable(hw.ram_pool())
        )
    };
    let disk = match hw.disk() {
        Some(disk) => format!("{disk:.1} GiB free"),
        None => "free space unknown; pass --free-disk GIB".to_owned(),
    };
    let separate_gpu = hw.vram() > Gib::ZERO;
    let reserved = if separate_gpu {
        format!(
            "{:.1} GiB of RAM for the system, {:.1} GiB of GPU memory, {context:.1} GiB for the context",
            hw.reserve(),
            hw.gpu_reserve()
        )
    } else {
        format!(
            "{:.1} GiB for the system, {context:.1} GiB for the context",
            hw.reserve()
        )
    };
    let options = if separate_gpu {
        "--reserve, --gpu-reserve and --context"
    } else {
        "--reserve and --context"
    };
    let hint = paint.paint(
        Style::DIM,
        format!("          Change these with {options}, each in GiB."),
    );
    let machine = if overridden {
        format!("{} (memory set by options)", hw.name())
    } else {
        hw.name().to_owned()
    };
    let line = |label: &str, value: String| {
        format!(
            "{}  {value}",
            paint.paint(Style::DIM, format!("{label:<8}"))
        )
    };
    vec![
        line("Machine", machine),
        line("Memory", memory),
        line("Reserved", reserved),
        hint,
        line("Disk", disk),
    ]
}

/// Returns why the build of an assessment does not run, or `None` when it runs.
fn reason(assessment: &Assessment<'_>) -> Option<&'static str> {
    match assessment.fit() {
        Fit::Native | Fit::TableOnDisk | Fit::SplitWithRam | Fit::SsdStreaming => None,
        _ if assessment.is_loadable() => Some("too large for the memory of this machine"),
        _ => Some("no engine loads this file on this machine"),
    }
}

/// Formats one assessment as the two lines of the report.
///
/// The first line has the repo id, followed by the engines, or by the reason
/// when the build does not run. The second line has the file size, the memory
/// the build occupies when it runs, and the file name.
fn model_lines(assessment: &Assessment<'_>, paint: Painter) -> [String; 2] {
    let (model, build) = (assessment.model(), assessment.build());
    let mark = if model.is_essential() {
        paint.paint(Style::YELLOW, "*")
    } else {
        " ".to_owned()
    };
    let reason = reason(assessment);
    let mut first = format!("  {mark} {}", paint.paint(Style::BOLD, model.id()));
    if let Some(reason) = reason {
        first.push_str(&paint.paint(Style::DIM, format!("  {reason}")));
    } else if !assessment.engines().is_empty() {
        let names: Vec<&str> = assessment.engines().iter().map(|e| e.name()).collect();
        first.push_str(&paint.paint(Style::DIM, format!("  [{}]", names.join(", "))));
    }

    let mut second = format!("      {:>6.1} GiB file   ", build.size());
    if reason.is_none() {
        let memory = match assessment.memory() {
            Some(memory) => format!("{memory:>6.1} GiB in memory"),
            None => "larger than memory".to_owned(),
        };
        second.push_str(&format!("{memory:<20}  "));
    }
    second.push_str(&paint.paint(Style::DIM, build.file()));
    if assessment.exceeds_disk() {
        second.push_str(&paint.paint(Style::RED, "  not enough free disk"));
    }
    [first, second]
}

/// Prints the report: the machine, then one group of models per fit.
fn print_report(
    hw: &Hardware,
    context: Gib,
    assessments: &[Assessment<'_>],
    options: &Args,
    paint: Painter,
) {
    for line in hardware_lines(hw, context, options.overrides_memory(), paint) {
        outln!("{line}");
    }
    for fit in Fit::ALL {
        let Group {
            heading,
            style,
            note,
        } = group(fit);
        let models: Vec<_> = assessments.iter().filter(|a| a.fit() == fit).collect();
        outln!(
            "\n{}  {}",
            paint.paint(style, heading),
            paint.paint(Style::DIM, plural(models.len(), "model"))
        );
        if models.is_empty() {
            continue;
        }
        outln!("{}", paint.paint(Style::DIM, note));
        if fit == Fit::None && !options.all {
            outln!("{}", paint.paint(Style::DIM, "Pass --all to list them."));
            continue;
        }
        outln!();
        for assessment in models {
            for line in model_lines(assessment, paint) {
                outln!("{line}");
            }
        }
    }
    let legend = [
        "* marks a model flagged essential in data/models.csv.",
        "A model is listed again under a fix when the fix lets a larger build run.",
        "The names in brackets are the engines whose documentation covers that build.",
        "Memory needs are estimates. See models.md section 12 for the rules.",
    ];
    outln!();
    for line in legend {
        outln!("{}", paint.paint(Style::DIM, line));
    }
}

/// Runs the command.
///
/// # Errors
///
/// Returns an error for undetectable memory or a malformed catalogue.
pub(crate) fn run(args: &Args, paint: Painter) -> Result<()> {
    let hw = args.hardware()?;
    let catalogue = Catalogue::load()?;
    let context = args.context.unwrap_or(fit::DEFAULT_CONTEXT);
    let assessments = fit::assess(&catalogue, &hw, context);
    print_report(&hw, context, &assessments, args, paint);
    outln!();
    save_list(&hw, context, &assessments, !args.overrides_memory(), paint);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::commands::parse;
    use crate::fixtures;

    #[test]
    fn parses_sizes_and_flags() {
        let line = "--ram 32 --vram 7.5 --free-disk 500 --reserve 6 --gpu-reserve 0.5 \
                    --context 4 --all";
        let expected = Args {
            ram: Some(Gib::new(32.0)),
            vram: Some(Gib::new(7.5)),
            free_disk: Some(Gib::new(500.0)),
            reserve: Some(Gib::new(6.0)),
            gpu_reserve: Some(Gib::new(0.5)),
            context: Some(Gib::new(4.0)),
            all: true,
            ..Args::default()
        };
        assert_eq!(parse::<Args>(line).unwrap(), expected);
        assert_eq!(parse::<Args>("").unwrap(), Args::default());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse::<Args>("--ram").is_err());
        assert!(parse::<Args>("--ram abc").is_err());
        assert!(parse::<Args>("--ram -4").is_err());
        assert!(parse::<Args>("--frobnicate").is_err());
        // `--disk` names an attached disk in the other commands.
        assert!(parse::<Args>("--disk 500").is_err());
    }

    #[test]
    fn a_reserve_is_a_setting_and_a_memory_size_describes_another_machine() {
        assert!(
            !parse::<Args>("--reserve 4 --gpu-reserve 1 --context 3")
                .unwrap()
                .overrides_memory()
        );
        assert!(parse::<Args>("--vram 24").unwrap().overrides_memory());
        assert!(parse::<Args>("--ram 64").unwrap().overrides_memory());
        assert!(parse::<Args>("--shared").unwrap().overrides_memory());
    }

    fn report(builds: &str, disk: f64) -> Vec<[String; 2]> {
        let rows: String = builds.lines().map(|row| format!("{row},rev\n")).collect();
        let catalogue = fixtures::catalogue(
            "pub/starred,fam,moe,yes,high,9,stock,,\n\
             pub/plain,fam,dense,,low,1,stock,,\n",
            &rows,
            "loader\n",
            "loader,*,gguf,*,yes,yes,table-on-disk\n",
        );
        let hw = Hardware::builder()
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .disk(Gib::new(disk))
            .build()
            .unwrap();
        fit::assess(&catalogue, &hw, fit::DEFAULT_CONTEXT)
            .iter()
            .map(|a| model_lines(a, fixtures::plain()))
            .collect()
    }

    #[test]
    fn the_machine_line_says_when_options_set_the_memory() {
        let hw = Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(32.0))
            .vram(Gib::new(24.0))
            .build()
            .unwrap();
        let paint = fixtures::plain();
        let detected = hardware_lines(&hw, fit::DEFAULT_CONTEXT, false, paint);
        let given = hardware_lines(&hw, fit::DEFAULT_CONTEXT, true, paint);
        assert_eq!(detected[0], "Machine   Test CPU");
        assert_eq!(given[0], "Machine   Test CPU (memory set by options)");
        assert_eq!(
            detected[1],
            "Memory    24.0 GiB GPU, 23.0 GiB usable. 32.0 GiB RAM, 26.0 GiB usable"
        );
        assert_eq!(
            detected[2],
            "Reserved  6.0 GiB of RAM for the system, 1.0 GiB of GPU memory, 2.0 GiB for the context"
        );
        assert_eq!(
            detected[3],
            "          Change these with --reserve, --gpu-reserve and --context, each in GiB."
        );
    }

    #[test]
    fn the_memory_line_says_when_the_gpu_has_no_usable_memory() {
        let lines = |vram: Option<f64>| {
            let builder = Hardware::builder().ram(Gib::new(32.0));
            let builder = match vram {
                Some(vram) => builder.vram(Gib::new(vram)),
                None => builder,
            };
            let hw = builder.build().unwrap();
            hardware_lines(&hw, fit::DEFAULT_CONTEXT, true, fixtures::plain())
        };
        let (weak_gpu, no_gpu) = (lines(Some(0.5)), lines(None));
        assert_eq!(
            weak_gpu[1],
            "Memory    32.0 GiB RAM, 26.0 GiB usable. \
             The 0.5 GiB GPU has no usable memory: models run on the CPU"
        );
        assert_eq!(
            weak_gpu[2],
            "Reserved  6.0 GiB of RAM for the system, 1.5 GiB of GPU memory, 2.0 GiB for the context"
        );
        assert_eq!(
            no_gpu[1],
            "Memory    32.0 GiB RAM, 26.0 GiB usable. No GPU found: models run on the CPU"
        );
        assert_eq!(
            no_gpu[2],
            "Reserved  6.0 GiB for the system, 2.0 GiB for the context"
        );
    }

    #[test]
    fn a_model_takes_two_aligned_lines() {
        let builds = "pub/starred,star.gguf,gguf,31.5,11.5\n\
                      pub/plain,plain.gguf,gguf,9,0\n";
        let lines = report(builds, 500.0);
        // Native comes first, then the build that needs its table on disk.
        assert_eq!(lines[0][0], "    pub/plain  [loader]");
        assert_eq!(
            lines[0][1],
            "         9.0 GiB file      9.0 GiB in memory  plain.gguf"
        );
        assert_eq!(lines[1][0], "  * pub/starred  [loader]");
        assert_eq!(
            lines[1][1],
            "        31.5 GiB file     20.0 GiB in memory  star.gguf"
        );
    }

    #[test]
    fn a_build_that_does_not_run_says_why() {
        let builds = "pub/starred,whole repo,safetensors,5,0\n\
                      pub/plain,huge.gguf,gguf,90,0\n";
        let lines = report(builds, 50.0);
        // No engine in the test data loads safetensors.
        assert!(lines.contains(&[
            "  * pub/starred  no engine loads this file on this machine".to_owned(),
            "         5.0 GiB file   whole repo".to_owned(),
        ]));
        // The loader takes the GGUF file, and 90 GiB does not fit.
        assert!(lines.contains(&[
            "    pub/plain  too large for the memory of this machine".to_owned(),
            "        90.0 GiB file   huge.gguf  not enough free disk".to_owned(),
        ]));
    }
}
