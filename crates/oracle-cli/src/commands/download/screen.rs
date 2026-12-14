//! The screen where the user picks the builds to download.
//!
//! The screen has four parts:
//!
//! - The header shows the device of the saved list, the download location
//!   with its free space, the size of the selection and the use case.
//! - The list shows the builds in three groups: the essential models that
//!   run, the other models that run, and the models that do not run. The
//!   presets select in the first group, the first two, or all three, one
//!   build of each model.
//! - The details describe the build under the cursor: its file, how it
//!   runs, the model, and what the catalogue records about its publisher.
//!   The likes are followed by their source: a fetch from Hugging Face with
//!   its age, or the list that is built into the program.
//! - The last two lines name the keys.
//!
//! [`State`] holds what the screen shows and changes only through
//! [`State::apply`]. [`State::render`] turns it into lines of text. Neither
//! touches the terminal, so both are tested without one. [`run`] connects
//! them to the terminal.

use std::io::{self, Write};

use crossterm::cursor::MoveTo;
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::queue;
use crossterm::style::Print;
use crossterm::terminal::{self, Clear, ClearType};
use oracle_core::Gib;
use oracle_core::catalogue::Credibility;
use oracle_core::select::{self, Candidate, Preset, UseCase};

use crate::format::{clip, fit_status, plural};
use crate::style::{Painter, Style};
use crate::terminal::{enter_full_screen, restore_terminal};

/// The lines above the list: title, location, selection, use case, a rule
/// and the column heading.
const HEADER_LINES: usize = 6;
/// The lines below the list: the title of the details, four lines of
/// details, a rule and two lines of key help.
const FOOTER_LINES: usize = 8;
/// The fewest columns of a window in which the screen is drawn.
const MIN_WIDTH: usize = 72;
/// The fewest rows of a window in which the screen is drawn: the header,
/// the footer and three rows of the list.
const MIN_HEIGHT: usize = HEADER_LINES + FOOTER_LINES + 3;
/// The width of the text before the model of a row, as in ` > [x] `.
const MARK_WIDTH: usize = 7;
/// The width of the build column.
const BUILD_WIDTH: usize = 22;
/// The narrowest window that has the build column.
const BUILD_MIN_WINDOW: usize = 100;
/// The width of the size column, as in ` 123.4 GiB`.
const SIZE_WIDTH: usize = 10;
/// The width of the widest status text.
const STATUS_WIDTH: usize = 17;
/// The width of the label of a line of details, as in ` File   `.
const DETAIL_INDENT: usize = 8;

/// A group of the list. The groups are the sets that the presets select.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    /// Builds that run, of models that the catalogue flags as essential.
    Essential,
    /// Builds that run, of the other models.
    Supported,
    /// The default build of each model that does not run.
    Unsupported,
}

impl Group {
    /// Returns the group of `candidate`.
    fn of(candidate: &Candidate<'_>) -> Self {
        match (candidate.is_supported(), candidate.model().is_essential()) {
            (true, true) => Self::Essential,
            (true, false) => Self::Supported,
            (false, _) => Self::Unsupported,
        }
    }

    /// Returns the heading of the group.
    fn title(self) -> &'static str {
        match self {
            Self::Essential => "Essential models that run",
            Self::Supported => "Other models that run",
            Self::Unsupported => "Models that do not run",
        }
    }
}

/// One row of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    /// The heading of a group, with its selected and its listed builds.
    Heading {
        group: Group,
        selected: usize,
        total: usize,
    },
    /// The candidate at this position.
    Build(usize),
}

/// A change to the screen, produced by a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    /// Select or deselect the build under the cursor.
    Toggle,
    /// Replace the selection with a preset.
    Select(Preset),
    /// Deselect every build.
    Clear,
    NextUseCase,
    EditLocation,
    /// Add a character to the location that is being edited.
    Insert(char),
    /// Remove the last character of the location that is being edited.
    Delete,
    /// Accept: the edited location, or the selection for download.
    Accept,
    /// Cancel: the edit of the location, or the whole screen.
    Cancel,
    /// Stop the command: Ctrl-C, in the list and in the editor.
    Interrupt,
}

/// What the screen does after an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Flow {
    /// Stay on the screen.
    Continue,
    /// Leave the screen and download the selection.
    Download,
    /// Leave the screen without a download.
    Quit,
    /// Leave the screen and stop the command.
    Interrupt,
}

/// What the selection screen shows: the builds, the selection, the cursor
/// and the download location.
#[derive(Clone, Debug)]
pub(crate) struct State<'a> {
    candidates: Vec<Candidate<'a>>,
    selected: Vec<bool>,
    usecase: UseCase,
    /// The position of the cursor among the visible builds.
    cursor: usize,
    /// The position of the first row of the list that is drawn.
    offset: usize,
    machine: String,
    location: String,
    /// The text of the location while the user edits it.
    edit: Option<String>,
    free: Option<Gib>,
    /// Why the location cannot take the selection, after Enter found it.
    problem: Option<String>,
    /// How long ago the likes of the live models were fetched, such as
    /// `12 min ago`.
    fetched: Option<String>,
}

