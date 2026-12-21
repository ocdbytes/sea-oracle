use std::collections::BTreeMap;
use std::env;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags};

use super::{Phase, Service, State};
use crate::serve::{Error, Result, clean_path, executable};

const WANTS: &str = "default.target.wants";
const PROPERTIES: &[&str] = &[
    "Id",
    "Names",
    "LoadState",
    "ActiveState",
    "SubState",
    "MainPID",
    "Result",
    "ExecMainCode",
    "ExecMainStatus",
    "ExecMainExitTimestampMonotonic",
    "FragmentPath",
    "SourcePath",
    "DropInPaths",
    "UnitFileState",
    "NeedDaemonReload",
    "Transient",
    "Following",
    "Job",
];

struct Unit {
    name: String,
    path: PathBuf,
    wants: PathBuf,
}

impl Unit {
    fn new(service: &Service<'_>) -> Result<Self> {
        let label = service.label;
        if !label.starts_with("sea-oracle-")
            || label.len() <= "sea-oracle-".len()
            || label.len() > 247
            || !label.bytes().all(|b| {
                b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
            })
        {
            return Err(Error::message("Invalid systemd service label"));
        }
        let config = match env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
            Some(config) => config.into(),
            None => {
                let home = env::var_os("HOME").ok_or_else(|| {
                    Error::message("Set HOME or XDG_CONFIG_HOME to locate systemd user units")
                })?;
                absolute(&PathBuf::from(home))?.join(".config")
            }
        };
        Self::in_config(label, &config)
    }

    fn in_config(label: &str, config: &Path) -> Result<Self> {
        let config = absolute(config)?;
        let root = config.join("systemd/user");
        let name = format!("{label}.service");
        let path = root.join(&name);
        Ok(Self {
            wants: root.join(WANTS).join(&name),
            name,
            path,
        })
    }

    fn root(&self) -> &Path {
        self.path.parent().expect("unit path has a parent")
    }

    fn wants_dir(&self) -> &Path {
        self.wants.parent().expect("enable link has a parent")
    }

    fn validate_dirs(&self, create: bool) -> Result<()> {
        directories(self.root(), 3, create)?;
        directories(self.wants_dir(), 4, false)
    }

    fn enabled(&self) -> Result<bool> {
        // An [Install] link to any other target is not Oracle's to remove.
        // Never use systemctl disable, which also deletes otherwise unrelated links to this unit.
        if let Some(entries) = optional(fs::read_dir(self.root()))? {
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name();
                if name == WANTS {
                    continue;
                }
                if name.to_str().is_some_and(|name| {
                    [".wants", ".requires", ".upholds"]
                        .iter()
                        .any(|suffix| name.ends_with(suffix))
                }) {
                    let kind = entry.file_type()?;
                    if (kind.is_dir() || kind.is_symlink())
                        && optional(entry.path().join(&self.name).symlink_metadata())?.is_some()
                    {
                        return Err(Error::message(
                            "Unexpected systemd dependency link for this job",
                        ));
                    }
                }
            }
        }
        match optional(self.wants.symlink_metadata())? {
            None => Ok(false),
            Some(meta)
                if meta.is_symlink()
                    && meta.uid() == rustix::process::geteuid().as_raw()
                    && fs::read_link(&self.wants)?.as_os_str() == self.path.as_os_str() =>
            {
                Ok(true)
            }
            Some(_) => Err(Error::message(format!(
                "Unexpected systemd login link at {}",
                self.wants.display()
            ))),
        }
    }
}

fn absolute(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute()
        || !clean_path(path)
        || path.to_str().is_none()
        || path.components().any(|part| part == Component::ParentDir)
    {
        return Err(Error::message(
            "systemd user config must be an absolute UTF-8 path without parent traversal or control characters",
        ));
    }
    Ok(path.components().collect())
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn directories(path: &Path, owned_tail: usize, create: bool) -> Result<()> {
    let count = path.components().count();
    let uid = rustix::process::geteuid().as_raw();
    let mut current = PathBuf::new();
    for (index, part) in path.components().enumerate() {
        current.push(part);
        let owned = count - index <= owned_tail && part != Component::RootDir;
        let meta = match optional(current.symlink_metadata())? {
            Some(meta) => meta,
            None if create => {
                match DirBuilder::new().mode(0o700).create(&current) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                    Err(error) => return Err(error.into()),
                }
                current.symlink_metadata()?
            }
            None => return Ok(()),
        };
        let trusted_ancestor = !owned && meta.uid() == 0;
        if !meta.is_dir()
            || !(meta.uid() == uid || trusted_ancestor)
            || (meta.mode() & 0o022 != 0 && !(trusted_ancestor && meta.mode() & 0o1000 != 0))
        {
            return Err(Error::message(format!(
                "Refusing unsafe systemd user directory: {}",
                current.display()
            )));
        }
    }
    Ok(())
}

