//! The folders and files that `sea-oracle` uses on this machine.
//!
//! Everything lives in one folder, the sea-oracle home. It is `~/.sea-oracle`, or the
//! folder named by the `SEA_ORACLE_HOME` environment variable.

use std::path::{Path, PathBuf};

fn user_home(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .find_map(|name| env(name).filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// Returns the sea-oracle home, or `None` when no home folder is known.
///
/// `env` returns the value of an environment variable.
pub fn oracle_home(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("SEA_ORACLE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(user_home(&env)?.join(".sea-oracle")))
}

/// Returns the file in `home` that holds the builds found by `analyse`.
pub fn saved_list(home: &Path) -> PathBuf {
    home.join("supported.csv")
}

/// Returns the file in `home` that holds the likes fetched from Hugging Face.
pub fn likes(home: &Path) -> PathBuf {
    home.join("likes.csv")
}

/// Returns the default download location in `home`.
pub fn models(home: &Path) -> PathBuf {
    home.join("models")
}

/// Returns the download location: `dir` as the user typed it, or the
/// default location in the sea-oracle home.
///
/// # Errors
///
/// Returns an error when `dir` is not given and no home folder is known.
pub fn location(dir: Option<&str>) -> Result<PathBuf, &'static str> {
    match dir {
        Some(dir) => Ok(expand(dir, env)),
        None => oracle_home(env)
            .map(|home| models(&home))
            .ok_or("no home folder is known; pass --dir or set SEA_ORACLE_HOME"),
    }
}

/// Turns a path typed by the user into a path, expanding a leading `~`.
pub fn expand(text: &str, env: impl Fn(&str) -> Option<String>) -> PathBuf {
    let text = text.trim();
    let rest = text
        .strip_prefix("~/")
        .or_else(|| (text == "~").then_some(""));
    match (rest, user_home(&env)) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(text),
    }
}

/// Formats a path for display, with the home folder written as `~`.
pub fn display(path: &Path, env: impl Fn(&str) -> Option<String>) -> String {
    match user_home(&env).and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::env as vars;

    #[test]
    fn the_oracle_home_is_in_the_user_home_unless_it_is_set() {
        let home = vars(&[("HOME", "/home/u")]);
        let set = vars(&[("HOME", "/home/u"), ("SEA_ORACLE_HOME", "/data/oracle")]);
        assert_eq!(
            oracle_home(home),
            Some(PathBuf::from("/home/u/.sea-oracle"))
        );
        assert_eq!(oracle_home(set), Some(PathBuf::from("/data/oracle")));
        assert_eq!(oracle_home(vars(&[])), None);
        assert_eq!(saved_list(Path::new("/h")), Path::new("/h/supported.csv"));
        assert_eq!(likes(Path::new("/h")), Path::new("/h/likes.csv"));
        assert_eq!(models(Path::new("/h")), Path::new("/h/models"));
    }

    #[test]
    fn a_tilde_is_expanded_and_shown_again() {
        let home = || vars(&[("HOME", "/home/u")]);
        assert_eq!(expand("~/models", home()), Path::new("/home/u/models"));
        assert_eq!(expand(" ~ ", home()), Path::new("/home/u"));
        assert_eq!(expand("/mnt/disk", home()), Path::new("/mnt/disk"));
        assert_eq!(expand("~other/x", home()), Path::new("~other/x"));
        assert_eq!(
            display(Path::new("/home/u/.sea-oracle/models"), home()),
            "~/.sea-oracle/models"
        );
        assert_eq!(display(Path::new("/home/u"), home()), "~");
        assert_eq!(display(Path::new("/mnt/disk"), home()), "/mnt/disk");
    }
}
