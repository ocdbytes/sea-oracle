//! Persistent local model definitions and per-user OS supervision.

mod frozen;
#[cfg(target_os = "macos")]
mod launchd;
#[cfg(target_os = "macos")]
mod log;
mod registry;
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod systemd;

#[cfg(target_os = "macos")]
use launchd as native;
#[cfg(target_os = "linux")]
use systemd as native;

use std::fmt;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use serde::Serialize;

use super::{
    Cancellation, Engine, Error, Install, Launch, Request, Resolution, Result, clean_command,
    clean_path, find_on_path, private_wifi, resolve,
};
use frozen::Frozen;
use registry::{Definition, Name, Record, Registry};

struct Service<'a> {
    label: &'a str,
    oracle: &'a Path,
    home: &'a Path,
    name: &'a str,
    #[cfg(target_os = "macos")]
    dir: &'a Path,
}

/// Current state from the OS supervisor, not a stored PID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// Registered or defined, without a running process.
    Stopped,
    /// The manager is starting the process.
    Starting,
    /// The manager reports the process running; HTTP readiness is separate.
    Running,
    /// The manager is stopping the process.
    Stopping,
    /// The supervisor reports a failed invocation.
    Failed,
    /// A service definition does not match this Oracle job.
    Drifted,
    /// The user service manager cannot be queried.
    Unavailable,
    /// The manager replied, but did not provide a recognized state.
    Unknown,
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Stopped => "stopped",
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Failed => "failed",
            Self::Drifted => "drifted",
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
        })
    }
}

/// A snapshot of one service's manager state.
#[derive(Debug, Serialize)]
pub struct State {
    /// State reported by the per-user supervisor.
    pub phase: Phase,
    /// Whether the job will start at login, if known.
    pub autostart: Option<bool>,
    /// Current manager-reported main process ID, if known.
    pub pid: Option<u32>,
    /// Last exit code as reported by the manager, if known.
    pub last_exit: Option<i32>,
    /// A short, printable reason or manager state, if available.
    pub detail: Option<String>,
}

/// Result of an optional request to the validated backend's `/health` route.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Health {
    /// No HTTP request was made.
    Unchecked,
    /// The endpoint returned a successful HTTP status.
    Ready,
    /// An HTTP response was received but the endpoint is not ready.
    NotReady,
    /// No HTTP response was received within the timeout or TLS failed.
    Unreachable,
}

impl fmt::Display for Health {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unchecked => "unchecked",
            Self::Ready => "ready",
            Self::NotReady => "not ready",
            Self::Unreachable => "unreachable",
        })
    }
}

/// One registered Oracle job and the current state of its supervisor.
#[derive(Debug, Serialize)]
pub struct Status {
    /// Name used by Oracle commands.
    pub name: String,
    /// Exact OS service label or unit name stem.
    pub label: String,
    /// Local model path in the saved definition.
    pub model: PathBuf,
    /// Backend distribution.
    pub engine: String,
    /// Exact release or identity selected when saving the definition.
    pub version: String,
    /// Absolute path of the frozen executable.
    pub executable: PathBuf,
    /// Backend origin, separate from whether it is reachable.
    pub endpoint: String,
    /// State from the supervisor.
    pub manager: State,
    /// Optional HTTP readiness observation.
    pub health: Health,
}

/// An in-process revision of a saved definition, including its file identity.
pub type JobRevision = [u8; 32];

/// A job and its listener settings, without sensitive launch arguments.
#[derive(Debug)]
pub struct Observation {
    /// The current state of the job's native supervisor.
    pub status: Status,
    /// The exact saved definition from which this observation was made.
    pub revision: JobRevision,
    /// The model identifier advertised to clients.
    pub alias: String,
    /// The address the model server is configured to bind.
    pub bind: SocketAddrV4,
    /// The optional tailnet origin accepted by the backend.
    pub tailscale_url: Option<String>,
    /// An optional unauthenticated check of a running loopback backend only.
    pub local_probe: Option<LocalProbe>,
}