fn quote(out: &mut String, arg: &str, executable: bool) {
    out.push('"');
    if executable {
        out.push(':');
    }
    for ch in arg.chars() {
        match ch {
            '%' => out.push_str("%%"),
            '\\' | '"' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
}

fn path_arg(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|_| path.is_absolute() && clean_path(path))
        .ok_or_else(|| {
            Error::message("Systemd runner paths must be absolute UTF-8 paths without controls")
        })
}

fn definition(service: &Service<'_>) -> Result<String> {
    let oracle = path_arg(service.oracle)?;
    let home = path_arg(service.home)?;
    if service.name.chars().any(char::is_control) {
        return Err(Error::message("Invalid systemd runner argument"));
    }
    // ':' disables systemd's $ expansion; percent specifiers still require escaping.
    let mut out = String::from(
        "[Unit]\nDescription=Sea Oracle model server\n\n[Service]\nType=exec\nExecStart=",
    );
    // Older systemd rejects quote/backslash characters in the parsed executable
    // name, but accepts them in argv. env directly execs the absolute path, without a shell.
    if oracle.contains(['\'', '"', '\\']) {
        out.push_str(":/usr/bin/env -- ");
        quote(&mut out, oracle, false);
    } else {
        quote(&mut out, oracle, true);
    }
    out.push_str(" serve job _run --home ");
    quote(&mut out, home, false);
    out.push(' ');
    quote(&mut out, service.name, false);
    out.push_str(concat!(
        "\nRestart=no\nTimeoutStartSec=30s\nTimeoutStopSec=15s\n",
        "KillMode=control-group\nStandardOutput=journal\nStandardError=journal\n",
        "\n[Install]\nWantedBy=default.target\n",
    ));
    Ok(out)
}

#[derive(PartialEq, Eq)]
struct Identity(u64, u64);

fn owned_file(path: &Path, expected: &[u8]) -> Result<Option<Identity>> {
    let conflict = || {
        Error::message(format!(
            "Refusing unowned or changed systemd unit at {}",
            path.display()
        ))
    };
    let Some(meta) = optional(path.symlink_metadata())? else {
        return Ok(None);
    };
    let valid = |meta: &fs::Metadata| {
        meta.is_file()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.nlink() == 1
            && meta.mode() & 0o7022 == 0
            && meta.len() == expected.len() as u64
    };
    if !valid(&meta) {
        return Err(conflict());
    }
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(io::Error::from)?;
    let file = File::from(fd);
    let opened = file.metadata()?;
    if !valid(&opened) || opened.dev() != meta.dev() || opened.ino() != meta.ino() {
        return Err(conflict());
    }
    let mut bytes = Vec::with_capacity(expected.len());
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes != expected {
        return Err(conflict());
    }
    Ok(Some(Identity(meta.dev(), meta.ino())))
}

fn publish(unit: &Unit, bytes: &[u8]) -> Result<Identity> {
    let mut file = tempfile::Builder::new()
        .prefix(".sea-oracle-")
        .tempfile_in(unit.root())?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    let meta = file.as_file().metadata()?;
    file.persist_noclobber(&unit.path).map_err(|error| {
        Error::io(
            format!("Cannot install systemd unit at {}", unit.path.display()),
            error.error,
        )
    })?;
    Ok(Identity(meta.dev(), meta.ino()))
}

fn unlink_unit(unit: &Unit, bytes: &[u8], id: &Identity) -> Result<()> {
    unit.validate_dirs(false)?;
    if owned_file(&unit.path, bytes)?.as_ref() != Some(id) {
        return Err(Error::message("Systemd unit changed before removal"));
    }
    fs::remove_file(&unit.path)?;
    Ok(())
}

fn native(name: &str) -> Option<PathBuf> {
    ["/usr/bin", "/bin"]
        .into_iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|path| executable(path))
}

fn systemctl() -> Option<Command> {
    let mut command = Command::new(native("systemctl")?);
    command
        .args(["--user", "--no-pager", "--no-ask-password"])
        .env("LC_ALL", "C")
        .env("SYSTEMD_COLORS", "0")
        .env("SYSTEMD_LOG_TARGET", "console")
        .env("SYSTEMD_BUS_TIMEOUT", "5s")
        .env_remove("SYSTEMD_OFFLINE")
        .env_remove("SYSTEMD_UNIT_PATH")
        .stdin(Stdio::null());
    Some(command)
}

