use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{thread, time::Duration};

use rustix::fs::OFlags;
use rustix::process::{Pid, Signal, kill_process_group};
use serde::{Deserialize, Serialize};

use super::{
    Cancellation, Engine, Error, Launch, Result, clean_command, clean_path, executable,
    find_on_path,
};

mod llama;
mod mlx;

const RECEIPT: &str = ".oracle-artifact-sha256";
const COMPLETION: &str = ".oracle-complete-v1.json";
const COMPLETION_LIMIT: u64 = 1024 * 1024;

/// Whether to install an engine, and which upstream channel to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Install {
    /// Reuse the pinned installation or a compatible external llama-server.
    #[default]
    No,
    /// Install or reuse the release pinned by Oracle.
    Pinned,
    /// Consult the official upstream metadata for its latest release.
    Latest,
}

#[derive(Debug)]
enum Package {
    Llama(llama::Package),
    Mlx { version: String },
}

impl Package {
    fn pinned(engine: Engine) -> Option<Self> {
        match engine {
            Engine::LlamaCpp => llama::Package::pinned().map(Self::Llama),
            Engine::MlxLm if mlx_supported() => Some(Self::Mlx {
                version: mlx::VERSION.to_owned(),
            }),
            Engine::MlxLm => None,
        }
    }
}

fn mlx_supported() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

/// The executable or installation needed to serve a validated model.
#[derive(Debug)]
pub enum Resolution {
    /// An explicit executable or unpinned `PATH` entry requiring flag preflight.
    External(PathBuf),
    /// The current managed installation is already available.
    Available(PathBuf),
    /// The pinned package is absent and installation was requested.
    Managed(Managed),
    /// Official metadata lookup was requested and has not yet contacted upstream.
    Latest(Latest),
    /// No supported executable is available under the requested policy.
    Missing(String),
}

/// A pending installation of an exact engine release for this host.
#[derive(Debug)]
pub struct Managed {
    engines: PathBuf,
    destination: PathBuf,
    binary: PathBuf,
    package: Package,
    latest: bool,
}

/// An opt-in request to discover the latest release from its official source.
#[derive(Debug)]
pub struct Latest {
    engine: Engine,
    engines: PathBuf,
}

/// Resolves an engine without running a process, downloading or writing files.
pub fn resolve(
    engine: Engine,
    explicit: Option<&Path>,
    home: Option<&Path>,
    install: Install,
) -> Result<Resolution> {
    if let Some(path) = explicit {
        if install != Install::No {
            return Err(Error::message("--engine-bin cannot be used with --install"));
        }
        if !path.is_absolute() || !clean_path(path) || !executable(path) {
            return Err(Error::message(format!(
                "--engine-bin is not an absolute executable: {}",
                path.display()
            )));
        }
        return Ok(Resolution::External(path.to_owned()));
    }
    let supported = match engine {
        Engine::LlamaCpp => llama::Package::supported(),
        Engine::MlxLm => mlx_supported(),
    };
    if supported {
        if let Some(home) = home {
            let engines = home.join("engines");
            check_storage(&engines, engine)?;
            if install == Install::Latest {
                return Ok(Resolution::Latest(Latest { engine, engines }));
            }
            let package = Package::pinned(engine).expect("supported hosts have an engine pin");
            let managed = Managed::new(engines, package, false);
            if managed.available().map_err(|error| managed.error(error))? {
                return Ok(Resolution::Available(managed.binary));
            }
            if install == Install::Pinned {
                return Ok(Resolution::Managed(managed));
            }
        } else if install != Install::No {
            return Ok(Resolution::Missing(
                "Cannot locate the managed engine directory; set SEA_ORACLE_HOME or HOME".into(),
            ));
        }
    }
    if engine == Engine::LlamaCpp
        && install == Install::No
        && let Some(path) = find_on_path("llama-server")
    {
        return Ok(Resolution::External(path));
    }
    let reason = match (engine, supported) {
        (Engine::LlamaCpp, true) => {
            "llama-server is not installed; use --install or supply --engine-bin PATH"
        }
        (Engine::LlamaCpp, false) => {
            "No managed llama.cpp asset for this host; use --engine-bin PATH"
        }
        (Engine::MlxLm, true) => {
            "MLX-LM is not installed; use --install on Apple Silicon with macOS 15+ and native CPython 3.12"
        }
        (Engine::MlxLm, false) => {
            "Managed MLX-LM requires Apple Silicon with macOS 15+ and native CPython 3.12"
        }
    };
    Ok(Resolution::Missing(reason.into()))
}

