//! The state of the terminal, and the prompts that read from it.
//!
//! A screen opens with [`enter_full_screen`], and a prompt that turns on
//! raw mode notes it with [`terminal_is`]. Both put the terminal back with
//! [`restore_terminal`].
//! `main` calls [`restore_terminal`] for a panic and for SIGTERM and SIGHUP.

use std::io::{self, BufRead, IsTerminal, Write};
use std::sync::atomic::{AtomicU8, Ordering};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};

/// The error of a command that the user stopped with Ctrl-C at a screen or a
/// prompt. `main` ends the program with exit code 130, as Ctrl-C ends it
/// everywhere else, and prints nothing more.
#[derive(Debug)]
pub(crate) struct Interrupted;

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped with Ctrl-C")
    }
}

impl std::error::Error for Interrupted {}

/// What a screen or a prompt changed on the terminal and has not put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Mode {
    /// The terminal is as the shell left it.
    Normal,
    /// Raw mode is on: keys are not shown, and Ctrl-C is a key and no signal.
    Raw,
    /// Raw mode is on, the alternate screen is shown, and the cursor is hidden.
    FullScreen,
}

/// The [`Mode`] of the terminal. `Relaxed` is enough: nothing else is read
/// through the value.
static MODE: AtomicU8 = AtomicU8::new(Mode::Normal as u8);

/// Notes that the terminal is now in `mode`.
fn terminal_is(mode: Mode) {
    MODE.store(mode as u8, Ordering::Relaxed);
}

/// Turns on raw mode, shows the alternate screen and hides the cursor.
///
/// # Errors
///
/// Returns the error of the terminal. The terminal is then put back.
pub(crate) fn enter_full_screen() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    terminal_is(Mode::FullScreen);
    execute!(io::stdout(), EnterAlternateScreen, Hide).inspect_err(|_| restore_terminal())
}

/// Puts the terminal back as the shell left it, when a screen or a prompt
/// changed it.
pub(crate) fn restore_terminal() {
    let mode = MODE.swap(Mode::Normal as u8, Ordering::Relaxed);
    // Nothing useful can be done when the terminal cannot be restored.
    if mode == Mode::FullScreen as u8 {
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    }
    if mode != Mode::Normal as u8 {
        let _ = terminal::disable_raw_mode();
    }
}

/// Reads a line of text without showing it, for a token.
///
/// Returns `None` when the user cancels with Esc. When standard input is
/// not a terminal, the line is read from it as it is.
///
/// # Errors
///
/// Returns [`Interrupted`] for Ctrl-C, and the error of the terminal.
pub(crate) fn read_secret(prompt: &str) -> Result<Option<String>, Box<dyn std::error::Error>> {
    if !io::stdin().is_terminal() {
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        return Ok(Some(line));
    }
    let mut stderr = io::stderr();
    write!(stderr, "{prompt}").and_then(|()| stderr.flush())?;
    terminal::enable_raw_mode()?;
    terminal_is(Mode::Raw);
    let mut text = String::new();
    let entered = loop {
        match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => match key.code {
                KeyCode::Enter => break Ok(Some(true)),
                KeyCode::Esc => break Ok(Some(false)),
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    break Ok(None);
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    text.push(c);
                }
                KeyCode::Backspace => {
                    text.pop();
                }
                _ => {}
            },
            Ok(_) => {}
            Err(error) => break Err(error),
        }
    };
    restore_terminal();
    writeln!(stderr)?;
    match entered? {
        Some(entered) => Ok(entered.then_some(text)),
        None => Err(Interrupted.into()),
    }
}

/// Asks `question` and returns true when the user answers yes. An empty
/// answer gives `default`.
///
/// # Errors
///
/// Returns an error when the answer cannot be read, or the input ends
/// without one.
pub(crate) fn confirm(question: &str, default: bool) -> io::Result<bool> {
    ask(&mut io::stdin().lock(), question, default)
}

/// Asks `question` until `input` gives `y`, `yes`, `n`, `no` in any case,
/// or an empty line, which gives `default`.
///
/// The end of the input is no answer: it neither agrees nor declines.
fn ask(input: &mut impl BufRead, question: &str, default: bool) -> io::Result<bool> {
    loop {
        out!("{question} {} ", if default { "[Y/n]" } else { "[y/N]" });
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            outln!();
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "the question got no answer",
            ));
        }
        match line.trim().to_ascii_lowercase().as_str() {
            "" => return Ok(default),
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => outln!("Answer y or n."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read_in_any_case_and_asked_again_when_unknown() {
        let answer = |text: &str, default| ask(&mut text.as_bytes(), "Go?", default);
        assert!(answer("\n", true).unwrap());
        assert!(!answer("\n", false).unwrap());
        assert!(answer("Yes\n", false).unwrap());
        assert!(answer("YES\n", false).unwrap());
        assert!(!answer("No\n", true).unwrap());
        assert!(answer("maybe\ny\n", false).unwrap());
        // The end of the input is no answer, also after an unknown one.
        assert!(answer("", true).is_err());
        assert!(answer("maybe\n", true).is_err());
    }
}
