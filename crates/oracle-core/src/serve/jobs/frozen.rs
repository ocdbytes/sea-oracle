use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use rustix::process::geteuid;
use serde::{Deserialize, Serialize};

use crate::download::sha256_of_file;
use crate::serve::install::{self, Install, Managed, Resolution, job_completion, managed_paths};
use crate::serve::launch::llama_command;
use crate::serve::{Cancellation, Engine, Error, Launch, Result, clean_path, executable};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frozen {
    engine: Engine,
    path: PathBuf,
    version: String,
    executable_sha256: String,
    identity: Identity,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
enum Identity {
    External {
        target: PathBuf,
    },
    Managed {
        latest: bool,
        completion_sha256: String,
        upstream_sha256: Option<String>,
    },
}

impl Frozen {
    pub(super) fn engine(&self) -> Engine {
        self.engine
    }

    pub(super) fn version(&self) -> &str {
        &self.version
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn validate(&self, home: &Path, explicit: Option<&Path>) -> Result<()> {
        let path_ok = |path: &Path| path.is_absolute() && clean_path(path);
        let valid = path_ok(&self.path)
            && valid_digest(&self.executable_sha256)
            && match &self.identity {
                Identity::External { target } => {
                    self.engine == Engine::LlamaCpp
                        && path_ok(target)
                        && explicit.is_none_or(|path| path == self.path)
                        && safe_display(&self.version)
                }
                Identity::Managed {
                    latest,
                    completion_sha256,
                    upstream_sha256,
                } => {
                    explicit.is_none()
                        && valid_release(&self.version)
                        && valid_digest(completion_sha256)
                        && match (self.engine, upstream_sha256) {
                            (Engine::LlamaCpp, Some(digest)) => valid_digest(digest),
                            (Engine::MlxLm, None) => true,
                            _ => false,
                        }
                        && managed_paths(&home.join("engines"), self.engine, &self.version, *latest)
                            .1
                            == self.path
                }
            };
        if !valid {
            return Err(Error::message(
                "Invalid frozen engine identity in saved job",
            ));
        }
        Ok(())
    }

    /// The sole job path that may resolve upstream metadata or install an engine.
    pub(super) fn provision(
        launch: &Launch,
        home: &Path,
        install: Install,
        cancel: &Cancellation,
    ) -> Result<Self> {
        cancel.check()?;
        let engine = launch.engine();
        if launch.engine_bin().is_none() {
            check_managed_dirs(home, &home.join("engines").join(engine.to_string()))?;
        }
        match install::resolve(engine, launch.engine_bin(), Some(home), install)? {
            Resolution::External(path) => {
                let target = external_target(&path)?;
                let executable_sha256 = sha256_of_file(&target)?;
                launch.check_external(&path, cancel)?;
                let mut probe = llama_command(&path)?;
                probe.arg("--version");
                let output = install::probe(&mut probe, cancel)?;
                let version = if output.status.success() {
                    [&output.stdout, &output.stderr]
                        .into_iter()
                        .filter_map(|text| std::str::from_utf8(text).ok())
                        .flat_map(str::lines)
                        .map(str::trim)
                        .find(|line| safe_display(line))
                } else {
                    None
                }
                .unwrap_or("external (version unavailable)")
                .to_owned();
                let frozen = Self {
                    engine,
                    path,
                    version,
                    executable_sha256,
                    identity: Identity::External { target },
                };
                frozen.verify(home, cancel)?;
                Ok(frozen)
            }
            Resolution::Available(_) => Self::managed(
                &Managed::pinned_job(engine, home)?,
                home,
                launch,
                cancel,
                false,
            ),
            Resolution::Managed(managed) => Self::managed(&managed, home, launch, cancel, true),
            Resolution::Latest(latest) => {
                Self::managed(&latest.resolve(cancel)?, home, launch, cancel, true)
            }
            Resolution::Missing(message) => Err(Error::message(message)),
        }
    }

    fn managed(
        managed: &Managed,
        home: &Path,
        launch: &Launch,
        cancel: &Cancellation,
        install: bool,
    ) -> Result<Self> {
        let engine = launch.engine();
        let (version, latest, upstream_sha256) = managed.job_package();
        if !valid_release(version) {
            return Err(Error::message("Invalid managed job release version"));
        }
        let (destination, path) = managed_paths(&home.join("engines"), engine, version, latest);
        debug_assert_eq!(managed.binary(), path.as_path());
        check_managed_dirs(home, &destination)?;
        if install {
            managed.install(launch, cancel)?;
            check_managed_dirs(home, &destination)?;
        }
        let completion_sha256 = job_completion(
            engine,
            &destination,
            &path,
            upstream_sha256.filter(|_| latest),
        )?;
        let executable_sha256 = sha256_of_file(&path)?;
        cancel.check()?;
        Ok(Self {
            engine,
            path,
            version: version.to_owned(),
            executable_sha256,
            identity: Identity::Managed {
                latest,
                completion_sha256,
                upstream_sha256: upstream_sha256.map(str::to_owned),
            },
        })
    }

    fn verify(&self, home: &Path, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        let target = match &self.identity {
            Identity::External { target } => {
                if external_target(&self.path)? != *target {
                    return Err(self.changed());
                }
                target
            }
            Identity::Managed {
                latest,
                completion_sha256,
                upstream_sha256,
            } => {
                let (destination, _) =
                    managed_paths(&home.join("engines"), self.engine, &self.version, *latest);
                check_managed_dirs(home, &destination)?;
                let current = job_completion(
                    self.engine,
                    &destination,
                    &self.path,
                    upstream_sha256.as_deref().filter(|_| *latest),
                )?;
                if current != *completion_sha256 {
                    return Err(self.changed());
                }
                &self.path
            }
        };
        if sha256_of_file(target)? != self.executable_sha256 {
            return Err(self.changed());
        }
        cancel.check()
    }

    fn changed(&self) -> Error {
        Error::message(format!(
            "Saved engine identity changed at {}; update the job with the intended engine",
            self.path.display()
        ))
    }

    pub(super) fn check(&self, launch: &Launch, home: &Path, cancel: &Cancellation) -> Result<()> {
        self.validate(home, launch.engine_bin())?;
        if launch.engine() != self.engine {
            return Err(Error::message(
                "Saved engine no longer matches the job's model format",
            ));
        }
        self.verify(home, cancel)?;
        if self.engine == Engine::LlamaCpp {
            launch.check_external(&self.path, cancel)?;
        }
        cancel.check()
    }

    /// Rebuilds the shell-free command without consulting PATH or upstream.
    pub(super) fn command(
        &self,
        launch: &Launch,
        home: &Path,
        cancel: &Cancellation,
    ) -> Result<Command> {
        self.check(launch, home, cancel)?;
        launch.command(&self.path)
    }
}

fn check_managed_dirs(home: &Path, destination: &Path) -> Result<()> {
    let relative = destination
        .strip_prefix(home)
        .expect("managed installation below Oracle home");
    let mut path = home.to_owned();
    for part in relative.components() {
        let Component::Normal(part) = part else {
            return Err(Error::message("Invalid managed engine directory"));
        };
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta)
                if meta.is_dir()
                    && meta.uid() == geteuid().as_raw()
                    && meta.mode() & 0o7022 == 0 => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(error.into()),
            Ok(_) => {
                return Err(Error::message(format!(
                    "Unsafe managed engine directory: {}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

fn external_target(path: &Path) -> Result<PathBuf> {
    let target = fs::canonicalize(path)
        .map_err(|error| Error::io("Cannot resolve the saved engine executable", error))?;
    if !clean_path(&target) || !executable(&target) {
        return Err(Error::message(
            "Saved engine does not resolve to an absolute executable",
        ));
    }
    Ok(target)
}

fn valid_release(value: &str) -> bool {
    value.len() <= 64
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
        && !value.ends_with('.')
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn safe_display(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};

    #[test]
    fn external_restart_rejects_retargeting_and_same_size_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path();
        let target = home.join("actual-llama");
        let sibling = home.join("other-llama");
        let path = home.join("llama-server");
        for executable in [&target, &sibling] {
            fs::write(executable, b"first").unwrap();
            fs::set_permissions(executable, fs::Permissions::from_mode(0o700)).unwrap();
        }
        symlink(&target, &path).unwrap();
        let frozen = Frozen {
            engine: Engine::LlamaCpp,
            path: path.clone(),
            version: "external fixture".into(),
            executable_sha256: sha256_of_file(&target).unwrap(),
            identity: Identity::External {
                target: fs::canonicalize(&target).unwrap(),
            },
        };
        let saved: Frozen = serde_json::from_slice(&serde_json::to_vec(&frozen).unwrap()).unwrap();
        let cancel = Cancellation::default();
        saved.verify(home, &cancel).unwrap();

        fs::remove_file(&path).unwrap();
        symlink(&sibling, &path).unwrap();
        assert!(saved.verify(home, &cancel).is_err());
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();
        fs::write(&target, b"other").unwrap();
        assert!(saved.verify(home, &cancel).is_err());
    }

    #[test]
    fn managed_restart_binds_the_versioned_release_receipt_and_executable() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path();
        let engine = Engine::LlamaCpp;
        let (destination, path) = managed_paths(&home.join("engines"), engine, "b42", true);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&destination)
            .unwrap();
        fs::write(&path, b"first").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let completion = destination.join(".oracle-complete-v1.json");
        let receipt = destination.join(".oracle-artifact-sha256");
        let digest = "a".repeat(64);
        fs::write(&completion, br#"{"llama-server":5}"#).unwrap();
        fs::write(&receipt, &digest).unwrap();
        for file in [&completion, &receipt] {
            fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let frozen = Frozen {
            engine,
            path: path.clone(),
            version: "b42".into(),
            executable_sha256: sha256_of_file(&path).unwrap(),
            identity: Identity::Managed {
                latest: true,
                completion_sha256: job_completion(engine, &destination, &path, Some(&digest))
                    .unwrap(),
                upstream_sha256: Some(digest.clone()),
            },
        };
        let cancel = Cancellation::default();
        frozen.validate(home, None).unwrap();
        frozen.verify(home, &cancel).unwrap();

        fs::write(&receipt, "b".repeat(64)).unwrap();
        assert!(frozen.verify(home, &cancel).is_err());
        fs::write(&receipt, digest).unwrap();
        fs::write(&completion, br#"{ "llama-server":5 }"#).unwrap();
        assert!(frozen.verify(home, &cancel).is_err());
        fs::write(&completion, br#"{"llama-server":5}"#).unwrap();
        fs::write(&path, b"other").unwrap();
        assert!(frozen.verify(home, &cancel).is_err());
    }
}