impl<'a> State<'a> {
    /// Creates the screen for `candidates`, with the builds of `preset`
    /// selected.
    ///
    /// `machine` describes the machine the list was made for. `location` is
    /// the download location as the user sees it. `fetched` says how long
    /// ago the likes were fetched from Hugging Face, such as `12 min ago`,
    /// and is `None` when no model has live numbers.
    pub(crate) fn new(
        candidates: Vec<Candidate<'a>>,
        preset: Preset,
        usecase: UseCase,
        machine: &str,
        location: &str,
        fetched: Option<&str>,
    ) -> Self {
        let selected = select::preselect(&candidates, preset, usecase);
        Self {
            candidates,
            selected,
            usecase,
            cursor: 0,
            offset: 0,
            machine: machine.to_owned(),
            location: location.to_owned(),
            edit: None,
            free: None,
            problem: None,
            fetched: fetched.map(str::to_owned),
        }
    }

    /// Returns the download location as the user typed it.
    pub(crate) fn location(&self) -> &str {
        &self.location
    }

    /// Sets the free space of the download location, when it is known.
    pub(crate) fn set_free(&mut self, free: Option<Gib>) {
        self.free = free;
    }

    /// Sets why the location cannot take the selection. The text is shown
    /// until the next key.
    pub(crate) fn set_problem(&mut self, problem: String) {
        self.problem = Some(problem);
    }

    /// Returns true while the user edits the download location.
    pub(crate) fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    /// Returns, for each candidate, whether it is selected.
    pub(crate) fn selected(&self) -> &[bool] {
        &self.selected
    }

    /// Returns the candidates, in the order of [`Self::selected`].
    #[cfg(test)]
    pub(crate) fn candidates(&self) -> &[Candidate<'a>] {
        &self.candidates
    }

    /// Returns the positions of the candidates of the current use case,
    /// group by group. The order inside a group is that of the saved list.
    fn visible(&self) -> Vec<usize> {
        let mut visible: Vec<usize> = (0..self.candidates.len())
            .filter(|&i| self.usecase.includes(self.candidates[i].model().category()))
            .collect();
        visible.sort_by_key(|&i| Group::of(&self.candidates[i]));
        visible
    }

    /// Returns the rows of the list: each visible build, and a heading
    /// before the first build of each group.
    fn rows(&self) -> Vec<Row> {
        let visible = self.visible();
        let group = |i: usize| Group::of(&self.candidates[i]);
        let mut rows = Vec::with_capacity(visible.len() + 3);
        for (position, &i) in visible.iter().enumerate() {
            if position == 0 || group(visible[position - 1]) != group(i) {
                let members = || visible.iter().filter(|&&j| group(j) == group(i));
                rows.push(Row::Heading {
                    group: group(i),
                    selected: members().filter(|&&j| self.selected[j]).count(),
                    total: members().count(),
                });
            }
            rows.push(Row::Build(i));
        }
        rows
    }

    /// Returns the number of selected builds and their total size.
    fn selection(&self) -> (usize, Gib) {
        let count = self.selected.iter().filter(|selected| **selected).count();
        (
            count,
            select::selected_size(&self.candidates, &self.selected),
        )
    }

    /// Applies `action`. `page` is the number of builds the list shows.
    pub(crate) fn apply(&mut self, action: Action, page: usize) -> Flow {
        self.problem = None;
        if let Some(text) = &mut self.edit {
            match action {
                Action::Insert(c) => text.push(c),
                Action::Delete => {
                    text.pop();
                }
                Action::Accept => {
                    let text = text.trim().to_owned();
                    if !text.is_empty() {
                        self.location = text;
                    }
                    self.edit = None;
                }
                Action::Cancel => self.edit = None,
                Action::Interrupt => return Flow::Interrupt,
                _ => {}
            }
            return Flow::Continue;
        }

        let visible = self.visible();
        let last = visible.len().saturating_sub(1);
        match action {
            Action::Up => self.cursor = self.cursor.saturating_sub(1),
            Action::Down => self.cursor = (self.cursor + 1).min(last),
            Action::PageUp => self.cursor = self.cursor.saturating_sub(page.max(1)),
            Action::PageDown => self.cursor = (self.cursor + page.max(1)).min(last),
            Action::First => self.cursor = 0,
            Action::Last => self.cursor = last,
            Action::Toggle => {
                if let Some(&i) = visible.get(self.cursor) {
                    self.selected[i] = !self.selected[i];
                }
            }
            Action::Select(preset) => {
                self.selected = select::preselect(&self.candidates, preset, self.usecase);
            }
            Action::Clear => self.selected.fill(false),
            Action::NextUseCase => {
                let position = UseCase::ALL.iter().position(|u| *u == self.usecase);
                self.usecase = UseCase::ALL[(position.unwrap_or(0) + 1) % UseCase::ALL.len()];
                // A build that is no longer listed must not be downloaded.
                for i in 0..self.candidates.len() {
                    if !self.usecase.includes(self.candidates[i].model().category()) {
                        self.selected[i] = false;
                    }
                }
                self.cursor = 0;
            }
            Action::EditLocation => self.edit = Some(self.location.clone()),
            Action::Accept => {
                if self.selection().0 > 0 {
                    return Flow::Download;
                }
            }
            Action::Cancel => return Flow::Quit,
            Action::Interrupt => return Flow::Interrupt,
            Action::Insert(_) | Action::Delete => {}
        }
        self.scroll(page);
        Flow::Continue
    }

