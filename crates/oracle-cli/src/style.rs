//! Colours and text styles for terminal output.
//!
//! Text is styled with ANSI escape sequences. In the default `auto` mode the
//! styles are applied only when all of these hold:
//!
//! - The output stream is a terminal, so piped and redirected output is plain.
//! - The `NO_COLOR` environment variable is unset or empty
//!   (<https://no-color.org>).
//! - `TERM` is not `dumb`.

use std::fmt::Display;
use std::io::IsTerminal;

use clap::ColorChoice;

/// A text style, held as the parameters of an ANSI "select graphic rendition"
/// sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Style(&'static str);

impl Style {
    /// Bold text, for names and headings.
    pub(crate) const BOLD: Self = Self("1");
    /// Dim text, for labels and secondary information.
    pub(crate) const DIM: Self = Self("2");
    /// Bold green text.
    pub(crate) const GREEN: Self = Self("1;32");
    /// Bold cyan text.
    pub(crate) const CYAN: Self = Self("1;36");
    /// Bold yellow text.
    pub(crate) const YELLOW: Self = Self("1;33");
    /// Bold magenta text.
    pub(crate) const MAGENTA: Self = Self("1;35");
    /// Bold red text.
    pub(crate) const RED: Self = Self("1;31");
    /// Bold text with foreground and background swapped, for the row under
    /// a cursor.
    pub(crate) const SELECTED: Self = Self("1;7");
}

/// Applies styles to text, or leaves the text plain when styling is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Painter {
    enabled: bool,
}

impl Painter {
    /// Returns the painter for standard output, with the colour rules of
    /// `choice`.
    pub(crate) fn stdout(choice: ColorChoice) -> Self {
        let terminal = std::io::stdout().is_terminal();
        Self::resolve(choice, terminal, |name| std::env::var(name).ok())
    }

    /// Returns the painter for standard error, with the colour rules of
    /// `choice`.
    pub(crate) fn stderr(choice: ColorChoice) -> Self {
        let terminal = std::io::stderr().is_terminal();
        Self::resolve(choice, terminal, |name| std::env::var(name).ok())
    }

    /// Decides whether styling is on.
    ///
    /// `terminal` says whether the output stream is a terminal. `env` returns
    /// the value of an environment variable.
    fn resolve(choice: ColorChoice, terminal: bool, env: impl Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
        let enabled = match choice {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                terminal && !set("NO_COLOR") && env("TERM").as_deref() != Some("dumb")
            }
        };
        Self { enabled }
    }

    /// Returns `text` in `style`, or as it is when colours are off.
    pub(crate) fn paint(self, style: Style, text: impl Display) -> String {
        if self.enabled {
            format!("\x1b[{}m{text}\x1b[0m", style.0)
        } else {
            text.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::env;

    #[test]
    fn auto_styles_only_a_terminal() {
        let term = env(&[("TERM", "xterm-256color")]);
        assert!(Painter::resolve(ColorChoice::Auto, true, &term).enabled);
        assert!(!Painter::resolve(ColorChoice::Auto, false, &term).enabled);
    }

    #[test]
    fn auto_respects_no_color_and_dumb_terminals() {
        let no_color = env(&[("TERM", "xterm"), ("NO_COLOR", "1")]);
        let empty = env(&[("TERM", "xterm"), ("NO_COLOR", "")]);
        let dumb = env(&[("TERM", "dumb")]);
        assert!(!Painter::resolve(ColorChoice::Auto, true, no_color).enabled);
        assert!(Painter::resolve(ColorChoice::Auto, true, empty).enabled);
        assert!(!Painter::resolve(ColorChoice::Auto, true, dumb).enabled);
    }

    #[test]
    fn an_explicit_choice_overrides_the_rules() {
        let no_color = env(&[("NO_COLOR", "1")]);
        let term = env(&[("TERM", "xterm")]);
        assert!(Painter::resolve(ColorChoice::Always, false, no_color).enabled);
        assert!(!Painter::resolve(ColorChoice::Never, true, term).enabled);
    }

    #[test]
    fn paint_wraps_the_text_only_when_enabled() {
        let on = Painter { enabled: true };
        let off = Painter { enabled: false };
        assert_eq!(on.paint(Style::GREEN, "ok"), "\x1b[1;32mok\x1b[0m");
        assert_eq!(off.paint(Style::GREEN, "ok"), "ok");
    }
}
