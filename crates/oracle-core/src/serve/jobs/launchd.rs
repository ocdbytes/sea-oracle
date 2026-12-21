use std::fs::{self, DirBuilder, File, Metadata};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::{Mode, OFlags, open};

use super::{Phase, Service, State};
use crate::serve::{Error, Result, clean_path};

const LAUNCHCTL: &str = "/bin/launchctl";
const TAIL: &str = "/usr/bin/tail";

pub(super) fn location(service: &Service<'_>) -> Result<PathBuf> {
    if !service.label.starts_with("sea-oracle-")
        || !service
            .label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        || !absolute(service.dir)
    {
        return Err(Error::message("Invalid launchd service identity"));
    }
    Ok(service.dir.join(format!("{}.plist", service.label)))
}

fn absolute(path: &Path) -> bool {
    path.is_absolute() && clean_path(path)
}

fn xml_path(path: &Path) -> Result<&str> {
    path.to_str()
        .filter(|text| absolute(path) && !text.contains(['\u{fffe}', '\u{ffff}']))
        .ok_or_else(|| Error::message("LaunchAgent paths must be absolute XML-compatible UTF-8"))
}

fn xml_string(out: &mut String, text: &str) {
    out.push_str("<string>");
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out.push_str("</string>\n");
}

fn plist(label: &str, arguments: &[&str], login: bool) -> String {
    // All element names and keys are static; the only interpolated XML nodes
    // are validated strings, with XML text escaping (not shell escaping).
    let mut out = String::from(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" ",
        "\"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
        "<plist version=\"1.0\">\n<dict>\n<key>Label</key>\n",
    ));
    xml_string(&mut out, label);
    out.push_str("<key>Program</key>\n");
    xml_string(&mut out, arguments[0]);
    out.push_str("<key>ProgramArguments</key>\n<array>\n");
    for arg in arguments {
        xml_string(&mut out, arg);
    }
    out.push_str("</array>\n");
    if login {
        out.push_str("<key>RunAtLoad</key>\n<true/>\n");
    }
    out.push_str("</dict>\n</plist>\n");
    out
}

fn uid() -> u32 {
    rustix::process::geteuid().as_raw()
}

fn account_home(uid: u32) -> Result<PathBuf> {
    // launchd scans the account's actual login home, not a caller's HOME
    // override. Keep the login artifact address stable across invocations.
    let output = Command::new("/usr/bin/dscacheutil")
        .env_clear()
        .env("LC_ALL", "C")
        .args(["-q", "user", "-a", "uid", &uid.to_string()])
        .output()?;
    if output.status.success()
        && let Ok(record) = std::str::from_utf8(&output.stdout)
    {
        let mut ids = record.lines().filter_map(|line| line.strip_prefix("uid: "));
        let mut homes = record.lines().filter_map(|line| line.strip_prefix("dir: "));
        if ids.next().and_then(|id| id.parse().ok()) == Some(uid)
            && ids.next().is_none()
            && let Some(home) = homes.next().map(PathBuf::from)
            && homes.next().is_none()
            && absolute(&home)
        {
            return Ok(home);
        }
    }
    Err(Error::message(
        "Cannot resolve the launchd user's login home",
    ))
}

fn owned(meta: &Metadata, forbidden: u32) -> bool {
    meta.uid() == uid() && meta.mode() & forbidden == 0
}

fn drift(path: &Path) -> Error {
    Error::message(format!(
        "Unexpected LaunchAgent file or directory: {}",
        path.display()
    ))
}

fn directory(path: &Path, private: bool) -> Result<bool> {
    let forbidden = if private { 0o077 } else { 0o022 };
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && owned(&meta, forbidden) => Ok(true),
        Ok(_) => Err(drift(path)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(Error::io(
            format!("Cannot inspect {}: {err}", path.display()),
            err,
        )),
    }
}

fn open_private(path: &Path) -> Result<Option<File>> {
    let file = match open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => File::from(fd),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(rustix::io::Errno::LOOP) => return Err(drift(path)),
        Err(err) => {
            return Err(Error::io(
                format!("Cannot open {}: {err}", path.display()),
                err.into(),
            ));
        }
    };
    let meta = file.metadata()?;
    if !meta.is_file() || !owned(&meta, 0o7077) || meta.nlink() != 1 {
        return Err(drift(path));
    }
    Ok(Some(file))
}