/// A readiness check constrained to a configured IPv4 loopback listener.
#[derive(Clone, Copy, Debug)]
pub struct LocalProbe(u16);

impl LocalProbe {
    fn for_job(request: &Request, phase: Phase) -> Option<Self> {
        (phase == Phase::Running
            && !request.llama.lan
            && request.host == Ipv4Addr::LOCALHOST
            && request.port != 0)
            .then_some(Self(request.port))
    }

    /// Check `/health`, without credentials, proxies or redirects.
    pub fn check(self) -> Result<Health> {
        probe_backend(
            &format!("http://{}:{}/health", Ipv4Addr::LOCALHOST, self.0),
            None,
        )
    }
}

/// An explicit operation on a previously defined job.
#[derive(Clone, Copy, Debug)]
pub enum Operation {
    /// Start in the current login session.
    Start,
    /// Stop without changing login auto-start.
    Stop,
    /// Stop and start the same definition.
    Restart,
    /// Opt into login auto-start without starting now.
    Enable,
    /// Disable login auto-start without stopping now.
    Disable,
    /// Stop and unregister the owned service and delete its definition.
    Remove,
}

/// Job definitions and native service management for one Oracle home.
#[derive(Debug)]
pub struct Jobs {
    registry: Registry,
}

/// Reviewed inputs for an update or creation. No write or service action has happened.
#[derive(Debug)]
pub struct Draft<'a> {
    registry: &'a Registry,
    name: Name,
    previous: Option<Record>,
    oracle: PathBuf,
    request: Request,
    launch: Launch,
    resolution: String,
    reuse: bool,
    install: Install,
}

impl Jobs {
    /// Opens the job registry without creating it or querying the service manager.
    pub fn open(home: &Path) -> Result<Self> {
        Ok(Self {
            registry: Registry::open(home)?,
        })
    }

