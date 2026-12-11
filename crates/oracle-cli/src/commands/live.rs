//! The live screen of `download` and `seed`.
//!
//! On a terminal, the two commands show a screen while they work: the logo,
//! what is being done, the progress, and the lines that the command prints.
//! The screen is only a view. The command prints its lines with `outln!` as
//! always, and `outln!` gives each line to the screen when one is open. When
//! the screen closes, the lines are printed to the terminal, so that the
//! record of the run stays there.
//!
//! - [`start`] opens the screen and returns a guard that closes it.
//! - [`stage`] and [`progress`] set what the upper part shows.
//! - [`log`] takes a line. `outln!` calls it.
//!
//! `d` detaches: the screen closes and the command goes on, with its lines
//! printed to the terminal as without a screen.
//!
//! `q` or Ctrl-C stops the command. The terminal is in raw mode while the
//! screen is open, so Ctrl-C does not reach the processes as a signal. The
//! screen closes, and then sends the signal of Ctrl-C to the process group.
//! The command and `curl` end as they do without a screen, and the next run
//! continues the files.

use std::io::{self, IsTerminal, Write};
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crossterm::cursor::{Hide, MoveTo};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::style::Print;
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen};
use crossterm::{execute, queue};

use super::{FULL_SCREEN, clip, restore_terminal, terminal_is};
use crate::style::{Painter, Style};

/// The logo: an anchor, as `install.sh` and the README show it.
const LOGO: [&str; 16] = [
    r"          .--.",
    r"         (    )",
    r"          `--'",
    r"   O=======[]=======O",
    r"           ||",
    r"~~~~~~~~~~~||~~~~~~~~~~~",
    r"           ||",
    r"   _       ||       _",
    r"  / \      ||      / \",
    r" /   \     ||     /   \",
    r"/_   _\    ||    /_   _\",
    r"  \  \     ||     /  /",
    r"   \  `.   ||   .'  /",
    r"    `.  `-.||.-'  .'",
    r"      `-.  \/  .-'",
    r"         `-..-'",
];
/// The columns of the widest line of the logo.
const LOGO_WIDTH: usize = 24;
/// The columns between the logo and the text beside it.
const GAP: usize = 3;
/// The smallest window that shows the logo. A smaller one shows the text
/// alone.
const LOGO_COLUMNS: usize = 72;
/// The rows under the upper part: two rules, the keys and three log lines.
const LOWER_ROWS: usize = 6;
/// The smallest window that gets a screen.
const MIN_COLUMNS: usize = 50;
const MIN_ROWS: usize = 14;
/// The most cells of the progress bar.
const BAR: usize = 40;
/// The shortest time between two drawings of the screen.
const FRAME: Duration = Duration::from_millis(100);
/// How long the keys are waited for before the screen is looked at again.
const TICK: Duration = Duration::from_millis(200);
/// How long the command gets to end after the signal, before it is ended.
const GRACE: Duration = Duration::from_secs(10);

/// What the screen shows.
#[derive(Debug)]
struct Screen {
    paint: Painter,
    /// The name of the command.
    title: String,
    /// Lines that do not change, such as the download location.
    info: Vec<String>,
    /// The text beside the keys, and the line that is printed after a stop.
    hint: String,
    /// What is being done now. The first line is the heading.
    stage: Vec<String>,
    /// The bytes done, the bytes in all, and the text under the bar.
    progress: Option<(u64, u64, String)>,
    /// The lines that the command printed.
    lines: Vec<String>,
    /// When the screen was last drawn.
    drawn: Option<Instant>,
    /// True when the screen does not show the newest state.
    stale: bool,
}

/// The open screen. The terminal is one for the whole program, and so is
/// its screen.
static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);

fn screen() -> MutexGuard<'static, Option<Screen>> {
    // A thread that stopped while it drew leaves a state that can be used.
    SCREEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Closes the screen when dropped, also when the command ends with an error.
#[derive(Debug)]
#[must_use = "the screen closes when the value is dropped"]
pub(crate) struct Live(());

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(screen) = screen().take() {
            screen.leave();
        }
    }
}