fn check_storage(path: &Path, engine: Engine) -> Result<()> {
    if !path.is_absolute() || !clean_path(path) {
        return Err(Error::message(
            "The Oracle engine directory must be an absolute path without control characters",
        ));
    }
    if engine == Engine::MlxLm && path.to_str().is_none() {
        return Err(Error::message("The MLX-LM engine directory must be UTF-8"));
    }
    Ok(())
}

impl Latest {
    /// The official metadata endpoint and versioned cache root, without a request.
    pub fn description(&self) -> String {
        let (url, engine) = match self.engine {
            Engine::LlamaCpp => (llama::LATEST_URL, "llama-cpp"),
            Engine::MlxLm => (mlx::LATEST_URL, "mlx-lm"),
        };
        format!(
            "{url} → {}",
            self.engines.join(engine).join("latest").display()
        )
    }

    /// Fetches official release metadata and resolves the exact install destination.
    pub fn resolve(&self, cancel: &Cancellation) -> Result<Managed> {
        let package = match self.engine {
            Engine::LlamaCpp => Package::Llama(llama::Package::latest(cancel)?),
            Engine::MlxLm => Package::Mlx {
                version: mlx::latest_version(cancel)?,
            },
        };
        Ok(Managed::new(self.engines.clone(), package, true))
    }
}

pub(super) fn managed_paths(
    engines: &Path,
    engine: Engine,
    version: &str,
    latest: bool,
) -> (PathBuf, PathBuf) {
    let (platform, entry) = match engine {
        Engine::LlamaCpp => (
            format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            "llama-server",
        ),
        Engine::MlxLm => ("macos-aarch64-py312".into(), "bin/python"),
    };
    let root = engines.join(engine.to_string());
    let root = if latest { root.join("latest") } else { root };
    let destination = root.join(version).join(platform);
    let binary = destination.join(entry);
    (destination, binary)
}

impl Managed {
    fn new(engines: PathBuf, package: Package, latest: bool) -> Self {
        let (engine, version) = match &package {
            Package::Llama(archive) => (Engine::LlamaCpp, archive.tag()),
            Package::Mlx { version } => (Engine::MlxLm, version.as_str()),
        };
        let (destination, binary) = managed_paths(&engines, engine, version, latest);
        Self {
            engines,
            destination,
            binary,
            package,
            latest,
        }
    }
    /// The executable path after installation.
    pub fn binary(&self) -> &Path {
        &self.binary
    }

    /// The exact source and final destination, for a launch preview.
    pub fn description(&self) -> String {
        match &self.package {
            Package::Llama(package) => {
                format!("{} → {}", package.source(), self.destination.display())
            }
            Package::Mlx { version } => format!(
                "MLX-LM {version} verified PyPI wheels → {}",
                self.destination.display()
            ),
        }
    }

    fn error(&self, error: impl std::fmt::Display) -> Error {
        Error::message(format!(
            "Engine installation at {}: {error}",
            self.destination.display()
        ))
    }

    fn unusable(&self, reason: impl std::fmt::Display) -> Error {
        let option = if self.latest {
            "--install=latest"
        } else {
            "--install"
        };
        Error::message(format!(
            "incomplete or malformed managed installation ({reason}); move this installation aside and rerun with {option}"
        ))
    }

    fn available(&self) -> Result<bool> {
        available_install(
            self.engine(),
            &self.destination,
            &self.binary,
            self.receipt(),
        )
        .map_err(|error| self.unusable(error))
    }

