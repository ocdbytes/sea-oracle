//! The texts that several commands format in the same way: counts, sizes,
//! errors and how a build fits.

use std::error::Error;

use oracle_core::Gib;
use oracle_core::fit::Fit;

use crate::style::Style;

/// Formats a count with its noun: `1 file`, `3 files`.
pub(crate) fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// Shortens `text` to `width` characters and marks the cut with `…`.
pub(crate) fn clip(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let kept: String = text.chars().take(width - 1).collect();
    format!("{kept}…")
}

/// Shortens `text` to `width` characters by cutting out its middle, and
/// marks the cut with `…`. The start, such as a label, and the end, such as
/// the folder at the end of a path, stay.
pub(crate) fn clip_middle(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let head = width / 3;
    let tail = width - head - 1;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

/// Formats a number of bytes as GiB with one decimal.
pub(crate) fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", Gib::from_bytes(bytes as f64))
}

/// Formats the size of one file in the unit that suits it: KiB, MiB or GiB.
pub(crate) fn file_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let size = bytes as f64;
    if size < KIB * KIB {
        format!("{:.0} KiB", (size / KIB).ceil())
    } else if size < KIB * KIB * KIB {
        format!("{:.1} MiB", size / (KIB * KIB))
    } else {
        gib(bytes)
    }
}

/// Returns the causes of `error`, the nearest first.
pub(crate) fn causes<'a>(error: &'a dyn Error) -> impl Iterator<Item = &'a (dyn Error + 'static)> {
    std::iter::successors(error.source(), |&cause| cause.source())
}

/// Returns the text of `error` followed by the text of each of its causes,
/// separated by `: `.
pub(crate) fn with_causes(error: &dyn Error) -> String {
    let mut text = error.to_string();
    for cause in causes(error) {
        text.push_str(&format!(": {cause}"));
    }
    text
}

/// Returns the colour of `fit`, which every command uses for it.
pub(crate) fn fit_style(fit: Fit) -> Style {
    match fit {
        Fit::Native => Style::GREEN,
        Fit::TableOnDisk => Style::CYAN,
        Fit::SplitWithRam => Style::YELLOW,
        Fit::SsdStreaming => Style::MAGENTA,
        Fit::None => Style::RED,
    }
}

/// Returns how a build runs on the device of the saved list: the colour,
/// the short text of the list and the text that follows `Runs` in the
/// details. `None` is a build that the list does not hold.
pub(crate) fn fit_status(fit: Option<Fit>) -> (Style, &'static str, &'static str) {
    let not_listed = (Style::DIM, "does not run", "not on the device of this list");
    let Some(fit) = fit else {
        return not_listed;
    };
    let (short, how) = match fit {
        Fit::Native => ("runs natively", "natively"),
        Fit::TableOnDisk => ("table on disk", "with the lookup table on disk"),
        Fit::SplitWithRam => ("uses system RAM", "with experts or layers in system RAM"),
        Fit::SsdStreaming => ("SSD streaming", "with experts streamed from the SSD"),
        Fit::None => return not_listed,
    };
    (fit_style(fit), short, how)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_to_the_width_with_a_mark() {
        assert_eq!(clip("abcdef", 6), "abcdef");
        assert_eq!(clip("abcdef", 4), "abc…");
        assert_eq!(clip("abcdef", 1), "…");
        assert_eq!(clip("abcdef", 0), "");
    }

    #[test]
    fn a_long_line_keeps_its_label_and_the_end_of_its_path() {
        let line = "Location  /private/tmp/models/disk/p1";
        assert_eq!(clip_middle(line, 60), line);
        let cut = clip_middle(line, 24);
        assert_eq!(cut, "Location…/models/disk/p1");
        assert_eq!(cut.chars().count(), 24);
        assert_eq!(clip_middle(line, 0), "");
    }

    #[test]
    fn a_size_is_given_in_the_unit_that_suits_it() {
        assert_eq!(gib(3 * 1024 * 1024 * 1024 / 2), "1.5 GiB");
        assert_eq!(file_size(1609), "2 KiB");
        assert_eq!(file_size(5 * 1024 * 1024 / 2), "2.5 MiB");
        assert_eq!(file_size(3 * 1024 * 1024 * 1024 / 2), "1.5 GiB");
    }

    #[test]
    fn an_error_is_printed_with_its_causes() {
        let cause = std::io::Error::other("No space left on device");
        let error = oracle_core::installed::RecordError::Io {
            path: "/models/installed.csv".into(),
            source: cause,
        };
        assert_eq!(
            with_causes(&error),
            "cannot use /models/installed.csv: No space left on device"
        );
        let plain = std::io::Error::other("no cause");
        assert_eq!(with_causes(&plain), "no cause");
    }
}
