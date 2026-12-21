//! Plan and apply opt-in configuration for local model clients.

mod config;
mod publish;
#[cfg(test)]
mod tests;

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};
use url::{Host, Url};

use super::{Cancellation, Engine, Error, Result, clean_path, private_wifi, valid_alias};
use publish::{Snapshot, exists, resolve_destination};

/// How the client reaches the model server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transport {
    /// HTTP on the same machine.
    Loopback,
    /// Direct HTTPS using a private address and a supplied CA.
    Wifi,
    /// HTTPS on an existing tailnet.
    Tailscale,
}

/// A supported client whose settings can be reviewed and applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    /// Claude Code, using an independent session settings file.
    ClaudeCode,
    /// Pi, using models.json.
    Pi,
    /// OMP, using models.yml or models.yaml.
    Omp,
}

impl fmt::Display for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ClaudeCode => "Claude Code",
            Self::Pi => "Pi",
            Self::Omp => "OMP",
        })
    }
}

/// Inputs to a setup review, before validation.
#[derive(Debug)]
pub struct Request {
    /// Network recipe selected by the operator.
    pub transport: Transport,
    /// Origin (not an API subpath) given by the operator.
    pub url: String,
    /// Clients to configure, in review order.
    pub clients: Vec<Client>,
    /// Engine running the API.
    pub engine: Engine,
    /// Identifier of the served model.
    pub alias: String,
    /// Usable tokens per server slot.
    pub context_window: u32,
    /// Maximum generated tokens.
    pub max_output_tokens: u32,
    /// Authentication method; environment variable values are never read.
    pub auth: Auth,
    /// Identifier for an independent local provider or Claude settings file.
    pub provider_id: String,
    /// Public CA certificate bundle for direct HTTPS.
    pub ca_cert: Option<PathBuf>,
    /// Explicit profile selection for OMP.
    pub omp_profile: Option<String>,
}

/// Authentication to guide the client to use at runtime.
#[derive(Debug)]
pub enum Auth {
    /// Bearer token held by the operator in the named environment variable.
    TokenEnv(String),
    /// Explicitly unauthenticated loopback endpoint.
    Unauthenticated,
}

/// The requested operation on an individual settings file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// No settings file existed.
    Create,
    /// Add one provider to an existing settings file.
    AddProvider,
    /// The requested settings were already present.
    AlreadyConfigured,
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Create => "create",
            Self::AddProvider => "add provider",
            Self::AlreadyConfigured => "already configured",
        })
    }
}

/// One change to display, with the destination and only newly generated settings.
pub struct Candidate {
    client: Client,
    directory: PathBuf,
    path: PathBuf,
    original: Option<Snapshot>,
    target: Option<Vec<u8>>,
    generated: Value,
}

impl fmt::Debug for Candidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Candidate")
            .field("client", &self.client)
            .field("path", &self.path)
            .field("action", &self.action())
            .finish_non_exhaustive()
    }
}

impl Candidate {
    /// The client whose settings are being edited.
    pub fn client(&self) -> Client {
        self.client
    }

    /// The resolved destination shown to the operator.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The settings this setup owns, with no values copied from the existing file.
    pub fn generated(&self) -> &Value {
        &self.generated
    }

    /// What applying this candidate would do.
    pub fn action(&self) -> Action {
        if self.target.is_none() {
            Action::AlreadyConfigured
        } else if self.original.is_none() {
            Action::Create
        } else {
            Action::AddProvider
        }
    }

    fn read(client: Client, directory: PathBuf, request: &Request, origin: &str) -> Result<Self> {
        let path = destination(client, &directory, &request.provider_id)?;
        let original = Snapshot::read(&path)?;
        let text = original.as_ref().map_or("", Snapshot::text);
        let generated = settings(client, request, origin);
        let fail =
            |reason| Error::message(format!("{client} settings at {}: {reason}", path.display()));
        let target = match client {
            Client::ClaudeCode => config::claude(text, original.is_some(), &generated),
            Client::Pi => config::pi(text, original.is_some(), &request.provider_id, &generated),
            Client::Omp => config::omp(text, &request.provider_id, &generated),
        }
        .map_err(fail)?
        .map(String::into_bytes);
        Ok(Self {
            client,
            directory,
            path,
            original,
            target,
            generated,
        })
    }
}

/// An in-memory review. No directories, lock or settings files have been written.
#[derive(Debug)]
pub struct Plan {
    request: Request,
    origin: String,
    profile: Option<String>,
    candidates: Vec<Candidate>,
}

