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
use std::sync::OnceLock;

use clap::ColorChoice;

/// A text style, held as the parameters of an ANSI "select graphic rendition"
/// sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Style(&'static str);

impl Style {
    /// Machine-readable output, independent of the color setting.
    pub(crate) const PLAIN: Self = Self("");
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

/// Whether standard output is styled. Text is plain until [`init`] sets it.
static STYLED: OnceLock<bool> = OnceLock::new();

/// Sets whether standard output is styled, with the colour rules of `choice`.
/// `main` calls it once, before a command prints.
pub(crate) fn init(choice: ColorChoice) {
    let _ = STYLED.set(enabled(choice, std::io::stdout().is_terminal()));
}

/// Returns `text` in `style`, or as it is when colours are off.
pub(crate) fn paint(style: Style, text: impl Display) -> String {
    wrap(STYLED.get().copied().unwrap_or(false), style, text)
}

/// Returns `text` in `style` for standard error, with the colour rules of
/// `choice`.
pub(crate) fn paint_stderr(choice: ColorChoice, style: Style, text: impl Display) -> String {
    wrap(
        enabled(choice, std::io::stderr().is_terminal()),
        style,
        text,
    )
}

/// Returns whether a stream is styled under `choice`. `terminal` says
/// whether the stream is a terminal.
fn enabled(choice: ColorChoice, terminal: bool) -> bool {
    resolve(choice, terminal, |name| std::env::var(name).ok())
}

/// Decides whether styling is on.
///
/// `terminal` says whether the output stream is a terminal. `env` returns
/// the value of an environment variable.
fn resolve(choice: ColorChoice, terminal: bool, env: impl Fn(&str) -> Option<String>) -> bool {
    let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
    match choice {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => terminal && !set("NO_COLOR") && env("TERM").as_deref() != Some("dumb"),
    }
}

/// Returns `text` in `style` when `styled`, and as it is otherwise.
fn wrap(styled: bool, style: Style, text: impl Display) -> String {
    if styled && style != Style::PLAIN {
        format!("\x1b[{}m{text}\x1b[0m", style.0)
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::env;

    #[test]
    fn auto_styles_only_a_terminal() {
        let term = env(&[("TERM", "xterm-256color")]);
        assert!(resolve(ColorChoice::Auto, true, &term));
        assert!(!resolve(ColorChoice::Auto, false, &term));
    }

    #[test]
    fn auto_respects_no_color_and_dumb_terminals() {
        let no_color = env(&[("TERM", "xterm"), ("NO_COLOR", "1")]);
        let empty = env(&[("TERM", "xterm"), ("NO_COLOR", "")]);
        let dumb = env(&[("TERM", "dumb")]);
        assert!(!resolve(ColorChoice::Auto, true, no_color));
        assert!(resolve(ColorChoice::Auto, true, empty));
        assert!(!resolve(ColorChoice::Auto, true, dumb));
    }

    #[test]
    fn an_explicit_choice_overrides_the_rules() {
        let no_color = env(&[("NO_COLOR", "1")]);
        let term = env(&[("TERM", "xterm")]);
        assert!(resolve(ColorChoice::Always, false, no_color));
        assert!(!resolve(ColorChoice::Never, true, term));
    }

    #[test]
    fn text_is_wrapped_only_when_styled() {
        assert_eq!(wrap(true, Style::GREEN, "ok"), "\x1b[1;32mok\x1b[0m");
        assert_eq!(wrap(false, Style::GREEN, "ok"), "ok");
    }

    #[test]
    fn text_is_plain_until_the_style_is_set() {
        // No test calls `init`, so the tests of the commands compare plain text.
        assert_eq!(paint(Style::GREEN, "ok"), "ok");
    }
}
