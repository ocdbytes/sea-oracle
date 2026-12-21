//! The folders and files that `sea-oracle` uses on this machine.
//!
//! Everything lives in one folder, the sea-oracle home. It is `~/.sea-oracle`,
//! or the folder named by the `SEA_ORACLE_HOME` environment variable.

use std::path::{Path, PathBuf};

use oracle_core::hardware::{self, Mount};
use oracle_core::{popularity, store};

/// Returns the home folder of the user from `HOME`, when it is set.
fn user_home(env: &impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Returns the sea-oracle home, or `None` when no home folder is known.
///
/// `SEA_ORACLE_HOME` is read as `--dir` is: a leading `~` is the home
/// folder, and a relative path is taken from the current folder.
pub(crate) fn oracle_home() -> Option<PathBuf> {
    oracle_home_with(env)
}

/// Does the work of [`oracle_home`]. `env` returns the value of an
/// environment variable.
fn oracle_home_with(env: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    env("SEA_ORACLE_HOME")
        .filter(|value| !value.trim().is_empty())
        .map(|value| expand_with(&value, &env))
        .or_else(|| Some(user_home(&env)?.join(".sea-oracle")))
}

/// Returns the file in `home` that holds the builds found by `analyse`.
pub(crate) fn saved_list(home: &Path) -> PathBuf {
    home.join(store::FILE)
}

/// Returns the file in `home` that holds the likes fetched from Hugging Face.
pub(crate) fn likes(home: &Path) -> PathBuf {
    home.join(popularity::FILE)
}

/// Returns the file in `home` that holds the location of the last download.
pub(crate) fn last_location(home: &Path) -> PathBuf {
    home.join("last-location")
}

/// Returns the default download location in `home`.
pub(crate) fn models(home: &Path) -> PathBuf {
    home.join("models")
}

/// The options that name the download location.
#[derive(Debug, Default, PartialEq, clap::Args)]
pub(crate) struct Location {
    /// Location of the downloads [default: ~/.sea-oracle/models]
    #[arg(long, value_name = "PATH")]
    pub dir: Option<String>,

    /// Use the folder sea-oracle/models on an attached disk
    ///
    /// NAME is the name of the disk. Without NAME, the only attached disk
    /// is used, and the attached disks are listed when there are several.
    #[arg(
        long,
        value_name = "NAME",
        num_args = 0..=1,
        default_missing_value = "",
        conflicts_with = "dir"
    )]
    pub disk: Option<String>,
}

impl Location {
    /// Returns the download location: the folder of `--dir`, the folder
    /// `sea-oracle/models` on the disk of `--disk`, or the default location
    /// in the sea-oracle home.
    ///
    /// # Errors
    ///
    /// Returns an error when the disk is not found, when several disks are
    /// attached and none is named, or when no option is given and no home
    /// folder is known.
    pub(crate) fn path(&self) -> Result<PathBuf, LocationError> {
        let problem = |text: String| LocationError(text);
        match (&self.dir, &self.disk) {
            (Some(dir), _) if dir.trim().is_empty() => Err(problem(
                "--dir needs the path of a folder, and got an empty text".to_owned(),
            )),
            (Some(dir), _) => Ok(expand(dir)),
            (None, Some(name)) => {
                let disks = hardware::disks();
                let names: Vec<String> = disks.iter().map(Mount::name).collect();
                match pick(&names, name) {
                    Ok(index) => Ok(disks[index].point().join("sea-oracle").join("models")),
                    Err(reason) => Err(problem(format!("{reason}{}", listing(&disks)))),
                }
            }
            (None, None) => oracle_home().map(|home| models(&home)).ok_or_else(|| {
                problem("no home folder is known; pass --dir or set SEA_ORACLE_HOME".to_owned())
            }),
        }
    }
}

/// Why the options give no download location. The text is one line, or one
/// line and the list of the attached disks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocationError(String);

impl std::fmt::Display for LocationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LocationError {}

/// Returns the index in `disks`, the names of the attached disks, of the
/// disk with the name `name`, or of the only disk when `name` is empty. The
/// case of ASCII letters in the name is ignored.
///
/// # Errors
///
/// Returns one line that says why no disk was chosen.
fn pick(disks: &[String], name: &str) -> Result<usize, String> {
    match disks {
        [] => Err("no attached disk was found; name a folder with --dir".to_owned()),
        [_] if name.is_empty() => Ok(0),
        _ if name.is_empty() => Err(format!(
            "{} disks are attached; name one with --disk NAME",
            disks.len()
        )),
        _ => disks
            .iter()
            .position(|disk| disk.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("no attached disk has the name `{name}`")),
    }
}

/// Formats `disks` as one line each, with the name, the file system, the
/// free space and the mount point.
fn listing(disks: &[Mount]) -> String {
    let width = disks
        .iter()
        .map(|disk| disk.name().len())
        .max()
        .unwrap_or(0);
    disks
        .iter()
        .map(|disk| {
            let free = hardware::free_disk(disk.point())
                .map_or_else(String::new, |free| format!("{free:.1} GiB free"));
            format!(
                "\n  {:<width$}  {:<6}  {free:>16}  {}",
                disk.name(),
                disk.kind(),
                disk.point().display()
            )
        })
        .collect()
}

