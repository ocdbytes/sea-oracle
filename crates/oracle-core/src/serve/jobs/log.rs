//! Bounded private output for jobs launched by launchd. The foreground job
//! runner stays in launchd's process group; the engine is not detached.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{OFlags, fcntl_setfl};
use rustix::process::{Pid, Signal, geteuid, kill_process};

use super::{Cancellation, Error, Result};

const LIMIT: usize = 1024 * 1024;
const GRACE: Duration = Duration::from_secs(8);
const POLL: Duration = Duration::from_millis(25);

fn private_file(path: &Path, truncate: bool) -> io::Result<File> {
    let mut create = OpenOptions::new();
    create.append(true).create_new(true).mode(0o600);
    if truncate {
        return create.open(path);
    }
    match create.open(path) {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let file = OpenOptions::new()
                .append(true)
                .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32)
                .open(path)?;
            verify_private(&file.metadata()?)?;
            Ok(file)
        }
        Err(error) => Err(error),
    }
}

fn verify_private(meta: &fs::Metadata) -> io::Result<()> {
    if meta.is_file()
        && meta.uid() == geteuid().as_raw()
        && meta.nlink() == 1
        && meta.mode() & 0o077 == 0
    {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "job log or lock is not a private, singly linked file owned by this user",
        ))
    }
}

pub(super) fn initialize(dir: &Path) -> Result<()> {
    private_file(&dir.join("output.log"), false)?;
    Ok(())
}

struct Log {
    current: PathBuf,
    previous: PathBuf,
    writer: File,
    size: usize,
}

impl Log {
    fn open(dir: &Path) -> io::Result<Self> {
        let current = dir.join("output.log");
        let previous = dir.join("output.log.1");
        let writer = private_file(&current, false)?;
        let size = writer.metadata()?.len().min(LIMIT as u64) as usize;
        Ok(Self {
            current,
            previous,
            writer,
            size,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        match fs::symlink_metadata(&self.previous) {
            Ok(meta) => verify_private(&meta)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        fs::rename(&self.current, &self.previous)?;
        self.writer = private_file(&self.current, true)?;
        self.size = 0;
        Ok(())
    }

    fn append(&mut self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            if self.size == LIMIT {
                self.rotate()?;
            }
            let copy = data.len().min(LIMIT - self.size);
            self.writer.write_all(&data[..copy])?;
            self.size += copy;
            data = &data[copy..];
        }
        Ok(())
    }
}

pub(super) fn run(
    dir: &Path,
    build: impl FnOnce() -> Result<Command>,
    cancel: &Cancellation,
) -> Result<ExitStatus> {
    let lock = private_file(&dir.join(".run.lock"), false)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err(Error::message("This serving job is already running"));
        }
        Err(TryLockError::Error(error)) => return Err(error.into()),
    }
    let result = run_locked(dir, build, cancel);
    let _ = lock.unlock();
    result
}

fn run_locked(
    dir: &Path,
    build: impl FnOnce() -> Result<Command>,
    cancel: &Cancellation,
) -> Result<ExitStatus> {
    let mut log = Log::open(dir)?;
    let mut command = build().inspect_err(|error| {
        let _ = log.append(format!("Oracle: {error}\n").as_bytes());
    })?;
    let (mut reader, writer) = io::pipe()?;
    fcntl_setfl(&reader, OFlags::NONBLOCK).map_err(io::Error::from)?;
    command.stdout(writer.try_clone()?).stderr(writer);
    cancel.check()?;
    let mut child = command.spawn().map_err(|error| {
        let _ = log.append(format!("Oracle: could not start engine: {error}\n").as_bytes());
        error
    })?;
    // Command keeps its stdio descriptors available for repeated spawn calls.
    drop(command);

    let mut buffer = [0; 8192];
    let mut stop = None;
    let mut writing = true;
    let mut drain = || {
        // Bound work per pass so a busy writer cannot delay signal handling.
        let mut progressed = false;
        for _ in 0..16 {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    progressed = true;
                    if writing {
                        writing = log.append(&buffer[..count]).is_ok();
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        progressed
    };
    loop {
        let progressed = drain();
        match child.try_wait() {
            Ok(Some(status)) => {
                drain();
                return Ok(status);
            }
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        }
        if let Some(deadline) = stop {
            if Instant::now() >= deadline {
                let _ = child.kill();
            }
        } else if cancel.check().is_err() {
            let _ = kill_process(Pid::from_child(&child), Signal::TERM);
            stop = Some(Instant::now() + GRACE);
        }
        if !progressed {
            thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_only_two_private_segments_as_output_grows() {
        let dir = tempfile::tempdir().unwrap();
        let mut log = Log::open(dir.path()).unwrap();
        log.append(&vec![1; LIMIT]).unwrap();
        log.append(&vec![2; LIMIT]).unwrap();
        log.append(b"recent").unwrap();
        let old = fs::read(dir.path().join("output.log.1")).unwrap();
        assert_eq!(old.len(), LIMIT);
        assert!(old.iter().all(|&b| b == 2));
        assert_eq!(fs::read(dir.path().join("output.log")).unwrap(), b"recent");
        assert_eq!(log.writer.metadata().unwrap().mode() & 0o777, 0o600);
    }
}