    /// Prepares a creation or replacement from its original request, if any.
    /// The closure applies explicit CLI changes; it must not perform writes.
    pub fn review(
        &self,
        name: &str,
        update: bool,
        install: Install,
        select_executable: bool,
        request: impl FnOnce(Option<&Request>) -> io::Result<Request>,
    ) -> Result<Draft<'_>> {
        let name = Name::parse(name)?;
        let previous = self.registry.read(&name)?;
        if previous.is_some() != update {
            return Err(Error::message(if update {
                format!("No serving job named {}", name.as_str())
            } else {
                format!(
                    "Serving job {} already exists; use serve job update",
                    name.as_str()
                )
            }));
        }
        let request = request(previous.as_ref().map(|record| &record.definition.request))?;
        // JSON and native manager encodings both require UTF-8. Check before any install.
        serde_json::to_writer(io::sink(), &request)
            .map_err(|_| Error::message("All job paths must be UTF-8"))?;
        let oracle = if let Some(previous) = &previous {
            previous.definition.oracle.clone()
        } else {
            std::env::current_exe()?.canonicalize()?
        };
        if !oracle.is_absolute() || oracle.to_str().is_none() || !clean_path(&oracle) {
            return Err(Error::message(
                "The Oracle executable needs an absolute UTF-8 path with no control characters",
            ));
        }
        let launch = request.clone().validate()?;
        let reuse = previous.as_ref().is_some_and(|record| {
            let old = &record.definition;
            install == Install::No
                && !select_executable
                && old.engine.engine() == launch.engine()
                && (request.llama.engine_bin.is_none()
                    || request.llama.engine_bin == old.request.llama.engine_bin)
        });
        let resolution = if reuse {
            let old = &previous
                .as_ref()
                .expect("reusing an existing engine")
                .definition
                .engine;
            format!("{} ({})", old.path().display(), old.version())
        } else {
            match resolve(
                launch.engine(),
                launch.engine_bin(),
                Some(self.registry.home()),
                install,
            )? {
                Resolution::External(path) | Resolution::Available(path) => {
                    path.display().to_string()
                }
                Resolution::Managed(install) => install.description(),
                Resolution::Latest(install) => format!(
                    "{} (version resolved only after approval)",
                    install.description()
                ),
                Resolution::Missing(reason) => return Err(Error::message(reason)),
            }
        };
        Ok(Draft {
            registry: &self.registry,
            name,
            previous,
            oracle,
            request,
            launch,
            resolution,
            reuse,
            install,
        })
    }

    /// Lists current OS state for each recorded job, without probing endpoints.
    pub fn list(&self) -> Result<Vec<Status>> {
        self.registry
            .list()?
            .iter()
            .map(|(name, record)| self.status_of(name, record))
            .collect()
    }

    /// Lists settings and OS states without making any HTTP requests.
    pub fn observe(&self) -> Result<Vec<Observation>> {
        self.registry
            .list()?
            .iter()
            .map(|(name, record)| {
                let status = self.status_of(name, record)?;
                let request = &record.definition.request;
                Ok(Observation {
                    revision: record.revision(),
                    local_probe: LocalProbe::for_job(request, status.manager.phase),
                    status,
                    alias: request.alias.clone(),
                    bind: SocketAddrV4::new(request.host, request.port),
                    tailscale_url: request.llama.tailscale_url.clone(),
                })
            })
            .collect()
    }

    /// Reads one job's current state and optionally checks HTTP readiness.
    pub fn status(&self, name: &str, health: bool, ca_cert: Option<&Path>) -> Result<Status> {
        let name = Name::parse(name)?;
        let record = required(&self.registry, &name)?;
        let mut status = self.status_of(&name, &record)?;
        if let Some(ca) = ca_cert {
            if !record.definition.request.llama.lan {
                return Err(Error::message("--ca-cert is only for a Wi-Fi HTTPS job"));
            }
            super::setup::ca_path(ca, &|path| Ok(path.to_owned()))?;
        }
        if health && status.manager.phase == Phase::Running {
            status.health = probe_health(&record.definition.request, ca_cert)?;
        }
        Ok(status)
    }

    /// Carries out an OS lifecycle action under the job registry lock.
    pub fn operate(&self, name: &str, op: Operation) -> Result<()> {
        self.operate_job(name, op, None)
    }

    /// Acts on a previously observed job only if its definition still matches.
    pub fn operate_reviewed(&self, name: &str, revision: JobRevision, op: Operation) -> Result<()> {
        self.operate_job(name, op, Some(revision))
    }

    fn operate_job(&self, name: &str, op: Operation, reviewed: Option<JobRevision>) -> Result<()> {
        let name = Name::parse(name)?;
        if reviewed.is_none() {
            // Refuse a missing definition before creating a registry or lock.
            required(&self.registry, &name)?;
        }
        let _lock = self.registry.lock()?;
        let record = if let Some(revision) = reviewed {
            self.registry
                .read(&name)?
                .filter(|record| record.revision() == revision)
                .ok_or_else(|| {
                    Error::message("Job definition changed; reopen Actions to review it")
                })?
        } else {
            required(&self.registry, &name)?
        };
        let label = self.registry.label(&name);
        let dir = self.registry.dir(&name);
        let service = service(
            &self.registry,
            &name,
            &label,
            &dir,
            &record.definition.oracle,
        );
        let state = native::state(&service)?;
        ensure_owned(&state)?;
        match op {
            Operation::Start => native::start(&service),
            Operation::Stop => native::stop(&service),
            Operation::Restart => {
                native::stop(&service)?;
                native::start(&service)
            }
            Operation::Enable => native::enable(&service),
            Operation::Disable => native::disable(&service),
            Operation::Remove => {
                native::unregister(&service)?;
                self.registry.remove(&name, &record).map_err(|error| {
                    Error::message(format!(
                        "Unregistered {label}; definition retained at {}: {error}",
                        dir.display()
                    ))
                })
            }
        }
    }

    /// Builds the native log command for one exact owned job.
    pub fn logs(&self, name: &str, lines: u16, follow: bool) -> Result<Command> {
        let name = Name::parse(name)?;
        let record = required(&self.registry, &name)?;
        let label = self.registry.label(&name);
        let dir = self.registry.dir(&name);
        let service = service(
            &self.registry,
            &name,
            &label,
            &dir,
            &record.definition.oracle,
        );
        native::logs(&service, lines, follow)
    }

    /// Runs the frozen launch inside the already supervised service process.
    /// No upstream lookup, package installation or weight download is allowed here.
    pub fn run(&self, name: &str, cancel: &Cancellation) -> Result<ExitStatus> {
        let name = Name::parse(name)?;
        let record = required(&self.registry, &name)?;
        let build = || {
            let definition = record.definition;
            let launch = definition.request.validate()?;
            cancel.check()?;
            definition
                .engine
                .command(&launch, self.registry.home(), cancel)
        };
        #[cfg(target_os = "macos")]
        {
            log::run(&self.registry.dir(&name), build, cancel)
        }
        #[cfg(target_os = "linux")]
        {
            let mut command = build()?;
            cancel.check()?;
            Err(command.exec().into())
        }
    }

    fn status_of(&self, name: &Name, record: &Record) -> Result<Status> {
        let label = self.registry.label(name);
        let dir = self.registry.dir(name);
        let definition = &record.definition;
        let manager = native::state(&service(
            &self.registry,
            name,
            &label,
            &dir,
            &definition.oracle,
        ))?;
        Ok(Status {
            name: name.as_str().into(),
            label,
            model: definition.request.model.clone(),
            engine: definition.engine.engine().to_string(),
            version: definition.engine.version().into(),
            executable: definition.engine.path().to_owned(),
            endpoint: definition.endpoint.clone(),
            manager,
            health: Health::Unchecked,
        })
    }
}

