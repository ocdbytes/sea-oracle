//! Command-line interface of `sea-oracle`.
//!
//! `main` parses the command line with `clap` and turns the result of the
//! command into an exit code. The commands are in [`commands`], one file or
//! folder per command. The logic they call is in the `oracle-core` crate.

#![forbid(unsafe_code)]
#![warn(missing_debug_implementations, rust_2018_idioms, unreachable_pub)]

/// Prints a line to standard output.
///
/// Unlike `println!`, it does not panic when the output cannot be written.
/// It ends the program quietly when the reader of the output has gone away,
/// as in `sea-oracle analyse | head`.
macro_rules! outln {
    () => {
        outln!("")
    };
    ($($arg:tt)*) => {{
        let text = format!($($arg)*);
        // An open live screen shows the line, and prints it when it closes.
        if !$crate::live::log(&text) {
            use std::io::Write as _;
            if let Err(error) = writeln!(std::io::stdout(), "{text}") {
                $crate::stdout_failed(&error);
            }
        }
    }};
}

/// Prints text to standard output without ending the line, and shows it at
/// once, so that it is visible during a slow step that follows.
///
/// It fails in the same way as `outln!`.
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let mut stdout = std::io::stdout();
        if let Err(error) = write!(stdout, $($arg)*).and_then(|()| stdout.flush()) {
            $crate::stdout_failed(&error);
        }
    }};
}

mod commands;
mod paths;
mod progress;
mod terminal;

use oracle_tui::{format, live, style};

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::process::ExitCode;
use std::sync::OnceLock;

use clap::{CommandFactory, FromArgMatches, Parser};

/// Finds the open-weight models your machine can run, and downloads them.
#[derive(Debug, Parser)]
#[command(name = "sea-oracle", version, arg_required_else_help = true)]
struct Cli {
    /// Colour the output
    ///
    /// `auto` colours the output on a terminal, unless `NO_COLOR` is set or
    /// `TERM` is `dumb`.
    #[arg(long, global = true, value_name = "WHEN", default_value_t)]
    color: clap::ColorChoice,

    /// Use line-oriented commands and prompts, without full-screen views
    #[arg(long, global = true)]
    no_tui: bool,

    #[command(subcommand)]
    command: commands::Command,
}

static NO_TUI: OnceLock<bool> = OnceLock::new();

fn interactive() -> bool {
    !NO_TUI.get().copied().unwrap_or_default() && oracle_tui::available()
}

/// Ends the program after a failed write to standard output.
///
/// A closed pipe, as after `sea-oracle ... | head`, ends the program as
/// `SIGPIPE` ends other programs: quietly, and with the status that tells a
/// shell with `pipefail` that the output was cut off. Its `curl` is stopped
/// first, as for SIGTERM. Any other failure is reported.
fn stdout_failed(error: &std::io::Error) -> ! {
    if error.kind() == std::io::ErrorKind::BrokenPipe {
        oracle_core::curl::stop_all();
        let _ = signal_hook::low_level::emulate_default_handler(signal_hook::consts::SIGPIPE);
        // 128 and the number of SIGPIPE: the status of a program that it ended.
        std::process::exit(141);
    }
    // `eprintln!` would panic when standard error is closed as well.
    let _ = writeln!(
        std::io::stderr(),
        "error: cannot write to standard output: {error}"
    );
    std::process::exit(1);
}

/// Makes a panic and the signals SIGTERM and SIGHUP put the terminal back
/// before the program ends. SIGINT is left alone: on a screen, Ctrl-C is a
/// key.
fn restore_terminal_at_the_end() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        live::close();
        terminal::restore_terminal();
        report(panic);
    }));

    use signal_hook::consts::{SIGHUP, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP]) else {
        return;
    };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            live::close();
            terminal::restore_terminal();
            // The signal reached this program alone, and not its `curl`.
            oracle_core::curl::stop_all();
            let _ = signal_hook::low_level::emulate_default_handler(signal);
        }
    });
}

/// Returns the value of `--color` in `args`, for the help and the errors of
/// the command line, which `clap` prints before `--color` is parsed. A
/// value that is not valid gives `auto`, and `clap` then reports it.
fn color_of(args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> clap::ColorChoice {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let Some(arg) = arg.as_ref().to_str() else {
            continue;
        };
        if arg == "--color" {
            return args
                .next()
                .and_then(|value| value.as_ref().to_str()?.parse().ok())
                .unwrap_or_default();
        }
        if let Some(value) = arg.strip_prefix("--color=") {
            return value.parse().unwrap_or_default();
        }
    }
    clap::ColorChoice::Auto
}