impl Plan {
    /// The normalized HTTP(S) origin, without an API path.
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// The validated setup inputs, including the resolved absolute CA path if supplied.
    pub fn request(&self) -> &Request {
        &self.request
    }

    /// The normalized profile used by OMP (`default` for the main profile).
    pub fn omp_profile(&self) -> &str {
        self.profile.as_deref().unwrap_or("default")
    }

    /// Settings files in review order.
    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    /// Whether any settings file needs to be written.
    pub fn has_changes(&self) -> bool {
        self.candidates
            .iter()
            .any(|candidate| candidate.target.is_some())
    }

    /// Apply only these reviewed changes, after acquiring the setup lock and rechecking the files.
    ///
    /// # Errors
    /// Refuses stale reviews and failed staging or publishing operations. On interruption or
    /// a publish error, attempts to restore published files and reports any restore conflicts.
    pub fn apply(&self, oracle_home: &Path, cancel: &Cancellation) -> Result<()> {
        if self.has_changes() {
            publish::apply(self, oracle_home, cancel)?;
        }
        Ok(())
    }
}

/// Validate settings and read configuration to prepare a review, without writing or networking.
/// `expand` resolves user-supplied paths to absolute paths using the application's path rules.
///
/// # Errors
/// Returns an actionable validation or file error if any selected client cannot be configured.
pub fn plan(request: Request, expand: impl Fn(&Path) -> io::Result<PathBuf>) -> Result<Plan> {
    plan_with(request, &expand, &|key| std::env::var_os(key))
}

fn plan_with(
    mut request: Request,
    expand: &impl Fn(&Path) -> io::Result<PathBuf>,
    env: &impl Fn(&str) -> Option<OsString>,
) -> Result<Plan> {
    let (origin, profile) = validate(&mut request, expand, env)?;
    let mut candidates: Vec<Candidate> = Vec::new();
    for &client in &request.clients {
        if candidates
            .iter()
            .any(|candidate| candidate.client == client)
        {
            continue;
        }
        let directory = client_directory(client, profile.as_deref(), env, expand)?;
        let candidate = Candidate::read(client, directory, &request, &origin)?;
        if candidates.iter().any(|other| {
            other.path == candidate.path
                || other
                    .original
                    .as_ref()
                    .zip(candidate.original.as_ref())
                    .is_some_and(|(left, right)| left.same_file(right))
        }) {
            return Err(Error::message(format!(
                "Selected harnesses alias the same settings file: {}",
                candidate.path.display()
            )));
        }
        candidates.push(candidate);
    }
    Ok(Plan {
        request,
        origin,
        profile,
        candidates,
    })
}

