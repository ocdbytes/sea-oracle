//! Local model paths and launch instructions shown after a download.

use std::path::Path;

use oracle_core::catalogue::Format;
use oracle_core::fit::Fit;

use super::Job;
use crate::commands::shell_word;
use crate::style::{Style, paint};

/// Shows what to open after a successful download without loading any file.
pub(super) fn show(jobs: &[Job<'_>], root: &Path) {
    outln!("\n{}", paint(Style::BOLD, "Model files"));
    for job in jobs {
        let candidate = job.candidate;
        let build = candidate.build();
        let file = (build.format() == Format::Gguf)
            .then(|| {
                job.transfers
                    .iter()
                    .find(|file| file.path() == build.file())
            })
            .flatten();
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
        if let Some(command) = file.and_then(|_| llama_command(path, candidate.fit(), engines)) {
            outln!("    {}", paint(Style::DIM, "With llama.cpp installed:"));
            outln!("    {}", paint(Style::CYAN, command));
        } else if !engines.is_empty() {
            outln!(
                "    {}",
                paint(
                    Style::DIM,
                    format!("Compatible engines: {}", engines.join(", "))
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
    }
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