struct Output {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn capture(mut command: Command, timeout: Duration) -> io::Result<Output> {
    // Capture into anonymous files so a verbose child can't block on a full pipe.
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut child = command
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()?;
    let until = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(15)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(result.err().unwrap_or_else(|| {
                    io::Error::new(io::ErrorKind::TimedOut, "systemctl did not respond in time")
                }));
            }
        }
    };
    fn read(file: &mut File) -> io::Result<Vec<u8>> {
        const LIMIT: u64 = 64 * 1024;
        file.rewind()?;
        let mut data = Vec::new();
        file.take(LIMIT + 1).read_to_end(&mut data)?;
        if data.len() as u64 > LIMIT {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "systemctl output exceeds limit",
            ));
        }
        Ok(data)
    }
    Ok(Output {
        status,
        stdout: read(&mut stdout)?,
        stderr: read(&mut stderr)?,
    })
}

struct Report<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> Report<'a> {
    fn parse(bytes: &'a [u8]) -> Option<Self> {
        let mut values = BTreeMap::new();
        for line in std::str::from_utf8(bytes).ok()?.lines() {
            let (name, value) = line.split_once('=')?;
            if !PROPERTIES.contains(&name) || values.insert(name, value).is_some() {
                return None;
            }
        }
        (values.len() == PROPERTIES.len()).then_some(Self(values))
    }

    fn get(&self, key: &str) -> &'a str {
        self.0[key]
    }

    fn exact(&self, unit: &Unit) -> bool {
        self.get("Id") == unit.name
            && self.get("Names") == unit.name
            && self.get("Following").is_empty()
            && self.get("SourcePath").is_empty()
            && self.get("DropInPaths").is_empty()
            && self.get("Transient") == "no"
    }

    fn absent(&self, unit: &Unit) -> bool {
        self.exact(unit)
            && self.get("LoadState") == "not-found"
            && self.get("FragmentPath").is_empty()
            && self.get("UnitFileState").is_empty()
            && self.get("ActiveState") == "inactive"
            && self.get("SubState") == "dead"
            && self.get("MainPID") == "0"
            && self.get("Job").is_empty()
    }

    fn state(&self, unit: &Unit, enabled: bool) -> State {
        if !self.exact(unit)
            || self.get("LoadState") != "loaded"
            || unit.path.as_os_str() != self.get("FragmentPath")
            || self.get("NeedDaemonReload") != "no"
            || self.get("UnitFileState") != if enabled { "enabled" } else { "disabled" }
        {
            return issue(
                Phase::Drifted,
                "systemd unit identity, login links or loaded definition differ; inspect the exact user unit and its overrides",
            );
        }
        let unknown = |detail| State {
            autostart: Some(enabled),
            ..issue(Phase::Unknown, detail)
        };
        let unexpected = || unknown("Unexpected systemd service state");
        let Ok(pid) = self.get("MainPID").parse::<u32>() else {
            return unexpected();
        };
        let result = self.get("Result");
        let job = self.get("Job");
        if result.is_empty()
            || (!job.is_empty() && job.parse::<u32>().ok().filter(|id| *id > 0).is_none())
        {
            return unexpected();
        }
        let (phase, detail) = match (self.get("ActiveState"), self.get("SubState"), pid) {
            ("inactive", "dead", 0) if result == "success" && job.is_empty() => {
                (Phase::Stopped, None)
            }
            ("failed", "failed", 0) if result != "success" && job.is_empty() => (
                Phase::Failed,
                (!result.chars().any(char::is_control))
                    .then(|| format!("systemd result: {result}")),
            ),
            ("active", "running", 1..) if result == "success" => (Phase::Running, None),
            ("activating", "start" | "start-pre" | "start-post" | "condition", _) => {
                (Phase::Starting, None)
            }
            (
                "deactivating",
                "stop" | "stop-watchdog" | "stop-sigterm" | "stop-sigkill" | "stop-post"
                | "final-watchdog" | "final-sigterm" | "final-sigkill",
                _,
            ) => (Phase::Stopping, None),
            ("inactive", "dead", 0) if !job.is_empty() => {
                return unknown("systemd has a queued job for an inactive service");
            }
            _ => return unexpected(),
        };
        let last_exit = if matches!(phase, Phase::Stopped | Phase::Failed)
            && self.get("ExecMainCode") == "1" // CLD_EXITED, not a signal number.
            && self.get("ExecMainExitTimestampMonotonic").parse::<u64>().is_ok_and(|time| time > 0)
        {
            self.get("ExecMainStatus").parse::<u8>().ok().map(i32::from)
        } else {
            None
        };
        State {
            pid: matches!(phase, Phase::Running).then_some(pid),
            phase,
            autostart: Some(enabled),
            last_exit,
            detail,
        }
    }
}