fn validate(
    request: &mut Request,
    expand: &impl Fn(&Path) -> io::Result<PathBuf>,
    env: &impl Fn(&str) -> Option<OsString>,
) -> Result<(String, Option<String>)> {
    if request.clients.is_empty() {
        return Err(Error::message("Select at least one --client"));
    }
    let claude = request.clients.contains(&Client::ClaudeCode);
    if !valid_alias(&request.alias) {
        return Err(Error::message(
            "--alias must match [A-Za-z0-9][A-Za-z0-9._-]* and be at most 64 bytes",
        ));
    }
    if claude
        && [
            "default", "best", "fable", "sonnet", "opus", "haiku", "opusplan", "inherit",
        ]
        .iter()
        .any(|word| request.alias.eq_ignore_ascii_case(word))
    {
        return Err(Error::message(
            "--alias is a reserved Claude Code model selector; choose a different server alias",
        ));
    }
    let id = &request.provider_id;
    if id.len() > 64
        || !(id == "sea-oracle" || id.starts_with("sea-oracle-"))
        || !id
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(Error::message(
            "--provider-id must be sea-oracle or start with sea-oracle-, with at most 64 lowercase ASCII letters, digits and hyphens",
        ));
    }
    if request.context_window > i32::MAX as u32
        || request.max_output_tokens == 0
        || request.max_output_tokens >= request.context_window
    {
        return Err(Error::message(
            "--max-output-tokens must be positive and less than --context-window (the usable per-slot budget, at most i32::MAX)",
        ));
    }
    match &request.auth {
        Auth::TokenEnv(name) => {
            let mut bytes = name.bytes();
            if name.len() > 64
                || !bytes
                    .next()
                    .is_some_and(|b| b == b'_' || b.is_ascii_uppercase())
                || !bytes.all(|b| b == b'_' || b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Err(Error::message(
                    "--token-env must match [A-Z_][A-Z0-9_]{0,63}",
                ));
            }
            if name == "NODE_EXTRA_CA_CERTS"
                && request.transport == Transport::Wifi
                && request
                    .clients
                    .iter()
                    .any(|client| *client != Client::ClaudeCode)
            {
                return Err(Error::message(
                    "--token-env cannot be NODE_EXTRA_CA_CERTS for Wi-Fi Pi/OMP launches; that variable is needed for the CA",
                ));
            }
        }
        Auth::Unauthenticated if claude || request.transport != Transport::Loopback => {
            return Err(Error::message(
                "--unauthenticated is only supported with loopback and Pi or OMP",
            ));
        }
        Auth::Unauthenticated => {}
    }
    if request.engine == Engine::MlxLm
        && (claude
            || request.transport != Transport::Loopback
            || !matches!(request.auth, Auth::Unauthenticated))
    {
        return Err(Error::message(
            "--engine mlx-lm requires --transport loopback, --unauthenticated and only Pi or OMP clients",
        ));
    }
    let origin = origin(request.transport, &request.url)?;
    match (request.transport, &request.ca_cert) {
        (Transport::Wifi, Some(path)) => request.ca_cert = Some(ca_path(path, expand)?),
        (Transport::Wifi, None) => {
            return Err(Error::message(
                "--transport wifi requires --ca-cert pointing to a public CA certificate PEM",
            ));
        }
        (_, Some(_)) => {
            return Err(Error::message(
                "--ca-cert is only used with --transport wifi",
            ));
        }
        (_, None) => {}
    }
    let profile = if request.clients.contains(&Client::Omp) {
        let raw = request
            .omp_profile
            .as_ref()
            .map(OsString::from)
            .or_else(|| env("OMP_PROFILE"))
            .or_else(|| env("PI_PROFILE"));
        normalize_profile(raw.as_deref())?
    } else if request.omp_profile.is_some() {
        return Err(Error::message("--omp-profile requires --client omp"));
    } else {
        None
    };
    Ok((origin, profile))
}

fn origin(transport: Transport, raw: &str) -> Result<String> {
    validate_origin(transport, raw, "--url")
}

pub(super) fn tailscale_origin(raw: &str) -> Result<String> {
    validate_origin(Transport::Tailscale, raw, "--tailscale-url")
}

fn validate_origin(transport: Transport, raw: &str, option: &str) -> Result<String> {
    let invalid = || {
        Error::message(format!(
            "{option} must be an HTTP(S) origin with no user info, query, fragment or path (remove any /v1 suffix)"
        ))
    };
    if raw.chars().any(|c| c.is_control() || c.is_whitespace()) || raw.contains('\\') {
        return Err(invalid());
    }
    let (_, rest) = raw.split_once("://").ok_or_else(invalid)?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains(['@', '/', '?', '#']) {
        return Err(invalid());
    }
    let url = Url::parse(raw).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(invalid());
    }
    // URL serialization removes explicit default ports, which still count as explicit.
    let (host, port) = if let Some((host, port)) = authority.rsplit_once(':') {
        if !port.bytes().all(|c| c.is_ascii_digit())
            || !port.parse::<u16>().is_ok_and(|value| value != 0)
        {
            return Err(invalid());
        }
        (host, true)
    } else {
        (authority, false)
    };
    match (transport, url.scheme(), url.host()) {
        (Transport::Loopback, "http", Some(Host::Ipv4(ip)))
            if ip == std::net::Ipv4Addr::LOCALHOST && host == "127.0.0.1" && port => {},
        (Transport::Wifi, "https", Some(Host::Ipv4(ip)))
            if private_wifi(ip) && host == ip.to_string() => {},
        (Transport::Tailscale, "https", Some(Host::Domain(name)))
            if name.len() <= 253 && name.strip_suffix(".ts.net").is_some_and(|prefix| !prefix.is_empty())
                && name.split('.').all(|label| {
                    !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-')
                        && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                }) => {},
        _ => return Err(Error::message(match transport {
            Transport::Loopback => "--transport loopback requires --url http://127.0.0.1:PORT with an explicit nonzero port".into(),
            Transport::Wifi => "--transport wifi requires an HTTPS --url with a numeric private IPv4 address".into(),
            Transport::Tailscale => format!("{option} must be an HTTPS origin with a DNS name under .ts.net"),
        })),
    }
    Ok(url.origin().ascii_serialization())
}