    pub(super) fn pinned_job(engine: Engine, home: &Path) -> Result<Self> {
        let package = Package::pinned(engine)
            .ok_or_else(|| Error::message("No pinned engine for this host"))?;
        Ok(Self::new(home.join("engines"), package, false))
    }

    fn engine(&self) -> Engine {
        match &self.package {
            Package::Llama(_) => Engine::LlamaCpp,
            Package::Mlx { .. } => Engine::MlxLm,
        }
    }

    pub(super) fn job_package(&self) -> (&str, bool, Option<&str>) {
        match &self.package {
            Package::Llama(package) => (package.tag(), self.latest, Some(package.sha256())),
            Package::Mlx { version } => (version, self.latest, None),
        }
    }

    fn entry(&self) -> &Path {
        self.binary
            .strip_prefix(&self.destination)
            .expect("engine binary is inside the destination")
    }

    fn receipt(&self) -> Option<&str> {
        match &self.package {
            Package::Llama(package) if self.latest => Some(package.sha256()),
            _ => None,
        }
    }

    /// Verifies and publishes the resolved engine, or reuses a compatible installation.
    pub fn install(&self, launch: &Launch, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        let result = self.install_inner(launch, cancel);
        cancel.check()?;
        result.map_err(|error| self.error(error))
    }

    fn check_launch(&self, binary: &Path, launch: &Launch, cancel: &Cancellation) -> Result<()> {
        if self.latest && matches!(&self.package, Package::Llama(_)) {
            launch.check_external(binary, cancel)?;
        }
        Ok(())
    }

    fn install_inner(&self, launch: &Launch, cancel: &Cancellation) -> Result<()> {
        if self.available()? {
            return self.check_launch(&self.binary, launch, cancel);
        }
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.engines)?;
        let _lock = install_lock(&self.engines)?;
        if self.available()? {
            return self.check_launch(&self.binary, launch, cancel);
        }
        cancel.check()?;
        let parent = self
            .destination
            .parent()
            .expect("managed destination has a parent");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
        let stage = Stage::create(parent)?;
        let (payload, inventory) = match &self.package {
            Package::Llama(package) => package.stage(&stage.0, cancel)?,
            Package::Mlx { version } => {
                mlx::stage(&stage.0, self.latest.then_some(version.as_str()), cancel)?
            }
        };
        fs::set_permissions(&payload, fs::Permissions::from_mode(0o700))?;
        self.check_launch(&payload.join(self.entry()), launch, cancel)?;
        if let Some(receipt) = self.receipt() {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(payload.join(RECEIPT))?
                .write_all(receipt.as_bytes())?;
        }
        inventory.write(&payload)?;
        if self.available()? {
            return self.check_launch(&self.binary, launch, cancel);
        }
        cancel.check()?;
        publish(&payload, &self.destination).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                self.unusable("destination appeared before publication")
            } else {
                error.into()
            }
        })
    }
}

fn available_install(
    engine: Engine,
    destination: &Path,
    binary: &Path,
    receipt: Option<&str>,
) -> Result<bool> {
    match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Err(Error::message("expected a directory")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    }
    let root = fs::canonicalize(destination)?;
    let inventory = Inventory::read(&root)?;
    let entry = binary
        .strip_prefix(destination)
        .expect("managed executable in destination");
    if !inventory.contains_nonempty_file(entry) || !executable(binary) {
        return Err(Error::message("missing managed executable"));
    }
    if engine == Engine::MlxLm
        && ![mlx::VENV_CONFIG, mlx::SERVER]
            .into_iter()
            .all(|path| inventory.contains_nonempty_file(Path::new(path)))
    {
        return Err(Error::message("missing MLX-LM environment files"));
    }
    inventory.verify(&root)?;
    if let Some(expected) = receipt {
        let mut digest = [0; 64];
        let matches = open_small_file(&root.join(RECEIPT), 64).is_ok_and(|mut file| {
            file.read_exact(&mut digest).is_ok()
                && digest.as_slice() == expected.as_bytes()
                && file.read(&mut [0]).is_ok_and(|n| n == 0)
        });
        if !matches {
            return Err(Error::message(
                "the cached artifact does not match current upstream metadata",
            ));
        }
    }
    Ok(true)
}