/// Opens the screen of the command `title`.
///
/// `info` holds lines that do not change. `hint` is shown beside the keys,
/// and printed after the user stopped the command.
///
/// Returns `None`, and opens nothing, when the output or the input is not a
/// terminal, the terminal is a dumb one, or the window is smaller than 50
/// columns and 14 rows. The command then prints its lines as usual.
pub(crate) fn start(title: &str, info: Vec<String>, hint: &str, paint: Painter) -> Option<Live> {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        return None;
    }
    if std::env::var("TERM").is_ok_and(|term| term == "dumb") {
        return None;
    }
    let (columns, rows) = terminal::size().ok()?;
    if usize::from(columns) < MIN_COLUMNS || usize::from(rows) < MIN_ROWS {
        return None;
    }
    terminal::enable_raw_mode().ok()?;
    terminal_is(FULL_SCREEN);
    if execute!(io::stdout(), EnterAlternateScreen, Hide).is_err() {
        restore_terminal();
        return None;
    }
    let mut opened = Screen {
        paint,
        title: title.to_owned(),
        info,
        hint: hint.to_owned(),
        stage: Vec::new(),
        progress: None,
        lines: Vec::new(),
        drawn: None,
        stale: false,
    };
    opened.draw(true);
    *screen() = Some(opened);
    std::thread::spawn(watch_keys);
    Some(Live(()))
}

/// Gives the screen a line that the command printed. A text with several
/// lines gives several.
///
/// Returns false when no screen is open: the caller then prints the line.
pub(crate) fn log(text: &str) -> bool {
    let mut screen = screen();
    let Some(screen) = screen.as_mut() else {
        return false;
    };
    screen.lines.extend(text.split('\n').map(str::to_owned));
    screen.draw(false);
    true
}

/// Sets what is being done now. The first line is the heading.
///
/// Returns false when no screen is open.
pub(crate) fn stage(lines: Vec<String>) -> bool {
    let mut screen = screen();
    let Some(screen) = screen.as_mut() else {
        return false;
    };
    if screen.stage != lines {
        screen.stage = lines;
        screen.draw(false);
    }
    true
}

/// Sets the progress: `done` of `total` bytes, and the text under the bar.
///
/// Returns false when no screen is open.
pub(crate) fn progress(done: u64, total: u64, text: &str) -> bool {
    let mut screen = screen();
    let Some(screen) = screen.as_mut() else {
        return false;
    };
    screen.progress = Some((done, total, text.to_owned()));
    screen.draw(false);
    true
}

/// What a key does on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    /// Stop the command.
    Stop,
    /// Close the screen and let the command go on.
    Detach,
}

/// Returns what a key does: `q` and Ctrl-C stop, and `d` detaches. A letter
/// counts in both cases, and only without Ctrl or Alt.
fn key(pressed: KeyEvent) -> Option<Key> {
    if pressed.kind != KeyEventKind::Press {
        return None;
    }
    let held = |modifier| pressed.modifiers.contains(modifier);
    match pressed.code {
        KeyCode::Char('c') if held(KeyModifiers::CONTROL) => Some(Key::Stop),
        _ if held(KeyModifiers::CONTROL) || held(KeyModifiers::ALT) => None,
        KeyCode::Char('q' | 'Q') => Some(Key::Stop),
        KeyCode::Char('d' | 'D') => Some(Key::Detach),
        _ => None,
    }
}