pub(super) fn ca_path(
    path: &Path,
    expand: &impl Fn(&Path) -> io::Result<PathBuf>,
) -> Result<PathBuf> {
    let path = expand(path)?;
    check_path(&path)?;
    let invalid = || {
        Error::message(
            "--ca-cert must be a readable public certificate PEM (no private-key blocks)",
        )
    };
    if !fs::metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return Err(invalid());
    }
    let text = fs::read_to_string(&path).map_err(|_| invalid())?;
    let mut certificates = 0;
    let mut body = None;
    for line in text.lines().map(str::trim) {
        match line {
            "-----BEGIN CERTIFICATE-----" if body.is_none() => body = Some((0usize, 0usize)),
            "-----END CERTIFICATE-----"
                if body.is_some_and(|(len, pads)| len > pads && len % 4 == 0) =>
            {
                certificates += 1;
                body = None;
            }
            "" => {}
            _ => {
                let (len, pads) = body.as_mut().ok_or_else(invalid)?;
                for b in line.bytes() {
                    match b {
                        b'=' if *pads < 2 => *pads += 1,
                        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' if *pads == 0 => {}
                        _ => return Err(invalid()),
                    }
                    *len += 1;
                }
            }
        }
    }
    if body.is_some() || certificates == 0 {
        return Err(invalid());
    }
    Ok(path)
}

fn normalize_profile(raw: Option<&OsStr>) -> Result<Option<String>> {
    let invalid = || {
        Error::message(
            "Invalid OMP profile: use 1–64 lowercase ASCII letters, digits, dots, underscores or hyphens, with no final dot or reserved device name",
        )
    };
    let Some(raw) = raw else { return Ok(None) };
    let name = raw.to_str().ok_or_else(invalid)?.trim();
    if name.is_empty() || name == "default" {
        return Ok(None);
    }
    let base = name
        .split('.')
        .next()
        .expect("profiles have a first component");
    let reserved = ["con", "prn", "aux", "nul"].contains(&base)
        || base.len() == 4
            && (base.starts_with("com") || base.starts_with("lpt"))
            && base.as_bytes()[3].is_ascii_digit();
    let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    if name.len() > 64
        || !alnum(name.as_bytes()[0])
        || name.ends_with('.')
        || reserved
        || !name.bytes().all(|b| alnum(b) || b"._-".contains(&b))
    {
        return Err(invalid());
    }
    Ok(Some(name.to_owned()))
}

fn check_path(path: &Path) -> Result<()> {
    if !path.is_absolute() || !clean_path(path) || path.to_str().is_none() {
        return Err(Error::message(
            "Harness and CA paths must resolve to absolute UTF-8 paths with no control characters",
        ));
    }
    Ok(())
}

fn client_directory(
    client: Client,
    profile: Option<&str>,
    env: &impl Fn(&str) -> Option<OsString>,
    expand: &impl Fn(&Path) -> io::Result<PathBuf>,
) -> Result<PathBuf> {
    let nonempty = |name| env(name).filter(|value| !value.is_empty());
    let home = || -> Result<PathBuf> {
        let path = nonempty("HOME").map(PathBuf::from).ok_or_else(|| {
            Error::message(format!(
                "Set HOME or the {client} configuration directory before setup"
            ))
        })?;
        check_path(&path)?;
        Ok(path)
    };
    let directory = match client {
        Client::ClaudeCode => match nonempty("CLAUDE_CONFIG_DIR") {
            Some(path) => expand(Path::new(&path))?,
            None => home()?.join(".claude"),
        },
        Client::Pi => match nonempty("PI_CODING_AGENT_DIR") {
            Some(path) => expand(Path::new(&path))?,
            None => home()?.join(".pi/agent"),
        },
        Client::Omp => {
            let component = nonempty("PI_CONFIG_DIR").unwrap_or_else(|| ".omp".into());
            let config = Path::new(&component);
            if !matches!(config.components().next(), Some(Component::Normal(name)) if name == component)
                || !clean_path(config)
                || component.to_str().is_none()
            {
                return Err(Error::message(
                    "PI_CONFIG_DIR must name one directory component under HOME; fix it before running setup",
                ));
            }
            if profile.is_none()
                && let Some(agent_dir) = nonempty("PI_CODING_AGENT_DIR")
            {
                let agent = expand(Path::new(&agent_dir))?;
                check_path(&agent)?;
                let inherited_profile = |key| {
                    let value = env(key);
                    normalize_profile(value.as_deref()).ok().flatten()
                };
                let derived = inherited_profile("OMP_PROFILE")
                    .or_else(|| inherited_profile("PI_PROFILE"))
                    .zip(home().ok())
                    .is_some_and(|(name, home)| {
                        let inferred = home.join(config).join("profiles").join(name).join("agent");
                        lexical_path(&agent) == lexical_path(&inferred)
                    });
                if !derived {
                    return Ok(agent);
                }
            }
            let root = home()?.join(config);
            if let Some(profile) = profile {
                let profile = root.join("profiles").join(profile);
                if !fs::metadata(&profile).is_ok_and(|meta| meta.is_dir()) {
                    return Err(Error::message(format!(
                        "OMP profile directory {} must already exist; create the profile in OMP first",
                        profile.display()
                    )));
                }
                profile.join("agent")
            } else {
                root.join("agent")
            }
        }
    };
    check_path(&directory)?;
    Ok(directory)
}