    /// Moves the drawn part of the list so that it holds the cursor.
    ///
    /// The heading of a group is drawn with the first build of the group
    /// when the list has room for both.
    fn scroll(&mut self, page: usize) {
        let page = page.max(1);
        let rows = self.rows();
        let line = self
            .visible()
            .get(self.cursor)
            .and_then(|&i| rows.iter().position(|row| *row == Row::Build(i)));
        let Some(line) = line else {
            self.offset = 0;
            return;
        };
        let under_heading = line > 0 && matches!(rows[line - 1], Row::Heading { .. });
        let top = if page > 1 && under_heading {
            line - 1
        } else {
            line
        };
        if top < self.offset {
            self.offset = top;
        } else if line >= self.offset + page {
            self.offset = line + 1 - page;
        }
        // A window that grew shows the rows above, and no empty rows below
        // the end of the list. The cursor stays in view.
        self.offset = self.offset.min(rows.len().saturating_sub(page));
    }

    /// Returns the number of rows the list shows in a window of `height`.
    pub(crate) fn page(height: usize) -> usize {
        height.saturating_sub(HEADER_LINES + FOOTER_LINES)
    }

    /// Draws the screen as lines for a window of `width` by `height`.
    pub(crate) fn render(&self, width: usize, height: usize, paint: Painter) -> Vec<String> {
        if !fits(width, height) {
            let leave = if self.is_editing() {
                "Press Esc, then q to leave."
            } else {
                "Press q to leave."
            };
            return vec![
                "The window is too small for the list.".to_owned(),
                format!("It needs {MIN_WIDTH} columns and {MIN_HEIGHT} rows. {leave}"),
            ];
        }
        let label = |text: &str| paint.paint(Style::DIM, format!(" {text:<9} "));
        let rule = || paint.paint(Style::DIM, format!(" {}", "─".repeat(width - 2)));
        let (count, size) = self.selection();
        let mut lines = vec![format!(
            " {}{}",
            paint.paint(Style::BOLD, "sea-oracle download"),
            paint.paint(
                Style::DIM,
                format!("  for {}", clip(&self.machine, width - 26))
            )
        )];

        lines.push(match &self.edit {
            Some(text) => format!(
                "{}{}{}",
                label("Location"),
                paint.paint(Style::YELLOW, format!("{}_", clip_left(text, width - 44))),
                paint.paint(Style::DIM, "  Enter accepts, Esc cancels")
            ),
            None => {
                let free = self
                    .free
                    .map_or_else(String::new, |free| format!("  {free:.1} GiB free"));
                format!(
                    "{}{}{}",
                    label("Location"),
                    clip_left(&self.location, width - 32),
                    paint.paint(Style::DIM, free)
                )
            }
        });

        let selected = format!("{}, {size:.1} GiB", plural(count, "build"));
        // The label takes 11 columns, and two spaces follow the selection.
        let room = width.saturating_sub(selected.chars().count() + 13);
        let mut selection = format!(
            "{}{}",
            label("Selected"),
            paint.paint(Style::BOLD, selected)
        );
        if let Some(problem) = &self.problem {
            selection.push_str(&paint.paint(Style::RED, format!("  {}", clip(problem, room))));
        } else if self.free.is_some_and(|free| size > free) {
            selection.push_str(&paint.paint(Style::RED, "  more than the free space"));
        }
        lines.push(selection);

        let usecases: Vec<String> = UseCase::ALL
            .iter()
            .map(|usecase| {
                if *usecase == self.usecase {
                    paint.paint(Style::CYAN, format!("[{}]", usecase.name()))
                } else {
                    paint.paint(Style::DIM, format!(" {} ", usecase.name()))
                }
            })
            .collect();
        lines.push(format!("{}{}", label("Use case"), usecases.join(" ")));
        lines.push(rule());

        // A row is: mark, model, build (in a wide window), size, status.
        let build_width = if width >= BUILD_MIN_WINDOW {
            BUILD_WIDTH
        } else {
            0
        };
        let build_column = if build_width > 0 { build_width + 2 } else { 0 };
        let model_width =
            width - (MARK_WIDTH + build_column + 2 + SIZE_WIDTH + 2 + STATUS_WIDTH + 1);
        let build_heading = if build_width > 0 {
            format!("  {:<build_width$}", "BUILD")
        } else {
            String::new()
        };
        lines.push(paint.paint(
            Style::DIM,
            format!(
                "{:MARK_WIDTH$}{:<model_width$}{build_heading}  {:>SIZE_WIDTH$}  {}",
                "", "MODEL", "SIZE", "HOW IT RUNS"
            ),
        ));

        let rows = self.rows();
        let visible = self.visible();
        let current = visible.get(self.cursor).copied();
        for line in self.offset..self.offset + Self::page(height) {
            lines.push(match rows.get(line) {
                Some(Row::Heading {
                    group,
                    selected,
                    total,
                }) => format!(
                    " {}{}",
                    paint.paint(Style::BOLD, group.title()),
                    paint.paint(Style::DIM, format!("  {selected} of {total} selected"))
                ),
                Some(Row::Build(i)) => {
                    self.row(*i, Some(*i) == current, model_width, build_width, paint)
                }
                None => String::new(),
            });
        }

        match current {
            Some(i) => {
                let position = format!("build {} of {}", self.cursor + 1, visible.len());
                lines.extend(self.details(i, &position, width, paint));
            }
            None => {
                lines.push(rule());
                lines.push(paint.paint(Style::DIM, " No model has this use case."));
                lines.extend([String::new(), String::new(), String::new()]);
            }
        }
        lines.push(rule());
        if self.is_editing() {
            let text = " Type the folder for the downloads. A leading ~ is your home folder.";
            lines.push(paint.paint(Style::DIM, text));
            lines.push(keys(&[("Enter", "accept"), ("Esc", "cancel")], paint));
        } else {
            let moving = [
                ("Up/Down", "move"),
                ("Space", "select"),
                ("Enter", "download"),
                ("q", "quit"),
            ];
            let choosing = [
                ("e", "essential"),
                ("s", "supported"),
                ("a", "all"),
                ("n", "none"),
                ("u", "use case"),
                ("l", "location"),
            ];
            lines.push(keys(&moving, paint));
            lines.push(keys(&choosing, paint));
        }
        lines
    }