fn matches_file(path: &Path, expected: &str) -> Result<bool> {
    let Some(file) = open_private(path)? else {
        return Ok(false);
    };
    let mut bytes = Vec::new();
    file.take(expected.len() as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes != expected.as_bytes() {
        return Err(drift(path));
    }
    Ok(true)
}

fn publish(path: &Path, content: &str) -> Result<()> {
    let mut stage = tempfile::NamedTempFile::new_in(path.parent().expect("absolute plist path"))?;
    stage.write_all(content.as_bytes())?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(path).map_err(|err| {
        Error::io(
            format!(
                "Could not exclusively publish {}: {}",
                path.display(),
                err.error
            ),
            err.error,
        )
    })?;
    Ok(())
}

struct Agent<'a> {
    arguments: [&'a str; 7],
    label: &'a str,
    domain: String,
    target: String,
    manual: PathBuf,
    library: PathBuf,
    login: PathBuf,
}

impl<'a> Agent<'a> {
    fn new(service: &Service<'a>) -> Result<Self> {
        let manual = location(service)?;
        xml_path(&manual)?;
        let uid = uid();
        let home = account_home(uid)?;
        if !directory(&home, false)? {
            return Err(drift(&home));
        }
        let library = home.canonicalize()?.join("Library");
        let login = library
            .join("LaunchAgents")
            .join(manual.file_name().expect("plist filename"));
        xml_path(&login)?;
        if service.name.is_empty()
            || !service
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(Error::message("Invalid LaunchAgent job name"));
        }
        let domain = format!("gui/{uid}");
        let target = format!("{domain}/{}", service.label);
        Ok(Self {
            arguments: [
                xml_path(service.oracle)?,
                "serve",
                "job",
                "_run",
                "--home",
                xml_path(service.home)?,
                service.name,
            ],
            label: service.label,
            domain,
            target,
            manual,
            library,
            login,
        })
    }

    fn definition(&self, login: bool) -> String {
        plist(self.label, &self.arguments, login)
    }

    fn login_directory(&self) -> &Path {
        self.login.parent().expect("login plist parent")
    }

    fn autostart(&self) -> Result<bool> {
        if !directory(&self.library, false)? || !directory(self.login_directory(), false)? {
            return Ok(false);
        }
        matches_file(&self.login, &self.definition(true))
    }

    fn check(&self, registered: bool) -> (State, bool) {
        let failed = |phase, autostart, detail| (describe(phase, autostart, detail), false);
        let autostart = match self.autostart() {
            Ok(value) => Some(value),
            Err(err) => return failed(Phase::Drifted, None, err.to_string()),
        };
        match matches_file(&self.manual, &self.definition(false)) {
            Ok(found) if found == registered => {}
            Ok(_) => return failed(Phase::Drifted, autostart, drift(&self.manual).to_string()),
            Err(err) => return failed(Phase::Drifted, autostart, err.to_string()),
        }
        if !registered && autostart == Some(true) {
            return failed(Phase::Drifted, autostart, drift(&self.login).to_string());
        }
        let output = match launchctl().args(["print", &self.target]).output() {
            Ok(output) => output,
            Err(err) => {
                return failed(
                    Phase::Unavailable,
                    autostart,
                    format!("Cannot run launchctl: {err}"),
                );
            }
        };
        if !output.status.success() {
            let (phase, detail) = probe_failure(&output, self.label, uid());
            return (
                State {
                    phase,
                    autostart,
                    detail: detail.map(str::to_owned),
                    pid: None,
                    last_exit: None,
                },
                false,
            );
        }
        if !registered {
            return failed(
                Phase::Drifted,
                autostart,
                "LaunchAgent label is already loaded".into(),
            );
        }
        (parse_print(&output.stdout, self, autostart), true)
    }

    fn manageable(&self, registered: bool) -> Result<(State, bool)> {
        let (state, loaded) = self.check(registered);
        if matches!(
            state.phase,
            Phase::Unknown | Phase::Unavailable | Phase::Drifted
        ) {
            return Err(Error::message(
                state
                    .detail
                    .unwrap_or_else(|| "Cannot verify the LaunchAgent".into()),
            ));
        }
        Ok((state, loaded))
    }

    fn action(&self, action: &str) -> Result<()> {
        run(
            launchctl().args([action, &self.target]),
            action,
            &self.target,
        )
    }
}

