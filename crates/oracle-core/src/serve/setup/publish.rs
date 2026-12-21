mod acl;

use std::fmt;
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io::{self, Read};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use rustix::fs::{self as at, AtFlags, Mode, OFlags};
use rustix::io::Errno;

use super::super::Cancellation;
use super::{Candidate, Client, Error, Plan, Result, check_path, destination};

const CHANGED: &str = "Harness settings changed since review; run setup again";
static NEXT_STAGE: AtomicUsize = AtomicUsize::new(0);

type Identity = (u64, u64);

fn identity(meta: &Metadata) -> Identity {
    (meta.dev(), meta.ino())
}

fn problem(action: &str, path: &Path, err: &io::Error) -> Error {
    Error::message(format!("Could not {action} {}: {err}", path.display()))
}

fn changed(path: &Path) -> Error {
    Error::message(format!("{CHANGED}: {}", path.display()))
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    text: String,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct State {
    identity: Identity,
    uid: u32,
    gid: u32,
    mode: u32,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<&Metadata> for State {
    fn from(meta: &Metadata) -> Self {
        Self {
            identity: identity(meta),
            uid: meta.uid(),
            gid: meta.gid(),
            mode: meta.mode() & 0o7777,
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

impl State {
    fn same_permissions(&self, other: &Self) -> bool {
        (self.uid, self.gid, self.mode) == (other.uid, other.gid, other.mode)
    }

    fn after_move(&self, other: &Self) -> bool {
        // Some filesystems update ctime on rename, so separately compare
        // the ACL and bytes when checking the entry captured by a move.
        self.identity == other.identity
            && self.modified == other.modified
            && self.same_permissions(other)
    }
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("mode", &self.state.mode)
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    pub(super) fn read(path: &Path) -> Result<Option<Self>> {
        Entry {
            dir: at::CWD,
            name: path,
            path,
        }
        .snapshot(false)
        .map(|entry| entry.map(|(snapshot, _)| snapshot))
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn same_file(&self, other: &Self) -> bool {
        self.state.identity == other.state.identity
    }
}

fn same_state(a: &Metadata, b: &Metadata) -> bool {
    a.is_file()
        && b.is_file()
        && a.len() == b.len()
        && a.nlink() == b.nlink()
        && State::from(a) == State::from(b)
}

#[derive(Clone, Copy)]
struct Entry<'a> {
    dir: BorrowedFd<'a>,
    name: &'a Path,
    path: &'a Path,
}

impl Entry<'_> {
    fn stat(&self) -> rustix::io::Result<at::Stat> {
        at::statat(self.dir, self.name, AtFlags::SYMLINK_NOFOLLOW)
    }

    fn identifies(&self, id: Identity) -> bool {
        self.stat().is_ok_and(|stat| stat_identity(&stat) == id)
    }

    fn open(&self) -> Result<Option<(File, Metadata)>> {
        let fail = |err| problem("read harness settings at", self.path, &err);
        let stat = match self.stat() {
            Ok(stat) => stat,
            Err(Errno::NOENT) => return Ok(None),
            Err(err) => return Err(fail(err.into())),
        };
        if at::FileType::from_raw_mode(stat.st_mode) != at::FileType::RegularFile
            || stat.st_nlink != 1
        {
            return Err(Error::message(format!(
                "Harness settings at {} must be a regular, singly linked file (not a symlink)",
                self.path.display()
            )));
        }
        let file = File::from(
            at::openat(
                self.dir,
                self.name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|err| fail(err.into()))?,
        );
        let before = file.metadata().map_err(fail)?;
        if !before.is_file() || before.nlink() != 1 || identity(&before) != stat_identity(&stat) {
            return Err(changed(self.path));
        }
        Ok(Some((file, before)))
    }

    fn snapshot(&self, with_acl: bool) -> Result<Option<(Snapshot, acl::Acl)>> {
        let fail = |err| problem("read harness settings at", self.path, &err);
        let Some((mut file, before)) = self.open()? else {
            return Ok(None);
        };
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(fail)?;
        let access = if with_acl {
            acl::read(&file, self.path)?
        } else {
            acl::Acl::default()
        };
        self.check_open(&file, &before)?;
        Ok(Some((
            Snapshot {
                text,
                state: State::from(&before),
            },
            access,
        )))
    }

    fn check_open(&self, file: &File, before: &Metadata) -> Result<()> {
        let observed = file
            .metadata()
            .map_err(|err| problem("read harness settings at", self.path, &err))?;
        if !same_state(before, &observed) || !self.identifies(identity(before)) {
            return Err(changed(self.path));
        }
        Ok(())
    }

    fn move_to(&self, to: Self, exchange: bool) -> io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            let flags = if exchange {
                at::RenameFlags::EXCHANGE
            } else {
                at::RenameFlags::NOREPLACE
            };
            at::renameat_with(self.dir, self.name, to.dir, to.name, flags).map_err(Into::into)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = (to, exchange);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "atomic harness publication requires Linux or macOS",
            ))
        }
    }
}

