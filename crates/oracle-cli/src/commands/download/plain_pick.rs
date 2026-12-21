//! Line-oriented selection when the terminal dashboard is disabled.

use std::io;

use oracle_core::select::{self, Candidate, Preset, UseCase};

use super::Result;
use crate::format::{file_size, fit_status};
use crate::style::{Style, paint};

pub(super) fn pick(candidates: &[Candidate<'_>], usecase: UseCase) -> Result<Option<Vec<bool>>> {
    if !super::prompts_available() {
        return Err(
            "pass --essential, --supported or --all when stdin or stdout is not a terminal".into(),
        );
    }
    let shown: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter(|(_, candidate)| usecase.includes(candidate.model().category()))
        .map(|(index, _)| index)
        .collect();
    if shown.is_empty() {
        outln!("{}", paint(Style::DIM, "No builds match the use case."));
        return Ok(None);
    }
    outln!("{}", paint(Style::BOLD, "Choose builds to download"));
    outln!(
        "{}",
        paint(
            Style::DIM,
            "Enter essential, supported, all, build numbers (1,3-5), list [search], or q."
        )
    );
    let mut text = String::new();
    loop {
        out!("{}", paint(Style::BOLD, "Selection: "));
        text.clear();
        if io::stdin().read_line(&mut text)? == 0 {
            outln!();
            return Ok(None);
        }
        let text = text.trim();
        match text {
            "q" => return Ok(None),
            "essential" => {
                return Ok(Some(select::preselect(
                    candidates,
                    Preset::Essential,
                    usecase,
                )));
            }
            "supported" => {
                return Ok(Some(select::preselect(
                    candidates,
                    Preset::Supported,
                    usecase,
                )));
            }
            "all" => return Ok(Some(select::preselect(candidates, Preset::All, usecase))),
            _ => {}
        }
        if text == "list" || text.starts_with("list ") {
            let query = text[4..].trim().to_ascii_lowercase();
            let mut found = false;
            for (position, &index) in shown.iter().enumerate() {
                let candidate = &candidates[index];
                let repo = candidate.model().id();
                let build = candidate.build().file();
                if query.is_empty()
                    || repo.to_ascii_lowercase().contains(&query)
                    || build.to_ascii_lowercase().contains(&query)
                {
                    let (style, fit, _) = fit_status(candidate.fit());
                    outln!(
                        "{} {} · {} · {} · {}",
                        paint(Style::DIM, format!("{:>4}.", position + 1)),
                        paint(Style::BOLD, repo),
                        paint(Style::PLAIN, build),
                        paint(Style::DIM, file_size(candidate.bytes())),
                        paint(style, fit)
                    );
                    found = true;
                }
            }
            if !found {
                outln!("{}", paint(Style::DIM, "No builds match that search."));
            }
            continue;
        }
        if let Some(picked) = numbers(text, &shown, candidates.len()) {
            return Ok(Some(picked));
        }
        outln!(
            "{}",
            paint(
                Style::YELLOW,
                format!(
                    "Use build numbers 1–{}, list [search], a preset, or q.",
                    shown.len()
                )
            )
        );
    }
}

fn numbers(text: &str, shown: &[usize], count: usize) -> Option<Vec<bool>> {
    let mut picked = vec![false; count];
    for part in text.split(',').map(str::trim) {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let first = first.trim().parse::<usize>().ok()?.checked_sub(1)?;
        let last = last.trim().parse::<usize>().ok()?.checked_sub(1)?;
        if first > last {
            return None;
        }
        for &index in shown.get(first..=last)? {
            picked[index] = true;
        }
    }
    Some(picked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_select_positions_in_the_filtered_list() {
        assert_eq!(
            numbers("1,2-3", &[0, 3, 4], 5),
            Some(vec![true, false, false, true, true])
        );
        for invalid in ["0", "3-1", "1,4", "2-", "", "1,"] {
            assert_eq!(numbers(invalid, &[0, 3, 4], 5), None, "{invalid}");
        }
    }
}