fn launchctl() -> Command {
    let mut command = Command::new(LAUNCHCTL);
    command.env_clear().env("LC_ALL", "C");
    command
}

fn run(command: &mut Command, action: &str, target: &str) -> Result<()> {
    let output = command
        .output()
        .map_err(|err| Error::io(format!("Could not run launchctl {action}: {err}"), err))?;
    if !output.status.success() {
        return Err(Error::message(format!(
            "launchctl {action} failed for {target} ({})",
            output.status
        )));
    }
    Ok(())
}

fn describe(phase: Phase, autostart: Option<bool>, detail: impl Into<String>) -> State {
    State {
        phase,
        autostart,
        pid: None,
        last_exit: None,
        detail: Some(detail.into()),
    }
}

fn probe_failure(output: &Output, label: &str, uid: u32) -> (Phase, Option<&'static str>) {
    let error = std::str::from_utf8(&output.stderr).unwrap_or_default();
    let absent = format!("Could not find service \"{label}\" in domain for user gui: {uid}");
    let no_domain = format!("Could not find domain for user gui: {uid}");
    match output.status.code() {
        Some(113) if error.lines().any(|line| line == absent) => (Phase::Stopped, None),
        Some(112) if error.lines().any(|line| line == no_domain) => (
            Phase::Unavailable,
            Some("No launchd GUI domain for this user; log in graphically"),
        ),
        Some(13) => (
            Phase::Unavailable,
            Some("Access to the launchd GUI domain was denied"),
        ),
        _ => (
            Phase::Unknown,
            Some("launchctl could not print the service; its state is unknown"),
        ),
    }
}

fn parse_print(bytes: &[u8], agent: &Agent<'_>, autostart: Option<bool>) -> State {
    // `launchctl print` is diagnostic output, not a stable API. Recognize only
    // the observed, exact format. Never treat an unparseable service as absent.
    let unknown = || {
        describe(
            Phase::Unknown,
            autostart,
            "Unrecognized launchctl service output",
        )
    };
    let Ok(text) = std::str::from_utf8(bytes) else {
        return unknown();
    };
    let mut lines = text.lines();
    if lines.next() != Some(format!("{} = {{", agent.target).as_str())
        || lines.next_back() != Some("}")
    {
        return unknown();
    }
    let mut source = None;
    let mut program = None;
    let mut args = None;
    let mut status = None;
    let mut pid = None;
    let mut exit = None;
    let mut signal = None;
    while let Some(line) = lines.next() {
        if line == "\targuments = {" {
            if args.is_some() {
                return unknown();
            }
            let mut count = 0;
            let mut same = true;
            loop {
                match lines.next() {
                    Some("\t}") => break,
                    Some(line) if line.starts_with("\t\t") => {
                        same &= agent.arguments.get(count).copied() == Some(&line[2..]);
                        count += 1;
                    }
                    _ => return unknown(),
                }
            }
            args = Some(same && count == agent.arguments.len());
        } else if let Some((field, value)) = line.split_once(" = ") {
            let dest = match field {
                "\tpath" => &mut source,
                "\tprogram" => &mut program,
                "\tstate" => &mut status,
                "\tpid" => &mut pid,
                "\tlast exit code" => &mut exit,
                "\tlast terminating signal" => &mut signal,
                _ => continue,
            };
            if dest.replace(value).is_some() {
                return unknown();
            }
        }
    }
    let wrong_identity = || {
        describe(
            Phase::Drifted,
            autostart,
            "Loaded LaunchAgent identity does not match this job",
        )
    };
    // A login-loaded job can still be running after its login plist was
    // removed by disable. Its source path and the loaded argv must still
    // match, and the private manual definition must still be owned and exact.
    if source.is_some_and(|path| {
        Some(path) != agent.manual.to_str() && Some(path) != agent.login.to_str()
    }) || program.is_some_and(|program| program != agent.arguments[0])
        || args == Some(false)
    {
        return wrong_identity();
    }
    let (Some(_), Some(_), Some(true), Some(status)) = (source, program, args, status) else {
        return unknown();
    };
    let last_exit = match exit {
        None | Some("(never exited)") => None,
        Some(exit) => match exit.parse::<i32>() {
            Ok(code) => Some(code),
            Err(_) => return unknown(),
        },
    };
    let pid = match pid {
        None => None,
        Some(pid) => match pid.parse::<u32>() {
            Ok(pid) if pid > 0 => Some(pid),
            _ => return unknown(),
        },
    };
    let phase = match status {
        "running" => Phase::Running,
        "not running" | "waiting" if pid.is_none() => {
            if signal.is_some() || last_exit.is_some_and(|exit| exit != 0) {
                Phase::Failed
            } else {
                Phase::Stopped
            }
        }
        "spawn scheduled" | "spawned" => Phase::Starting,
        "exiting" | "SIGTERMed" | "SIGKILLed" => Phase::Stopping,
        _ => return unknown(),
    };
    State {
        phase,
        autostart,
        pid,
        last_exit,
        detail: None,
    }
}