    /// Draws the row of candidate `i`.
    ///
    /// The row under the cursor is drawn as one highlighted bar. `build_width`
    /// is zero in a window that is too narrow for the build column.
    fn row(
        &self,
        i: usize,
        current: bool,
        model_width: usize,
        build_width: usize,
        paint: Painter,
    ) -> String {
        let candidate = &self.candidates[i];
        let mark = if self.selected[i] { "[x]" } else { "[ ]" };
        let id = clip(candidate.model().id(), model_width);
        let pad = " ".repeat(model_width - id.chars().count());
        let build = if build_width > 0 {
            format!(
                "  {:<build_width$}",
                clip_left(&build_label(candidate), build_width)
            )
        } else {
            String::new()
        };
        let size = format!("{:.1} GiB", Gib::from_bytes(candidate.bytes() as f64));
        let (style, status, _) = fit_status(candidate.fit());
        if current {
            let line =
                format!(" > {mark} {id}{pad}{build}  {size:>SIZE_WIDTH$}  {status:<STATUS_WIDTH$}");
            return paint.paint(Style::SELECTED, line);
        }
        let (publisher, name) = match id.split_once('/') {
            Some((publisher, name)) => (format!("{publisher}/"), name),
            None => (String::new(), id.as_str()),
        };
        let (mark, name) = if self.selected[i] {
            (
                paint.paint(Style::GREEN, mark),
                paint.paint(Style::BOLD, name),
            )
        } else {
            (paint.paint(Style::DIM, mark), name.to_owned())
        };
        format!(
            "   {mark} {}{name}{pad}{}  {size:>SIZE_WIDTH$}  {}",
            paint.paint(Style::DIM, publisher),
            paint.paint(Style::DIM, build),
            paint.paint(style, status)
        )
    }

    /// Draws the details of candidate `i`: a title with the repo id and
    /// `position`, then the file, how the build runs, the model and how far
    /// its publisher can be trusted.
    fn details(&self, i: usize, position: &str, width: usize, paint: Painter) -> [String; 5] {
        let candidate = &self.candidates[i];
        let (model, build) = (candidate.model(), candidate.build());
        let dim = |text: &str| paint.paint(Style::DIM, text);

        // The title is a rule with the repo id on the left and the position
        // on the right: 10 characters of it are rule ends and spaces.
        let id = clip(model.id(), width - position.len() - 13);
        let fill = "─".repeat(width - 10 - id.chars().count() - position.len());
        let title = format!(
            " {} {} {} {} {}",
            dim("──"),
            paint.paint(Style::BOLD, id),
            dim(&fill),
            dim(position),
            dim("──")
        );

        let room = width - DETAIL_INDENT - 1;
        let files = plural(build.files().len(), "file");
        let size = Gib::from_bytes(candidate.bytes() as f64);
        let about_file = format!(" · {} · {files} · {size:.1} GiB", build.format().name());
        let file = clip_left(build.file(), room - about_file.chars().count());

        let (style, _, how) = fit_status(candidate.fit());
        let mut about_run = String::new();
        if let Some(memory) = candidate.memory() {
            about_run.push_str(&format!(" · {memory:.1} GiB in memory"));
        }
        if !candidate.engines().is_empty() {
            about_run.push_str(&format!(" · with {}", candidate.engines().join(", ")));
        }

        let essential = if model.is_essential() {
            "essential"
        } else {
            ""
        };
        let separator = if essential.is_empty() { "" } else { " · " };
        // The likes and the credibility are live, or those of the catalogue.
        let source = match &self.fetched {
            Some(ago) if model.is_live() => format!("fetched {ago}"),
            _ if model.data_date().is_empty() => "built-in list".to_owned(),
            _ => format!("list of {}", model.data_date()),
        };
        let about_model = format!(
            "{separator}{} · {} likes ({source})",
            model.category().name(),
            model.likes()
        );

        let credibility = model.credibility();
        let trust_style = match credibility {
            Credibility::High => Style::GREEN,
            Credibility::Medium => Style::YELLOW,
            Credibility::Low => Style::RED,
        };
        let publisher = if model.is_verified() {
            "publisher is a verified lab"
        } else {
            "publisher not verified"
        };
        let gated = if model.is_gated() {
            " · gated: needs a token"
        } else {
            ""
        };
        [
            title,
            detail("File", Style::BOLD, &file, &about_file, room, paint),
            detail("Runs", style, how, &about_run, room, paint),
            detail("Model", Style::YELLOW, essential, &about_model, room, paint),
            detail(
                "Trust",
                trust_style,
                &format!("credibility {}", credibility.name()),
                &format!(" · {publisher}{gated}"),
                room,
                paint,
            ),
        ]
    }
}

