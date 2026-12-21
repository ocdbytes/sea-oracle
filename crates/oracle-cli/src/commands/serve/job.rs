//! Manage local inference through the user's native service manager.

use std::io::{self, IsTerminal};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;

use oracle_core::serve::jobs::{Draft, Jobs, Operation, Phase, Status};

use super::{LaunchArgs, line, word};
use crate::commands::Result;
use crate::style::{Style, paint};
use crate::{paths, terminal};

#[derive(Debug, clap::Args)]
pub(super) struct Args {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Debug, clap::Subcommand)]
enum Action {
    /// Review and record a job without starting it
    Create(Box<Create>),
    /// Show the recorded jobs and their current OS state
    List {
        /// Output JSON rather than terminal text.
        #[arg(long)]
        json: bool,
    },
    /// Open the interactive dashboard for serving jobs
    Ui,
    /// Show the OS state and optionally check HTTP readiness
    Status(StatusArgs),
    /// Start the job without changing its login policy
    Start(Named),
    /// Stop the job without changing its login policy
    Stop(Named),
    /// Stop and start the same job and engine release
    Restart(Named),
    /// Read the job's output without starting or stopping it
    Logs(LogArgs),
    /// Start the job at future logins, but not now
    Enable(Named),
    /// Disable future login startup without stopping the current process
    Disable(Named),
    /// Stop and unregister a job; keep its model, engine, and any private logs
    Remove(Named),
    /// Review changes to a stopped job
    Update(Box<Update>),
    #[command(name = "_run", hide = true)]
    Run(Run),
}

#[derive(Debug, clap::Args)]
struct Named {
    /// Job name from `serve job create`.
    name: String,
}

#[derive(Debug, clap::Args)]
struct Create {
    #[command(flatten)]
    job: Named,
    /// Local model file or directory.
    model: PathBuf,
    #[command(flatten)]
    launch: LaunchArgs,
}

#[derive(Debug, clap::Args)]
struct Update {
    #[command(flatten)]
    job: Named,
    /// Replace the model path; omit to keep it.
    model: Option<PathBuf>,
    /// Reset omitted launch settings to defaults instead of keeping them.
    #[arg(long)]
    reset_options: bool,
    #[command(flatten)]
    launch: LaunchArgs,
}

#[derive(Debug, clap::Args)]
struct StatusArgs {
    #[command(flatten)]
    job: Named,
    /// Output JSON rather than terminal text.
    #[arg(long)]
    json: bool,
    /// Check the running backend's /health route with a short timeout.
    #[arg(long)]
    health: bool,
    /// Public CA PEM for a Wi-Fi HTTPS health check.
    #[arg(long, requires = "health", value_name = "PATH")]
    ca_cert: Option<PathBuf>,
}

#[derive(Debug, clap::Args)]
struct LogArgs {
    #[command(flatten)]
    job: Named,
    /// Number of recent lines to show.
    #[arg(long, default_value_t = 50, value_parser = clap::value_parser!(u16).range(1..=10000))]
    lines: u16,
    /// Follow output until interrupted; the job keeps running.
    #[arg(long)]
    follow: bool,
}

#[derive(Debug, clap::Args)]
struct Run {
    #[arg(long)]
    home: PathBuf,
    name: String,
}