fn private_job_directory(service: &Service<'_>) -> Result<()> {
    if !directory(service.dir, true)? {
        return Err(drift(service.dir));
    }
    Ok(())
}

pub(super) fn state(service: &Service<'_>) -> Result<State> {
    if let Err(err) = private_job_directory(service) {
        return Ok(describe(Phase::Drifted, None, err.to_string()));
    }
    let agent = match Agent::new(service) {
        Ok(agent) => agent,
        Err(err) => return Ok(describe(Phase::Unavailable, None, err.to_string())),
    };
    // A retained registry record can predate a failed registration.
    let registered = match matches_file(&agent.manual, &agent.definition(false)) {
        Ok(registered) => registered,
        Err(err) => return Ok(describe(Phase::Drifted, None, err.to_string())),
    };
    let (mut state, _) = agent.check(registered);
    if !registered && state.phase == Phase::Stopped {
        state.autostart = None;
        state.detail = Some("The native job definition was not registered".into());
    }
    Ok(state)
}

pub(super) fn ensure_vacant(service: &Service<'_>) -> Result<()> {
    Agent::new(service)?.manageable(false)?;
    Ok(())
}

pub(super) fn register(service: &Service<'_>) -> Result<()> {
    private_job_directory(service)?;
    let agent = Agent::new(service)?;
    agent.manageable(false)?;
    publish(&agent.manual, &agent.definition(false))
}

pub(super) fn start(service: &Service<'_>) -> Result<()> {
    private_job_directory(service)?;
    let agent = Agent::new(service)?;
    let (state, loaded) = agent.manageable(true)?;
    match state.phase {
        Phase::Running | Phase::Starting => return Ok(()),
        Phase::Stopping => return Err(Error::message("LaunchAgent is still stopping")),
        _ => {}
    }
    if !loaded {
        run(
            launchctl()
                .args(["bootstrap", &agent.domain])
                .arg(&agent.manual),
            "bootstrap",
            &agent.target,
        )?;
        if !agent.manageable(true)?.1 {
            return Err(Error::message("LaunchAgent did not load after bootstrap"));
        }
    }
    agent.action("kickstart")
}

fn stop_agent(agent: &Agent<'_>) -> Result<()> {
    if !agent.manageable(true)?.1 {
        return Ok(());
    }
    agent.action("bootout")?;
    // bootout acknowledges the request while the process can still be
    // shutting down. Keep the definition until launchd confirms unloading.
    let deadline = Instant::now() + Duration::from_secs(25);
    loop {
        let (state, loaded) = agent.check(true);
        match state.phase {
            Phase::Stopped if !loaded => return Ok(()),
            Phase::Drifted | Phase::Unavailable => {
                return Err(Error::message(
                    state
                        .detail
                        .unwrap_or_else(|| "Cannot verify LaunchAgent shutdown".into()),
                ));
            }
            _ if Instant::now() >= deadline => {
                return Err(Error::message(
                    "Timed out waiting for launchd to unload the job",
                ));
            }
            _ => thread::sleep(Duration::from_millis(50)),
        }
    }
}

pub(super) fn stop(service: &Service<'_>) -> Result<()> {
    private_job_directory(service)?;
    stop_agent(&Agent::new(service)?)
}