/// An optional flag value normally consumes the next positional token. Only
/// join the two named install channels so a bare flag never takes MODEL.
fn join_install_channel(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut args = args.into_iter().peekable();
    let mut joined = Vec::new();
    joined.extend(args.next());
    loop {
        let Some(arg) = args.next() else {
            return joined;
        };
        let is_serve = arg == "serve";
        let separate_color = arg == "--color";
        let inline_global = arg.as_encoded_bytes().starts_with(b"--color=") || arg == "--no-tui";
        joined.push(arg);
        if is_serve {
            break;
        }
        if separate_color {
            joined.extend(args.next());
        } else if !inline_global {
            joined.extend(args);
            return joined;
        }
    }

    while let Some(mut arg) = args.next() {
        if arg == "--" {
            joined.push(arg);
            joined.extend(args);
            break;
        }
        if arg == "--install"
            && let Some(channel @ ("pinned" | "latest")) = args.peek().and_then(|arg| arg.to_str())
        {
            arg.push("=");
            arg.push(channel);
            args.next();
        }
        joined.push(arg);
    }
    joined
}

fn parse_cli(args: impl IntoIterator<Item = OsString>) -> Result<Cli, clap::Error> {
    use clap::parser::ValueSource;

    let args = join_install_channel(args);
    let mut command = Cli::command().color(color_of(&args));
    let matches = command.try_get_matches_from_mut(args)?;
    let conflict = matches.subcommand_matches("serve").and_then(|serve| {
        let action = serve.subcommand_name()?;
        command
            .find_subcommand("serve")
            .expect("serve subcommand")
            .get_arguments()
            .find(|arg| {
                !arg.is_global_set()
                    && serve.value_source(arg.get_id().as_str()) == Some(ValueSource::CommandLine)
            })
            .map(|arg| format!("{arg} cannot be used with 'serve {action}'"))
    });
    if let Some(message) = conflict {
        return Err(command.error(clap::error::ErrorKind::ArgumentConflict, message));
    }
    Cli::from_arg_matches(&matches)
}

fn serve_cancellation() -> std::io::Result<oracle_core::serve::Cancellation> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

    let cancellation = oracle_core::serve::Cancellation::default();
    for signal in [SIGINT, SIGHUP, SIGTERM] {
        signal_hook::flag::register_usize(signal, cancellation.flag().clone(), signal as usize)?;
    }
    Ok(cancellation)
}

fn run(command: &commands::Command) -> commands::Result<()> {
    if let commands::Command::Serve(args) = command {
        if args.is_model() {
            let cancellation = serve_cancellation()?;
            let result = commands::run(command, Some(&cancellation));
            cancellation.check()?;
            return result;
        }
    } else {
        restore_terminal_at_the_end();
    }
    commands::run(command, None)
}