pub(super) fn run(args: &Args) -> Result<()> {
    let action = args.action.as_ref().unwrap_or(&Action::Ui);
    if let Action::Run(run) = action {
        let cancel = crate::serve_cancellation()?;
        let status = Jobs::open(&run.home)?.run(&run.name, &cancel)?;
        std::process::exit(
            status
                .code()
                .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)),
        );
    }
    let home =
        paths::oracle_home().ok_or("Set SEA_ORACLE_HOME or HOME before managing serving jobs")?;
    let jobs = Jobs::open(&home)?;
    match action {
        Action::Ui if crate::interactive() => {
            crate::restore_terminal_at_the_end();
            match oracle_tui::serve::run(jobs) {
                Ok(oracle_tui::serve::Exit::Quit) => {}
                Ok(oracle_tui::serve::Exit::Interrupted) => {
                    return Err(terminal::Interrupted.into());
                }
                Err(error) => {
                    if let Some(io) = error.downcast_ref::<io::Error>()
                        && io.kind() == io::ErrorKind::BrokenPipe
                    {
                        crate::stdout_failed(io);
                    }
                    return Err(error);
                }
            }
        }
        Action::Create(args) => {
            let draft = jobs.review(&args.job.name, false, args.launch.install(), false, |_| {
                args.launch.request(Some(&args.model), None)
            })?;
            apply(draft, &args.job.name, args.launch.dry_run)?;
        }
        Action::Update(args) => {
            let draft = jobs.review(
                &args.job.name,
                true,
                args.launch.install(),
                args.launch.llama.engine_bin.is_some(),
                |previous| {
                    let model = args
                        .model
                        .as_deref()
                        .or_else(|| previous.map(|request| request.model.as_path()));
                    args.launch
                        .request(model, previous.filter(|_| !args.reset_options))
                },
            )?;
            apply(draft, &args.job.name, args.launch.dry_run)?;
        }
        Action::List { .. } | Action::Ui => {
            let list = jobs.list()?;
            if matches!(action, Action::List { json: true }) {
                outln!("{}", paint(Style::PLAIN, serde_json::to_string(&list)?));
            } else if list.is_empty() {
                outln!("{}", paint(Style::DIM, "No serving jobs defined."));
            } else {
                for status in &list {
                    summary(status);
                }
            }
        }
        Action::Status(args) => {
            let ca = args.ca_cert.as_deref().map(paths::expand_os).transpose()?;
            let status = jobs.status(&args.job.name, args.health, ca.as_deref())?;
            if args.json {
                outln!("{}", paint(Style::PLAIN, serde_json::to_string(&status)?));
            } else {
                summary(&status);
                line("Service", &status.label);
                line("Executable", status.executable.display());
                if let Some(pid) = status.manager.pid {
                    line("Manager PID", pid);
                }
                if let Some(exit) = status.manager.last_exit {
                    line("Last exit", exit);
                }
                line("HTTP health", status.health);
                if let Some(detail) = status.manager.detail {
                    line("Manager detail", detail);
                }
            }
        }
        Action::Start(job) => operate(&jobs, job, Operation::Start, "Start requested")?,
        Action::Stop(job) => operate(&jobs, job, Operation::Stop, "Stopped")?,
        Action::Restart(job) => operate(&jobs, job, Operation::Restart, "Restart requested")?,
        Action::Enable(job) => operate(&jobs, job, Operation::Enable, "Login startup enabled")?,
        Action::Disable(job) => operate(&jobs, job, Operation::Disable, "Login startup disabled")?,
        Action::Remove(job) => {
            let status = jobs.status(&job.name, false, None)?;
            summary(&status);
            line("Unregister", &status.label);
            if approved("Remove this job? Its model, engine and retained logs will stay.")? {
                operate(&jobs, job, Operation::Remove, "Removed")?;
            }
        }
        Action::Logs(args) => {
            let error = jobs.logs(&args.job.name, args.lines, args.follow)?.exec();
            return Err(error.into());
        }
        Action::Run(_) => unreachable!("job launch already dispatched"),
    }
    Ok(())
}

fn approved(question: &str) -> Result<bool> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Err("Approving a job change requires a terminal on stdin and stdout".into());
    }
    let yes = terminal::confirm(question, false)?;
    if !yes {
        outln!("{}", paint(Style::DIM, "No job changes made."));
    }
    Ok(yes)
}

fn apply(draft: Draft<'_>, name: &str, dry_run: bool) -> Result<()> {
    let launch = draft.launch();
    outln!(
        "{}",
        paint(
            Style::BOLD,
            if dry_run {
                "Serving job (dry run)"
            } else {
                "Review serving job"
            }
        )
    );
    line("Name", name);
    line("Model", launch.model().display());
    line("Endpoint", launch.endpoint());
    line("Engine", launch.engine());
    line("Release", draft.resolution());
    line("Definition", draft.definition_path().display());
    line("OS service", draft.service_path()?.display());
    line(
        "Arguments",
        launch
            .reviewed_args()
            .map(word)
            .collect::<Vec<_>>()
            .join(" "),
    );
    outln!(
        "{}",
        paint(
            Style::DIM,
            "Saving this definition does not start the server or change login policy."
        )
    );
    if !dry_run && approved("Save this serving job?")? {
        let cancel = crate::serve_cancellation()?;
        draft.apply(&cancel)?;
        line("Saved", name);
    }
    Ok(())
}

fn operate(jobs: &Jobs, job: &Named, op: Operation, label: &str) -> Result<()> {
    jobs.operate(&job.name, op)?;
    line(label, &job.name);
    Ok(())
}

fn summary(status: &Status) {
    let style = match status.manager.phase {
        Phase::Running => Style::GREEN,
        Phase::Stopped => Style::DIM,
        Phase::Failed | Phase::Drifted => Style::RED,
        _ => Style::YELLOW,
    };
    let login = match status.manager.autostart {
        Some(true) => "enabled",
        Some(false) => "disabled",
        None => "unknown",
    };
    outln!(
        "{}  {}  {}",
        paint(Style::BOLD, &status.name),
        paint(style, status.manager.phase),
        paint(Style::DIM, format_args!("login startup: {login}"))
    );
    line("Model", status.model.display());
    line("Endpoint", &status.endpoint);
    line(
        "Release",
        format_args!("{} {}", status.engine, status.version),
    );
}
