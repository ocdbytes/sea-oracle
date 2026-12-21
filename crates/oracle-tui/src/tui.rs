//! Shared presentation for the interactive screens, not shell output.

use std::borrow::Cow;
use std::io::{self, Write};

use crossterm::cursor::MoveTo;
use crossterm::queue;
use crossterm::style::Print;
use crossterm::terminal::{self, Clear, ClearType};

use crate::format::clip;
use crate::style::{Style, paint};
use crate::terminal::{Guard, enter_full_screen};

/// Owns the alternate screen across a series of interactive views.
#[derive(Debug)]
pub struct Screen {
    _guard: Guard,
}

impl Screen {
    pub fn open() -> io::Result<Self> {
        Ok(Self {
            _guard: enter_full_screen()?,
        })
    }

    pub fn size() -> io::Result<(usize, usize)> {
        terminal::size().map(|(width, height)| (usize::from(width), usize::from(height)))
    }

    pub fn draw(&mut self, lines: &[String]) -> io::Result<()> {
        let mut out = io::stdout().lock();
        if lines.is_empty() {
            queue!(out, MoveTo(0, 0))?;
        }
        for (row, line) in lines.iter().enumerate() {
            let Ok(row) = u16::try_from(row) else { break };
            queue!(
                out,
                MoveTo(0, row),
                Print(line),
                Clear(ClearType::UntilNewLine)
            )?;
        }
        queue!(out, Clear(ClearType::FromCursorDown))?;
        out.flush()
    }
}

/// Keep control sequences from external paths and messages out of output.
pub fn single_line(text: &str) -> Cow<'_, str> {
    if text.chars().any(char::is_control) {
        Cow::Owned(
            text.chars()
                .map(|c| if c.is_control() { '�' } else { c })
                .collect(),
        )
    } else {
        Cow::Borrowed(text)
    }
}

/// A compact anchor and wordmark, with secondary status at the right.
pub(crate) fn heading(section: &str, status: &str, width: usize) -> String {
    if width < 2 {
        return String::new();
    }
    // Reserve two cells for the anchor even in terminals that draw it wide.
    let (mark, mark_width) = if width >= 72 { ("⚓ ", 3) } else { ("", 0) };
    let room = width.saturating_sub(2 + mark_width);
    let title = clip(&format!("sea-oracle / {section}"), room);
    let room = room - title.chars().count();
    let status = clip(&single_line(status), room.saturating_sub(3));
    let padding = if status.is_empty() {
        0
    } else {
        room - status.chars().count()
    };
    format!(
        " {}{:padding$}{}",
        paint(Style::CYAN, format!("{mark}{title}")),
        "",
        paint(Style::DIM, status)
    )
}
