//! The live screen of `download` and `seed`.
//!
//! On a terminal, the commands show a Transfer or Seed dashboard while
//! they work. The events view shows the lines that the command prints.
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
//! screen closes before invoking the command's interruption handler.

use std::fmt::Display;
use std::io::{self, Write};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::format::{clip, clip_middle};
use crate::style::{Style, paint};
use crate::terminal::restore_terminal;
use crate::tui;

mod seed;

pub use seed::{seed_active, seed_status, start_seed};

/// The fewest columns of a window that gets a screen.
const MIN_COLUMNS: usize = 50;
/// The fewest rows of a window that gets a screen.
const MIN_ROWS: usize = 14;
/// The most cells of the progress bar.
const BAR: usize = 40;
/// The shortest time between two drawings of the screen.
const FRAME: Duration = Duration::from_millis(100);
/// How long the keys are waited for before the screen is looked at again.
const TICK: Duration = Duration::from_millis(200);

/// What the screen shows.
#[derive(Debug)]
struct Screen {
    /// The name of the command.
    title: String,
    /// Lines that do not change, such as the download location.
    info: Vec<String>,
    /// The text beside the keys, and the line that is printed after a stop.
    hint: String,
    /// The current transfer phase, separate from the build context.
    phase: String,
    /// Build context. The first line is the heading.
    stage: Vec<String>,
    /// The bytes done, the bytes in all, and the text under the bar.
    progress: Option<(u64, u64, String)>,
    seed: Option<seed::Dashboard>,
    /// Events view: how far it is scrolled back from the latest line.
    events: Option<usize>,
    /// The lines that the command printed.
    lines: Vec<String>,
}

struct Session {
    terminal: tui::Screen,
    view: Screen,
    drawn: Option<Instant>,
    stale: bool,
}

/// The terminal is one for the whole program, and so is its live session.
static SCREEN: Mutex<Option<Session>> = Mutex::new(None);

/// Locks the open session.
fn screen() -> MutexGuard<'static, Option<Session>> {
    // A thread that stopped while it drew leaves a state that can be used.
    SCREEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Closes the screen when dropped, also when the command ends with an error.
#[derive(Debug)]
#[must_use = "the screen closes when the value is dropped"]
pub struct Live(());

impl Drop for Live {
    fn drop(&mut self) {
        if let Some(screen) = screen().take() {
            screen.leave();
        }
    }
}

/// Opens the screen of the command `title`.
///
/// `info` holds lines that do not change. `hint` is shown beside the keys
/// and printed on stop; `on_stop` is called after the screen closes.
///
/// Returns `None`, and opens nothing, when the output or the input is not a
/// terminal, the terminal is a dumb one, or the window is smaller than 50
/// columns and 14 rows. The command then prints its lines as usual.
pub fn start(title: &str, info: Vec<String>, hint: &str, on_stop: fn()) -> Option<Live> {
    open(title, info, hint, None, on_stop)
}

fn open(
    title: &str,
    info: Vec<String>,
    hint: &str,
    seed: Option<seed::Dashboard>,
    on_stop: fn(),
) -> Option<Live> {
    if !crate::available() {
        return None;
    }
    let (columns, rows) = tui::Screen::size().ok()?;
    if columns < MIN_COLUMNS || rows < MIN_ROWS {
        return None;
    }
    let mut opened = Session {
        terminal: tui::Screen::open().ok()?,
        view: Screen {
            title: title.to_owned(),
            info: info.into_iter().map(|line| safe_line(&line)).collect(),
            hint: hint.to_owned(),
            phase: String::new(),
            stage: Vec::new(),
            progress: None,
            seed,
            events: None,
            lines: Vec::new(),
        },
        drawn: None,
        stale: false,
    };
    opened.draw(true);
    *screen() = Some(opened);
    std::thread::spawn(move || watch_keys(on_stop));
    Some(Live(()))
}