fn issue(phase: Phase, detail: impl Into<String>) -> State {
    State {
        phase,
        autostart: None,
        pid: None,
        last_exit: None,
        detail: Some(detail.into()),
    }
}

fn bus_unavailable(stderr: &[u8]) -> bool {
    let stderr = String::from_utf8_lossy(stderr);
    [
        "Failed to connect to bus:",
        "Failed to connect to user scope bus",
        "Failed to get D-Bus connection:",
        "Failed to connect to system scope bus",
        "org.freedesktop.DBus.Error.NoServer",
        "org.freedesktop.DBus.Error.ServiceUnknown",
        "The name org.freedesktop.systemd1 was not provided",
        "Could not activate remote peer 'org.freedesktop.systemd1'",
        "Transport endpoint is not connected",
        "Failed to get properties: Access denied",
        "Failed to get properties: Permission denied",
    ]
    .iter()
    .any(|message| stderr.contains(message))
}

fn show(unit: &Unit) -> Result<Output, State> {
    let Some(mut command) = systemctl() else {
        return Err(issue(
            Phase::Unavailable,
            "systemctl was not found in /usr/bin or /bin",
        ));
    };
    command.args(["show", "--all"]);
    for property in PROPERTIES {
        command.args(["--property", property]);
    }
    command.args(["--", &unit.name]);
    match capture(command, Duration::from_secs(8)) {
        Ok(output) if bus_unavailable(&output.stderr) => Err(issue(
            Phase::Unavailable,
            "The systemd user manager is not available in this session",
        )),
        Ok(output)
            if output.status.success()
                || Report::parse(&output.stdout).is_some_and(|report| report.absent(unit)) =>
        {
            Ok(output)
        }
        Ok(_) => Err(issue(
            Phase::Unknown,
            "systemctl could not query the exact user unit",
        )),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied | io::ErrorKind::TimedOut
            ) =>
        {
            Err(issue(
                Phase::Unavailable,
                "Could not reach the systemd user manager",
            ))
        }
        Err(_) => Err(issue(Phase::Unknown, "Could not read systemctl output")),
    }
}

fn action(action: &str, unit: Option<&Unit>) -> Result<()> {
    let mut command =
        systemctl().ok_or_else(|| Error::message("systemctl was not found in /usr/bin or /bin"))?;
    command.arg(action);
    if let Some(unit) = unit {
        command.args(["--", &unit.name]);
    }
    let label = unit.map_or("", |unit| unit.name.as_str());
    let output = capture(command, Duration::from_secs(45)).map_err(|error| {
        let detail = if error.kind() == io::ErrorKind::TimedOut {
            "; a request already submitted may still complete through systemd"
        } else {
            ""
        };
        Error::io(
            format!("systemctl --user {action} {label} failed{detail}"),
            error,
        )
    })?;
    if output.status.success() {
        Ok(())
    } else if bus_unavailable(&output.stderr) {
        Err(Error::message(
            "The systemd user manager is not available in this session",
        ))
    } else {
        Err(Error::message(format!(
            "systemctl --user {action} {label} failed ({})",
            output.status
        )))
    }
}

fn inspect(unit: &Unit, bytes: &[u8]) -> Result<(Option<Identity>, State), State> {
    let drift = |error: Error| issue(Phase::Drifted, error.to_string());
    unit.validate_dirs(false).map_err(drift)?;
    let id = owned_file(&unit.path, bytes).map_err(drift)?;
    let enabled = unit.enabled().map_err(drift)?;
    let output = show(unit)?;
    let report = Report::parse(&output.stdout)
        .ok_or_else(|| issue(Phase::Unknown, "Unexpected systemctl show output"))?;
    if id.is_none() {
        if !enabled && report.absent(unit) {
            return Ok((
                None,
                issue(Phase::Stopped, "No registered systemd user unit"),
            ));
        }
        return Err(issue(
            Phase::Drifted,
            "Unexpected systemd manager state without an owned unit file",
        ));
    }
    Ok((id, report.state(unit, enabled)))
}

fn require(unit: &Unit, bytes: &[u8]) -> Result<(Identity, State)> {
    let (id, state) = inspect(unit, bytes).map_err(state_error)?;
    if matches!(
        state.phase,
        Phase::Drifted | Phase::Unknown | Phase::Unavailable
    ) {
        return Err(state_error(state));
    }
    id.map(|id| (id, state))
        .ok_or_else(|| Error::message("The managed systemd unit file is missing"))
}

fn state_error(state: State) -> Error {
    Error::message(
        state
            .detail
            .unwrap_or_else(|| "Cannot verify systemd job state".into()),
    )
}