fn lexical_path(path: &Path) -> PathBuf {
    // OMP compares path.resolve values without following symlinks.
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                result.pop();
            }
            Component::CurDir => {}
            _ => result.push(component),
        }
    }
    result
}

fn destination(client: Client, dir: &Path, id: &str) -> Result<PathBuf> {
    let name = match client {
        Client::ClaudeCode => return resolve_destination(dir, &format!("{id}.json")),
        Client::Pi => "models.json",
        Client::Omp => {
            if exists(&dir.join("models.yml"))? {
                "models.yml"
            } else if exists(&dir.join("models.yaml"))? {
                "models.yaml"
            } else if exists(&dir.join("models.json"))? {
                return Err(Error::message(
                    "OMP has only legacy models.json; let OMP migrate it before running setup",
                ));
            } else {
                "models.yml"
            }
        }
    };
    resolve_destination(dir, name)
}

fn settings(client: Client, request: &Request, origin: &str) -> Value {
    let Request {
        alias,
        context_window,
        max_output_tokens,
        auth,
        ..
    } = request;
    if client == Client::ClaudeCode {
        return json!({
            "model": alias,
            "env": {
                "ANTHROPIC_BASE_URL": origin,
                "ANTHROPIC_CUSTOM_MODEL_OPTION": alias,
                "ANTHROPIC_CUSTOM_MODEL_OPTION_NAME": "Sea Oracle local",
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
                "CLAUDE_CODE_MAX_CONTEXT_TOKENS": context_window.to_string(),
                "CLAUDE_CODE_MAX_OUTPUT_TOKENS": max_output_tokens.to_string(),
            },
        });
    }
    let mut provider = json!({
        "baseUrl": format!("{origin}/v1"),
        "api": "openai-completions",
        "models": [{
            "id": alias, "name": alias, "input": ["text"], "reasoning": false,
            "contextWindow": context_window, "maxTokens": max_output_tokens,
            "cost": {"input": 0, "output": 0, "cacheRead": 0, "cacheWrite": 0},
        }],
    });
    match (client, auth) {
        (Client::Pi, Auth::TokenEnv(name)) => {
            provider["apiKey"] = json!(format!("${name}"));
            provider["authHeader"] = json!(true);
        }
        (Client::Pi, Auth::Unauthenticated) => {
            provider["apiKey"] = json!("sea-oracle-local");
            provider["authHeader"] = json!(false);
        }
        (Client::Omp, Auth::TokenEnv(name)) => {
            provider["auth"] = json!("apiKey");
            provider["apiKey"] = json!(name);
            provider["authHeader"] = json!(true);
        }
        (Client::Omp, Auth::Unauthenticated) => provider["auth"] = json!("none"),
        (Client::ClaudeCode, _) => unreachable!("Claude Code settings are returned above"),
    }
    provider
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn default_omp_ignores_a_profile_derived_agent_dir_but_honors_a_custom_override() {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path();
        let inherited = home.join(".omp/profiles/work/agent");
        let prior = home.join(".omp/profiles/work/../work/agent");
        let custom = home.join("custom-agent");
        let default = home.join(".omp/agent");
        for (omp_profile, agent, expected) in [
            ("work", &inherited, &default),
            ("", &prior, &default),
            ("work", &custom, &custom),
        ] {
            let dir = client_directory(
                Client::Omp,
                None,
                &|name| match name {
                    "HOME" => Some(home.as_os_str().to_owned()),
                    "PI_CODING_AGENT_DIR" => Some(agent.as_os_str().to_owned()),
                    "OMP_PROFILE" => Some(omp_profile.into()),
                    "PI_PROFILE" => Some("work".into()),
                    _ => None,
                },
                &|path| std::path::absolute(path),
            )
            .unwrap();
            assert_eq!(&dir, expected);
        }
    }
}
