//! Terminal state shared by full-screen views and the CLI's secret prompt.

use std::io;
use std::sync::atomic::{AtomicU8, Ordering};

use crossterm::cursor::{Hide, Show};
use crossterm::execute;
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};

#[derive(Clone, Copy)]
#[repr(u8)]
enum Mode {
    Normal,
    Raw,
    FullScreen,
}

static MODE: AtomicU8 = AtomicU8::new(Mode::Normal as u8);

/// Restores the terminal when the prompt or screen closes.
#[derive(Debug)]
#[must_use = "dropping the guard restores the terminal"]
pub struct Guard(());

impl Drop for Guard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

fn enter(mode: Mode) -> io::Result<Guard> {
    terminal::enable_raw_mode()?;
    MODE.store(mode as u8, Ordering::Relaxed);
    Ok(Guard(()))
}

/// Enable raw input without opening a screen, for a secret prompt.
pub fn enter_raw() -> io::Result<Guard> {
    enter(Mode::Raw)
}

pub(crate) fn enter_full_screen() -> io::Result<Guard> {
    let guard = enter(Mode::FullScreen)?;
    execute!(io::stdout(), EnterAlternateScreen, Hide)?;
    Ok(guard)
}

/// Restore only the terminal state that the application changed.
pub fn restore_terminal() {
    let mode = MODE.swap(Mode::Normal as u8, Ordering::Relaxed);
    if mode == Mode::FullScreen as u8 {
        let _ = execute!(io::stdout(), Show, LeaveAlternateScreen);
    }
    if mode != Mode::Normal as u8 {
        let _ = terminal::disable_raw_mode();
    }
}