pub(super) fn location(service: &Service<'_>) -> Result<PathBuf> {
    let unit = Unit::new(service)?;
    unit.validate_dirs(false)?;
    Ok(unit.path)
}

pub(super) fn state(service: &Service<'_>) -> Result<State> {
    let unit = Unit::new(service)?;
    let bytes = definition(service)?;
    match inspect(&unit, bytes.as_bytes()) {
        Ok((_, state)) | Err(state) => Ok(state),
    }
}

pub(super) fn register(service: &Service<'_>) -> Result<()> {
    let unit = Unit::new(service)?;
    let text = definition(service)?;
    let bytes = text.as_bytes();
    unit.validate_dirs(false)?;
    if optional(unit.path.symlink_metadata())?.is_some() || unit.enabled()? {
        return Err(Error::message(format!(
            "Systemd unit already exists: {}",
            unit.path.display()
        )));
    }
    let output = show(&unit).map_err(state_error)?;
    if !Report::parse(&output.stdout).is_some_and(|report| report.absent(&unit)) {
        return Err(Error::message(
            "Cannot register over existing or unknown systemd manager state",
        ));
    }
    unit.validate_dirs(true)?;
    let id = publish(&unit, bytes)?;
    let verified = action("daemon-reload", None).and_then(|()| {
        let (current, status) = require(&unit, bytes)?;
        if current != id
            || !matches!(status.phase, Phase::Stopped)
            || status.autostart != Some(false)
        {
            return Err(Error::message(
                "New systemd job was not loaded as stopped and disabled",
            ));
        }
        Ok(())
    });
    if let Err(error) = verified {
        // Don't detach a service now active under the label or an independently enabled unit.
        let can_remove = show(&unit).ok().and_then(|output| {
            let report = Report::parse(&output.stdout)?;
            Some(report.get("ActiveState") == "inactive" && report.get("Job").is_empty())
        }) == Some(true);
        if can_remove
            && unit.enabled().ok() == Some(false)
            && unlink_unit(&unit, bytes, &id).is_ok()
            && action("daemon-reload", None).is_ok()
        {
            return Err(error);
        }
        return Err(Error::message(format!(
            "{error}; could not verify registration cleanup for {}, inspect this exact user unit before retrying",
            unit.path.display()
        )));
    }
    Ok(())
}

fn service_action(service: &Service<'_>, operation: &str) -> Result<()> {
    let unit = Unit::new(service)?;
    let bytes = definition(service)?;
    require(&unit, bytes.as_bytes())?;
    action(operation, Some(&unit))
}

pub(super) fn start(service: &Service<'_>) -> Result<()> {
    service_action(service, "start")
}

pub(super) fn stop(service: &Service<'_>) -> Result<()> {
    service_action(service, "stop")
}

fn set_enabled(unit: &Unit, enable: bool) -> Result<()> {
    unit.validate_dirs(false)?;
    if unit.enabled()? == enable {
        return Ok(());
    }
    if enable {
        directories(unit.wants_dir(), 4, true)?;
        symlink(&unit.path, &unit.wants)?;
    } else {
        fs::remove_file(&unit.wants)?;
    }
    Ok(())
}

fn change_login(service: &Service<'_>, enable: bool) -> Result<()> {
    let unit = Unit::new(service)?;
    let text = definition(service)?;
    let bytes = text.as_bytes();
    let (id, status) = require(&unit, bytes)?;
    if status.autostart == Some(enable) {
        return Ok(());
    }
    set_enabled(&unit, enable)?;
    let result = action("daemon-reload", None).and_then(|()| {
        let (current, status) = require(&unit, bytes)?;
        if current != id || status.autostart != Some(enable) {
            return Err(Error::message(
                "systemd did not load the requested login policy",
            ));
        }
        Ok(())
    });
    if let Err(error) = result {
        if owned_file(&unit.path, bytes).ok().flatten().as_ref() == Some(&id)
            && set_enabled(&unit, !enable).is_ok()
            && action("daemon-reload", None).is_ok()
        {
            return Err(error);
        }
        return Err(Error::message(format!(
            "{error}; could not restore login policy at {}",
            unit.wants.display()
        )));
    }
    Ok(())
}

pub(super) fn enable(service: &Service<'_>) -> Result<()> {
    change_login(service, true)
}

pub(super) fn disable(service: &Service<'_>) -> Result<()> {
    change_login(service, false)
}