#[allow(clippy::unnecessary_cast)] // These rustix Stat fields differ across targets.
fn stat_identity(stat: &at::Stat) -> Identity {
    (stat.st_dev as u64, stat.st_ino as u64)
}

fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub(super) fn exists(path: &Path) -> Result<bool> {
    metadata(path)
        .map(|meta| meta.is_some())
        .map_err(|err| problem("inspect", path, &err))
}

fn resolve_directory(path: &Path) -> Result<PathBuf> {
    let fail = |err| problem("resolve harness directory", path, &err);
    match path.canonicalize() {
        Ok(canonical) => {
            check_path(&canonical)?;
            if !fs::metadata(&canonical).map_err(fail)?.is_dir() {
                return Err(Error::message(format!(
                    "Expected a directory at {}",
                    path.display()
                )));
            }
            Ok(canonical)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound && !exists(path)? => {
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(fail(err));
            };
            Ok(resolve_directory(parent)?.join(name))
        }
        Err(err) => Err(fail(err)),
    }
}

pub(super) fn resolve_destination(directory: &Path, name: &str) -> Result<PathBuf> {
    Ok(resolve_directory(directory)?.join(name))
}

pub(super) fn apply(plan: &Plan, oracle_home: &Path, cancel: &Cancellation) -> Result<()> {
    apply_with(plan, oracle_home, cancel, |_, _| {})
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Staged,
    BeforePublish,
    Published,
    BeforeRollback,
    RollbackCaptured,
}

pub(super) fn apply_with(
    plan: &Plan,
    oracle_home: &Path,
    cancel: &Cancellation,
    mut observe: impl FnMut(Phase, &Path),
) -> Result<()> {
    cancel.check()?;
    check_path(oracle_home)?;
    let mut home_dirs = NewDirectories::default();
    let home = resolve_directory(oracle_home)?;
    home_dirs.ensure(&home)?;
    let _lock = setup_lock(&home.join("serve-setup.lock"))?;
    let mut dirs = NewDirectories::default();

    let recheck = |candidate: &Candidate| -> Result<()> {
        cancel.check()?;
        same_destination(plan, candidate)?;
        if Snapshot::read(&candidate.path).is_ok_and(|current| current == candidate.original) {
            Ok(())
        } else {
            Err(changed(&candidate.path))
        }
    };
    plan.candidates.iter().try_for_each(recheck)?;

    let mut staged = Vec::new();
    for candidate in &plan.candidates {
        let Some(target) = &candidate.target else {
            continue;
        };
        cancel.check()?;
        same_destination(plan, candidate)?;
        dirs.ensure(parent(&candidate.path))?;
        staged.push((candidate, Stage::write(candidate, target)?));
        observe(Phase::Staged, &candidate.path);
    }
    plan.candidates.iter().try_for_each(recheck)?;

    // When both clients share an agent directory, publish OMP's YAML before Pi's
    // new models.json; until the YAML exists OMP would see that JSON as legacy.
    staged.sort_by_key(|(candidate, _)| candidate.client != Client::Omp);
    let mut published = 0;
    let result: Result<()> = (|| {
        for (candidate, stage) in &mut staged {
            stage.check_directories(candidate)?;
            stage.check_output(stage.slot(), candidate)?;
            recheck(candidate)?;
            observe(Phase::BeforePublish, &candidate.path);
            cancel.check()?;
            stage.publish(candidate)?;
            published += 1;
            observe(Phase::Published, &candidate.path);
            cancel.check()?;
            let _ = stage.checked_displacement(candidate)?;
            stage.check_output(stage.destination(candidate), candidate)?;
        }

        // Keep all displacement slots until we can commit the whole batch.
        for (candidate, stage) in &mut staged {
            cancel.check()?;
            same_destination(plan, candidate)?;
            stage.check_directories(candidate)?;
            stage.verified_original = stage.checked_displacement(candidate)?;
        }
        cancel.check()
    })();
    if let Err(mut err) = result {
        let mut conflicts = Vec::new();
        for (candidate, stage) in staged[..published].iter_mut().rev() {
            if let Err(restore) = stage.rollback(candidate, &mut observe) {
                let recovery = if stage.work.discard.is_none() && stage.slot().stat().is_ok() {
                    format!("; displaced file kept at {}", stage.work.path.display())
                } else {
                    String::new()
                };
                conflicts.push(format!(
                    "{} ({restore}{recovery})",
                    candidate.path.display()
                ));
            }
        }
        if !conflicts.is_empty() {
            err.message = format!("{err}. Could not fully restore: {}", conflicts.join(", "));
        }
        return Err(err);
    }

    // This is the commit point: removing any original makes batch rollback
    // impossible. Do not treat cleanup failures as a failed publication.
    dirs.0.clear();
    let mut retained = Vec::new();
    for (_, stage) in &staged {
        if let Some(original) = stage.verified_original
            && let Err(err) = stage.work.remove_checked(original)
        {
            retained.push(format!("{} ({err})", stage.work.path.display()));
        }
    }
    if retained.is_empty() {
        Ok(())
    } else {
        Err(Error::message(format!(
            "Harness settings were published, but displaced files were retained at {}",
            retained.join(", ")
        )))
    }
}