/// Formats one line of the details: a label, a text in `style` and a dim
/// rest. The line is cut to `room` characters after the label.
fn detail(
    label: &str,
    style: Style,
    head: &str,
    rest: &str,
    room: usize,
    paint: Painter,
) -> String {
    let head = clip(head, room);
    let rest = clip(rest, room - head.chars().count());
    let label = format!(" {label:<width$} ", width = DETAIL_INDENT - 2);
    format!(
        "{}{}{}",
        paint.paint(Style::DIM, label),
        paint.paint(style, head),
        paint.paint(Style::DIM, rest)
    )
}

/// Formats a line of key help: each key in bold, followed by what it does.
fn keys(pairs: &[(&str, &str)], paint: Painter) -> String {
    let parts: Vec<String> = pairs
        .iter()
        .map(|(key, effect)| {
            format!(
                "{} {}",
                paint.paint(Style::BOLD, key),
                paint.paint(Style::DIM, effect)
            )
        })
        .collect();
    format!(" {}", parts.join("   "))
}

/// Returns the text of the build column: the file name of a build that is
/// one GGUF file, without its extension, or the format of the files of
/// another build.
fn build_label(candidate: &Candidate<'_>) -> String {
    let build = candidate.build();
    match build.file().strip_suffix(".gguf") {
        Some(stem) => stem.to_owned(),
        None => format!("{} files", build.format().name()),
    }
}

/// Shortens `text` to `width` characters from the left, keeping its end.
///
/// The end of a path is the part the user is typing.
fn clip_left(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.to_owned();
    }
    let kept: String = text.chars().skip(count + 1 - width).collect();
    format!("…{kept}")
}

/// Returns true when a window of `width` columns and `height` rows shows
/// the list.
fn fits(width: usize, height: usize) -> bool {
    width >= MIN_WIDTH && height >= MIN_HEIGHT
}

/// Returns true when `action` may act in a window of `width` columns and
/// `height` rows. A window that is too small shows no list, so it takes
/// only the key that its message names: the one that leaves the screen, or
/// the editor first.
fn acts(action: Action, width: usize, height: usize) -> bool {
    fits(width, height) || matches!(action, Action::Cancel | Action::Interrupt)
}

/// Returns the action of a key, or `None` for a key without one.
///
/// `editing` says whether the user edits the download location, where
/// letters are text and not commands.
pub(crate) fn action(key: KeyEvent, editing: bool) -> Option<Action> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return (key.code == KeyCode::Char('c')).then_some(Action::Interrupt);
    }
    if editing {
        return match key.code {
            KeyCode::Char(c) => Some(Action::Insert(c)),
            KeyCode::Backspace => Some(Action::Delete),
            KeyCode::Enter => Some(Action::Accept),
            KeyCode::Esc => Some(Action::Cancel),
            _ => None,
        };
    }
    match key.code {
        KeyCode::Up | KeyCode::Char('k') => Some(Action::Up),
        KeyCode::Down | KeyCode::Char('j') => Some(Action::Down),
        KeyCode::PageUp => Some(Action::PageUp),
        KeyCode::PageDown => Some(Action::PageDown),
        KeyCode::Home | KeyCode::Char('g') => Some(Action::First),
        KeyCode::End | KeyCode::Char('G') => Some(Action::Last),
        KeyCode::Char(' ') => Some(Action::Toggle),
        KeyCode::Char('e') => Some(Action::Select(Preset::Essential)),
        KeyCode::Char('s') => Some(Action::Select(Preset::Supported)),
        KeyCode::Char('a') => Some(Action::Select(Preset::All)),
        KeyCode::Char('n') => Some(Action::Clear),
        KeyCode::Char('u') => Some(Action::NextUseCase),
        KeyCode::Char('l') => Some(Action::EditLocation),
        KeyCode::Enter => Some(Action::Accept),
        KeyCode::Esc | KeyCode::Char('q') => Some(Action::Cancel),
        _ => None,
    }
}

/// Restores the terminal when dropped, also when the screen stops with an
/// error.
struct Terminal;