impl Draft<'_> {
    /// The validated launch, with secrets omitted from its preview.
    pub fn launch(&self) -> &Launch {
        &self.launch
    }

    /// The selected executable or install source and destination.
    pub fn resolution(&self) -> &str {
        &self.resolution
    }

    /// The private definition file shown before approval.
    pub fn definition_path(&self) -> PathBuf {
        self.registry.dir(&self.name).join("job.json")
    }

    /// The native service definition file shown before approval.
    pub fn service_path(&self) -> Result<PathBuf> {
        let label = self.registry.label(&self.name);
        let dir = self.registry.dir(&self.name);
        native::location(&service(
            self.registry,
            &self.name,
            &label,
            &dir,
            &self.oracle,
        ))
    }

    /// Stores the approved definition and registers it without launching it.
    pub fn apply(mut self, cancel: &Cancellation) -> Result<()> {
        cancel.check()?;
        let _lock = self.registry.lock()?;
        self.registry.recheck(&self.name, self.previous.as_ref())?;
        let label = self.registry.label(&self.name);
        let dir = self.registry.dir(&self.name);
        let svc = service(self.registry, &self.name, &label, &dir, &self.oracle);
        let ensure_stopped = || {
            #[cfg(target_os = "macos")]
            if self.previous.is_none() {
                return native::ensure_vacant(&svc);
            }
            let state = native::state(&svc)?;
            ensure_owned(&state)?;
            if self.previous.is_some() && state.autostart.is_none() {
                return Err(Error::message(
                    "The native job definition is missing; remove and recreate the job",
                ));
            }
            if self.previous.is_none() && state.autostart.is_some() {
                return Err(Error::message("The native job label is already registered"));
            }
            if !matches!(state.phase, Phase::Stopped | Phase::Failed) || state.pid.is_some() {
                return Err(Error::message(
                    "Stop the job before changing its definition",
                ));
            }
            Ok(())
        };
        ensure_stopped()?;
        let engine = if self.reuse {
            let engine = self
                .previous
                .as_ref()
                .expect("reusing an existing engine")
                .definition
                .engine
                .clone();
            // Revalidate without launching or retaining key input for an update.
            engine.check(&self.launch, self.registry.home(), cancel)?;
            engine
        } else {
            Frozen::provision(&self.launch, self.registry.home(), self.install, cancel)?
        };
        ensure_stopped()?;
        cancel.check()?;
        self.request.engine = Some(self.launch.engine());
        let definition = Definition {
            oracle: self.oracle.clone(),
            request: self.request,
            engine,
            endpoint: self.launch.endpoint().to_owned(),
        };
        self.registry
            .save(&self.name, self.previous.as_ref(), &definition)?;
        if self.previous.is_none() {
            let register = || {
                #[cfg(target_os = "macos")]
                log::initialize(&dir)?;
                cancel.check()?;
                native::register(&svc)
            };
            if let Err(mut error) = register() {
                error.message = format!(
                    "{error}; job definition retained at {}. Check status, then remove and recreate the job if needed",
                    dir.join("job.json").display()
                );
                return Err(error);
            }
        }
        Ok(())
    }
}

