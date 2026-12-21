//! Interactive terminal screens for the sea-oracle command line.

#![forbid(unsafe_code)]

use std::io::{self, IsTerminal};

pub mod browse;
pub mod format;
pub mod live;
pub mod review;
pub mod serve;
pub mod style;
pub mod terminal;
pub mod tui;

pub type Result<T, E = Box<dyn std::error::Error>> = std::result::Result<T, E>;

/// Whether stdin and stdout can run a full-screen interface.
pub fn available() -> bool {
    io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && std::env::var("TERM").as_deref() != Ok("dumb")
}

#[cfg(test)]
mod fixtures {
    pub(crate) use oracle_core::fixtures::{FILES, catalogue, temp};

    pub(crate) fn env(
        vars: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<String> {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }
}