pub(super) fn job_completion(
    engine: Engine,
    destination: &Path,
    binary: &Path,
    receipt: Option<&str>,
) -> Result<String> {
    if !available_install(engine, destination, binary, receipt)? {
        return Err(Error::message(
            "the recorded managed installation is missing",
        ));
    }
    let completion = destination.join(COMPLETION);
    let receipt_path = receipt.map(|_| destination.join(RECEIPT));
    for path in [
        Some(binary),
        Some(completion.as_path()),
        receipt_path.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file()
            || meta.uid() != rustix::process::geteuid().as_raw()
            || meta.mode() & 0o7022 != 0
        {
            return Err(Error::message(format!(
                "Unsafe managed engine file: {}",
                path.display()
            )));
        }
    }
    Ok(crate::download::sha256_of_file(&completion)?)
}

/// A lightweight inventory of the staged runtime. `None` denotes a directory;
/// files record their length, not a hash.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
struct Inventory(BTreeMap<PathBuf, Option<u64>>);

impl Inventory {
    fn record(&mut self, root: &Path, path: &Path, metadata: &Metadata) -> Result<()> {
        let relative = path
            .strip_prefix(root)
            .expect("inventory path is in the payload");
        let len = if metadata.is_file() {
            Some(metadata.len())
        } else if metadata.is_dir() {
            None
        } else {
            return Err(Error::message(format!(
                "invalid managed path: {}",
                relative.display()
            )));
        };
        self.0.insert(relative.to_owned(), len);
        Ok(())
    }

    fn contains_nonempty_file(&self, path: &Path) -> bool {
        self.0
            .get(path)
            .is_some_and(|len| len.is_some_and(|len| len > 0))
    }

    fn read(root: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        open_small_file(&root.join(COMPLETION), COMPLETION_LIMIT)
            .map_err(|_| Error::message("missing or invalid completion marker"))?
            .take(COMPLETION_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > COMPLETION_LIMIT {
            return Err(Error::message("invalid completion marker"));
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::message("invalid completion marker"))
    }

    fn write(&self, root: &Path) -> Result<()> {
        let bytes = serde_json::to_vec(self).map_err(|error| {
            Error::message(format!("could not record the managed payload: {error}"))
        })?;
        if bytes.len() as u64 > COMPLETION_LIMIT {
            return Err(Error::message(
                "managed payload inventory exceeds its size limit",
            ));
        }
        let mut marker = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(root.join(COMPLETION))?;
        marker.write_all(&bytes)?;
        marker.sync_all()?;
        Ok(())
    }

    fn verify(&self, root: &Path) -> Result<()> {
        for (path, len) in &self.0 {
            if path.as_os_str().is_empty()
                || !clean_path(path)
                || !path
                    .components()
                    .all(|part| matches!(part, Component::Normal(_)))
            {
                return Err(Error::message("invalid path in completion marker"));
            }
            let valid = fs::canonicalize(root.join(path)).is_ok_and(|resolved| {
                resolved.starts_with(root)
                    && fs::metadata(resolved).is_ok_and(|metadata| match len {
                        Some(len) => metadata.is_file() && metadata.len() == *len,
                        None => metadata.is_dir(),
                    })
            });
            if !valid {
                return Err(Error::message(format!(
                    "missing or changed runtime path: {}",
                    path.display()
                )));
            }
        }
        Ok(())
    }
}

fn open_small_file(path: &Path, limit: u64) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid marker file",
        ));
    }
    Ok(file)
}

fn publish(payload: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};

        renameat_with(CWD, payload, CWD, destination, RenameFlags::NOREPLACE)?;
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fs::rename(payload, destination)
}