impl Drop for Terminal {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Shows the screen until the user accepts the selection or leaves.
///
/// `free` returns the free space of a download location. It is called at
/// the start and each time the user changes the location. `problems`
/// returns why a location cannot take a selection. It is called when the
/// user accepts: with a problem the screen stays open and shows it, so that
/// the selection is not lost.
///
/// # Errors
///
/// Returns an error when the terminal cannot be read or written.
pub(crate) fn run(
    state: &mut State<'_>,
    paint: Painter,
    free: impl Fn(&str) -> Option<Gib>,
    problems: impl Fn(&str, &[bool]) -> Vec<String>,
) -> io::Result<Flow> {
    state.set_free(free(state.location()));
    enter_full_screen()?;
    let _terminal = Terminal;
    let mut out = io::stdout();
    loop {
        let (width, height) = terminal::size()?;
        let (width, height) = (usize::from(width), usize::from(height));
        // The window may have a new size.
        state.scroll(State::page(height));
        queue!(out, MoveTo(0, 0), Clear(ClearType::All))?;
        for (row, line) in state.render(width, height, paint).iter().enumerate() {
            let Ok(row) = u16::try_from(row) else { break };
            queue!(out, MoveTo(0, row), Print(line))?;
        }
        out.flush()?;

        // Any other event, such as a resize, only redraws the screen.
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        let Some(action) =
            action(key, state.is_editing()).filter(|action| acts(*action, width, height))
        else {
            continue;
        };
        let location = state.location().to_owned();
        match state.apply(action, State::page(height)) {
            Flow::Continue => {}
            Flow::Download => {
                let found = problems(state.location(), state.selected());
                if found.is_empty() {
                    return Ok(Flow::Download);
                }
                state.set_problem(found.join(" "));
            }
            flow => return Ok(flow),
        }
        if state.location() != location {
            state.set_free(free(state.location()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{self, plain};
    use oracle_core::catalogue::Catalogue;
    use oracle_core::popularity;
    use oracle_core::store::SavedList;

    /// Returns a catalogue of five models: two security models and three
    /// general ones. The last model does not run on the test machine.
    fn catalogue() -> Catalogue {
        let files = format!(
            "{}sec/one,one.gguf,one.gguf,1073741824,\n\
             sec/two,two.gguf,two.gguf,2147483648,\n\
             gen/three,three.gguf,three.gguf,3221225472,\n\
             gen/four,four.gguf,four.gguf,4294967296,\n\
             lab/a-model-with-a-very-long-name-that-does-not-fit-the-column-of-a-narrow-window,whole repo,a.safetensors,5368709120,\n\
             lab/a-model-with-a-very-long-name-that-does-not-fit-the-column-of-a-narrow-window,whole repo,b.json,0,\n",
            fixtures::FILES
        );
        fixtures::catalogue(
            "sec/one,f,moe,yes,high,9,security-tuned,,\n\
             sec/two,f,moe,,high,8,security-tuned,,\n\
             gen/three,f,moe,yes,high,7,uncensored,,\n\
             gen/four,f,moe,,high,6,stock,,\n\
             lab/a-model-with-a-very-long-name-that-does-not-fit-the-column-of-a-narrow-window,f,moe,,high,5,stock,,\n",
            "sec/one,one.gguf,gguf,1,0,r\n\
             sec/two,two.gguf,gguf,2,0,r\n\
             gen/three,three.gguf,gguf,3,0,r\n\
             gen/four,four.gguf,gguf,4,0,r\n\
             lab/a-model-with-a-very-long-name-that-does-not-fit-the-column-of-a-narrow-window,whole repo,safetensors,5,0,r\n",
            "loader\n",
            "loader,*,gguf,*,yes,yes,\n",
        )
        .with_files(&files)
        .unwrap()
    }

    /// Returns the saved list of a machine that runs the four GGUF models.
    fn saved() -> SavedList {
        let text = concat!(
            "# sea-oracle saved list, version 2, sea-oracle ",
            env!("CARGO_PKG_VERSION"),
            "\n# device: Test machine\n# os: test\n\
                    # arch: test\n# ram_gib: 32.000\n# vram_gib: 24.000\n# shared_memory: no\n\
                    # reserve_gib: 6.000\n# gpu_reserve_gib: 1.000\n# context_gib: 2.000\n\
                    # memory_detected: yes\n\
                    list,model,build_file,fit,memory_gib,engines\n\
                    essential,sec/one,one.gguf,native,1.0,loader\n\
                    essential,gen/three,three.gguf,table-on-disk,2.5,loader;second\n\
                    supported,sec/two,two.gguf,split-with-ram,2.0,loader\n\
                    supported,gen/four,four.gguf,ssd-streaming,,loader\n"
        );
        SavedList::parse(text).unwrap()
    }

    fn state<'a>(catalogue: &'a Catalogue, saved: &'a SavedList) -> State<'a> {
        State::new(
            select::candidates(catalogue, saved),
            Preset::Essential,
            UseCase::All,
            "Test machine",
            "~/models",
            None,
        )
    }

    fn picked(state: &State<'_>) -> Vec<String> {
        state
            .candidates()
            .iter()
            .zip(state.selected())
            .filter(|(_, selected)| **selected)
            .map(|(c, _)| c.model().id().to_owned())
            .collect()
    }

    #[test]
    fn the_screen_starts_with_the_preset_and_toggles_builds() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        assert_eq!(picked(&state), ["sec/one", "gen/three"]);

        // The cursor starts on the first build. Space deselects it.
        assert_eq!(state.apply(Action::Toggle, 5), Flow::Continue);
        assert_eq!(picked(&state), ["gen/three"]);
        state.apply(Action::Down, 5);
        state.apply(Action::Down, 5);
        state.apply(Action::Toggle, 5);
        assert_eq!(picked(&state), ["gen/three", "sec/two"]);
    }

    #[test]
    fn presets_replace_the_selection() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Select(Preset::Supported), 5);
        assert_eq!(picked(&state).len(), 4);
        state.apply(Action::Select(Preset::All), 5);
        assert_eq!(picked(&state).len(), 5);
        state.apply(Action::Clear, 5);
        assert!(picked(&state).is_empty());
        // Nothing is selected, so Enter does not start a download.
        assert_eq!(state.apply(Action::Accept, 5), Flow::Continue);
        state.apply(Action::Toggle, 5);
        assert_eq!(state.apply(Action::Accept, 5), Flow::Download);
        assert_eq!(state.apply(Action::Cancel, 5), Flow::Quit);
        assert_eq!(state.apply(Action::Interrupt, 5), Flow::Interrupt);
    }

    #[test]
    fn the_use_case_filters_the_list_and_drops_hidden_selections() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Select(Preset::All), 5);
        state.apply(Action::NextUseCase, 5);
        assert_eq!(picked(&state), ["sec/one", "sec/two"]);
        let lines = state.render(100, 20, plain()).join("\n");
        assert!(lines.contains("[security]"));
        assert!(lines.contains("sec/two") && !lines.contains("gen/four"));
        assert!(lines.contains("2 builds, 3.0 GiB"));

        state.apply(Action::NextUseCase, 5);
        assert!(picked(&state).is_empty());
        let lines = state.render(100, 20, plain()).join("\n");
        assert!(lines.contains("[coding]") && lines.contains("gen/four"));
    }

