//! The progress line of a download.
//!
//! `curl` runs silent. The core reports how many bytes are on disk, and the
//! [`Meter`] turns that into one line that it redraws in place:
//!
//! ```text
//!   12.4 GiB of 63.8 GiB  19%  31.2 MiB/s  about 28 min left
//! ```
//!
//! The line covers the whole download, not one file. It is drawn only on a
//! terminal.

use std::collections::VecDeque;
use std::io::IsTerminal;
use std::time::{Duration, Instant};

use oracle_core::download::Progress;

use crate::format::{file_size, plural};
use crate::live;
use crate::style::{Style, paint};

/// The time span over which the speed is averaged.
const WINDOW: Duration = Duration::from_secs(10);
/// The shortest time of measuring before a speed is shown.
const WARM_UP: Duration = Duration::from_secs(2);
const MIB: f64 = 1024.0 * 1024.0;

/// Draws the progress of a download of several files.
#[derive(Debug)]
pub(super) struct Meter {
    /// The bytes that the whole download has to fetch.
    total: u64,
    /// The bytes of the files that are finished.
    finished: u64,
    /// The bytes on disk of the files that are being fetched.
    current: u64,
    /// The bytes that were on disk before this run fetched anything. They
    /// are part of the progress and not of the speed.
    earlier: u64,
    /// True when a report arrived for the files that are being fetched.
    started: bool,
    /// The time and the bytes fetched in this run, oldest first.
    samples: VecDeque<(Instant, u64)>,
    /// A short text that is drawn at the end of the line, such as the
    /// number of peers of a torrent.
    note: String,
    /// The number of characters of the line that is on the screen.
    drawn: usize,
    /// False when standard output is not a terminal.
    enabled: bool,
}

impl Meter {
    /// Creates the meter of a download of `total` bytes.
    pub(super) fn new(total: u64) -> Self {
        Self {
            total,
            finished: 0,
            current: 0,
            earlier: 0,
            started: false,
            samples: VecDeque::new(),
            note: String::new(),
            drawn: 0,
            enabled: std::io::stdout().is_terminal(),
        }
    }

    /// Shows a report of the core for the files that are being fetched: the
    /// bytes on disk and the peers on the line, and the start of the hash
    /// check as a line of its own.
    pub(super) fn report(&mut self, progress: Progress) {
        match progress {
            Progress::Received(bytes) => self.received(bytes),
            Progress::Peers(peers) => self.note(plural(peers as usize, "peer")),
            Progress::Checking => {
                live::phase("Verifying file");
                self.clear();
                outln!("  {}", paint(Style::DIM, "checking the SHA-256"));
            }
        }
    }

    /// Records that the files that are being fetched have `bytes` on disk,
    /// and redraws the line with the speed and the time that is left.
    pub(super) fn received(&mut self, bytes: u64) {
        self.record(bytes);
        let now = Instant::now();
        let fetched = (self.finished + self.current).saturating_sub(self.earlier);
        self.samples.push_back((now, fetched));
        while self
            .samples
            .front()
            .is_some_and(|(time, _)| now.duration_since(*time) > WINDOW)
        {
            self.samples.pop_front();
        }
        self.draw();
    }

    /// Records that the files that are being fetched have `bytes` on disk,
    /// and redraws the line without a speed.
    ///
    /// It is for small files. Their speed is set by the start of each
    /// transfer, so it says nothing about the time that the large files
    /// need.
    pub(super) fn received_small(&mut self, bytes: u64) {
        self.record(bytes);
        self.draw();
    }

    /// Stores the bytes on disk of the files that are being fetched.
    fn record(&mut self, bytes: u64) {
        if !self.started {
            // The first report comes before curl has written anything, so
            // it is the data of an earlier run.
            self.earlier += bytes;
            self.started = true;
        }
        self.current = bytes;
    }

    /// Records that the files that were being fetched are finished and have
    /// `bytes` together, and removes the line. A file that failed counts
    /// with 0 bytes.
    pub(super) fn finish(&mut self, bytes: u64) {
        if !self.started {
            // Nothing was reported, so nothing was fetched in this run.
            self.earlier += bytes;
        }
        self.finished += bytes;
        self.current = 0;
        self.started = false;
        // The speed is measured again for the next file. The time between
        // two files, when a file is hashed, is not download time.
        self.samples.clear();
        self.note.clear();
        self.clear();
    }

    /// Sets the text that is drawn at the end of the line until the files
    /// that are being fetched are finished, and redraws the line when the
    /// text is new.
    pub(super) fn note(&mut self, text: String) {
        if self.note != text {
            self.note = text;
            self.draw();
        }
    }