pub(super) fn unregister(service: &Service<'_>) -> Result<()> {
    let unit = Unit::new(service)?;
    let text = definition(service)?;
    let bytes = text.as_bytes();
    let (id, status) = inspect(&unit, bytes).map_err(state_error)?;
    if matches!(
        status.phase,
        Phase::Drifted | Phase::Unknown | Phase::Unavailable
    ) {
        return Err(state_error(status));
    }
    let Some(id) = id else { return Ok(()) };
    if !matches!(status.phase, Phase::Stopped | Phase::Failed) {
        action("stop", Some(&unit))?;
    }
    let (current, mut status) = require(&unit, bytes)?;
    if current != id {
        return Err(Error::message("Systemd unit changed before removal"));
    }
    if status.phase == Phase::Failed {
        // Prevent a failed unit from persisting in the manager after removal.
        action("reset-failed", Some(&unit))?;
        let (current, refreshed) = require(&unit, bytes)?;
        if current != id {
            return Err(Error::message("Systemd unit changed before removal"));
        }
        status = refreshed;
    }
    if status.phase != Phase::Stopped {
        return Err(Error::message(
            "Stop the systemd job before unregistering it",
        ));
    }
    let enabled = status.autostart == Some(true);
    set_enabled(&unit, false)?;
    if let Err(error) = unlink_unit(&unit, bytes, &id) {
        if enabled
            && owned_file(&unit.path, bytes).ok().flatten().as_ref() == Some(&id)
            && set_enabled(&unit, true).is_err()
        {
            return Err(Error::message(format!(
                "{error}; could not restore {}",
                unit.wants.display()
            )));
        }
        return Err(error);
    }
    if let Err(error) = action("daemon-reload", None) {
        if unit.validate_dirs(false).is_ok()
            && publish(&unit, bytes).is_ok()
            && (!enabled || set_enabled(&unit, true).is_ok())
            && action("daemon-reload", None).is_ok()
        {
            return Err(error);
        }
        return Err(Error::message(format!(
            "{error}; could not restore {}",
            unit.path.display()
        )));
    }
    Ok(())
}

pub(super) fn logs(service: &Service<'_>, lines: u16, follow: bool) -> Result<Command> {
    let unit = Unit::new(service)?;
    let text = definition(service)?;
    require(&unit, text.as_bytes())?;
    let mut command = Command::new(
        native("journalctl")
            .ok_or_else(|| Error::message("journalctl was not found in /usr/bin or /bin"))?,
    );
    journal_args(&mut command, &unit, lines, follow);
    Ok(command)
}