fn main() -> ExitCode {
    let cli = parse_cli(std::env::args_os()).unwrap_or_else(|error| error.exit());
    style::init(cli.color);
    let _ = NO_TUI.set(cli.no_tui);
    match run(&cli.command) {
        Ok(()) => ExitCode::SUCCESS,
        // The screen or the prompt said what was left undone.
        Err(error) if error.is::<terminal::Interrupted>() => ExitCode::from(130),
        Err(error) => {
            let code = error
                .downcast_ref::<oracle_core::serve::Error>()
                .and_then(oracle_core::serve::Error::signal)
                .map_or(1, |signal| 128 + signal);
            let label = style::paint_stderr(cli.color, style::Style::RED, "error:");
            let mut text = format!("{label} {error}");
            for cause in format::causes(&*error) {
                text.push_str(&format!("\n  caused by: {cause}"));
            }
            let _ = writeln!(std::io::stderr(), "{text}");
            ExitCode::from(code)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn commands_are_found_by_name() {
        let parse = |line: &str| Cli::try_parse_from(line.split_whitespace());
        assert!(matches!(
            parse("sea-oracle analyse").unwrap().command,
            commands::Command::Analyse(_)
        ));
        assert!(matches!(
            parse("sea-oracle analyze --all").unwrap().command,
            commands::Command::Analyse(_)
        ));
        assert!(matches!(
            parse("sea-oracle download --essential").unwrap().command,
            commands::Command::Download(_)
        ));
        assert!(matches!(
            parse("sea-oracle verify --dir /mnt/models")
                .unwrap()
                .command,
            commands::Command::Verify(_)
        ));
        assert!(matches!(
            parse("sea-oracle update --dry-run").unwrap().command,
            commands::Command::Update(_)
        ));
        assert!(matches!(
            parse("sea-oracle seed --minutes 5").unwrap().command,
            commands::Command::Seed(_)
        ));
        assert!(parse("sea-oracle frobnicate").is_err());
        assert!(parse("sea-oracle").is_err());
    }

    #[test]
    fn serving_distinguishes_a_model_path_from_local_setup() {
        let parse = |line: &str| parse_cli(line.split_whitespace().map(Into::into));
        let commands::Command::Serve(args) = parse("sea-oracle serve ./local").unwrap().command
        else {
            panic!("expected serve");
        };
        assert!(args.is_model());

        let setup = "local setup --transport loopback --url http://127.0.0.1:8080 --client pi --alias fixture --context-window 2048";
        let commands::Command::Serve(args) =
            parse(&format!("sea-oracle serve {setup}")).unwrap().command
        else {
            panic!("expected serve");
        };
        assert!(!args.is_model());
        assert_eq!(
            parse(&format!("sea-oracle serve --color never {setup}"))
                .unwrap()
                .color,
            clap::ColorChoice::Never
        );
        for arg in ["--install", "--dry-run", "--host 127.0.0.1", "model.gguf"] {
            let error = parse(&format!("sea-oracle serve {arg} {setup}")).unwrap_err();
            assert_eq!(
                error.kind(),
                clap::error::ErrorKind::ArgumentConflict,
                "{error}"
            );
        }
        assert!(parse("sea-oracle serve --dry-run").is_err());
    }

    #[test]
    fn latest_install_is_opt_in_and_cannot_use_an_external_binary() {
        let parse = |line: &str| parse_cli(line.split_whitespace().map(Into::into));
        for line in [
            "serve model.gguf --install",
            "serve --install model.gguf",
            "serve --install latest model.gguf",
            "serve model.gguf --install latest",
            "serve model.gguf --install=latest",
            "serve model-directory --engine mlx-lm --install latest --dry-run",
            "serve --color never --install pinned ./latest",
            "--color=never serve --install -- --install",
        ] {
            assert!(parse(&format!("sea-oracle {line}")).is_ok(), "{line}");
        }
        assert!(parse("sea-oracle serve model.gguf --install nightly").is_err());
        assert!(
            parse("sea-oracle serve model.gguf --install latest --engine-bin /bin/ls").is_err()
        );
    }

    #[test]
    fn serving_jobs_keep_nested_options_separate_from_foreground_options() {
        let parse = |line: &str| parse_cli(line.split_whitespace().map(Into::into));
        for command in [
            "serve --color never job create lab model.gguf --install latest --dry-run",
            "serve job update lab --ctx-size 8192",
            "serve job update lab mlx-model --reset-options --engine mlx-lm",
            "serve job list --json",
            "serve job",
            "serve --no-tui job",
            "serve job ui",
            "serve job status lab --health --ca-cert ca.pem",
            "serve job start lab",
            "serve job stop lab",
            "serve job restart lab",
            "serve job logs lab --follow --lines 15",
            "serve job enable lab",
            "serve job disable lab",
            "serve job remove lab",
            "serve job _run --home /tmp/oracle lab",
            "serve ./job",
        ] {
            assert!(parse(&format!("sea-oracle {command}")).is_ok(), "{command}");
        }
        assert!(parse("sea-oracle serve --port 1234 job list").is_err());
        assert!(parse("sea-oracle serve job status lab --ca-cert ca.pem").is_err());
        assert!(parse("sea-oracle serve job logs lab --lines 0").is_err());
    }

    #[test]
    fn no_tui_is_global_and_preserves_serve_install_parsing() {
        for line in [
            "sea-oracle --no-tui serve model.gguf --install latest",
            "sea-oracle download --no-tui",
            "sea-oracle serve job list --json --no-tui",
        ] {
            let cli = parse_cli(line.split_whitespace().map(Into::into)).unwrap();
            assert!(cli.no_tui, "{line}");
        }
        let default = parse_cli(["sea-oracle", "download"].into_iter().map(Into::into)).unwrap();
        assert!(!default.no_tui);
    }

    #[test]
    fn the_colour_of_the_command_line_errors_follows_the_option() {
        let color = |line: &str| color_of(line.split_whitespace());
        assert_eq!(
            color("sea-oracle analyse --color never"),
            clap::ColorChoice::Never
        );
        assert_eq!(
            color("sea-oracle --color=always analyse"),
            clap::ColorChoice::Always
        );
        assert_eq!(color("sea-oracle analyse"), clap::ColorChoice::Auto);
        assert_eq!(color("sea-oracle analyse --color"), clap::ColorChoice::Auto);
        assert_eq!(
            color("sea-oracle analyse --color blue"),
            clap::ColorChoice::Auto
        );
    }

    #[test]
    fn the_colour_option_is_accepted_after_every_command() {
        let color = |line: &str| Cli::try_parse_from(line.split_whitespace()).map(|cli| cli.color);
        assert_eq!(
            color("sea-oracle analyse").unwrap(),
            clap::ColorChoice::Auto
        );
        for command in [
            "analyse",
            "download",
            "verify",
            "update",
            "seed",
            "serve ./local",
        ] {
            let line = format!("sea-oracle {command} --color never");
            assert_eq!(color(&line).unwrap(), clap::ColorChoice::Never);
        }
        assert!(color("sea-oracle analyse --color blue").is_err());
    }
}

#[cfg(test)]
mod fixtures {
    pub(crate) use oracle_core::fixtures::{FILES, catalogue, temp};

    pub(crate) fn env(
        vars: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<String> {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }
}
