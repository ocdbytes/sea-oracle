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
        if !$crate::commands::live::log(&text) {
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
mod style;

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;

/// Finds the open-weight models your machine can run, and downloads them.
#[derive(Debug, Parser)]
#[command(name = "sea-oracle", version, arg_required_else_help = true)]
struct Cli {
    /// Colour the output
    ///
    /// `auto` colours the output on a terminal, unless NO_COLOR is set or
    /// TERM is dumb.
    #[arg(long, global = true, value_name = "WHEN", default_value_t)]
    color: clap::ColorChoice,

    #[command(subcommand)]
    command: commands::Command,
}

/// Ends the program after a failed write to standard output.
///
/// A closed pipe is the normal end of `sea-oracle ... | head`, so it is not an
/// error. Any other failure is reported.
fn stdout_failed(error: &std::io::Error) -> ! {
    if error.kind() == std::io::ErrorKind::BrokenPipe {
        std::process::exit(0);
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
        commands::live::close();
        commands::restore_terminal();
        report(panic);
    }));

    use signal_hook::consts::{SIGHUP, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP]) else {
        return;
    };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            commands::live::close();
            commands::restore_terminal();
            let _ = signal_hook::low_level::emulate_default_handler(signal);
        }
    });
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    restore_terminal_at_the_end();
    match commands::run(&cli.command, style::Painter::stdout(cli.color)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let paint = style::Painter::stderr(cli.color);
            let mut text = format!("{} {error}", paint.paint(style::Style::RED, "error:"));
            let mut source = error.source();
            while let Some(cause) = source {
                text.push_str(&format!("\n  caused by: {cause}"));
                source = cause.source();
            }
            let _ = writeln!(std::io::stderr(), "{text}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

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
    fn the_colour_option_is_accepted_after_every_command() {
        let color = |line: &str| Cli::try_parse_from(line.split_whitespace()).map(|cli| cli.color);
        assert_eq!(
            color("sea-oracle analyse").unwrap(),
            clap::ColorChoice::Auto
        );
        for command in ["analyse", "download", "verify", "update", "seed"] {
            let line = format!("sea-oracle {command} --color never");
            assert_eq!(color(&line).unwrap(), clap::ColorChoice::Never);
        }
        assert!(color("sea-oracle analyse --color blue").is_err());
    }
}

#[cfg(test)]
mod fixtures {
    use oracle_core::catalogue::Catalogue;

    use crate::style::Painter;

    pub(crate) const FILES: &str = "model,build_file,path,bytes,sha256\n";

    pub(crate) fn catalogue(models: &str, builds: &str, engines: &str, support: &str) -> Catalogue {
        let models = format!(
            "model,family,arch,essential,credibility,likes,category,notes,one_build_file\n{models}"
        );
        let builds = format!("model,build_file,format,build_gib,table_gib,revision\n{builds}");
        let engines = format!("engine\n{engines}");
        let support = format!("engine,family,formats,publishers,apple,cpu_only,methods\n{support}");
        Catalogue::from_csv(&models, &builds, &engines, &support).unwrap()
    }

    pub(crate) fn temp(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("oracle-{name}-{}", std::process::id()))
    }

    pub(crate) fn env(
        vars: &'static [(&'static str, &'static str)],
    ) -> impl Fn(&str) -> Option<String> {
        move |name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_owned())
        }
    }

    pub(crate) fn plain() -> Painter {
        Painter::stdout(clap::ColorChoice::Never)
    }
}