/// Gives the screen a line that the command printed. A text with several
/// lines gives several.
///
/// Returns false when no screen is open: the caller then prints the line.
pub fn log(text: &str) -> bool {
    let mut screen = screen();
    let Some(session) = screen.as_mut() else {
        return false;
    };
    let view = &mut session.view;
    let before = view.lines.len();
    view.lines.extend(text.split('\n').map(safe_event));
    if let Some(back) = &mut view.events
        && *back > 0
    {
        *back += view.lines.len() - before;
    }
    session.draw(false);
    true
}

/// Sets the transfer phase independently of the build context.
pub fn phase(text: &str) -> bool {
    let mut open = screen();
    let Some(session) = open.as_mut().filter(|session| session.view.seed.is_none()) else {
        return false;
    };
    if session.view.phase != text {
        session.view.phase = safe_line(text);
        session.draw(false);
    }
    true
}

/// Sets what is being done now. The first line is the heading.
///
/// Returns false when no screen is open.
pub fn stage(lines: Vec<String>) -> bool {
    let mut screen = screen();
    let Some(session) = screen
        .as_mut()
        .filter(|session| session.view.seed.is_none())
    else {
        return false;
    };
    if session.view.stage != lines {
        session.view.stage = lines.into_iter().map(|line| safe_line(&line)).collect();
        session.draw(false);
    }
    true
}

/// Sets the progress: `done` of `total` bytes, and the text under the bar.
///
/// Returns false when no screen is open.
pub fn progress(done: u64, total: u64, text: &str) -> bool {
    let mut screen = screen();
    let Some(session) = screen
        .as_mut()
        .filter(|session| session.view.seed.is_none())
    else {
        return false;
    };
    session.view.progress = Some((done, total, safe_line(text)));
    session.draw(false);
    true
}

/// What a key does on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    /// Stop the command.
    Stop,
    /// Close the screen and let the command go on.
    Detach,
    Events,
    Focus(bool),
    Addresses,
    Scroll(Motion),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Previous,
    Next,
    PageUp,
    PageDown,
    Start,
    End,
}

impl Motion {
    fn position(self, current: usize, last: usize, page: usize) -> usize {
        match self {
            Self::Previous => current.saturating_sub(1),
            Self::Next => current.saturating_add(1).min(last),
            Self::PageUp => current.saturating_sub(page.max(1)),
            Self::PageDown => current.saturating_add(page.max(1)).min(last),
            Self::Start => 0,
            Self::End => last,
        }
    }
}

/// A letter counts in both cases, and only without Ctrl or Alt, except
/// Ctrl-C. Movement may repeat while a key is held.
fn key(pressed: KeyEvent) -> Option<Key> {
    if pressed.kind == KeyEventKind::Release {
        return None;
    }
    let held = |modifier| pressed.modifiers.contains(modifier);
    match pressed.code {
        KeyCode::Char('c' | 'C') if held(KeyModifiers::CONTROL) => Some(Key::Stop),
        _ if held(KeyModifiers::CONTROL) || held(KeyModifiers::ALT) => None,
        KeyCode::Char('q' | 'Q') => Some(Key::Stop),
        KeyCode::Char('d' | 'D') => Some(Key::Detach),
        KeyCode::Char('v' | 'V') if pressed.kind == KeyEventKind::Press => Some(Key::Events),
        KeyCode::Char('a' | 'A') if pressed.kind == KeyEventKind::Press => Some(Key::Addresses),
        KeyCode::Tab => Some(Key::Focus(held(KeyModifiers::SHIFT))),
        KeyCode::BackTab => Some(Key::Focus(true)),
        KeyCode::Up => Some(Key::Scroll(Motion::Previous)),
        KeyCode::Down => Some(Key::Scroll(Motion::Next)),
        KeyCode::PageUp => Some(Key::Scroll(Motion::PageUp)),
        KeyCode::PageDown => Some(Key::Scroll(Motion::PageDown)),
        KeyCode::Home => Some(Key::Scroll(Motion::Start)),
        KeyCode::End => Some(Key::Scroll(Motion::End)),
        _ => None,
    }
}