    #[test]
    fn the_cursor_stays_in_the_list_and_the_list_scrolls() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Up, 2);
        assert_eq!((state.cursor, state.offset), (0, 0));
        // The list has eight rows: three headings and five builds. The last
        // build is row 7, and a page of two rows then starts at row 6.
        state.apply(Action::Last, 2);
        assert_eq!((state.cursor, state.offset), (4, 6));
        state.apply(Action::Down, 2);
        assert_eq!(state.cursor, 4);
        // The third build is the first of its group, so its heading in row
        // 3 is drawn with it.
        state.apply(Action::PageUp, 2);
        assert_eq!((state.cursor, state.offset), (2, 3));
        state.apply(Action::First, 2);
        assert_eq!((state.cursor, state.offset), (0, 0));
        state.apply(Action::PageDown, 2);
        assert_eq!((state.cursor, state.offset), (2, 3));
        // A page of one row has no room for the heading.
        state.apply(Action::First, 1);
        assert_eq!((state.cursor, state.offset), (0, 1));
        // At the end of the list, a window that grows shows the rows above.
        state.apply(Action::Last, 2);
        state.scroll(4);
        assert_eq!((state.cursor, state.offset), (4, 4));
        state.scroll(20);
        assert_eq!(state.offset, 0);
    }

    #[test]
    fn the_location_is_edited_in_place() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::EditLocation, 5);
        assert!(state.is_editing());
        // While editing, letters are text. A cancelled edit changes nothing.
        state.apply(Action::Delete, 5);
        state.apply(Action::Insert('q'), 5);
        assert!(state.render(100, 20, plain())[1].contains("~/modelq_"));
        state.apply(Action::Cancel, 5);
        assert_eq!(state.location(), "~/models");

        state.apply(Action::EditLocation, 5);
        for c in "/2".chars() {
            state.apply(Action::Insert(c), 5);
        }
        assert_eq!(state.apply(Action::Accept, 5), Flow::Continue);
        assert_eq!(state.location(), "~/models/2");
        assert!(!state.is_editing());
        // Ctrl-C in the editor stops the command, as in the list.
        state.apply(Action::EditLocation, 5);
        assert_eq!(state.apply(Action::Interrupt, 5), Flow::Interrupt);
    }

    #[test]
    fn the_header_shows_the_device_the_location_and_the_total() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.set_free(Some(Gib::new(3.5)));
        let lines = state.render(100, 24, plain());
        assert_eq!(lines.len(), 24);
        assert_eq!(lines[0], " sea-oracle download  for Test machine");
        assert_eq!(lines[1], " Location  ~/models  3.5 GiB free");
        // 1 GiB and 3 GiB are selected, which is more than the 3.5 GiB free.
        assert_eq!(
            lines[2],
            " Selected  2 builds, 4.0 GiB  more than the free space"
        );
        assert_eq!(lines[3], " Use case  [all]  security   coding ");
        assert_eq!(lines[4], format!(" {}", "─".repeat(98)));
        assert!(lines.iter().all(|line| line.chars().count() <= 100));
        // What Enter found is shown in place of the hint, until the next key.
        state.set_problem("The location has too little free space for 4.0 GiB.".to_owned());
        assert_eq!(
            state.render(100, 24, plain())[2],
            " Selected  2 builds, 4.0 GiB  The location has too little free space for 4.0 GiB."
        );
        let narrow = state.render(72, 24, plain());
        assert!(narrow[2].ends_with('…') && narrow[2].chars().count() <= 72);
        state.apply(Action::Down, 5);
        assert_eq!(
            state.render(100, 24, plain())[2],
            " Selected  2 builds, 4.0 GiB  more than the free space"
        );
    }

    #[test]
    fn the_list_is_grouped_and_a_wide_window_has_the_build_column() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Down, 10);
        let lines = state.render(100, 24, plain());
        let columns: Vec<&str> = lines[5].split_whitespace().collect();
        assert_eq!(columns, ["MODEL", "BUILD", "SIZE", "HOW", "IT", "RUNS"]);
        assert_eq!(lines[6], " Essential models that run  2 of 2 selected");
        // The columns of a window of 100: 37 for the model, 22 for the
        // build, 10 for the size.
        assert_eq!(
            lines[7],
            format!(
                "   [x] {:<37}  {:<22}  {:>10}  runs natively",
                "sec/one", "one", "1.0 GiB"
            )
        );
        // The cursor is on the second build. Its row is one bar that ends
        // at the last column but one.
        assert!(lines[8].starts_with(" > [x] gen/three"));
        assert!(lines[8].ends_with("3.0 GiB  table on disk    "));
        assert_eq!(lines[8].chars().count(), 99);
        assert_eq!(lines[9], " Other models that run  0 of 2 selected");
        assert!(lines[10].starts_with("   [ ] sec/two"));
        assert!(lines[11].ends_with("4.0 GiB  SSD streaming"));
        assert_eq!(lines[12], " Models that do not run  0 of 1 selected");
        assert!(lines[13].ends_with(&format!(
            "{:<22}  {:>10}  does not run",
            "safetensors files", "5.0 GiB"
        )));
        assert_eq!(lines[14], "");

        // A narrow window has no build column.
        let narrow = state.render(MIN_WIDTH, 24, plain());
        assert!(!narrow[5].contains("BUILD"));
        assert_eq!(
            narrow[7],
            format!("   [x] {:<33}  {:>10}  runs natively", "sec/one", "1.0 GiB")
        );
    }

    #[test]
    fn the_details_describe_the_build_under_the_cursor() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Down, 10);
        let lines = state.render(100, 24, plain());
        // The title is as wide as the rules: 99 characters.
        let title = format!(" ── gen/three {} build 2 of 5 ──", "─".repeat(69));
        assert_eq!(lines[16], title);
        assert_eq!(title.chars().count(), 99);
        assert_eq!(lines[17], " File   three.gguf · gguf · 1 file · 3.0 GiB");
        assert_eq!(
            lines[18],
            " Runs   with the lookup table on disk · 2.5 GiB in memory · with loader, second"
        );
        assert_eq!(
            lines[19],
            " Model  essential · uncensored · 7 likes (built-in list)"
        );
        assert_eq!(
            lines[20],
            " Trust  credibility high · publisher not verified"
        );
        assert_eq!(lines[21], format!(" {}", "─".repeat(98)));
        assert_eq!(
            lines[22],
            " Up/Down move   Space select   Enter download   q quit"
        );

        // The last build does not run, is not essential and has two files.
        state.apply(Action::Last, 10);
        let lines = state.render(100, 24, plain());
        assert_eq!(
            lines[17],
            " File   whole repo · safetensors · 2 files · 5.0 GiB"
        );
        assert_eq!(lines[18], " Runs   not on the device of this list");
        assert_eq!(lines[19], " Model  stock · 5 likes (built-in list)");
    }

    #[test]
    fn live_likes_name_their_age_and_set_the_credibility() {
        let folder = fixtures::temp("screen");
        let path = folder.join("likes.csv");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            &path,
            "model,likes,downloads_all_time\ngen/three,150,20000\n",
        )
        .unwrap();
        // The numbers were saved just now, so nothing is fetched.
        let live = popularity::current(&catalogue(), &path, || panic!("a fetch was started"));
        std::fs::remove_dir_all(&folder).unwrap();

        let catalogue = catalogue().with_popularity(&live.unwrap());
        let saved = saved();
        let mut state = State::new(
            select::candidates(&catalogue, &saved),
            Preset::Essential,
            UseCase::All,
            "Test machine",
            "~/models",
            Some("12 min ago"),
        );
        state.apply(Action::Down, 10);
        let lines = state.render(100, 24, plain());
        assert_eq!(
            lines[19],
            " Model  essential · uncensored · 150 likes (fetched 12 min ago)"
        );
        assert_eq!(
            lines[20],
            " Trust  credibility medium · publisher not verified"
        );
        // A model without live numbers keeps those of the catalogue.
        state.apply(Action::Up, 10);
        let lines = state.render(100, 24, plain());
        assert_eq!(
            lines[19],
            " Model  essential · security-tuned · 9 likes (built-in list)"
        );
    }

    #[test]
    fn long_names_are_cut_and_a_small_window_says_so() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Last, 10);
        let lines = state.render(MIN_WIDTH, 24, plain());
        assert!(lines[13].contains("lab/a-model-with-a-very-long-n") && lines[13].contains('…'));
        assert!(lines[16].contains('…') && lines[16].ends_with(" build 5 of 5 ──"));
        assert!(lines.iter().all(|line| line.chars().count() <= MIN_WIDTH));
        assert!(state.render(40, 24, plain())[0].contains("too small"));
        assert!(state.render(100, MIN_HEIGHT - 1, plain())[0].contains("too small"));
        assert_eq!(clip_left("/a/long/path", 6), "…/path");
    }

    #[test]
    fn a_window_that_is_too_small_takes_only_the_key_that_leaves() {
        for action in [Action::Toggle, Action::Accept, Action::Select(Preset::All)] {
            assert!(acts(action, MIN_WIDTH, MIN_HEIGHT));
            assert!(!acts(action, MIN_WIDTH - 1, MIN_HEIGHT));
            assert!(!acts(action, MIN_WIDTH, MIN_HEIGHT - 1));
        }
        assert!(acts(Action::Cancel, 10, 5));
        assert!(acts(Action::Interrupt, 10, 5));
    }

    #[test]
    fn keys_are_commands_in_the_list_and_text_in_the_location() {
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(action(key(KeyCode::Char(' ')), false), Some(Action::Toggle));
        assert_eq!(action(key(KeyCode::Char('q')), false), Some(Action::Cancel));
        assert_eq!(
            action(key(KeyCode::Char('q')), true),
            Some(Action::Insert('q'))
        );
        assert_eq!(action(key(KeyCode::Enter), true), Some(Action::Accept));
        assert_eq!(action(key(KeyCode::Char('x')), false), None);
        let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(action(ctrl_c, true), Some(Action::Interrupt));
        assert_eq!(action(ctrl_c, false), Some(Action::Interrupt));
    }
}