fn journal_args(command: &mut Command, unit: &Unit, lines: u16, follow: bool) {
    command
        .args(["--user", "--user-unit", &unit.name, "--no-pager", "--lines"])
        .arg(lines.to_string());
    if follow {
        command.arg("--follow");
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const LABEL: &str = "sea-oracle-f00-forest";
    const UNIT: &str = "sea-oracle-f00-forest.service";

    fn service<'a>(oracle: &'a Path, home: &'a Path) -> Service<'a> {
        Service {
            label: LABEL,
            oracle,
            home,
            name: "forest",
            #[cfg(target_os = "macos")]
            dir: home,
        }
    }

    #[test]
    fn executable_argv_encodes_percent_dollar_unicode_and_quoted_paths() {
        let home = Path::new(r#"/home/模型's \"$HOME" %n"#);
        let direct = definition(&service(Path::new("/opt/模型 %n/$ORACLE"), home)).unwrap();
        assert_eq!(
            direct.lines().find(|line| line.starts_with("ExecStart=")),
            Some(
                r#"ExecStart=":/opt/模型 %%n/$ORACLE" serve job _run --home "/home/模型's \\\"$HOME\" %%n" "forest""#
            )
        );
        assert!(direct.contains("[Service]\nType=exec\n"));
        assert!(direct.contains("\nRestart=no\nTimeoutStartSec=30s\nTimeoutStopSec=15s\n"));
        assert!(direct.contains("\nStandardOutput=journal\nStandardError=journal\n"));
        assert!(direct.ends_with("[Install]\nWantedBy=default.target\n"));
        let quoted =
            definition(&service(Path::new(r#"/opt/O'Reilly \"$ORACLE" %p"#), home)).unwrap();
        assert_eq!(
            quoted.lines().find(|line| line.starts_with("ExecStart=")),
            Some(
                r#"ExecStart=:/usr/bin/env -- "/opt/O'Reilly \\\"$ORACLE\" %%p" serve job _run --home "/home/模型's \\\"$HOME\" %%n" "forest""#
            )
        );
        let bad_utf8 = PathBuf::from(OsString::from_vec(b"/home/\xff".to_vec()));
        for invalid in [
            bad_utf8.as_path(),
            Path::new("/home/with\ncontrol"),
            Path::new("relative"),
        ] {
            assert!(definition(&service(Path::new("/bin/oracle"), invalid)).is_err());
        }
    }

    #[test]
    fn rejects_nonliteral_labels_and_configuration_paths() {
        let mut spec = service(Path::new("/bin/oracle"), Path::new("/tmp"));
        for invalid in [
            "foreign",
            "sea-oracle-*",
            "sea-oracle-@other",
            "sea-oracle-../other",
            "sea-oracle-",
        ] {
            spec.label = invalid;
            assert!(Unit::new(&spec).is_err());
        }
        for invalid in ["relative", "/home/x/../y", "/home/\ncontrol"] {
            assert!(Unit::in_config(LABEL, Path::new(invalid)).is_err());
        }
    }

    fn fixture(unit: &Unit, changes: &[(&str, &str)]) -> String {
        let mut fields = BTreeMap::from([
            ("Id", UNIT),
            ("Names", UNIT),
            ("LoadState", "loaded"),
            ("ActiveState", "inactive"),
            ("SubState", "dead"),
            ("MainPID", "0"),
            ("Result", "success"),
            ("ExecMainCode", "0"),
            ("ExecMainStatus", "0"),
            ("ExecMainExitTimestampMonotonic", "0"),
            ("FragmentPath", unit.path.to_str().unwrap()),
            ("SourcePath", ""),
            ("DropInPaths", ""),
            ("UnitFileState", "disabled"),
            ("NeedDaemonReload", "no"),
            ("Transient", "no"),
            ("Following", ""),
            ("Job", ""),
        ]);
        fields.extend(changes.iter().copied());
        let mut output = String::new();
        for (key, value) in fields {
            use std::fmt::Write as _;
            writeln!(output, "{key}={value}").unwrap();
        }
        output
    }

    #[test]
    fn normalizes_coherent_states_and_authoritative_pid_and_exit() {
        let unit = Unit::in_config(LABEL, Path::new("/home/中文 custom=config")).unwrap();
        let check = |changes: &[(&str, &str)], phase, pid, last_exit| {
            let output = fixture(&unit, changes);
            let state = Report::parse(output.as_bytes())
                .unwrap()
                .state(&unit, false);
            assert_eq!(state.phase, phase);
            assert_eq!(state.pid, pid);
            assert_eq!(state.last_exit, last_exit);
            assert_eq!(state.autostart, Some(false));
        };
        check(&[], Phase::Stopped, None, None);
        check(
            &[
                ("ActiveState", "active"),
                ("SubState", "running"),
                ("MainPID", "4242"),
            ],
            Phase::Running,
            Some(4242),
            None,
        );
        check(
            &[
                ("ActiveState", "activating"),
                ("SubState", "start"),
                ("Job", "97"),
            ],
            Phase::Starting,
            None,
            None,
        );
        check(
            &[
                ("ActiveState", "deactivating"),
                ("SubState", "stop-sigterm"),
                ("MainPID", "4242"),
            ],
            Phase::Stopping,
            None,
            None,
        );
        let failed = [
            ("ActiveState", "failed"),
            ("SubState", "failed"),
            ("Result", "exit-code"),
            ("ExecMainCode", "1"),
            ("ExecMainStatus", "42"),
            ("ExecMainExitTimestampMonotonic", "123"),
        ];
        check(&failed, Phase::Failed, None, Some(42));
        check(
            &[&failed[..], &[("ExecMainCode", "2"), ("Result", "signal")]].concat(),
            Phase::Failed,
            None,
            None,
        );
        check(
            &[("ActiveState", "active"), ("SubState", "running")],
            Phase::Unknown,
            None,
            None,
        );
        check(&[("MainPID", "-1")], Phase::Unknown, None, None);
        check(&[("Job", "97")], Phase::Unknown, None, None);
    }

    #[test]
    fn manager_presence_and_ownership_are_not_inferred_from_process_state() {
        let unit = Unit::in_config(LABEL, Path::new("/home/test/.config")).unwrap();
        let missing = fixture(
            &unit,
            &[
                ("LoadState", "not-found"),
                ("FragmentPath", ""),
                ("UnitFileState", ""),
            ],
        );
        assert!(Report::parse(missing.as_bytes()).unwrap().absent(&unit));
        let queued = missing.replace("Job=\n", "Job=101\n");
        assert!(!Report::parse(queued.as_bytes()).unwrap().absent(&unit));
        assert!(Report::parse(b"LoadState=loaded\nMainPID=0\n").is_none());
        assert!(Report::parse(format!("{missing}LoadState=loaded\n").as_bytes()).is_none());
        assert!(bus_unavailable(
            b"Failed to connect to bus: No medium found\n"
        ));
        assert!(!bus_unavailable(b"Unit does not exist\n"));
        for suspect in [
            (
                "FragmentPath",
                "/etc/systemd/user/sea-oracle-f00-forest.service",
            ),
            ("Id", "some-other-job.service"),
            ("Names", "sea-oracle-f00-forest.service one-more.service"),
            ("DropInPaths", "/etc/systemd/user/service.d/override.conf"),
            ("SourcePath", "/some/unit/generator"),
            ("Transient", "yes"),
            ("NeedDaemonReload", "yes"),
            ("UnitFileState", "enabled-runtime"),
            ("UnitFileState", "enabled"),
            ("LoadState", "masked"),
        ] {
            let output = fixture(&unit, &[suspect]);
            let state = Report::parse(output.as_bytes())
                .unwrap()
                .state(&unit, false);
            assert_eq!(state.phase, Phase::Drifted, "property {suspect:?}");
            assert_eq!(state.autostart, None);
            assert_eq!(state.pid, None);
        }
    }

    #[test]
    fn does_not_clobber_dangling_bytedrift_or_multiply_linked_units() {
        let scratch = tempfile::tempdir().unwrap();
        fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let unit = Unit::in_config(LABEL, &scratch.path().canonicalize().unwrap()).unwrap();
        unit.validate_dirs(true).unwrap();
        let target = scratch.path().join("does-not-exist");
        let bytes = b"managed contents";
        symlink(&target, &unit.path).unwrap();
        assert!(owned_file(&unit.path, bytes).is_err());
        assert!(publish(&unit, bytes).is_err());
        assert_eq!(fs::read_link(&unit.path).unwrap(), target);
        fs::remove_file(&unit.path).unwrap();
        let id = publish(&unit, bytes).unwrap();
        assert!(owned_file(&unit.path, bytes).unwrap().as_ref() == Some(&id));
        let alias = scratch.path().join("alias.service");
        fs::hard_link(&unit.path, &alias).unwrap();
        assert!(unlink_unit(&unit, bytes, &id).is_err());
        fs::remove_file(alias).unwrap();
        fs::write(&unit.path, b"foreign content!").unwrap(); // Same length as the managed bytes.
        assert!(unlink_unit(&unit, bytes, &id).is_err());
        assert_eq!(fs::read(&unit.path).unwrap(), b"foreign content!");
    }

    #[test]
    fn refuses_symlinked_config_directories_and_nonowned_policy_links() {
        let scratch = tempfile::tempdir().unwrap();
        fs::set_permissions(scratch.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let root = scratch.path().canonicalize().unwrap();
        let redirect = root.join("redirect");
        symlink(&root, &redirect).unwrap();
        let redirected = Unit::in_config(LABEL, &redirect).unwrap();
        assert!(redirected.validate_dirs(true).is_err());

        let unit = Unit::in_config(LABEL, &root).unwrap();
        unit.validate_dirs(true).unwrap();
        directories(unit.wants_dir(), 4, true).unwrap();
        let foreign = root.join("foreign.service");
        symlink(&foreign, &unit.wants).unwrap();
        assert!(set_enabled(&unit, false).is_err());
        assert_eq!(fs::read_link(&unit.wants).unwrap(), foreign);
        fs::remove_file(&unit.wants).unwrap();
        let alternative = unit.root().join("other.target.wants");
        fs::create_dir(&alternative).unwrap();
        symlink(&unit.path, alternative.join(UNIT)).unwrap();
        assert!(set_enabled(&unit, true).is_err());
        assert!(unit.wants.symlink_metadata().is_err());

        fs::remove_file(alternative.join(UNIT)).unwrap();
        let bytes = b"owned unit";
        publish(&unit, bytes).unwrap();
        set_enabled(&unit, true).unwrap();
        assert_eq!(fs::read_link(&unit.wants).unwrap(), unit.path);
        assert!(unit.enabled().unwrap());
        set_enabled(&unit, false).unwrap();
        assert!(!unit.enabled().unwrap());
        assert_eq!(fs::read(&unit.path).unwrap(), bytes);
    }

    #[test]
    fn journal_uses_only_the_exact_user_unit() {
        let unit = Unit::in_config(LABEL, Path::new("/home/test/.config")).unwrap();
        let expected = [
            "--user",
            "--user-unit",
            UNIT,
            "--no-pager",
            "--lines",
            "17",
            "--follow",
        ];
        for follow in [false, true] {
            let mut command = Command::new("/usr/bin/journalctl");
            journal_args(&mut command, &unit, 17, follow);
            assert!(
                command
                    .get_args()
                    .eq(expected[..6 + usize::from(follow)].iter().map(OsStr::new))
            );
        }
    }
}