fn same_destination(plan: &Plan, candidate: &Candidate) -> Result<()> {
    if candidate.client == Client::Omp
        && plan.profile.is_some()
        && !fs::metadata(parent(&candidate.directory)).is_ok_and(|meta| meta.is_dir())
    {
        return Err(changed(&candidate.path));
    }
    if destination(
        candidate.client,
        &candidate.directory,
        &plan.request.provider_id,
    )
    .is_ok_and(|path| path == candidate.path)
    {
        Ok(())
    } else {
        Err(changed(&candidate.path))
    }
}

fn setup_lock(path: &Path) -> Result<File> {
    let fail = |err| problem("lock harness setup at", path, &err);
    let lock = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if !metadata(path)
                .map_err(fail)?
                .is_some_and(|meta| meta.is_file() && meta.nlink() == 1)
            {
                return Err(Error::message(format!(
                    "Expected a regular setup lock at {}",
                    path.display()
                )));
            }
            OpenOptions::new().write(true).open(path).map_err(fail)?
        }
        Err(err) => return Err(fail(err)),
    };
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Err(Error::message("Harness setup is already running"));
        }
        Err(TryLockError::Error(err)) => return Err(fail(err)),
    }
    let opened = lock.metadata().map_err(fail)?;
    if !metadata(path)
        .map_err(fail)?
        .is_some_and(|observed| same_state(&opened, &observed) && observed.nlink() == 1)
    {
        return Err(Error::message(format!(
            "Harness setup lock changed at {}",
            path.display()
        )));
    }
    Ok(lock)
}

fn parent(path: &Path) -> &Path {
    path.parent().expect("setup files have an absolute parent")
}

#[derive(Default)]
struct NewDirectories(Vec<(PathBuf, Identity)>);

impl NewDirectories {
    fn ensure(&mut self, path: &Path) -> Result<()> {
        let fail = |err| problem("prepare directory", path, &err);
        match metadata(path).map_err(fail)? {
            Some(meta) if meta.is_dir() => return Ok(()),
            Some(_) => {
                return Err(Error::message(format!(
                    "Expected a directory at {}",
                    path.display()
                )));
            }
            None => self.ensure(parent(path))?,
        }
        match DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {
                let meta = fs::symlink_metadata(path).map_err(fail)?;
                if !meta.is_dir() {
                    return Err(changed(path));
                }
                self.0.push((path.to_owned(), identity(&meta)));
                Ok(())
            }
            Err(err)
                if err.kind() == io::ErrorKind::AlreadyExists
                    && metadata(path)
                        .map_err(fail)?
                        .is_some_and(|meta| meta.is_dir()) =>
            {
                Ok(())
            }
            Err(err) => Err(fail(err)),
        }
    }
}

impl Drop for NewDirectories {
    fn drop(&mut self) {
        for (path, created) in self.0.iter().rev() {
            if fs::symlink_metadata(path)
                .is_ok_and(|meta| meta.is_dir() && identity(&meta) == *created)
            {
                let _ = fs::remove_dir(path);
            }
        }
    }
}

const SLOT: &str = "displaced-settings";

struct StagingDir {
    parent: File,
    dir: File,
    name: String,
    identity: Identity,
    path: PathBuf,
    discard: Option<Identity>,
}