pub(super) fn enable(service: &Service<'_>) -> Result<()> {
    private_job_directory(service)?;
    let agent = Agent::new(service)?;
    if agent.manageable(true)?.0.autostart == Some(true) {
        return Ok(());
    }
    for dir in [&agent.library, agent.login_directory()] {
        if !directory(dir, false)? {
            match DirBuilder::new().mode(0o700).create(dir) {
                Ok(()) => {}
                Err(err)
                    if err.kind() == io::ErrorKind::AlreadyExists && directory(dir, false)? => {}
                Err(err) => return Err(err.into()),
            }
        }
    }
    publish(&agent.login, &agent.definition(true))
}

fn disable_agent(agent: &Agent<'_>) -> Result<()> {
    if agent.autostart()? {
        fs::remove_file(&agent.login)?;
    }
    Ok(())
}

pub(super) fn disable(service: &Service<'_>) -> Result<()> {
    private_job_directory(service)?;
    let agent = Agent::new(service)?;
    agent.manageable(true)?;
    disable_agent(&agent)
}

pub(super) fn unregister(service: &Service<'_>) -> Result<()> {
    private_job_directory(service)?;
    let agent = Agent::new(service)?;
    if !matches_file(&agent.manual, &agent.definition(false))? {
        agent.manageable(false)?;
        return Ok(());
    }
    stop_agent(&agent)?;
    disable_agent(&agent)?;
    if !matches_file(&agent.manual, &agent.definition(false))? {
        return Err(drift(&agent.manual));
    }
    fs::remove_file(&agent.manual)?;
    Ok(())
}