/// Turns a path typed by the user into an absolute path, expanding a
/// leading `~`. A relative path is taken from the current folder, so that
/// the path names the same folder when the program runs from another one.
pub(crate) fn expand(text: &str) -> PathBuf {
    expand_with(text, env)
}

/// Expands a literal `~` component without trimming or resolving symlinks.
pub(crate) fn expand_os(path: &Path) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};

    if path.as_os_str().is_empty() {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "A path cannot be empty",
        ));
    }
    if let Ok(rest) = path.strip_prefix("~") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|home| home.is_absolute())
            .ok_or_else(|| {
                Error::new(ErrorKind::NotFound, "Expanding ~ requires an absolute HOME")
            })?;
        return Ok(home.join(rest));
    }
    std::path::absolute(path)
}

/// Does the work of [`expand`]. `env` returns the value of an environment
/// variable.
fn expand_with(text: &str, env: impl Fn(&str) -> Option<String>) -> PathBuf {
    let text = text.trim();
    let rest = text
        .strip_prefix("~/")
        .or_else(|| (text == "~").then_some(""));
    let path = match (rest, user_home(&env)) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(text),
    };
    // Without a current folder, the path stays relative.
    std::path::absolute(&path).unwrap_or(path)
}

/// Formats a path for display, with the home folder written as `~`.
pub(crate) fn display(path: &Path) -> String {
    display_with(path, env)
}

/// Does the work of [`display`]. `env` returns the value of an environment
/// variable.
fn display_with(path: &Path, env: impl Fn(&str) -> Option<String>) -> String {
    match user_home(&env).and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned)) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// Returns the value of the environment variable `name`, when it is set
/// and is valid text.
pub(crate) fn env(name: &str) -> Option<String> {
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
            oracle_home_with(home),
            Some(PathBuf::from("/home/u/.sea-oracle"))
        );
        assert_eq!(oracle_home_with(set), Some(PathBuf::from("/data/oracle")));
        let tilde = vars(&[("HOME", "/home/u"), ("SEA_ORACLE_HOME", "~/oracle")]);
        assert_eq!(
            oracle_home_with(tilde),
            Some(PathBuf::from("/home/u/oracle"))
        );
        assert_eq!(oracle_home_with(vars(&[])), None);
        assert_eq!(saved_list(Path::new("/h")), Path::new("/h/supported.csv"));
        assert_eq!(likes(Path::new("/h")), Path::new("/h/likes.csv"));
        assert_eq!(models(Path::new("/h")), Path::new("/h/models"));
    }

    #[test]
    fn the_location_options_name_a_folder_or_a_disk() {
        use crate::commands::parse;

        let named: Location = parse("--disk T7").unwrap();
        assert_eq!(named.disk.as_deref(), Some("T7"));
        // Without a name the value is empty, also before another option.
        let unnamed: Location = parse("--disk").unwrap();
        assert_eq!(unnamed.disk.as_deref(), Some(""));
        assert_eq!(parse::<Location>("").unwrap(), Location::default());
        assert!(parse::<Location>("--disk T7 --dir /mnt/models").is_err());

        let folder: Location = parse("--dir /mnt/models").unwrap();
        assert_eq!(folder.path(), Ok(PathBuf::from("/mnt/models")));
        for empty in ["", "   "] {
            let location = Location {
                dir: Some(empty.to_owned()),
                disk: None,
            };
            let error = location.path().unwrap_err().to_string();
            assert!(
                error.starts_with("--dir needs the path of a folder"),
                "{error}"
            );
        }
    }

    #[test]
    fn a_disk_is_picked_by_its_name_or_when_it_is_the_only_one() {
        let disks = ["T7".to_owned(), "Backup".to_owned()];
        assert_eq!(pick(&disks, "backup"), Ok(1));
        assert_eq!(pick(&disks[..1], ""), Ok(0));
        assert_eq!(
            pick(&disks, ""),
            Err("2 disks are attached; name one with --disk NAME".to_owned())
        );
        assert_eq!(
            pick(&disks, "T9"),
            Err("no attached disk has the name `T9`".to_owned())
        );
        assert!(pick(&[], "T7").unwrap_err().starts_with("no attached disk"));
    }

    #[test]
    fn a_tilde_is_expanded_and_shown_again() {
        let home = || vars(&[("HOME", "/home/u")]);
        assert_eq!(expand_with("~/models", home()), Path::new("/home/u/models"));
        assert_eq!(expand_with(" ~ ", home()), Path::new("/home/u"));
        assert_eq!(expand_with("/mnt/disk", home()), Path::new("/mnt/disk"));
        let here = std::env::current_dir().unwrap();
        assert_eq!(expand_with("~other/x", home()), here.join("~other/x"));
        assert_eq!(expand_with("models", home()), here.join("models"));
        assert_eq!(
            display_with(Path::new("/home/u/.sea-oracle/models"), home()),
            "~/.sea-oracle/models"
        );
        assert_eq!(display_with(Path::new("/home/u"), home()), "~");
        assert_eq!(display_with(Path::new("/mnt/disk"), home()), "/mnt/disk");
    }
}