impl StagingDir {
    fn open(destination: &Path) -> Result<Self> {
        let fail = |err| problem("prepare private stage for", destination, &err);
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let directory = parent(destination);
        let parent_dir = File::from(
            at::openat(at::CWD, directory, flags, Mode::empty()).map_err(|err| fail(err.into()))?,
        );
        let name = loop {
            let sequence = NEXT_STAGE.fetch_add(1, Ordering::Relaxed);
            let name = format!(".sea-oracle-recovery-{}-{sequence}", std::process::id());
            match at::mkdirat(&parent_dir, name.as_str(), Mode::RWXU) {
                Ok(()) => break name,
                Err(Errno::EXIST) => {}
                Err(err) => return Err(fail(err.into())),
            }
        };
        let dir = match at::openat(&parent_dir, name.as_str(), flags, Mode::empty()) {
            Ok(fd) => File::from(fd),
            Err(err) => {
                let _ = at::unlinkat(&parent_dir, name.as_str(), AtFlags::REMOVEDIR);
                return Err(fail(err.into()));
            }
        };
        let path = directory.join(&name).join(SLOT);
        let meta = dir.metadata().map_err(fail)?;
        let stage = Self {
            parent: parent_dir,
            dir,
            name,
            identity: identity(&meta),
            path,
            discard: None,
        };
        if meta.mode() & 0o777 != 0o700 || meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(changed(parent(&stage.path)));
        }
        acl::private_dir(&stage.dir, parent(&stage.path))?;
        Ok(stage)
    }

    fn slot(&self) -> Entry<'_> {
        Entry {
            dir: self.dir.as_fd(),
            name: Path::new(SLOT),
            path: &self.path,
        }
    }

    fn destination<'a>(&'a self, candidate: &'a Candidate) -> Entry<'a> {
        Entry {
            dir: self.parent.as_fd(),
            name: Path::new(
                candidate
                    .path
                    .file_name()
                    .expect("harness settings file name"),
            ),
            path: &candidate.path,
        }
    }

    fn remove_checked(&self, expected: State) -> Result<()> {
        let slot = self.slot();
        let Some((file, metadata)) = slot.open()? else {
            return Err(changed(slot.path));
        };
        if State::from(&metadata) != expected {
            return Err(changed(slot.path));
        }
        slot.check_open(&file, &metadata)?;
        at::unlinkat(slot.dir, slot.name, AtFlags::empty()).map_err(|err| {
            problem(
                "clean up displaced harness settings at",
                slot.path,
                &err.into(),
            )
        })
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        if self.discard.is_some_and(|id| self.slot().identifies(id)) {
            let _ = at::unlinkat(&self.dir, SLOT, AtFlags::empty());
        }
        if at::statat(&self.parent, self.name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| stat_identity(&stat) == self.identity)
        {
            // In particular, never recursively remove a recovery directory.
            let _ = at::unlinkat(&self.parent, self.name.as_str(), AtFlags::REMOVEDIR);
        }
    }
}

struct Stage {
    work: StagingDir,
    installed: State,
    access: acl::Acl,
    verified_original: Option<State>,
}

impl Stage {
    fn write(candidate: &Candidate, bytes: &[u8]) -> Result<Self> {
        let mut work = StagingDir::open(&candidate.path)?;
        let fail = |err| problem("stage harness settings for", &candidate.path, &err);
        let flags =
            OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let file = File::from(
            at::openat(&work.dir, SLOT, flags, Mode::RUSR | Mode::WUSR)
                .map_err(|err| fail(err.into()))?,
        );
        let initial = State::from(&file.metadata().map_err(fail)?);
        work.discard = Some(initial.identity);
        let (expected, access) = if let Some(original) = &candidate.original {
            let dest = work.destination(candidate);
            let Some((source, before)) = dest.open()? else {
                return Err(changed(&candidate.path));
            };
            if original.state != State::from(&before) {
                return Err(changed(&candidate.path));
            }
            let access = acl::read(&source, &candidate.path)?;
            acl::copy(&source, &file, &work.path, &access)?;
            dest.check_open(&source, &before)?;
            (original.state, access)
        } else {
            let mut expected = initial;
            expected.mode = 0o600;
            let access = acl::Acl::default();
            acl::clear_inherited(&file, &work.path)?;
            (expected, access)
        };

        file.write_all_at(bytes, 0).map_err(fail)?;
        let actual = State::from(&file.metadata().map_err(fail)?);
        if (actual.uid, actual.gid) != (expected.uid, expected.gid) {
            at::fchown(
                &file,
                Some(at::Uid::from_raw(expected.uid)),
                Some(at::Gid::from_raw(expected.gid)),
            )
            .map_err(|err| {
                problem(
                    "preserve harness settings ownership at",
                    &candidate.path,
                    &err.into(),
                )
            })?;
        }
        file.set_permissions(fs::Permissions::from_mode(expected.mode))
            .map_err(fail)?;
        file.sync_all().map_err(fail)?;
        let installed = State::from(&file.metadata().map_err(fail)?);
        if !installed.same_permissions(&expected) || acl::read(&file, &work.path)? != access {
            return Err(Error::message(format!(
                "Could not preserve harness settings ownership, permissions or ACL at {}",
                candidate.path.display()
            )));
        }
        Ok(Self {
            work,
            installed,
            access,
            verified_original: None,
        })
    }