pub(super) fn logs(service: &Service<'_>, lines: u16, follow: bool) -> Result<Command> {
    private_job_directory(service)?;
    let path = service.dir.join("output.log");
    if open_private(&path)?.is_none() {
        return Err(Error::message("This job has no retained log yet"));
    }
    let mut command = Command::new(TAIL);
    command.env_clear().arg("-n").arg(lines.to_string());
    if follow {
        command.arg("-F");
    }
    command.arg("--").arg(path);
    Ok(command)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    use serde_json::{Value, json};

    use super::*;

    fn agent() -> Agent<'static> {
        Agent {
            arguments: [
                "/Applications/a \"b'\" %$ <>&/sea-oracle",
                "serve",
                "job",
                "_run",
                "--home",
                "/Users/example/& jobs ",
                "example",
            ],
            label: "sea-oracle-fixture-example",
            domain: "gui/501".into(),
            target: "gui/501/sea-oracle-fixture-example".into(),
            manual: "/Users/example/& jobs /sea-oracle-fixture-example.plist".into(),
            library: "/Users/example/Library".into(),
            login: "/Users/example/Library/LaunchAgents/sea-oracle-fixture-example.plist".into(),
        }
    }

    fn printed(agent: &Agent<'_>, source: &Path, status: &str, extras: &str) -> String {
        let arguments = agent.arguments.join("\n\t\t");
        format!(
            "{} = {{\n\tpath = {}\n\tstate = {status}\n\tprogram = {}\n\targuments = {{\n\t\t{arguments}\n\t}}\n\tresource coalition = {{\n\t\tstate = active\n\t}}\n{extras}}}\n",
            agent.target,
            source.display(),
            agent.arguments[0],
        )
    }

    #[test]
    fn recognizes_owned_loaded_state_and_authoritative_fields() {
        let agent = agent();
        let case = |status, extras, source: &Path| {
            parse_print(
                printed(&agent, source, status, extras).as_bytes(),
                &agent,
                Some(false),
            )
        };
        let running = case(
            "running",
            "\tpid = 123\n\tlast exit code = (never exited)\n",
            &agent.manual,
        );
        assert!(matches!(running.phase, Phase::Running));
        assert_eq!(running.pid, Some(123));
        assert_eq!(running.last_exit, None);

        let failed = case("not running", "\tlast exit code = 42\n", &agent.manual);
        assert!(matches!(failed.phase, Phase::Failed));
        assert_eq!(failed.last_exit, Some(42));
        let signaled = case(
            "not running",
            "\tlast terminating signal = Terminated: 15\n",
            &agent.manual,
        );
        assert!(matches!(signaled.phase, Phase::Failed));
        assert_eq!(signaled.last_exit, None);
        let stopped = case("not running", "\tlast exit code = 0\n", &agent.manual);
        assert!(matches!(stopped.phase, Phase::Stopped));
        assert_eq!(stopped.last_exit, Some(0));
        assert!(matches!(
            case("spawn scheduled", "", &agent.manual).phase,
            Phase::Starting
        ));
        assert!(matches!(
            case("exiting", "", &agent.manual).phase,
            Phase::Stopping
        ));
        // Removing the login plist does not unload an already loaded job.
        let disabled = case("running", "\tpid = 123\n", &agent.login);
        assert!(matches!(disabled.phase, Phase::Running));
        assert_eq!(disabled.autostart, Some(false));
    }

    #[test]
    fn print_rejects_foreign_and_unknown_loaded_jobs() {
        let agent = agent();
        let normal = printed(&agent, &agent.manual, "running", "\tpid = 123\n");
        for changed in [
            normal.replace(agent.manual.to_str().unwrap(), "/tmp/foreign.plist"),
            normal.replace("\t\t--home\n", "\t\t--foreign\n"),
            normal.replace("\t\texample\n", "\t\texample \n"),
        ] {
            let state = parse_print(changed.as_bytes(), &agent, Some(false));
            assert!(matches!(state.phase, Phase::Drifted));
            assert_eq!(state.pid, None);
        }
        for changed in [
            normal.replace("\tstate = running\n", "\tstate = future-format\n"),
            normal.replace("\tpid = 123\n", "\tpid = 0\n"),
            normal.replace("\tpath = ", "\tnew path field = "),
            normal.replace(
                "\tstate = running\n",
                "\tstate = running\n\tstate = not running\n",
            ),
        ] {
            assert!(matches!(
                parse_print(changed.as_bytes(), &agent, None).phase,
                Phase::Unknown
            ));
        }
    }

    #[test]
    fn only_exact_launchctl_absence_diagnostic_means_stopped() {
        let classify = |code, diagnostic: &str| {
            let output = Output {
                status: ExitStatus::from_raw(code << 8),
                stdout: Vec::new(),
                stderr: diagnostic.as_bytes().to_vec(),
            };
            probe_failure(&output, "sea-oracle-fixture-example", 501).0
        };
        let missing = "Bad request.\nCould not find service \"sea-oracle-fixture-example\" in domain for user gui: 501\n";
        assert!(matches!(classify(113, missing), Phase::Stopped));
        assert!(matches!(
            classify(
                112,
                "Bad request.\nCould not find domain for user gui: 501\n"
            ),
            Phase::Unavailable
        ));
        assert!(matches!(
            classify(13, "Permission denied"),
            Phase::Unavailable
        ));
        assert!(matches!(
            classify(113, "Unexpected diagnostic"),
            Phase::Unknown
        ));
        assert!(matches!(classify(1, missing), Phase::Unknown));
        assert!(matches!(
            classify(113, &missing.replace("501", "502")),
            Phase::Unknown
        ));
    }

    #[test]
    fn generated_plists_round_trip_literal_arguments() {
        let agent = agent();
        let dir = tempfile::tempdir().unwrap();
        for login in [false, true] {
            let path = dir.path().join("test.plist");
            fs::write(&path, agent.definition(login)).unwrap();
            let output = Command::new("/usr/bin/plutil")
                .args(["-convert", "json", "-o", "-", "--"])
                .arg(path)
                .output()
                .unwrap();
            assert!(output.status.success());
            let mut expected = json!({
                "Label": agent.label,
                "Program": agent.arguments[0],
                "ProgramArguments": agent.arguments,
            });
            if login {
                expected["RunAtLoad"] = json!(true);
            }
            assert_eq!(
                serde_json::from_slice::<Value>(&output.stdout).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn refuses_changed_aliased_or_unprivate_definition_without_clobbering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.plist");
        let alias = dir.path().join("alias.plist");
        let definition = agent().definition(false);
        assert!(!matches_file(&path, &definition).unwrap());
        publish(&path, &definition).unwrap();
        assert!(matches_file(&path, &definition).unwrap());
        assert!(publish(&path, "foreign").is_err());
        assert!(matches_file(&path, &definition).unwrap());
        symlink(&path, &alias).unwrap();
        assert!(matches_file(&alias, &definition).is_err());
        fs::remove_file(&alias).unwrap();
        fs::hard_link(&path, &alias).unwrap();
        assert!(matches_file(&path, &definition).is_err());
        fs::remove_file(&alias).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches_file(&path, &definition).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::write(&path, "independent edit").unwrap();
        assert!(matches_file(&path, &definition).is_err());
    }
}
