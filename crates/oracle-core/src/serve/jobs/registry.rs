use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};

use rustix::fs::OFlags;
use rustix::process::geteuid;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{JobRevision, frozen::Frozen};
use crate::serve::{Error, Request, Result, clean_path};

const SCHEMA: u32 = 1;
const LIMIT: u64 = 64 * 1024;
const DEFINITION: &str = "job.json";
const STAGE_PREFIX: &str = ".job-stage-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Name(String);

impl Name {
    pub(super) fn parse(value: &str) -> Result<Self> {
        let mut bytes = value.bytes();
        let alphanumeric = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
        if value.len() <= 64
            && bytes.next().is_some_and(alphanumeric)
            && bytes.all(|b| alphanumeric(b) || matches!(b, b'-' | b'_'))
        {
            Ok(Self(value.to_owned()))
        } else {
            Err(Error::message(
                "Job name must match [a-z0-9][a-z0-9_-]* and be 1–64 bytes",
            ))
        }
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Definition {
    pub(super) oracle: PathBuf,
    pub(super) request: Request,
    pub(super) engine: Frozen,
    pub(super) endpoint: String,
}

impl Definition {
    fn validate(&self, home: &Path) -> Result<()> {
        if !self.oracle.is_absolute() || !clean_path(&self.oracle) {
            return Err(Error::message(
                "Invalid Oracle executable path in saved job",
            ));
        }
        self.request.validate_job_fields()?;
        if self.endpoint != self.request.endpoint()
            || self
                .request
                .engine
                .is_some_and(|engine| engine != self.engine.engine())
        {
            return Err(Error::message("Inconsistent saved job launch settings"));
        }
        self.engine
            .validate(home, self.request.llama.engine_bin.as_deref())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Stored<T> {
    schema: u32,
    definition: T,
}

#[derive(Debug)]
pub(super) struct Record {
    pub(super) definition: Definition,
    bytes: Vec<u8>,
    identity: Identity,
}

impl Record {
    pub(super) fn revision(&self) -> JobRevision {
        let Identity(device, inode, ctime, ctime_nsec, mtime, mtime_nsec) = self.identity;
        let mut digest = Sha256::new();
        digest.update(device.to_ne_bytes());
        digest.update(inode.to_ne_bytes());
        digest.update(ctime.to_ne_bytes());
        digest.update(ctime_nsec.to_ne_bytes());
        digest.update(mtime.to_ne_bytes());
        digest.update(mtime_nsec.to_ne_bytes());
        digest.update(&self.bytes);
        digest.finalize().into()
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Identity(u64, u64, i64, i64, i64, i64);

impl From<&Metadata> for Identity {
    fn from(meta: &Metadata) -> Self {
        Self(
            meta.dev(),
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec(),
            meta.mtime(),
            meta.mtime_nsec(),
        )
    }
}

#[derive(Debug)]
pub(super) struct Registry {
    home: PathBuf,
    jobs: PathBuf,
}

pub(super) struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl Registry {
    pub(super) fn open(home: &Path) -> Result<Self> {
        if !home.is_absolute()
            || !clean_path(home)
            || home.components().any(|part| part == Component::ParentDir)
            || home.parent().is_none()
        {
            return Err(Error::message(
                "Job storage requires an absolute Oracle home without '..' or control characters",
            ));
        }
        let home = canonical_home(home)?;
        let jobs = home.join("jobs");
        directory(&jobs, true)?;
        Ok(Self { home, jobs })
    }

    pub(super) fn home(&self) -> &Path {
        &self.home
    }

    pub(super) fn dir(&self, name: &Name) -> PathBuf {
        self.jobs.join(name.as_str())
    }

    pub(super) fn label(&self, name: &Name) -> String {
        let mut digest = Sha256::new();
        digest.update(self.home.as_os_str().as_encoded_bytes());
        digest.update(b"\0");
        digest.update(name.as_str().as_bytes());
        use std::fmt::Write as _;
        let mut label = String::with_capacity("sea-oracle-".len() + 64);
        label.push_str("sea-oracle-");
        for byte in digest.finalize() {
            write!(label, "{byte:02x}").expect("write to String");
        }
        label
    }

    fn exists(&self) -> Result<bool> {
        if !directory(&self.home, false)? {
            return Ok(false);
        }
        if fs::canonicalize(&self.home)? != self.home {
            return Err(unsafe_path(&self.home));
        }
        directory(&self.jobs, true)
    }

    fn job_exists(&self, name: &Name) -> Result<bool> {
        let dir = self.dir(name);
        if !self.exists()? || !directory(&dir, true)? {
            return Ok(false);
        }
        let plist = format!("{}.plist", self.label(name));
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let filename = entry.file_name();
            if !matches!(
                filename.to_str(),
                Some(DEFINITION | "output.log" | "output.log.1" | ".run.lock")
            ) && filename.to_str() != Some(plist.as_str())
            {
                return Err(unsafe_path(&entry.path()));
            }
            // Log rotation can unlink a file after enumeration.
            if let Some(meta) = metadata(&entry.path())? {
                private_file(&entry.path(), &meta)?;
            }
        }
        Ok(true)
    }

    pub(super) fn read(&self, name: &Name) -> Result<Option<Record>> {
        if !self.job_exists(name)? {
            return Ok(None);
        }
        let path = self.dir(name).join(DEFINITION);
        let Some(file) = open_file(&path, false)? else {
            return Ok(None);
        };
        let meta = file.metadata()?;
        let mut bytes = Vec::new();
        (&file).take(LIMIT + 1).read_to_end(&mut bytes)?;
        let identity = Identity::from(&meta);
        if bytes.len() as u64 > LIMIT || identity != Identity::from(&file.metadata()?) {
            return Err(Error::message(format!(
                "Job definition changed while reading or exceeds {LIMIT} bytes: {}",
                path.display()
            )));
        }
        let stored: Stored<Definition> = serde_json::from_slice(&bytes)
            .map_err(|_| Error::message(format!("Malformed job definition: {}", path.display())))?;
        if stored.schema != SCHEMA {
            return Err(Error::message(format!(
                "Unsupported job definition schema: {}",
                path.display()
            )));
        }
        stored.definition.validate(&self.home)?;
        Ok(Some(Record {
            definition: stored.definition,
            bytes,
            identity,
        }))
    }

    pub(super) fn list(&self) -> Result<Vec<(Name, Record)>> {
        let mut records = Vec::new();
        if self.exists()? {
            for entry in fs::read_dir(&self.jobs)? {
                let entry = entry?;
                let filename = entry.file_name();
                let path = entry.path();
                let text = filename.to_str().ok_or_else(|| unsafe_path(&path))?;
                if text == ".lock" || text.starts_with(STAGE_PREFIX) {
                    if let Some(meta) = metadata(&path)? {
                        private_file(&path, &meta)?;
                    }
                    continue;
                }
                let name = Name::parse(text)?;
                if let Some(record) = self.read(&name)? {
                    records.push((name, record));
                }
            }
            records.sort_unstable_by(|(a, _), (b, _)| a.as_str().cmp(b.as_str()));
        }
        Ok(records)
    }

    pub(super) fn lock(&self) -> Result<Lock> {
        ensure_home(&self.home)?;
        create_private_dir(&self.jobs)?;
        if !self.exists()? {
            return Err(unsafe_path(&self.jobs));
        }
        let path = self.jobs.join(".lock");
        let file = open_file(&path, true)?.ok_or_else(|| unsafe_path(&path))?;
        match file.try_lock() {
            Ok(()) => Ok(Lock(file)),
            Err(TryLockError::WouldBlock) => {
                Err(Error::message("Another job operation is in progress"))
            }
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }

    pub(super) fn recheck(&self, name: &Name, expected: Option<&Record>) -> Result<()> {
        let current = self.read(name)?;
        let matches = match (expected, current) {
            (None, None) => true,
            (Some(expected), Some(current)) => {
                current.identity == expected.identity && current.bytes == expected.bytes
            }
            _ => false,
        };
        if !matches {
            return Err(Error::message(format!(
                "Job {} changed; review it again",
                name.as_str()
            )));
        }
        Ok(())
    }

    // Mutators are called under the registry lock. Recheck immediately before
    // the final filesystem operation, even if the caller already checked.
    pub(super) fn save(
        &self,
        name: &Name,
        expected: Option<&Record>,
        next: &Definition,
    ) -> Result<()> {
        next.validate(&self.home)?;
        self.recheck(name, expected)?;
        let bytes = serde_json::to_vec(&Stored {
            schema: SCHEMA,
            definition: next,
        })
        .map_err(|_| Error::message("Job definition cannot be encoded; job paths must be UTF-8"))?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::message("Job definition is too large"));
        }
        let dir = self.dir(name);
        create_private_dir(&dir)?;
        let mut stage = tempfile::Builder::new()
            .prefix(STAGE_PREFIX)
            .tempfile_in(&self.jobs)?;
        stage.write_all(&bytes)?;
        stage.as_file().sync_all()?;
        self.recheck(name, expected)?;
        let path = dir.join(DEFINITION);
        if expected.is_some() {
            stage.persist(&path)
        } else {
            stage.persist_noclobber(&path)
        }
        .map_err(|error| error.error)?;
        sync_directory(&dir)?;
        sync_directory(&self.jobs)
    }

    pub(super) fn remove(&self, name: &Name, expected: &Record) -> Result<()> {
        self.recheck(name, Some(expected))?;
        let dir = self.dir(name);
        fs::remove_file(dir.join(DEFINITION))?;
        sync_directory(&dir)
    }
}

fn unsafe_path(path: &Path) -> Error {
    Error::message(format!(
        "Unsafe job storage path (unexpected file type, owner, or permissions): {}",
        path.display()
    ))
}

fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn directory(path: &Path, private: bool) -> Result<bool> {
    let Some(meta) = metadata(path)? else {
        return Ok(false);
    };
    let forbidden = if private { 0o7077 } else { 0o7022 };
    if !meta.is_dir() || meta.uid() != geteuid().as_raw() || meta.mode() & forbidden != 0 {
        return Err(unsafe_path(path));
    }
    Ok(true)
}

fn private_file(path: &Path, meta: &Metadata) -> Result<()> {
    if !meta.is_file()
        || meta.uid() != geteuid().as_raw()
        || meta.mode() & 0o7177 != 0
        || meta.nlink() != 1
    {
        return Err(unsafe_path(path));
    }
    Ok(())
}

fn open_file(path: &Path, create: bool) -> Result<Option<File>> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(create)
        .create(create)
        .mode(0o600)
        .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    match options.open(path) {
        Ok(file) => {
            private_file(path, &file.metadata()?)?;
            Ok(Some(file))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound && !create => Ok(None),
        Err(error) => Err(Error::io(
            format!("Could not open job file {}", path.display()),
            error,
        )),
    }
}

fn canonical_home(path: &Path) -> Result<PathBuf> {
    if directory(path, false)? {
        Ok(fs::canonicalize(path)?)
    } else {
        let parent = path.parent().ok_or_else(|| unsafe_path(path))?;
        let resolved = match fs::canonicalize(parent) {
            Ok(resolved) => resolved,
            Err(error) if error.kind() == io::ErrorKind::NotFound => canonical_home(parent)?,
            Err(error) => return Err(error.into()),
        };
        Ok(resolved.join(path.file_name().ok_or_else(|| unsafe_path(path))?))
    }
}

fn ensure_home(path: &Path) -> Result<()> {
    if !directory(path, false)? {
        let parent = path.parent().ok_or_else(|| unsafe_path(path))?;
        match fs::canonicalize(parent) {
            Ok(resolved) if resolved == parent => {}
            Ok(_) => return Err(unsafe_path(parent)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => ensure_home(parent)?,
            Err(error) => return Err(error.into()),
        }
        create_private_dir(path)?;
    }
    if fs::canonicalize(path)? != path {
        return Err(unsafe_path(path));
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => sync_directory(path.parent().ok_or_else(|| unsafe_path(path))?),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if !directory(path, true)? {
                return Err(unsafe_path(path));
            }
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

fn sync_directory(path: &Path) -> Result<()> {
    Ok(File::open(path)?.sync_all()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::{Engine, Llama, Mlx};
    use std::net::Ipv4Addr;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn definition(home: &Path) -> Definition {
        let executable = home.join("llama-server");
        Definition {
            oracle: home.join("sea-oracle"),
            request: Request {
                model: home.join("large model.gguf"),
                engine: Some(Engine::LlamaCpp),
                host: Ipv4Addr::LOCALHOST,
                port: 8080,
                alias: "local".into(),
                max_tokens: None,
                llama: Llama {
                    engine_bin: Some(executable.clone()),
                    api_key_file: Some(home.join("unreadable-api-key")),
                    ..Llama::default()
                },
                mlx: Mlx::default(),
            },
            engine: serde_json::from_value(serde_json::json!({
                "engine": "LlamaCpp",
                "path": executable,
                "version": "external fixture",
                "executable_sha256": "a".repeat(64),
                "identity": {"External": {"target": executable}}
            }))
            .unwrap(),
            endpoint: "http://127.0.0.1:8080".into(),
        }
    }

    #[test]
    fn read_only_open_does_not_create_storage_and_labels_use_the_canonical_home() {
        let sandbox = tempfile::tempdir().unwrap();
        let path = sandbox.path().join("first/oracle");
        let registry = Registry::open(&path).unwrap();
        let name = Name::parse("local_1").unwrap();
        assert!(registry.read(&name).unwrap().is_none());
        assert!(registry.list().unwrap().is_empty());
        assert!(!path.parent().unwrap().exists());

        let _lock = registry.lock().unwrap();
        let alias = sandbox.path().join("alias");
        symlink(path.parent().unwrap(), &alias).unwrap();
        let via_alias = Registry::open(&alias.join("oracle")).unwrap();
        assert_eq!(registry.label(&name), via_alias.label(&name));
        let other = Registry::open(&sandbox.path().join("second")).unwrap();
        assert_ne!(registry.label(&name), other.label(&name));
        assert!(other.lock().is_ok());
        assert!(via_alias.lock().is_err());
        for invalid in ["", ".", "..", "Local", "job/name", "é", "-bad", "job\n"] {
            assert!(Name::parse(invalid).is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn stale_updates_are_refused_across_reopen_and_reuse_keeps_logs() {
        let sandbox = tempfile::tempdir().unwrap();
        let registry = Registry::open(&sandbox.path().join("oracle")).unwrap();
        let name = Name::parse("local").unwrap();
        let first = definition(registry.home());
        let _lock = registry.lock().unwrap();
        registry.save(&name, None, &first).unwrap();
        assert!(registry.save(&name, None, &first).is_err());

        let reopened = Registry::open(registry.home()).unwrap();
        let original = reopened.read(&name).unwrap().unwrap();
        let log = registry.dir(&name).join("output.log");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&log)
            .unwrap()
            .write_all(b"previous run")
            .unwrap();
        let mut next = first.clone();
        next.request.alias = "new".into();
        registry.save(&name, Some(&original), &next).unwrap();
        assert!(reopened.remove(&name, &original).is_err());
        assert!(reopened.save(&name, Some(&original), &first).is_err());
        let current = reopened.read(&name).unwrap().unwrap();
        assert_eq!(current.definition.request.alias, "new");
        registry.remove(&name, &current).unwrap();
        assert!(registry.list().unwrap().is_empty());
        assert_eq!(fs::read(&log).unwrap(), b"previous run");
        registry.save(&name, None, &first).unwrap();
        assert_eq!(fs::read(log).unwrap(), b"previous run");
    }

    #[test]
    fn dashboard_actions_refuse_stale_definitions_under_the_registry_lock() {
        use super::super::{Jobs, Operation};

        let sandbox = tempfile::tempdir().unwrap();
        let jobs = Jobs::open(&sandbox.path().join("oracle")).unwrap();
        let registry = &jobs.registry;
        let name = Name::parse("lab").unwrap();
        let original = definition(registry.home());
        let lock = registry.lock().unwrap();
        registry.save(&name, None, &original).unwrap();
        let reviewed = registry.read(&name).unwrap().unwrap();
        let mut edited = original.clone();
        edited.request.alias = "updated".into();
        registry.save(&name, Some(&reviewed), &edited).unwrap();

        let operate = |revision| {
            jobs.operate_reviewed(name.as_str(), revision, Operation::Remove)
                .unwrap_err()
                .to_string()
        };
        assert!(operate(reviewed.revision()).contains("operation is in progress"));
        drop(lock);
        assert!(operate(reviewed.revision()).contains("changed; reopen Actions"));

        let lock = registry.lock().unwrap();
        let updated = registry.read(&name).unwrap().unwrap();
        let old_file = File::open(registry.dir(&name).join(DEFINITION)).unwrap();
        registry.remove(&name, &updated).unwrap();
        drop(lock);
        assert!(operate(updated.revision()).contains("changed; reopen Actions"));

        let lock = registry.lock().unwrap();
        registry.save(&name, None, &edited).unwrap();
        let replacement = registry.read(&name).unwrap().unwrap();
        assert_eq!(replacement.bytes, updated.bytes);
        drop(old_file);
        drop(lock);
        assert!(operate(updated.revision()).contains("changed; reopen Actions"));
        assert!(registry.read(&name).unwrap().is_some());
    }

    #[test]
    fn refusing_tampered_files_does_not_clobber_them() {
        let sandbox = tempfile::tempdir().unwrap();
        let registry = Registry::open(&sandbox.path().join("oracle")).unwrap();
        let name = Name::parse("local").unwrap();
        let first = definition(registry.home());
        let _lock = registry.lock().unwrap();
        registry.save(&name, None, &first).unwrap();
        let record = registry.read(&name).unwrap().unwrap();
        let path = registry.dir(&name).join(DEFINITION);
        let mut value: serde_json::Value = serde_json::from_slice(&record.bytes).unwrap();
        value["definition"]["request"]["model"] = "../untrusted.gguf".into();
        fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(registry.read(&name).is_err());

        fs::write(&path, &record.bytes).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(registry.read(&name).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let outside = sandbox.path().join("outside");
        fs::hard_link(&path, &outside).unwrap();
        assert!(registry.read(&name).is_err());
        fs::remove_file(&path).unwrap();
        symlink(&outside, &path).unwrap();
        assert!(registry.save(&name, None, &first).is_err());
        assert_eq!(fs::read(outside).unwrap(), record.bytes);
    }
}
