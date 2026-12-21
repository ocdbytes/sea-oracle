//! Review and apply settings on the machine that will run the clients.

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use oracle_core::serve::setup::{self, Action, Auth, Client, Plan, Request, Transport};

use super::{EngineArg, positive};
use crate::commands::{Result, shell_word};
use crate::style::{Style, paint};
use crate::{paths, terminal};

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum TransportArg {
    Loopback,
    Wifi,
    Tailscale,
}

impl From<TransportArg> for Transport {
    fn from(transport: TransportArg) -> Self {
        match transport {
            TransportArg::Loopback => Self::Loopback,
            TransportArg::Wifi => Self::Wifi,
            TransportArg::Tailscale => Self::Tailscale,
        }
    }
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum ClientArg {
    ClaudeCode,
    Pi,
    Omp,
}

impl From<ClientArg> for Client {
    fn from(client: ClientArg) -> Self {
        match client {
            ClientArg::ClaudeCode => Self::ClaudeCode,
            ClientArg::Pi => Self::Pi,
            ClientArg::Omp => Self::Omp,
        }
    }
}

#[derive(Debug, clap::Args)]
pub(super) struct SetupArgs {
    /// How this machine reaches the running server.
    #[arg(long, value_enum)]
    transport: TransportArg,
    /// Server origin, without /v1 or another path.
    #[arg(long, value_name = "URL")]
    url: String,
    /// Client to configure locally; repeat to select more than one.
    #[arg(long, value_enum, required = true)]
    client: Vec<ClientArg>,
    /// Engine already running on the host.
    #[arg(long, value_enum, default_value = "llama-cpp")]
    engine: EngineArg,
    /// Model alias served by the host.
    #[arg(long, value_name = "ID")]
    alias: String,
    /// Usable context tokens per server slot, not total across parallel slots.
    #[arg(long, value_parser = positive, value_name = "N")]
    context_window: u32,
    /// Maximum tokens the client requests for output.
    #[arg(long, value_parser = positive, default_value = "1024", value_name = "N")]
    max_output_tokens: u32,
    /// ID of this local provider or Claude Code settings file.
    #[arg(long, default_value = "sea-oracle", value_name = "ID")]
    provider_id: String,
    /// Name only, never the value, of the API key environment variable.
    #[arg(long, conflicts_with = "unauthenticated", value_name = "NAME")]
    token_env: Option<String>,
    /// Use Pi or OMP against an explicitly keyless loopback server.
    #[arg(long)]
    unauthenticated: bool,
    /// Public CA PEM for Wi-Fi; used only in the suggested launch commands.
    #[arg(long, value_name = "PATH")]
    ca_cert: Option<PathBuf>,
    /// Select an existing OMP profile for this setup.
    #[arg(long, value_name = "NAME")]
    omp_profile: Option<String>,
    /// Review proposed changes without prompting, writing files or making requests.
    #[arg(long)]
    dry_run: bool,
}

pub(super) fn run(args: &SetupArgs) -> Result<()> {
    let plan = setup::plan(
        Request {
            transport: args.transport.into(),
            url: args.url.clone(),
            clients: args.client.iter().copied().map(Client::from).collect(),
            engine: args.engine.into(),
            alias: args.alias.clone(),
            context_window: args.context_window,
            max_output_tokens: args.max_output_tokens,
            auth: if args.unauthenticated {
                Auth::Unauthenticated
            } else {
                Auth::TokenEnv(
                    args.token_env
                        .clone()
                        .unwrap_or_else(|| "SEA_ORACLE_LOCAL_API_KEY".into()),
                )
            },
            provider_id: args.provider_id.clone(),
            ca_cert: args.ca_cert.clone(),
            omp_profile: args.omp_profile.clone(),
        },
        paths::expand_os,
    )?;
    let has_changes = plan.has_changes();
    review(&plan);
    if !has_changes {
        outln!("{}", paint(Style::DIM, "No file changes needed."));
    }
    if args.dry_run {
        guidance(&plan, true);
        return Ok(());
    }
    if !has_changes {
        return Ok(());
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("Applying harness settings requires a terminal on stdin and stdout; use --dry-run to preview".into());
    }
    if !terminal::confirm("Apply these file changes?", false)? {
        outln!("{}", paint(Style::DIM, "No files changed."));
        return Ok(());
    }
    let home = paths::oracle_home()
        .ok_or("Set SEA_ORACLE_HOME or HOME before applying harness settings")?;
    let cancellation = crate::serve_cancellation()?;
    plan.apply(&home, &cancellation)?;
    for candidate in plan.candidates() {
        if candidate.action() != Action::AlreadyConfigured {
            outln!(
                "{}: {}",
                paint(Style::GREEN, "Applied"),
                paint(Style::BOLD, candidate.path().display())
            );
        }
    }
    guidance(&plan, false);
    Ok(())
}

fn review(plan: &Plan) {
    let request = plan.request();
    outln!("{}", paint(Style::BOLD, "Review harness changes"));
    for candidate in plan.candidates() {
        let client = candidate.client();
        outln!(
            "\n{} — {}",
            paint(Style::BOLD, client),
            paint(Style::DIM, candidate.action())
        );
        detail("Path", candidate.path().display());
        detail(
            "Endpoint",
            format_args!(
                "{}{}",
                plan.origin(),
                if client == Client::ClaudeCode {
                    ""
                } else {
                    "/v1"
                }
            ),
        );
        detail("Model", &request.alias);
        detail(
            "Tokens",
            format_args!(
                "{} usable context per slot; {} maximum output",
                request.context_window, request.max_output_tokens
            ),
        );
        if client == Client::Omp {
            detail("Profile", plan.omp_profile());
        }
        match &request.auth {
            Auth::TokenEnv(name) => detail(
                "API key environment variable",
                format_args!("{name} (value not read)"),
            ),
            Auth::Unauthenticated => detail("Authentication", "none (loopback only)"),
        }
        if let Some(ca) = &request.ca_cert {
            detail("Process-only CA", ca.display());
        }
        if client == Client::ClaudeCode {
            outln!("  {}", paint(Style::DIM, "Session settings:"));
        } else {
            outln!(
                "  {}",
                paint(
                    Style::DIM,
                    format_args!("providers.{}:", request.provider_id)
                )
            );
        }
        for line in format!("{:#}", candidate.generated()).lines() {
            outln!("    {}", paint(Style::BOLD, line));
        }
    }
    outln!(
        "\n{}",
        paint(Style::DIM, "No network or system settings will be changed.")
    );
}

fn detail(label: &str, value: impl std::fmt::Display) {
    outln!(
        "  {}: {}",
        paint(Style::DIM, label),
        paint(Style::BOLD, value)
    );
}

fn guidance(plan: &Plan, proposed: bool) {
    let request = plan.request();
    outln!(
        "\n{}",
        paint(
            Style::BOLD,
            if proposed {
                "Proposed client launch commands"
            } else {
                "Client launch commands"
            }
        )
    );
    for candidate in plan.candidates() {
        let client = candidate.client();
        let alias = shell_word(&request.alias);
        let command = match client {
            Client::ClaudeCode => format!(
                "claude --settings {} --model {alias}",
                path_word(candidate.path())
            ),
            Client::Pi => format!("pi --provider {} --model {alias}", request.provider_id),
            Client::Omp => format!(
                "omp --offline --profile {} --model {}/{alias}",
                plan.omp_profile(),
                request.provider_id
            ),
        };
        let command = scoped_launch(command, client, &request.auth, request.ca_cert.as_deref());
        detail(&client.to_string(), command);
        let guidance = match client {
            Client::ClaudeCode => {
                "Prompts and project content go to the configured endpoint; tools run on the client. Not all Claude Code workflows are guaranteed."
            }
            Client::Pi => {
                "Use the same Pi agent directory and reopen the model picker if it was open."
            }
            Client::Omp => {
                "Use the same OMP configuration directories. --offline keeps ancillary model calls on the provider; it is not a network firewall."
            }
        };
        outln!("    {}", paint(Style::DIM, guidance));
    }
    let ca = request
        .ca_cert
        .as_deref()
        .map_or_else(String::new, |path| format!(" --cacert {}", path_word(path)));
    let health = shell_word(&format!("{}/health", plan.origin()));
    outln!(
        "\n{} {}",
        paint(Style::DIM, "Health check (run separately):"),
        paint(Style::BOLD, format_args!("curl --fail{ca} {health}"))
    );
    outln!(
        "{}",
        paint(
            Style::DIM,
            "This checks reachability, not inference authentication or model/tool compatibility."
        )
    );
}

fn scoped_launch(command: String, client: Client, auth: &Auth, ca_cert: Option<&Path>) -> String {
    let mut scoped = String::new();
    if let Auth::TokenEnv(name) = auth {
        scoped.push_str(&format!(
            "set +x; : \"${{{name}:?Set {name} to the server API key}}\"; "
        ));
        if client == Client::ClaudeCode {
            // Copy the token before unsetting an Anthropic override that could itself name it.
            scoped.push_str(&format!(
                "export ANTHROPIC_AUTH_TOKEN=\"${{{name}}}\" || exit; unset ANTHROPIC_API_KEY ANTHROPIC_MODEL || exit; "
            ));
        }
    }
    if let Some(ca) = ca_cert {
        scoped.push_str(&format!(
            "export NODE_EXTRA_CA_CERTS={} || exit; ",
            path_word(ca)
        ));
    }
    if scoped.is_empty() {
        command
    } else {
        format!("({scoped}exec {command})")
    }
}

fn path_word(path: &Path) -> String {
    shell_word(
        path.to_str()
            .expect("setup validates printable UTF-8 paths"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traced_claude_wrapper_hands_off_the_token_without_logging_it() {
        let token = "synthetic-tracing-test-token";
        let command = scoped_launch(
            "/bin/sh -c 'test \"$ANTHROPIC_AUTH_TOKEN\" = \"$EXPECTED\" && test -z \"${ANTHROPIC_API_KEY:-}\"'".into(),
            Client::ClaudeCode,
            &Auth::TokenEnv("ANTHROPIC_API_KEY".into()),
            None,
        );
        let result = std::process::Command::new("/bin/sh")
            .env_clear()
            .env("ANTHROPIC_API_KEY", token)
            .env("EXPECTED", token)
            .args(["-xc", &command])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!String::from_utf8_lossy(&result.stderr).contains(token));
        assert!(!String::from_utf8_lossy(&result.stdout).contains(token));
    }
}