    fn slot(&self) -> Entry<'_> {
        self.work.slot()
    }

    fn destination<'a>(&'a self, candidate: &'a Candidate) -> Entry<'a> {
        self.work.destination(candidate)
    }

    fn check_directories(&self, candidate: &Candidate) -> Result<()> {
        let id = |file: &File| file.metadata().map(|meta| identity(&meta));
        if id(&self.work.parent).is_ok_and(|expected| {
            fs::symlink_metadata(parent(&candidate.path))
                .is_ok_and(|meta| meta.is_dir() && identity(&meta) == expected)
        }) && fs::symlink_metadata(parent(&self.work.path))
            .is_ok_and(|meta| meta.is_dir() && identity(&meta) == self.work.identity)
        {
            Ok(())
        } else {
            Err(changed(&candidate.path))
        }
    }

    fn check_output(&self, entry: Entry<'_>, candidate: &Candidate) -> Result<State> {
        let target = candidate
            .target
            .as_deref()
            .expect("only changed candidates are staged");
        if let Ok(Some((snapshot, access))) = entry.snapshot(true)
            && self.installed.after_move(&snapshot.state)
            && snapshot.text.as_bytes() == target
            && access == self.access
        {
            Ok(snapshot.state)
        } else {
            Err(changed(&candidate.path))
        }
    }

    fn checked_displacement(&self, candidate: &Candidate) -> Result<Option<State>> {
        let Some(original) = &candidate.original else {
            return Ok(None);
        };
        if let Ok(Some((snapshot, access))) = self.slot().snapshot(true)
            && original.state.after_move(&snapshot.state)
            && original.text == snapshot.text
            && access == self.access
        {
            Ok(Some(snapshot.state))
        } else {
            Err(changed(&candidate.path))
        }
    }

    fn publish(&mut self, candidate: &Candidate) -> Result<()> {
        let replace = candidate.original.is_some();
        self.slot()
            .move_to(self.destination(candidate), replace)
            .map_err(|err| {
                if matches!(
                    err.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::NotFound
                ) {
                    changed(&candidate.path)
                } else {
                    problem(
                        "atomically publish harness settings at",
                        &candidate.path,
                        &err,
                    )
                }
            })?;
        self.work.discard = None;
        Ok(())
    }

    fn rollback(
        &mut self,
        candidate: &Candidate,
        observe: &mut impl FnMut(Phase, &Path),
    ) -> Result<()> {
        let destination = self.destination(candidate);
        self.check_output(destination, candidate)?;
        observe(Phase::BeforeRollback, &candidate.path);
        let replace = candidate.original.is_some();

        // Capture rather than unlink: another writer may have installed or
        // edited a different inode after our check. For a replacement, this
        // also puts the exact displaced inode back without reconstructing it.
        destination.move_to(self.slot(), replace).map_err(|err| {
            problem(
                "atomically restore harness settings at",
                &candidate.path,
                &err,
            )
        })?;
        observe(Phase::RollbackCaptured, &candidate.path);
        match self.check_output(self.slot(), candidate) {
            Ok(captured) => self.work.remove_checked(captured),
            Err(conflict) => {
                if !replace {
                    // On a create rollback, put the unrelated edit back only if
                    // the destination is still vacant; otherwise keep it here.
                    self.slot().move_to(destination, false).map_err(|err| {
                        problem(
                            "return concurrent harness settings edit to",
                            &candidate.path,
                            &err,
                        )
                    })?;
                }
                // On an exchange rollback the destination already contains the
                // first displaced inode. Keep this second displacement rather than
                // performing another exchange against a possibly changed name.
                Err(conflict)
            }
        }
    }
}
