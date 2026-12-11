//! Colours and text styles for terminal output.
//!
//! Text is styled with ANSI escape sequences. In the default `auto` mode the
//! styles are applied only when all of these hold:
//!
//! - The output stream is a terminal, so piped and redirected output is plain.
//! - The `NO_COLOR` environment variable is unset or empty (<https://no-color.org>).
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

/// The light end of the blue gradient of the logo, as red, green and blue.
const LIGHT_BLUE: [u8; 3] = [130, 200, 255];
/// The deep end of the gradient.
const DEEP_BLUE: [u8; 3] = [40, 100, 235];
/// The gradient in the 256 colours that every colour terminal has, from the
/// light end to the deep end.
const BLUES: [u8; 6] = [117, 111, 75, 69, 33, 27];

/// Applies styles to text, or leaves the text plain when styling is off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Painter {
    enabled: bool,
    /// True when the terminal says that it shows 24-bit colours.
    truecolor: bool,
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
        // Terminals with 24-bit colours set this variable. There is no
        // other common way to ask.
        let truecolor = matches!(env("COLORTERM").as_deref(), Some("truecolor" | "24bit"));
        Self { enabled, truecolor }
    }

    /// Returns `text` in `style`, or as it is when colours are off.
    pub(crate) fn paint(self, style: Style, text: impl Display) -> String {
        if self.enabled {
            format!("\x1b[{}m{text}\x1b[0m", style.0)
        } else {
            text.to_string()
        }
    }

    /// Paints `text` in one colour of the blue gradient of the logo.
    ///
    /// `position` runs from 0.0, the light end, to 1.0, the deep end. A
    /// terminal with 24-bit colours gets the exact colour, and every other
    /// one the nearest of six blues of the 256-colour palette.
    pub(crate) fn blue(self, position: f32, text: impl Display) -> String {
        if !self.enabled {
            return text.to_string();
        }
        let position = position.clamp(0.0, 1.0);
        if self.truecolor {
            let [red, green, blue] = [0, 1, 2].map(|part| {
                let (light, deep) = (f32::from(LIGHT_BLUE[part]), f32::from(DEEP_BLUE[part]));
                (light + (deep - light) * position).round() as u8
            });
            format!("\x1b[38;2;{red};{green};{blue}m{text}\x1b[0m")
        } else {
            let step = (position * (BLUES.len() - 1) as f32).round() as usize;
            format!("\x1b[38;5;{}m{text}\x1b[0m", BLUES[step])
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
        let on = Painter {
            enabled: true,
            truecolor: false,
        };
        let off = Painter {
            enabled: false,
            truecolor: true,
        };
        assert_eq!(on.paint(Style::GREEN, "ok"), "\x1b[1;32mok\x1b[0m");
        assert_eq!(off.paint(Style::GREEN, "ok"), "ok");
    }

    #[test]
    fn the_blue_gradient_runs_from_light_to_deep() {
        let full = env(&[("TERM", "xterm"), ("COLORTERM", "truecolor")]);
        let full = Painter::resolve(ColorChoice::Always, true, full);
        assert_eq!(full.blue(0.0, "x"), "\x1b[38;2;130;200;255mx\x1b[0m");
        assert_eq!(full.blue(0.5, "x"), "\x1b[38;2;85;150;245mx\x1b[0m");
        assert_eq!(full.blue(1.0, "x"), "\x1b[38;2;40;100;235mx\x1b[0m");
        // A position outside the gradient is its nearest end.
        assert_eq!(full.blue(7.0, "x"), full.blue(1.0, "x"));
        // Without 24-bit colours, six blues of the 256-colour palette.
        let basic = Painter::resolve(ColorChoice::Always, true, env(&[("TERM", "xterm")]));
        assert_eq!(basic.blue(0.0, "x"), "\x1b[38;5;117mx\x1b[0m");
        assert_eq!(basic.blue(0.5, "x"), "\x1b[38;5;69mx\x1b[0m");
        assert_eq!(basic.blue(1.0, "x"), "\x1b[38;5;27mx\x1b[0m");
        // With colours off, the text is plain.
        let off = Painter::resolve(ColorChoice::Never, true, env(&[("COLORTERM", "truecolor")]));
        assert_eq!(off.blue(0.5, "x"), "x");
    }
}