fn service<'a>(
    registry: &'a Registry,
    name: &'a Name,
    label: &'a str,
    _dir: &'a Path,
    oracle: &'a Path,
) -> Service<'a> {
    Service {
        label,
        oracle,
        home: registry.home(),
        name: name.as_str(),
        #[cfg(target_os = "macos")]
        dir: _dir,
    }
}

fn required(registry: &Registry, name: &Name) -> Result<Record> {
    registry
        .read(name)?
        .ok_or_else(|| Error::message(format!("No serving job named {}", name.as_str())))
}

fn ensure_owned(state: &State) -> Result<()> {
    if matches!(
        state.phase,
        Phase::Drifted | Phase::Unavailable | Phase::Unknown
    ) {
        return Err(Error::message(format!(
            "Cannot manage job: {}{}",
            state.phase,
            state
                .detail
                .as_ref()
                .map_or(String::new(), |detail| format!(": {detail}"))
        )));
    }
    Ok(())
}

fn probe_health(request: &Request, ca_cert: Option<&Path>) -> Result<Health> {
    // Derive it from typed bind settings, not an arbitrary saved origin string.
    let scheme = if request.llama.lan
        && request.engine == Some(Engine::LlamaCpp)
        && private_wifi(request.host)
    {
        "https"
    } else if !request.llama.lan && request.host == Ipv4Addr::LOCALHOST {
        "http"
    } else {
        return Err(Error::message(
            "Invalid saved bind address; refusing HTTP probe",
        ));
    };
    if request.port == 0 {
        return Err(Error::message("Invalid saved port"));
    }
    probe_backend(
        &format!("{scheme}://{}:{}/health", request.host, request.port),
        ca_cert,
    )
}

fn probe_backend(url: &str, ca_cert: Option<&Path>) -> Result<Health> {
    let curl = find_on_path("curl")
        .ok_or_else(|| Error::message("curl was not found on an absolute PATH entry"))?;
    Ok(
        match crate::curl::health_status(&mut clean_command(&curl), url, ca_cert) {
            Some(200..=299) => Health::Ready,
            Some(_) => Health::NotReady,
            None => Health::Unreachable,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_probes_only_running_loopback_backends() {
        let mut request = Request {
            model: "/models/lab.gguf".into(),
            engine: Some(Engine::LlamaCpp),
            host: Ipv4Addr::LOCALHOST,
            port: 8080,
            alias: "lab".into(),
            max_tokens: None,
            llama: super::super::Llama {
                tailscale_url: Some("https://lab.example.ts.net".into()),
                ..Default::default()
            },
            mlx: Default::default(),
        };
        assert!(LocalProbe::for_job(&request, Phase::Stopped).is_none());
        assert_eq!(
            LocalProbe::for_job(&request, Phase::Running).unwrap().0,
            8080
        );

        request.host = Ipv4Addr::new(192, 168, 10, 5);
        request.llama.lan = true;
        assert!(LocalProbe::for_job(&request, Phase::Running).is_none());
        request.llama.lan = false;
        assert!(LocalProbe::for_job(&request, Phase::Running).is_none());
    }
}
