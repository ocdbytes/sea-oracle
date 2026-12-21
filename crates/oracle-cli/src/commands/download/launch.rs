//! Local model paths and launch instructions shown after a download.

use std::path::Path;

use oracle_core::catalogue::Format;
use oracle_core::download::Transfer;
use oracle_core::fit::Fit;

use super::Job;
use crate::commands::shell_word;
use crate::style::{Style, paint};

/// Shows what to open after a successful download without loading any file.
pub(super) fn show(jobs: &[Job<'_>], root: &Path) {
    outln!("\n{}", paint(Style::BOLD, "Model files"));
    for job in jobs {
        let candidate = job.candidate;
        let file = model_file(job);
        let folder;
        let path = if let Some(file) = file {
            file.target()
        } else {
            folder = root.join(candidate.model().id());
            &folder
        };
        match path.to_str() {
            Some(text) if !text.chars().any(char::is_control) => {
                outln!("  {}", paint(Style::BOLD, text));
            }
            _ => outln!("  {}", paint(Style::BOLD, format!("{path:?}"))),
        }
        let engines = candidate.engines();
        let fit = assessed_fit(job);
        let size_changed = fit != candidate.fit();
        if let Some(command) = file.and_then(|file| llama_command(file.target(), fit, engines)) {
            outln!("    {}", paint(Style::DIM, "With llama.cpp installed:"));
            outln!("    {}", paint(Style::CYAN, command));
        } else if !engines.is_empty() {
            outln!(
                "    {}",
                paint(
                    Style::DIM,
                    format!(
                        "{}: {}",
                        if size_changed {
                            "Catalogue engines"
                        } else {
                            "Compatible engines"
                        },
                        engines.join(", ")
                    )
                )
            );
        } else {
            outln!(
                "    {}",
                paint(
                    Style::DIM,
                    "No compatible fit on the device of this analysis."
                )
            );
        }
        if size_changed && file.is_some() && candidate.fit() == Some(Fit::Native) {
            outln!(
                "    {}",
                paint(
                    Style::DIM,
                    "The files changed size; native fit is not confirmed."
                )
            );
        }
    }
}

fn model_file<'a>(job: &'a Job<'_>) -> Option<&'a Transfer> {
    let build = job.candidate.build();
    if build.format() != Format::Gguf {
        return None;
    }
    job.transfers
        .iter()
        .find(|file| file.path() == build.file())
        .or_else(|| {
            job.transfers
                .iter()
                .find(|file| build.is_first_gguf_shard(file.path()))
        })
}

/// The saved fit applies only while the resolved files have the assessed size.
fn assessed_fit(job: &Job<'_>) -> Option<Fit> {
    job.candidate
        .fit()
        .filter(|_| job.bytes() == job.candidate.build().bytes())
}

fn llama_command(path: &Path, fit: Option<Fit>, engines: &[String]) -> Option<String> {
    if fit != Some(Fit::Native) || !engines.iter().any(|engine| engine == "llama.cpp") {
        return None;
    }
    let path = path
        .to_str()
        .filter(|text| !text.chars().any(char::is_control))?;
    Some(format!(
        "llama-cli --model {} --ctx-size 2048",
        shell_word(path)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use oracle_core::Gib;
    use oracle_core::fit;
    use oracle_core::hardware::Hardware;
    use oracle_core::installed::Installed;
    use oracle_core::select;
    use oracle_core::store::{Device, SavedList};

    use crate::commands::download::{jobs, reread};
    use crate::fixtures;

    #[test]
    fn offers_the_first_shard_but_not_a_native_example_after_an_update_changes_size() {
        let first = "variant/a-00001-of-00002.gguf";
        let second = "variant/a-00002-of-00002.gguf";
        let files = format!(
            "{}pub/model,a.gguf,{second},5,\npub/model,a.gguf,{first},5,\n",
            fixtures::FILES
        );
        let catalogue = fixtures::catalogue(
            "pub/model,f,moe,,high,1,stock,,\n",
            "pub/model,a.gguf,gguf,1,0,rev\n",
            "llama.cpp\n",
            "llama.cpp,*,gguf,*,yes,yes,\n",
        )
        .with_files(&files)
        .unwrap();
        let hw = Hardware::builder()
            .name("Test CPU")
            .ram(Gib::new(16.0))
            .build()
            .unwrap();
        let context = fit::DEFAULT_CONTEXT;
        let saved = SavedList::from_assessments(
            Device::new(&hw, context, true),
            &fit::assess(&catalogue, &hw, context),
        );
        let candidates = select::candidates(&catalogue, &saved);
        let root = Path::new("/models");
        let mut jobs = jobs(&candidates, &[true], root, &Installed::default(), false).unwrap();
        let [job] = jobs.as_slice() else {
            panic!("expected one named build");
        };
        let entry = model_file(job).unwrap();
        assert_eq!(entry.path(), first);
        let engines = job.candidate.engines();
        assert!(
            llama_command(entry.target(), assessed_fit(job), engines)
                .unwrap()
                .contains("a-00001-of-00002.gguf")
        );

        let newer = Transfer::new("pub/model", "new", first, 15, None, root).unwrap();
        let mut installed = Installed::default();
        installed.record("pub/model", "a.gguf", &[newer]).unwrap();
        reread(&mut jobs, &installed, root).unwrap();
        let job = &jobs[0];
        let entry = model_file(job).unwrap();
        assert_eq!(entry.path(), first);
        assert!(llama_command(entry.target(), assessed_fit(job), engines).is_none());
    }

    #[test]
    fn the_launch_example_quotes_the_path_and_only_covers_native_llama_cpp() {
        let path = Path::new("/Volumes/My disk/library's $model.gguf");
        let engines = ["llama.cpp".to_owned()];
        assert_eq!(
            llama_command(path, Some(Fit::Native), &engines).as_deref(),
            Some(r"llama-cli --model '/Volumes/My disk/library'\''s $model.gguf' --ctx-size 2048")
        );
        assert_eq!(llama_command(path, Some(Fit::TableOnDisk), &engines), None);
        assert_eq!(
            llama_command(path, Some(Fit::Native), &["ds4".to_owned()]),
            None
        );
        assert_eq!(
            llama_command(
                Path::new("/models/break\x1b.gguf"),
                Some(Fit::Native),
                &engines
            ),
            None
        );
    }
}