    /// Removes the line from the screen, so that other text can be printed.
    pub(super) fn clear(&mut self) {
        if self.drawn > 0 {
            out!("\r{:width$}\r", "", width = self.drawn);
            self.drawn = 0;
        }
    }

    /// Returns the speed of the last seconds in bytes per second, or `None`
    /// when too little time was measured.
    fn speed(&self) -> Option<f64> {
        let (first, last) = (self.samples.front()?, self.samples.back()?);
        let span = last.0.duration_since(first.0);
        // The bytes on disk are fewer after a file was started again.
        (span >= WARM_UP).then(|| last.1.saturating_sub(first.1) as f64 / span.as_secs_f64())
    }

    /// Draws the line, or gives it to the live screen when one is open.
    fn draw(&mut self) {
        if !self.enabled || self.total == 0 {
            return;
        }
        let done = self.finished + self.current;
        let mut text = line(done, self.total, self.speed());
        if !self.note.is_empty() {
            text.push_str("  ");
            text.push_str(&self.note);
        }
        // An open live screen shows the progress in its own place.
        if live::progress(done, self.total, text.trim_start()) {
            return;
        }
        // A line that is wider than the window would wrap and could not be
        // drawn over.
        let width = crossterm::terminal::size().map_or(80, |(columns, _)| usize::from(columns));
        let text: String = text.chars().take(width.saturating_sub(1)).collect();
        let count = text.chars().count();
        out!(
            "\r{text}{:pad$}",
            "",
            pad = self.drawn.saturating_sub(count)
        );
        self.drawn = count;
    }
}

/// Formats the progress line: `done` of `total` bytes, and the speed in
/// bytes per second with the time that is left, when a speed is known.
fn line(done: u64, total: u64, speed: Option<f64>) -> String {
    let done = done.min(total);
    let percent = (done * 100).checked_div(total).unwrap_or(100);
    let mut text = format!("  {} of {}  {percent}%", file_size(done), file_size(total));
    if let Some(speed) = speed.filter(|speed| *speed > 0.0) {
        let left = (total - done) as f64 / speed;
        text.push_str(&format!("  {:.1} MiB/s  {} left", speed / MIB, time(left)));
    }
    text
}

/// Formats a number of seconds as a rough time, such as `about 28 min`.
fn time(seconds: f64) -> String {
    let minutes = (seconds / 60.0).round() as u64;
    match minutes {
        0 => "under 1 min".to_owned(),
        1..60 => format!("about {minutes} min"),
        _ => format!("about {} h {} min", minutes / 60, minutes % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn the_line_shows_the_part_that_is_done_the_speed_and_the_time_left() {
        // 16 GiB are left at 32 MiB/s, which is 512 seconds.
        let text = line(48 * GIB, 64 * GIB, Some(32.0 * MIB));
        assert_eq!(
            text,
            "  48.0 GiB of 64.0 GiB  75%  32.0 MiB/s  about 9 min left"
        );
        // Without a speed, and with a speed of zero, no time is shown.
        assert_eq!(line(0, 64 * GIB, None), "  0 KiB of 64.0 GiB  0%");
        assert_eq!(line(GIB, 2 * GIB, Some(0.0)), "  1.0 GiB of 2.0 GiB  50%");
        // More bytes than the total, from a file that grew, stay at 100%.
        assert!(line(3 * GIB, 2 * GIB, None).ends_with("100%"));
    }

    #[test]
    fn a_time_is_rounded_to_minutes() {
        assert_eq!(time(20.0), "under 1 min");
        assert_eq!(time(45.0), "about 1 min");
        assert_eq!(time(28.0 * 60.0), "about 28 min");
        assert_eq!(time(3.0 * 3600.0 + 25.0 * 60.0), "about 3 h 25 min");
    }

    #[test]
    fn data_of_an_earlier_run_counts_as_done_and_not_as_speed() {
        let mut meter = Meter::new(100);
        meter.enabled = false;
        // The first report of a file is what an earlier run left: 40 bytes.
        meter.received(40);
        meter.received(60);
        assert_eq!((meter.earlier, meter.current), (40, 60));
        assert_eq!(meter.samples.back().unwrap().1, 20);
        meter.finish(70);
        assert_eq!(
            (meter.finished, meter.current, meter.started),
            (70, 0, false)
        );
        // The speed is measured again for the next file, and small files
        // are not measured at all.
        assert!(meter.samples.is_empty());
        meter.received_small(0);
        meter.received_small(5);
        assert!(meter.samples.is_empty() && meter.current == 5);
        meter.finish(0);

        // A file that was complete on disk gives no report at all.
        meter.finish(30);
        assert_eq!((meter.finished, meter.earlier), (100, 70));
        // Two reports within the warm-up time give no speed yet.
        assert_eq!(meter.speed(), None);
    }
}