/// Closes the screen at once and prints its lines, for a panic and for a
/// signal that ends the program.
///
/// The caller may be the thread that holds the screen, so the lock is not
/// waited for long. Without it, only the terminal is restored.
pub(crate) fn close() {
    for _ in 0..20 {
        let open = match SCREEN.try_lock() {
            Ok(open) => Some(open),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        };
        if let Some(mut open) = open {
            if let Some(screen) = open.take() {
                screen.leave();
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    restore_terminal();
}

/// Reads the keys while the screen is open, and draws a state that was not
/// drawn yet. It runs in a thread of its own, because the command is busy
/// with its files. It ends when the screen closes.
fn watch_keys() {
    loop {
        let event = match event::poll(TICK) {
            Ok(true) => event::read().ok(),
            Ok(false) => None,
            Err(_) => return,
        };
        if let Some(Event::Key(pressed)) = event {
            match key(pressed) {
                Some(Key::Stop) => return stop(),
                Some(Key::Detach) => return detach(),
                None => {}
            }
        }
        let mut screen = screen();
        let Some(screen) = screen.as_mut() else {
            return;
        };
        // A window that changed its size is drawn again at once.
        if screen.stale || matches!(event, Some(Event::Resize(..))) {
            screen.draw(true);
        }
    }
}

/// Closes the screen for the user and lets the command go on. Its lines are
/// printed to the terminal from then on, and Ctrl-C stops it there.
fn detach() {
    let mut open = screen();
    let Some(screen) = open.take() else {
        return;
    };
    let text = "Left the screen. The command goes on, and Ctrl-C stops it.";
    let text = screen.paint.paint(Style::DIM, text);
    screen.leave();
    let mut out = io::stdout();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

/// Stops the command for the user.
///
/// Ctrl-C on a terminal sends `SIGINT` to every process of the foreground
/// group: the command, and `curl` when it runs. `kill` with the process id
/// 0 sends the signal to the same processes.
fn stop() {
    // The screen stays locked until the lines are printed, so that a line
    // that the command prints meanwhile comes after them.
    let mut open = screen();
    let Some(screen) = open.take() else {
        return;
    };
    let text = format!("Stopped. {}", screen.hint);
    screen.leave();
    let mut out = io::stdout();
    let _ = writeln!(out, "{}", text.trim_end());
    let _ = out.flush();
    drop(open);
    // `kill` is built into the shell. A program of that name is not on every system.
    let kill = Command::new("sh").args(["-c", "kill -INT 0"]).status();
    if kill.is_ok() {
        std::thread::sleep(GRACE);
    }
    // Without a shell, or when the signal did not end the command: 130 is
    // the exit code of a command that Ctrl-C ended.
    std::process::exit(130);
}

impl Screen {
    /// Leaves the screen, restores the terminal, and prints the lines of the
    /// command there.
    fn leave(self) {
        let mut out = io::stdout();
        restore_terminal();
        for line in &self.lines {
            if writeln!(out, "{line}").is_err() {
                break;
            }
        }
        let _ = out.flush();
    }

    /// Draws the screen. Without `force`, a screen that was drawn a moment
    /// ago is left as it is and marked as stale.
    fn draw(&mut self, force: bool) {
        let now = Instant::now();
        if !force && self.drawn.is_some_and(|at| now.duration_since(at) < FRAME) {
            self.stale = true;
            return;
        }
        let Ok((columns, rows)) = terminal::size() else {
            return;
        };
        let mut out = io::stdout().lock();
        let frame = self.frame(usize::from(columns), usize::from(rows));
        for (row, line) in frame.iter().enumerate() {
            let Ok(row) = u16::try_from(row) else { break };
            let _ = queue!(
                out,
                MoveTo(0, row),
                Print(line),
                Clear(ClearType::UntilNewLine)
            );
        }
        let _ = queue!(out, Clear(ClearType::FromCursorDown));
        let _ = out.flush();
        self.drawn = Some(now);
        self.stale = false;
    }

    /// Returns the lines beside the logo: the title, the lines that do not
    /// change, the stage and the progress, each at most `width` columns.
    fn summary(&self, width: usize) -> Vec<String> {
        let paint = self.paint;
        let mut lines = vec![paint.paint(Style::BOLD, clip(&self.title, width))];
        lines.extend(
            self.info
                .iter()
                .map(|line| paint.paint(Style::DIM, clip(line, width))),
        );
        if !self.stage.is_empty() {
            lines.push(String::new());
        }
        for (number, line) in self.stage.iter().enumerate() {
            let text = clip(line, width);
            lines.push(if number == 0 {
                paint.paint(Style::BOLD, text)
            } else {
                text
            });
        }
        if let Some((done, total, text)) = &self.progress {
            lines.push(String::new());
            lines.push(bar(*done, *total, width, paint));
            lines.push(clip(text, width));
        }
        lines
    }

    /// Returns the lines of the screen for a window of `columns` and `rows`.
    ///
    /// The upper part has the logo with the summary beside it. A window
    /// that is too small for the logo has the summary alone. Under a rule
    /// are the last lines of the command, and the keys are on the last row.
    fn frame(&self, columns: usize, rows: usize) -> Vec<String> {
        let paint = self.paint;
        // One column is free on each side.
        let inner = columns.saturating_sub(2);
        let with_logo = columns >= LOGO_COLUMNS && rows >= LOGO.len() + LOWER_ROWS;
        let mut frame: Vec<String> = if with_logo {
            let summary = self.summary(inner - LOGO_WIDTH - GAP);
            LOGO.iter()
                .enumerate()
                .map(|(row, art)| {
                    let shade = row as f32 / (LOGO.len() - 1) as f32;
                    let art = paint.blue(shade, format!("{art:<LOGO_WIDTH$}"));
                    // The summary starts one row under the top of the logo.
                    let text = row.checked_sub(1).and_then(|row| summary.get(row));
                    format!(" {art}{:GAP$}{}", "", text.map_or("", String::as_str))
                })
                .collect()
        } else {
            self.summary(inner)
                .into_iter()
                .map(|line| format!(" {line}"))
                .collect()
        };
        let rule = format!(" {}", paint.paint(Style::DIM, "─".repeat(inner)));
        // The rows of the log: what is left between the two rules.
        let log = rows.saturating_sub(frame.len() + 3);
        if log > 0 {
            frame.push(rule.clone());
            let first = self.lines.len().saturating_sub(log);
            frame.extend(
                self.lines[first..]
                    .iter()
                    .map(|line| format!(" {}", clip_styled(line, inner))),
            );
            frame.resize(rows.saturating_sub(2), String::new());
        }
        frame.truncate(rows.saturating_sub(2));
        frame.push(rule);
        // The keys take 12 columns before the text of the second one.
        let rest = format!("detach   {}", self.hint);
        let rest = clip(rest.trim_end(), inner.saturating_sub(11));
        let keys = format!(
            " {} {}   {} {}",
            paint.paint(Style::BOLD, "q"),
            paint.paint(Style::DIM, "stop"),
            paint.paint(Style::BOLD, "d"),
            paint.paint(Style::DIM, rest)
        );
        frame.push(keys);
        frame
    }
}

/// Returns the progress bar for `done` of `total` bytes, with the percent
/// after it, in at most `width` columns.
fn bar(done: u64, total: u64, width: usize, paint: Painter) -> String {
    let done = done.min(total);
    let percent = (done * 100).checked_div(total).unwrap_or(100);
    // Six columns are for the percent.
    let cells = width.saturating_sub(6).min(BAR);
    let filled = (done as f64 / total.max(1) as f64 * cells as f64).round() as usize;
    let mut text: String = (0..filled)
        .map(|cell| paint.blue(cell as f32 / cells.max(2) as f32, "█"))
        .collect();
    text.push_str(&paint.paint(Style::DIM, "░".repeat(cells - filled)));
    text.push_str(&format!("  {percent}%"));
    text
}

/// Shortens a line that holds style sequences to `width` characters that
/// are shown, and marks the cut with `…`. The sequences are kept, and a
/// style is ended after the cut. A line without a sequence gets none.
fn clip_styled(text: &str, width: usize) -> String {
    let mut shown = 0;
    let mut in_sequence = false;
    // The characters that are shown, without the style sequences.
    let visible = text
        .chars()
        .filter(|&c| {
            let hidden = in_sequence || c == '\x1b';
            in_sequence = hidden && !c.is_ascii_alphabetic();
            !hidden
        })
        .count();
    if visible <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    in_sequence = false;
    for c in text.chars() {
        if in_sequence || c == '\x1b' {
            // A style sequence ends with a letter.
            in_sequence = !c.is_ascii_alphabetic();
            out.push(c);
        } else if shown + 1 < width {
            shown += 1;
            out.push(c);
        } else {
            break;
        }
    }
    out.push('…');
    if out.contains('\x1b') {
        out.push_str("\x1b[0m");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::plain;

    fn screen() -> Screen {
        Screen {
            paint: plain(),
            title: "sea-oracle download".to_owned(),
            info: vec!["Location  ~/.sea-oracle/models".to_owned()],
            hint: "Run the same command again to continue.".to_owned(),
            stage: vec!["Build 2 of 4".to_owned(), "pub/model-GGUF".to_owned()],
            progress: Some((1, 4, "1.0 GiB of 4.0 GiB  25%".to_owned())),
            lines: (1..=30).map(|n| format!("line {n}")).collect(),
            drawn: None,
            stale: false,
        }
    }

    #[test]
    fn a_large_window_has_the_logo_the_summary_the_log_and_the_keys() {
        let frame = screen().frame(100, 30);
        assert_eq!(frame.len(), 30);
        // The logo is at the left, and the summary starts in its second row.
        assert_eq!(frame[0].trim_end(), "           .--.");
        assert!(frame[1].starts_with("          (    )"));
        assert!(frame[1].ends_with("sea-oracle download"));
        assert!(frame[2].ends_with("Location  ~/.sea-oracle/models"));
        assert!(frame[4].ends_with("Build 2 of 4"));
        assert!(frame[5].ends_with("pub/model-GGUF"));
        assert!(frame[7].contains("██████████░") && frame[7].ends_with("  25%"));
        assert!(frame[8].ends_with("1.0 GiB of 4.0 GiB  25%"));
        assert!(frame[15].trim_end().ends_with("`-..-'"));
        // Under the rule are the last lines of the command, and the keys
        // are on the last row.
        assert!(frame[16].starts_with(" ───"));
        assert_eq!(frame[17], " line 20");
        assert_eq!(frame[27], " line 30");
        assert!(frame[28].starts_with(" ───"));
        assert_eq!(
            frame[29],
            " q stop   d detach   Run the same command again to continue."
        );
        // No line is wider than the window.
        assert!(frame.iter().all(|line| line.chars().count() < 100));
    }

    #[test]
    fn a_small_window_has_no_logo_and_a_log_that_fills_the_rest() {
        // Too few rows for the logo, and then too few columns.
        for (columns, rows) in [(100, 21), (71, 30)] {
            let frame = screen().frame(columns, rows);
            assert_eq!(frame.len(), rows);
            assert_eq!(frame[0], " sea-oracle download");
            assert_eq!(frame[3], " Build 2 of 4");
            assert!(frame[8].starts_with(" ───"));
            assert_eq!(frame[9], format!(" line {}", 30 - (rows - 12)));
            assert_eq!(frame[rows - 3], " line 30");
        }
        // A log with few lines leaves the rows under it empty.
        let mut few = screen();
        few.lines.truncate(2);
        let frame = few.frame(100, 21);
        assert_eq!(
            (frame[9].as_str(), frame[10].as_str()),
            (" line 1", " line 2")
        );
        assert!(frame[11].is_empty() && frame[19].starts_with(" ───"));
    }

    #[test]
    fn the_bar_is_filled_by_the_part_that_is_done() {
        assert_eq!(bar(0, 10, 16, plain()), "░░░░░░░░░░  0%");
        assert_eq!(bar(5, 10, 16, plain()), "█████░░░░░  50%");
        assert_eq!(bar(10, 10, 16, plain()), "██████████  100%");
        // More bytes than the total, and no bytes to fetch at all.
        assert_eq!(bar(30, 10, 16, plain()), "██████████  100%");
        assert_eq!(bar(0, 0, 16, plain()), "░░░░░░░░░░  100%");
        // The bar has 40 cells at most.
        assert_eq!(bar(1, 1, 200, plain()).chars().count(), 40 + 6);
    }

    #[test]
    fn a_styled_line_is_cut_by_the_characters_that_are_shown() {
        let line = "\x1b[1;32mdone\x1b[0m, checked";
        // The line fits: the style sequences do not count.
        assert_eq!(clip_styled(line, 13), line);
        assert_eq!(clip_styled(line, 8), "\x1b[1;32mdone\x1b[0m, c…\x1b[0m");
        assert_eq!(clip_styled(line, 3), "\x1b[1;32mdo…\x1b[0m");
        assert_eq!(clip_styled("plain text", 6), "plain…");
        assert_eq!(clip_styled(line, 0), "");
    }

    #[test]
    fn q_and_ctrl_c_stop_the_command_and_d_detaches() {
        let pressed = |code, modifiers| key(KeyEvent::new(code, modifiers));
        assert_eq!(
            pressed(KeyCode::Char('q'), KeyModifiers::NONE),
            Some(Key::Stop)
        );
        assert_eq!(
            pressed(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(Key::Stop)
        );
        assert_eq!(
            pressed(KeyCode::Char('d'), KeyModifiers::NONE),
            Some(Key::Detach)
        );
        assert_eq!(pressed(KeyCode::Char('c'), KeyModifiers::NONE), None);
        assert_eq!(pressed(KeyCode::Enter, KeyModifiers::NONE), None);
        assert_eq!(
            pressed(KeyCode::Char('Q'), KeyModifiers::SHIFT),
            Some(Key::Stop)
        );
        assert_eq!(
            pressed(KeyCode::Char('D'), KeyModifiers::SHIFT),
            Some(Key::Detach)
        );
        assert_eq!(pressed(KeyCode::Char('d'), KeyModifiers::CONTROL), None);
        assert_eq!(pressed(KeyCode::Char('q'), KeyModifiers::CONTROL), None);
        assert_eq!(pressed(KeyCode::Char('q'), KeyModifiers::ALT), None);
        close();
        restore_terminal();
        // With no screen open, a line is left to the caller.
        assert!(!log("a line") && !stage(Vec::new()) && !progress(0, 1, ""));
    }
}