#[derive(Debug)]
struct InstallLock(File);

impl Drop for InstallLock {
    fn drop(&mut self) {
        // A child between fork and exec can briefly keep the same open file
        // description alive after our descriptor closes.
        let _ = self.0.unlock();
    }
}

fn install_lock(engines: &Path) -> Result<InstallLock> {
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(engines.join(".install.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(InstallLock(lock)),
        Err(TryLockError::WouldBlock) => Err(Error::message("engine installation already running")),
        Err(TryLockError::Error(error)) => Err(error.into()),
    }
}

struct Stage(PathBuf);

impl Stage {
    fn create(parent: &Path) -> io::Result<Self> {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        loop {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = parent.join(format!(".install-{}-{counter}", std::process::id()));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn download(
    url: &str,
    path: &Path,
    length: Option<u64>,
    sha256: &str,
    cancel: &Cancellation,
) -> Result<()> {
    fetch(url, path, length, cancel)?;
    verify_hash(path, length, sha256)
}

fn release_metadata(url: &str, limit: u64, cancel: &Cancellation) -> Result<Vec<u8>> {
    cancel.check()?;
    let stage = Stage::create(&std::env::temp_dir())?;
    let path = stage.0.join("release.json");
    fetch(url, &path, Some(limit), cancel)?;
    if fs::metadata(&path)?.len() > limit {
        return Err(Error::message(format!(
            "Official release metadata exceeds the size limit: {url}"
        )));
    }
    Ok(fs::read(path)?)
}

fn fetch(url: &str, path: &Path, max_bytes: Option<u64>, cancel: &Cancellation) -> Result<()> {
    let curl = find_on_path("curl")
        .ok_or_else(|| Error::message("curl was not found on an absolute PATH entry"))?;
    let mut command = clean_command(&curl);
    command.current_dir(path.parent().expect("artifact has a staging directory"));
    let filename = Path::new(path.file_name().expect("artifact has a filename"));
    crate::curl::artifact(&mut command, url, filename, max_bytes, || cancel.check())?
        .map_err(|error| Error::message(format!("failed to fetch {url}: {error}")))?;
    cancel.check()
}

fn verify_hash(path: &Path, length: Option<u64>, sha256: &str) -> Result<()> {
    if let Some(length) = length
        && fs::metadata(path)?.len() != length
    {
        return Err(Error::message(format!(
            "unexpected download length for {} (expected {length} bytes)",
            path.display()
        )));
    }
    if crate::download::sha256_of_file(path)? != sha256 {
        return Err(Error::message(format!(
            "SHA-256 mismatch for {}",
            path.display()
        )));
    }
    Ok(())
}

fn terminate_group(child: &mut Child) {
    if kill_process_group(Pid::from_child(child), Signal::KILL).is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
}

pub(super) fn probe(command: &mut Command, cancel: &Cancellation) -> Result<Output> {
    cancel.check()?;
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            pipe.read_to_end(&mut bytes)?;
            Ok(bytes)
        })
    }
    let stdout = drain(child.stdout.take().expect("piped stdout"));
    let stderr = drain(child.stderr.take().expect("piped stderr"));
    let status = loop {
        if let Err(error) = cancel.check() {
            terminate_group(&mut child);
            return Err(error);
        }
        // A descendant may hold a pipe open after the leader exits. Keep the
        // leader unreaped until the pipes close so its group ID cannot be reused.
        if stdout.is_finished() && stderr.is_finished() {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(error) => {
                    terminate_group(&mut child);
                    return Err(error.into());
                }
            }
        }
        thread::sleep(Duration::from_millis(25));
    };
    let stdout = stdout.join().expect("stdout reader panicked")?;
    let stderr = stderr.join().expect("stderr reader panicked")?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn checked_probe(command: &mut Command, cancel: &Cancellation, what: &str) -> Result<Output> {
    let result = probe(command, cancel);
    cancel.check()?;
    let output = result.map_err(|error| Error::message(format!("{what}: {error}")))?;
    if !output.status.success() {
        return Err(Error::message(format!(
            "{what}: {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    #[test]
    fn rejects_truncated_and_mismatched_artifacts() {
        let stage = Stage::create(&std::env::temp_dir()).unwrap();
        let path = stage.0.join("fixture");
        const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        fs::write(&path, b"abc").unwrap();
        verify_hash(&path, Some(3), DIGEST).unwrap();
        fs::write(&path, b"ab").unwrap();
        assert!(
            verify_hash(&path, Some(3), DIGEST)
                .unwrap_err()
                .to_string()
                .contains("length")
        );
        fs::write(&path, b"abd").unwrap();
        assert!(
            verify_hash(&path, Some(3), DIGEST)
                .unwrap_err()
                .to_string()
                .contains("SHA-256 mismatch")
        );
    }

    #[test]
    fn installation_refuses_a_concurrent_holder() {
        let stage = Stage::create(&std::env::temp_dir()).unwrap();
        let holder = install_lock(&stage.0).unwrap();
        let inherited = holder.0.try_clone().unwrap();
        let error = install_lock(&stage.0).unwrap_err();
        assert!(error.to_string().contains("installation already running"));
        drop(holder);
        assert!(install_lock(&stage.0).is_ok());
        drop(inherited);
    }

    fn fixture_file(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"fixture").unwrap();
    }

    fn fixture_executable(path: &Path) {
        fixture_file(path);
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }

    #[test]
    fn pinned_llama_cache_requires_completion_and_its_native_libraries() {
        if !llama::Package::supported() {
            return;
        }
        let home = Stage::create(&std::env::temp_dir()).unwrap();
        let Resolution::Managed(managed) =
            resolve(Engine::LlamaCpp, None, Some(&home.0), Install::Pinned).unwrap()
        else {
            panic!("expected pending managed engine");
        };
        fixture_executable(managed.binary());
        let library = managed.destination.join("libllama.dylib");
        fixture_file(&library);
        let error = resolve(Engine::LlamaCpp, None, Some(&home.0), Install::Pinned)
            .expect_err("unmarked engine must not be reused")
            .to_string();
        assert!(error.contains("completion marker"));
        assert!(error.contains("move this installation aside and rerun with --install"));

        llama::bundle_inventory(&managed.destination)
            .unwrap()
            .write(&managed.destination)
            .unwrap();
        let Resolution::Available(path) =
            resolve(Engine::LlamaCpp, None, Some(&home.0), Install::Pinned).unwrap()
        else {
            panic!("expected reused managed engine");
        };
        assert_eq!(path, managed.binary());

        fs::remove_file(&library).unwrap();
        let error = resolve(Engine::LlamaCpp, None, Some(&home.0), Install::No)
            .expect_err("marked engine without a native library must not be reused")
            .to_string();
        assert!(error.contains("libllama.dylib"));
        assert!(!managed.engines.join(".install.lock").exists());
    }

    #[test]
    fn latest_llama_cache_is_separate_and_requires_matching_artifact_identity() {
        let Some(package) = llama::Package::pinned() else {
            return;
        };
        let home = Stage::create(&std::env::temp_dir()).unwrap();
        let pinned = Managed::new(
            home.0.clone(),
            Package::pinned(Engine::LlamaCpp).unwrap(),
            false,
        );
        let latest = Managed::new(home.0.clone(), Package::Llama(package), true);
        assert_ne!(pinned.binary(), latest.binary());

        fixture_executable(latest.binary());
        let library = latest.destination.join("libggml-base.so.0");
        fixture_file(&library);
        let receipt = latest.destination.join(RECEIPT);
        fs::write(&receipt, latest.receipt().unwrap()).unwrap();
        assert!(
            latest
                .available()
                .unwrap_err()
                .to_string()
                .contains("completion marker"),
            "the old artifact receipt alone is insufficient"
        );
        fs::remove_file(&receipt).unwrap();
        llama::bundle_inventory(&latest.destination)
            .unwrap()
            .write(&latest.destination)
            .unwrap();
        fs::write(&receipt, "0".repeat(64)).unwrap();
        assert!(
            latest
                .available()
                .unwrap_err()
                .to_string()
                .contains("upstream metadata")
        );
        fs::write(receipt, latest.receipt().unwrap()).unwrap();
        assert!(latest.available().unwrap());
        assert!(!pinned.available().unwrap());

        fs::write(&library, b"").unwrap();
        let error = latest.available().unwrap_err().to_string();
        assert!(error.contains("libggml-base.so.0"));
        assert!(error.contains("rerun with --install=latest"));
    }

    #[test]
    fn mlx_caches_require_completion_and_the_provisioned_environment() {
        for latest in [false, true] {
            let home = Stage::create(&std::env::temp_dir()).unwrap();
            let package = Package::Mlx {
                version: mlx::VERSION.to_owned(),
            };
            let managed = Managed::new(home.0.clone(), package, latest);
            fixture_executable(managed.binary());
            let files = [
                mlx::VENV_CONFIG,
                mlx::SERVER,
                "lib/python3.12/site-packages/mlx/lib/libmlx.dylib",
                "lib/python3.12/site-packages/transformers/__init__.py",
                "lib/python3.12/site-packages/transformers-5.0.dist-info/METADATA",
                "lib/python3.12/site-packages/transformers-5.0.dist-info/RECORD",
            ];
            for name in files {
                fixture_file(&managed.destination.join(name));
            }
            assert!(
                managed
                    .available()
                    .unwrap_err()
                    .to_string()
                    .contains("completion marker")
            );
            mlx::environment_inventory(&managed.destination)
                .unwrap()
                .write(&managed.destination)
                .unwrap();
            assert!(managed.available().unwrap());

            for name in files {
                let path = managed.destination.join(name);
                fs::remove_file(&path).unwrap();
                let error = managed.available().unwrap_err().to_string();
                assert!(error.contains(name), "{error}");
                fixture_file(&path);
            }
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn publication_never_replaces_an_existing_empty_directory() {
        let stage = Stage::create(&std::env::temp_dir()).unwrap();
        let payload = stage.0.join("payload");
        fixture_file(&payload.join("fixture"));
        let destination = stage.0.join("destination");
        fs::create_dir(&destination).unwrap();
        assert_eq!(
            publish(&payload, &destination).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(payload.join("fixture").is_file());
        assert!(fs::read_dir(destination).unwrap().next().is_none());
    }

    #[test]
    fn group_termination_kills_a_live_descendant() {
        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                r"exec 3<&0
                  (printf 'ready\n'; read -r release <&3 || :; printf 'survived\n') &
                  wait",
            ])
            .env_clear()
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let descendant_gate = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        assert_eq!(line, "ready\n");

        terminate_group(&mut child);
        // If only the leader died, EOF on its old stdin lets the descendant
        // print "survived" before closing the output pipe.
        drop(descendant_gate);
        line.clear();
        assert_eq!(output.read_line(&mut line).unwrap(), 0, "{line}");
    }

    #[test]
    fn probe_honors_cancellation_during_execution() {
        let stage = Stage::create(&std::env::temp_dir()).unwrap();
        let marker = stage.0.join("started");
        let cancel = Cancellation::default();
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                let mut cmd = Command::new("/bin/sh");
                cmd.args(["-c", r#": > "$1"; exec /bin/sleep 10"#, "probe"])
                    .arg(&marker);
                probe(&mut cmd, &cancel)
            });
            let start = Instant::now();
            while !marker.exists() && start.elapsed() < Duration::from_secs(2) {
                thread::sleep(Duration::from_millis(10));
            }
            cancel.flag().store(15, Ordering::Relaxed);
            assert_eq!(worker.join().unwrap().unwrap_err().signal(), Some(15));
            assert!(marker.exists(), "test never reached a running probe");
        });
    }
}
