//! Validation, engine provisioning and client setup for local inference.

mod install;
pub mod jobs;
mod launch;
pub mod setup;

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub use install::{Install, Latest, Managed, Resolution, resolve};
pub use launch::{
    CacheType, FlashAttention, GpuLayers, KvBits, Launch, Llama, Mlx, Request, Switch,
};

/// The engine selected for a model on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Engine {
    /// llama.cpp's server for GGUF files.
    LlamaCpp,
    /// The guarded MLX-LM server for compatible Apple Silicon models.
    MlxLm,
}

impl fmt::Display for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::LlamaCpp => "llama-cpp",
            Self::MlxLm => "mlx-lm",
        })
    }
}

/// The default identifier advertised by the local server.
pub const DEFAULT_ALIAS: &str = "sea-oracle-local";

/// A serving operation failed or was interrupted before exec.
#[derive(Debug)]
pub struct Error {
    message: String,
    source: Option<io::Error>,
    signal: Option<u8>,
}

impl Error {
    /// The signal that interrupted serving, if one was received.
    pub fn signal(&self) -> Option<u8> {
        self.signal
    }

    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            source: None,
            signal: None,
        }
    }

    fn io(message: impl Into<String>, source: io::Error) -> Self {
        Self {
            message: message.into(),
            source: Some(source),
            signal: None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.message.is_empty()
            && let Some(source) = &self.source
        {
            return source.fmt(f);
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        if self.message.is_empty() {
            None
        } else {
            self.source
                .as_ref()
                .map(|source| source as &dyn std::error::Error)
        }
    }
}

impl From<io::Error> for Error {
    fn from(source: io::Error) -> Self {
        Self::io("", source)
    }
}

/// The result of a serving operation.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// A pre-exec cancellation flag, storing the received Unix signal number.
#[derive(Debug, Default)]
pub struct Cancellation(std::sync::Arc<AtomicUsize>);

impl Cancellation {
    /// The flag to register for SIGINT, SIGHUP and SIGTERM.
    pub fn flag(&self) -> &std::sync::Arc<AtomicUsize> {
        &self.0
    }

    /// Stops the operation if a signal was received.
    pub fn check(&self) -> Result<()> {
        let signal = self.0.load(Ordering::Relaxed) as u8;
        if signal == 0 {
            Ok(())
        } else {
            Err(Error {
                message: "Serving interrupted".into(),
                source: None,
                signal: Some(signal),
            })
        }
    }
}

fn valid_alias(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
}

fn private_wifi(ip: Ipv4Addr) -> bool {
    ip.is_private()
}

fn clean_path(path: &Path) -> bool {
    clean_text(path.as_os_str())
}

fn clean_text(value: &OsStr) -> bool {
    !value.to_string_lossy().chars().any(char::is_control)
}

fn executable(path: &Path) -> bool {
    use rustix::fs::{Access, AtFlags, CWD, accessat};

    path.is_absolute()
        && clean_path(path)
        && path.is_file()
        && accessat(CWD, path, Access::EXEC_OK, AtFlags::EACCESS).is_ok()
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    find_in_path(name, &std::env::var_os("PATH")?)
}

fn find_in_path(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|p| p.is_absolute())
        .map(|p| p.join(name))
        .find(|p| executable(p))
}

fn clean_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().env("PATH", "/usr/bin:/bin");
    for name in ["HOME", "LANG", "LC_CTYPE", "TMPDIR"] {
        if let Some(value) = std::env::var_os(name).filter(|v| !v.is_empty() && clean_text(v))
            && (name != "HOME" || Path::new(&value).is_absolute())
        {
            command.env(name, value);
        }
    }
    command
}

fn mlx_command(python: &Path, hf_home: &Path) -> Command {
    let mut command = clean_command(python);
    command
        .env("HF_HUB_OFFLINE", "1")
        .env("TRANSFORMERS_OFFLINE", "1")
        .env("HF_HUB_DISABLE_TELEMETRY", "1")
        .env("HF_HUB_DISABLE_IMPLICIT_TOKEN", "1")
        .env("HF_HOME", hf_home)
        .args(["-I", "-c", include_str!("mlx_server.py")]);
    command
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::{env, fs};

    use super::*;

    #[test]
    fn path_search_skips_an_executable_the_caller_cannot_run() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        for directory in [&first, &second] {
            fs::create_dir(directory).unwrap();
            fs::write(directory.join("llama-server"), "#!/bin/sh\nexit 0\n").unwrap();
        }
        let denied = if rustix::process::geteuid().as_raw() == 0 {
            0o600
        } else {
            0o010
        };
        fs::set_permissions(
            first.join("llama-server"),
            fs::Permissions::from_mode(denied),
        )
        .unwrap();
        let allowed = second.join("llama-server");
        fs::set_permissions(&allowed, fs::Permissions::from_mode(0o700)).unwrap();
        let path = env::join_paths([first, second]).unwrap();
        assert_eq!(find_in_path("llama-server", &path), Some(allowed));
    }
}