/// Closes the screen at once and prints its lines, for a panic and for a
/// signal that ends the program.
///
/// The caller may be the thread that holds the screen, so the lock is not
/// waited for long. Without it, only the terminal is restored.
pub fn close() {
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
fn watch_keys(on_stop: fn()) {
    loop {
        let event = match event::poll(TICK) {
            Ok(true) => event::read().ok(),
            Ok(false) => None,
            Err(_) => return,
        };
        let pressed = match event {
            Some(Event::Key(pressed)) => key(pressed),
            _ => None,
        };
        if let Some(key @ (Key::Stop | Key::Detach)) = pressed {
            return finish(key == Key::Stop, on_stop);
        }
        let mut screen = screen();
        let Some(session) = screen.as_mut() else {
            return;
        };
        // A window that changed its size is drawn again at once.
        if pressed.is_some_and(|pressed| session.view.apply(pressed))
            || session.stale
            || matches!(event, Some(Event::Resize(..)))
        {
            session.draw(true);
        }
    }
}

/// Restore the terminal before returning to ordinary output or stopping.
fn finish(stop: bool, on_stop: fn()) {
    // Keep the lock until the notice is printed, so command output follows it.
    let mut open = screen();
    let Some(session) = open.take() else {
        return;
    };
    let text = if stop {
        format!("Stopped. {}", session.view.hint)
    } else {
        paint(
            Style::DIM,
            "Left the screen. The command goes on, and Ctrl-C stops it.",
        )
    };
    session.leave();
    {
        let mut out = io::stdout().lock();
        let _ = writeln!(out, "{}", text.trim_end());
        let _ = out.flush();
    }
    drop(open);
    if stop {
        on_stop();
    }
}

impl Session {
    /// Restores the terminal and replays its event lines.
    fn leave(self) {
        drop(self.terminal);
        let mut out = io::stdout().lock();
        for line in &self.view.lines {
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
        let Ok((columns, rows)) = tui::Screen::size() else {
            return;
        };
        let _ = self.terminal.draw(&self.view.frame(columns, rows));
        self.drawn = Some(now);
        self.stale = false;
    }
}

impl Screen {
    fn apply(&mut self, pressed: Key) -> bool {
        match pressed {
            Key::Events => {
                self.events = self.events.is_none().then_some(0);
                true
            }
            Key::Scroll(motion) if self.events.is_some() => {
                let page = tui::Screen::size().map_or(1, |(_, rows)| rows.saturating_sub(5));
                let last = self.lines.len().saturating_sub(page);
                let back = self.events.unwrap_or_default().min(last);
                self.events = Some(last - motion.position(last - back, last, page));
                true
            }
            _ if self.events.is_some() => false,
            _ => self.seed.as_mut().is_some_and(|seed| seed.apply(pressed)),
        }
    }

    fn transfer_body(&self, frame: &mut Vec<String>, width: usize, rows: usize) {
        self.info
            .iter()
            .map(|line| inset(Style::DIM, clip_middle(line, width)))
            .for_each(|line| frame.push(line));
        if !self.phase.is_empty() {
            frame.push(inset(Style::CYAN, clip(&self.phase, width)));
        }
        for (index, line) in self.stage.iter().enumerate() {
            let style = if index == 0 {
                Style::BOLD
            } else {
                Style::PLAIN
            };
            frame.push(inset(style, clip(line, width)));
        }
        if let Some((done, total, text)) = &self.progress {
            frame.push(format!(" {}", bar(*done, *total, width)));
            frame.push(inset(Style::PLAIN, clip(text, width)));
        }
        let count = rows
            .saturating_sub(frame.len() + 1)
            .min(self.lines.len())
            .min(3);
        if count > 0 {
            frame.push(inset(Style::DIM, clip("Latest events", width)));
            self.event_lines(frame, width, 0, count);
        }
    }

    fn event_lines(&self, frame: &mut Vec<String>, width: usize, back: usize, count: usize) {
        let back = back.min(self.lines.len().saturating_sub(count));
        let end = self.lines.len() - back;
        frame.extend(
            self.lines[end.saturating_sub(count)..end]
                .iter()
                .map(|line| format!(" {}", clip_styled(line, width))),
        );
    }

    /// Returns the screen rows, leaving a column free at each side.
    fn frame(&self, columns: usize, rows: usize) -> Vec<String> {
        if columns < 3 || rows == 0 {
            return Vec::new();
        }
        let width = columns - 2;
        let (section, status) = match &self.seed {
            Some(seed) => ("Seed", seed.status()),
            None => ("Transfer", self.title.trim_start_matches("sea-oracle ")),
        };
        let mut frame = vec![tui::heading(section, status, columns)];
        let bottom = if self.seed.is_some() || self.events.is_some() {
            3
        } else {
            2
        };
        let body_end = rows.saturating_sub(bottom).max(1);
        if let Some(back) = self.events {
            frame.push(inset(Style::CYAN, clip("Events", width)));
            if self.lines.is_empty() && frame.len() < body_end {
                frame.push(inset(Style::DIM, clip("No events yet.", width)));
            }
            let count = body_end.saturating_sub(frame.len());
            self.event_lines(&mut frame, width, back, count);
        } else if let Some(seed) = &self.seed {
            seed.body(
                &mut frame,
                self.info.first().map_or("", String::as_str),
                width,
                body_end,
            );
        } else {
            self.transfer_body(&mut frame, width, body_end);
        }
        frame.resize(body_end, String::new());
        if frame.len() < rows {
            frame.push(inset(Style::DIM, "─".repeat(width)));
        }
        if frame.len() + 1 < rows {
            let controls = if self.events.is_some() {
                "↑↓ scroll  PgUp/PgDn page  Home/End"
            } else {
                "Tab pane  ↑↓ move  PgUp/PgDn page  a addresses"
            };
            frame.push(inset(Style::DIM, clip(controls, width)));
        }
        if frame.len() < rows {
            let view = if self.events.is_some() {
                "back"
            } else {
                "events"
            };
            let keys = format!("q/Ctrl-C stop  d plain  v {view}");
            let text = if width >= keys.len() + self.hint.len() + 3
                && self.events.is_none()
                && !self.hint.is_empty()
            {
                format!("{keys}   {}", self.hint)
            } else {
                keys
            };
            frame.push(inset(Style::BOLD, clip(&text, width)));
        }
        frame
    }
}

fn inset(style: Style, text: impl Display) -> String {
    format!(" {}", paint(style, text))
}

/// Local paths and other external strings must not act as terminal commands.
fn safe_line(text: &str) -> String {
    text.replace(char::is_control, "�")
}

/// Events can carry the CLI's ANSI styling but no cursor or terminal commands.
fn safe_event(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(char::is_control) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some(parameters) = rest.strip_prefix("\x1b[") {
            let end = parameters
                .bytes()
                .take_while(|byte| byte.is_ascii_digit() || *byte == b';')
                .count();
            if parameters.as_bytes().get(end) == Some(&b'm') {
                let length = end + 3;
                out.push_str(&rest[..length]);
                rest = &rest[length..];
                continue;
            }
        }
        out.push('�');
        rest = &rest[rest.chars().next().unwrap().len_utf8()..];
    }
    out.push_str(rest);
    out
}

/// Returns the progress bar for `done` of `total` bytes, with the percent
/// after it, in at most `width` columns.
fn bar(done: u64, total: u64, width: usize) -> String {
    let done = done.min(total);
    let percent = (u128::from(done) * 100)
        .checked_div(u128::from(total))
        .unwrap_or(100);
    // Six columns are for the percent.
    let cells = width.saturating_sub(6).min(BAR);
    let filled = (done as f64 / total.max(1) as f64 * cells as f64).round() as usize;
    let mut text = paint(Style::CYAN, "█".repeat(filled));
    text.push_str(&paint(Style::DIM, "░".repeat(cells - filled)));
    text.push_str(&format!("  {percent}%"));
    if width < 6 {
        clip_styled(&text, width)
    } else {
        text
    }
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

    fn screen() -> Screen {
        Screen {
            title: "sea-oracle download".to_owned(),
            info: vec!["Location  ~/.sea-oracle/models".to_owned()],
            hint: "Run the same command again to continue.".to_owned(),
            phase: "Downloading via BitTorrent".to_owned(),
            stage: vec!["Build 2 of 4".to_owned(), "pub/model-GGUF".to_owned()],
            progress: Some((1, 4, "1.0 GiB of 4.0 GiB  25%".to_owned())),
            seed: None,
            events: None,
            lines: (1..=30).map(|n| format!("line {n}")).collect(),
        }
    }

    #[test]
    fn transfer_keeps_progress_and_recent_events_in_wide_and_narrow_windows() {
        for (columns, rows) in [(100, 30), (50, 14)] {
            let frame = screen().frame(columns, rows);
            assert_eq!(frame.len(), rows);
            assert!(frame[0].contains("sea-oracle / Transfer"));
            assert!(frame[1].ends_with("Location  ~/.sea-oracle/models"));
            assert_eq!(frame[2], " Downloading via BitTorrent");
            assert_eq!(frame[3], " Build 2 of 4");
            assert_eq!(frame[4], " pub/model-GGUF");
            assert!(frame[5].contains("██████████░") && frame[5].ends_with("  25%"));
            assert_eq!(frame[6], " 1.0 GiB of 4.0 GiB  25%");
            assert_eq!(frame[7], " Latest events");
            assert_eq!(frame[8..11], [" line 28", " line 29", " line 30"]);
            assert!(frame[rows - 1].contains("q/Ctrl-C stop  d plain  v events"));
            assert!(frame.iter().all(|line| line.chars().count() < columns));
        }
    }

    #[test]
    fn transfer_event_view_can_read_earlier_lines_without_discarding_progress() {
        let mut screen = screen();
        assert!(screen.apply(Key::Events));
        screen.events = Some(10);
        let frame = screen.frame(50, 14);
        assert_eq!(frame[1], " Events");
        let expected: Vec<_> = (12..=20).map(|i| format!(" line {i}")).collect();
        assert_eq!(&frame[2..11], expected.as_slice());
        assert!(frame[13].contains("v back"));
        assert!(screen.apply(Key::Events));
        let frame = screen.frame(50, 14);
        assert_eq!(frame[6], " 1.0 GiB of 4.0 GiB  25%");
        assert_eq!(frame[10], " line 30");
    }

    #[test]
    fn the_bar_is_filled_by_the_part_that_is_done() {
        assert_eq!(bar(0, 10, 16), "░░░░░░░░░░  0%");
        assert_eq!(bar(5, 10, 16), "█████░░░░░  50%");
        assert_eq!(bar(10, 10, 16), "██████████  100%");
        // More bytes than the total, and no bytes to fetch at all.
        assert_eq!(bar(30, 10, 16), "██████████  100%");
        assert_eq!(bar(0, 0, 16), "░░░░░░░░░░  100%");
        // The bar has 40 cells at most.
        assert_eq!(bar(1, 1, 200).chars().count(), 40 + 6);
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
    fn events_preserve_style_but_cannot_issue_terminal_commands() {
        assert_eq!(
            safe_event("\x1b[1;36mStyled\x1b[0m \x1b]0;renamed\x07 \x1b[2J"),
            "\x1b[1;36mStyled\x1b[0m �]0;renamed� �[2J"
        );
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
            pressed(
                KeyCode::Char('C'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            ),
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
        assert!(!log("a line") && !stage(Vec::new()) && !phase("Waiting") && !progress(0, 1, ""));
    }
}
