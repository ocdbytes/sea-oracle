//! The screen where the user picks the builds to download.
//!
//! The screen has four parts:
//!
//! - The header shows the device of the saved list, the download location
//!   with its free space, the size of the selection and the filters.
//! - The list shows the builds in three groups: the essential models that
//!   run, the other models that run, and the models that do not run. The
//!   presets select shown builds in the first group, the first two, or all
//!   three, one build of each model.
//! - The details describe the build under the cursor: its file, how it
//!   runs, the model, and what the catalogue records about its publisher.
//!   The likes are followed by their source: a fetch from Hugging Face with
//!   its age, or the list that is built into the program.
//! - The last two lines name the keys.
//!
//! [`State`] holds what the screen shows. [`State::apply`] handles keys and
//! [`State::render`] turns the state into lines of text. Neither touches the
//! terminal; [`run`] connects them to it.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::task::Poll;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use oracle_core::Gib;
use oracle_core::catalogue::Credibility;
use oracle_core::fit::Fit;
use oracle_core::popularity::{Popularity, Refresh};
use oracle_core::select::{self, Candidate, Preset, UseCase};

use crate::format::{clip, fit_status, plural};
use crate::style::{Style, paint};
use crate::tui::{Screen, heading, single_line};

/// The lines above the list: title, location, selection, use case and fit,
/// search, and the column heading.
const HEADER_LINES: usize = 6;
/// A rule and two lines of key help.
const FOOTER_LINES: usize = 3;
const DETAIL_LINES: usize = 5;
/// The fewest columns of a window in which the screen is drawn.
const MIN_WIDTH: usize = 60;
const SIDE_BY_SIDE: usize = 122;
/// The fewest rows of a window in which the screen is drawn: the header,
/// the footer and three rows of the list.
const MIN_HEIGHT: usize = HEADER_LINES + FOOTER_LINES + 3;
/// The width of the text before the model of a row, as in ` > [x] `.
const MARK_WIDTH: usize = 7;
/// The width of the build column.
const BUILD_WIDTH: usize = 22;
const FULL_LIST_WIDTH: usize = 100;
const COMPACT_STATUS_WIDTH: usize = 11;
/// The width of the size column, as in ` 123.4 GiB`.
const SIZE_WIDTH: usize = 10;
/// The width of the widest status text.
const STATUS_WIDTH: usize = 17;
/// The width of the label of a line of details, as in ` File   `.
const DETAIL_INDENT: usize = 8;
/// How often the screen checks for popularity while a refresh is pending.
const POPULARITY_POLL: Duration = Duration::from_millis(150);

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
pub enum Action {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    /// Select or deselect the build under the cursor.
    Toggle,
    /// Replace the selection among the shown builds with a preset.
    Select(Preset),
    /// Deselect every build, including hidden builds.
    Clear,
    Undo,
    Details,
    Help,
    NextUseCase,
    ToggleFit,
    EditLocation,
    EditSearch,
    /// Add a character to the active editor.
    Insert(char),
    /// Remove the last character in the active editor.
    Delete,
    /// Accept the edit, or review the selection.
    Accept,
    /// Cancel the edit, or leave the screen.
    Cancel,
    /// Stop the command: Ctrl-C, in the list and in either editor.
    Interrupt,
}

/// What the screen does after an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// Stay on the screen.
    Continue,
    /// Leave the screen to review the selection.
    Download,
    /// Leave the screen without a download.
    Quit,
    /// Leave the screen and stop the command.
    Interrupt,
}

#[derive(Clone, Debug)]
enum Edit {
    Location(String),
    Search {
        text: String,
        cursor: usize,
        offset: usize,
    },
}

#[derive(Clone, Debug)]
enum Undo {
    Toggle(usize),
    Batch(Vec<bool>),
}

/// What the selection screen shows: the builds, the selection, the cursor
/// and the download location.
#[derive(Clone, Debug)]
pub struct State<'a> {
    candidates: Vec<Candidate<'a>>,
    selected: Vec<bool>,
    usecase: UseCase,
    native_only: bool,
    query: String,
    /// The indices of the shown candidates, ordered by group.
    visible: Vec<usize>,
    /// The position of the cursor among the visible builds.
    cursor: usize,
    /// The position of the first row of the list that is drawn.
    offset: usize,
    machine: String,
    location: OsString,
    edit: Option<Edit>,
    free: Option<Gib>,
    notice: Option<&'static str>,
    undo: Option<Undo>,
    details: Option<bool>,
    help: bool,
    popularity: Option<Popularity>,
}

impl<'a> State<'a> {
    /// Creates the screen for `candidates` with no builds selected.
    ///
    /// `machine` describes the machine the list was made for. `location` is
    /// the editable download location, before any display sanitization.
    /// `popularity` holds available counts from Hugging Face.
    pub fn new(
        candidates: Vec<Candidate<'a>>,
        usecase: UseCase,
        machine: &str,
        location: &OsStr,
        popularity: Option<Popularity>,
    ) -> Self {
        let mut state = Self {
            selected: vec![false; candidates.len()],
            candidates,
            usecase,
            native_only: false,
            query: String::new(),
            visible: Vec::new(),
            cursor: 0,
            offset: 0,
            machine: machine.to_owned(),
            location: location.to_owned(),
            edit: None,
            free: None,
            notice: None,
            undo: None,
            details: None,
            help: false,
            popularity,
        };
        state.filter();
        state
    }

    /// Returns the download location as the user typed it.
    pub fn location(&self) -> &OsStr {
        &self.location
    }

    /// Sets the free space of the download location, when it is known.
    pub(crate) fn set_free(&mut self, free: Option<Gib>) {
        self.free = free;
    }

    /// Restores the picks of an interrupted download before opening review.
    pub fn restore_selection(&mut self, selected: Vec<bool>) {
        self.selected = selected;
    }

    /// Selected candidates, including the ones hidden by browse filters.
    pub fn picks(&self) -> impl Iterator<Item = (usize, &Candidate<'a>, bool)> {
        self.candidates
            .iter()
            .enumerate()
            .filter(|(index, _)| self.selected[*index])
            .map(|(index, candidate)| (index, candidate, self.visible.contains(&index)))
    }

    pub fn remove_pick(&mut self, index: usize) {
        self.selected[index] = false;
        self.undo = Some(Undo::Toggle(index));
    }

    /// Returns true while the user edits the location or the search.
    pub(crate) fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    /// Returns, for each candidate, whether it is selected.
    pub fn selected(&self) -> &[bool] {
        &self.selected
    }

    /// Returns the candidates, in the order of [`Self::selected`].
    pub fn candidates(&self) -> &[Candidate<'a>] {
        &self.candidates
    }

    /// Refreshes the shown builds without changing the selection.
    fn filter(&mut self) {
        let query = match &self.edit {
            Some(Edit::Search { text, .. }) => text,
            _ => &self.query,
        }
        .trim()
        .to_lowercase();
        self.visible.clear();
        self.visible.extend(
            self.candidates
                .iter()
                .enumerate()
                .filter(|(_, candidate)| {
                    self.usecase.includes(candidate.model().category())
                        && (!self.native_only || candidate.fit() == Some(Fit::Native))
                        && (query.is_empty() || matches_query(candidate, &query))
                })
                .map(|(i, _)| i),
        );
        self.visible
            .sort_by_key(|&i| Group::of(&self.candidates[i]));
    }

    fn reset_filter(&mut self) {
        self.cursor = 0;
        self.offset = 0;
        self.filter();
    }

    /// Selects the first shown build of each eligible model, in saved-list
    /// order within a group. A preset never changes a hidden selection.
    fn select_shown(&mut self, preset: Preset) {
        let mut picked = HashSet::new();
        for &i in &self.visible {
            let candidate = &self.candidates[i];
            let eligible = match preset {
                Preset::Essential => Group::of(candidate) == Group::Essential,
                Preset::Supported => candidate.is_supported(),
                Preset::All => true,
            };
            self.selected[i] = eligible && picked.insert(candidate.model().id());
        }
    }

    /// Returns the rows of the list: each visible build, and a heading
    /// before the first build of each group.
    fn rows(&self) -> Vec<Row> {
        let visible = &self.visible;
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
    pub fn apply(&mut self, action: Action, page: usize) -> Flow {
        self.notice = None;
        if let Some(Edit::Location(text)) = &mut self.edit {
            match action {
                Action::Insert(c) => text.push(c),
                Action::Delete => {
                    text.pop();
                }
                Action::Accept => {
                    if !text.is_empty() {
                        self.location = OsString::from(std::mem::take(text));
                    }
                    self.edit = None;
                }
                Action::Cancel => self.edit = None,
                Action::Interrupt => return Flow::Interrupt,
                _ => {}
            }
            return Flow::Continue;
        }

        if let Some(Edit::Search {
            text,
            cursor,
            offset,
        }) = &mut self.edit
        {
            match action {
                Action::Insert(c) => {
                    text.push(c);
                    self.reset_filter();
                }
                Action::Delete => {
                    if text.pop().is_some() {
                        self.reset_filter();
                    }
                }
                Action::Accept => {
                    self.query = std::mem::take(text);
                    self.edit = None;
                }
                Action::Cancel => {
                    self.cursor = *cursor;
                    self.offset = *offset;
                    self.edit = None;
                    self.filter();
                }
                Action::Interrupt => return Flow::Interrupt,
                _ => {}
            }
            self.scroll(page);
            return Flow::Continue;
        }

        let last = self.visible.len().saturating_sub(1);
        match action {
            Action::Up => self.cursor = self.cursor.saturating_sub(1),
            Action::Down => self.cursor = (self.cursor + 1).min(last),
            Action::PageUp => self.cursor = self.cursor.saturating_sub(page.max(1)),
            Action::PageDown => self.cursor = (self.cursor + page.max(1)).min(last),
            Action::First => self.cursor = 0,
            Action::Last => self.cursor = last,
            Action::Toggle => {
                if let Some(&i) = self.visible.get(self.cursor) {
                    self.selected[i] = !self.selected[i];
                    self.undo = Some(Undo::Toggle(i));
                }
            }
            Action::Select(preset) => {
                let previous = self.selected.clone();
                self.select_shown(preset);
                if previous != self.selected {
                    self.undo = Some(Undo::Batch(previous));
                    self.notice = Some("Preset applied to shown builds. z Undo");
                }
            }
            Action::Clear => {
                if self.selected.contains(&true) {
                    self.undo = Some(Undo::Batch(self.selected.clone()));
                    self.selected.fill(false);
                    self.notice = Some("Selection cleared. z Undo");
                }
            }
            Action::Undo => match self.undo.take() {
                Some(Undo::Toggle(i)) => self.selected[i] = !self.selected[i],
                Some(Undo::Batch(previous)) => self.selected = previous,
                None => self.notice = Some("No selection change to undo."),
            },
            Action::Details => {}
            Action::Help => self.help = !self.help,
            Action::NextUseCase => {
                let position = UseCase::ALL.iter().position(|u| *u == self.usecase);
                self.usecase = UseCase::ALL[(position.unwrap_or(0) + 1) % UseCase::ALL.len()];
                self.reset_filter();
            }
            Action::ToggleFit => {
                self.native_only = !self.native_only;
                self.reset_filter();
            }
            Action::EditLocation => {
                let text = self.location.to_str().unwrap_or_default().to_owned();
                self.edit = Some(Edit::Location(text));
            }
            Action::EditSearch => {
                self.edit = Some(Edit::Search {
                    text: self.query.clone(),
                    cursor: self.cursor,
                    offset: self.offset,
                });
            }
            Action::Accept => {
                if self.selected.contains(&true) {
                    return Flow::Download;
                }
                self.notice = Some("Select a build with Space to review.");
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
            .visible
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

    fn show_details(&self, width: usize, height: usize) -> bool {
        (width >= SIDE_BY_SIDE || height >= MIN_HEIGHT + DETAIL_LINES)
            && self
                .details
                .unwrap_or(width >= SIDE_BY_SIDE || height >= 22)
    }

    fn detail_view(&self, width: usize, height: usize) -> bool {
        self.details == Some(true) && !self.show_details(width, height)
    }

    fn page(&self, width: usize, height: usize) -> usize {
        let stacked = self.show_details(width, height) && width < SIDE_BY_SIDE;
        height.saturating_sub(HEADER_LINES + FOOTER_LINES + if stacked { DETAIL_LINES } else { 0 })
    }

    /// Draws the screen as lines for a window of `width` by `height`.
    pub(crate) fn render(&self, width: usize, height: usize) -> Vec<String> {
        if !fits(width, height) {
            return [
                " Window too small to browse.".to_owned(),
                format!(" Need {MIN_WIDTH} columns × {MIN_HEIGHT} rows. Esc to go back."),
            ]
            .iter()
            .take(height)
            .map(|line| paint(Style::DIM, clip(line, width.saturating_sub(1))))
            .collect();
        }
        if self.detail_view(width, height) {
            let mut lines = vec![heading("Build details", "", width)];
            if let Some(&index) = self.visible.get(self.cursor) {
                let position = format!("build {} of {}", self.cursor + 1, self.visible.len());
                lines.extend(self.details(index, &position, width));
            }
            lines.push(keys(&[("Esc / i", "back")]));
            return lines;
        }
        let label = |text: &str| paint(Style::DIM, format!(" {text:<9} "));
        let rule = || paint(Style::DIM, format!(" {}", "─".repeat(width - 2)));
        let (count, size) = self.selection();
        let mut lines = vec![heading(
            "Browse",
            &format!("Free speech. Local control. · {}", self.machine),
            width,
        )];

        lines.push(match &self.edit {
            Some(Edit::Location(text)) => format!(
                "{}{}{}",
                label("Location"),
                paint(
                    Style::YELLOW,
                    format!("{}_", clip_left(&single_line(text), width - 44)),
                ),
                paint(Style::DIM, "  Enter accepts, Esc cancels")
            ),
            _ => {
                let free = self
                    .free
                    .map_or_else(String::new, |free| format!("  {free:.1} GiB free"));
                format!(
                    "{}{}{}",
                    label("Location"),
                    clip_left(&single_line(&self.location.to_string_lossy()), width - 32),
                    paint(Style::DIM, free)
                )
            }
        });

        let shown = self.visible.iter().filter(|&&i| self.selected[i]).count();
        let hidden = if shown < count {
            format!(" ({} hidden)", count - shown)
        } else {
            String::new()
        };
        let selected = format!("{}, {size:.1} GiB{hidden}", plural(count, "build"));
        // The label takes 11 columns, and two spaces follow the selection.
        let room = width.saturating_sub(selected.chars().count() + 13);
        let mut selection = format!("{}{}", label("Selected"), paint(Style::BOLD, selected));
        if let Some(notice) = self.notice {
            selection.push_str(&paint(Style::CYAN, format!("  {}", clip(notice, room))));
        }
        lines.push(selection);

        let usecases: Vec<String> = UseCase::ALL
            .iter()
            .map(|usecase| {
                if *usecase == self.usecase {
                    paint(Style::CYAN, format!("[{}]", usecase.name()))
                } else {
                    paint(Style::DIM, format!(" {} ", usecase.name()))
                }
            })
            .collect();
        let fit = if self.native_only { "on" } else { "off" };
        lines.push(format!(
            "{}{} {}",
            label("Use case"),
            usecases.join(" "),
            keys(&[("f", &format!("full RAM: {fit}"))])
        ));
        let search = match &self.edit {
            Some(Edit::Search { text, .. }) => {
                paint(Style::YELLOW, format!("{}_", clip_left(text, width - 13)))
            }
            _ if self.query.trim().is_empty() => paint(Style::DIM, "no filter"),
            _ => clip_left(&self.query, width - 12),
        };
        lines.push(format!("{}{search}", label("Search")));

        let show_details = self.show_details(width, height);
        let side = show_details && width >= SIDE_BY_SIDE;
        let list_width = if side { width - 48 } else { width };
        let compact = list_width < FULL_LIST_WIDTH;
        let build_width = if compact { 16 } else { BUILD_WIDTH };
        let status_width = if compact {
            COMPACT_STATUS_WIDTH
        } else {
            STATUS_WIDTH
        };
        let model_width = list_width - (MARK_WIDTH + build_width + SIZE_WIDTH + status_width + 7);
        let details_width = if side { width - list_width - 1 } else { width };
        let current = self.visible.get(self.cursor).copied();
        let details = if show_details {
            current.map(|index| {
                let position = format!("build {} of {}", self.cursor + 1, self.visible.len());
                self.details(index, &position, details_width)
            })
        } else {
            None
        };
        let divider = paint(Style::DIM, "│");
        let add_row = |lines: &mut Vec<String>, row: String, cells: usize, panel: usize| {
            if side {
                let details = details.as_ref().and_then(|lines| lines.get(panel));
                lines.push(format!(
                    "{row}{:pad$}{divider}{}",
                    "",
                    details.map_or("", String::as_str),
                    pad = list_width.saturating_sub(cells),
                ));
            } else {
                lines.push(row);
            }
        };
        let columns = format!(
            "{:MARK_WIDTH$}{:<model_width$}  {:<build_width$}  {:>SIZE_WIDTH$}  {}",
            "", "MODEL", "BUILD", "DISK", "FIT"
        );
        let cells = columns.len();
        add_row(&mut lines, paint(Style::DIM, columns), cells, 0);
        let rows = self.rows();
        for (panel, line) in (self.offset..self.offset + self.page(width, height)).enumerate() {
            let (row, cells) = match rows.get(line) {
                Some(Row::Heading {
                    group,
                    selected,
                    total,
                }) => {
                    let title = group.title();
                    let count = format!("  {selected} of {total} selected");
                    (
                        format!(
                            " {}{}",
                            paint(Style::BOLD, title),
                            paint(Style::DIM, &count)
                        ),
                        1 + title.len() + count.len(),
                    )
                }
                Some(Row::Build(i)) => (
                    self.row(
                        *i,
                        Some(*i) == current,
                        model_width,
                        build_width,
                        status_width,
                    ),
                    list_width - 1,
                ),
                None if panel == 0 && current.is_none() => {
                    let text = " No builds match. / Search  f Full RAM  u Use case";
                    (paint(Style::DIM, text), text.len())
                }
                None => (String::new(), 0),
            };
            add_row(&mut lines, row, cells, panel + 1);
        }

        if show_details && !side {
            lines.extend(details.unwrap_or_default());
        }
        lines.push(rule());
        match &self.edit {
            Some(Edit::Location(_)) => {
                let text = if self.location.to_str().is_some() {
                    " Type a folder. A leading ~ means your home folder."
                } else {
                    " Non-UTF-8 path. Type a new folder, or Esc to keep it."
                };
                lines.push(paint(Style::DIM, text));
                lines.push(keys(&[("Enter", "accept"), ("Esc", "cancel")]));
            }
            Some(Edit::Search { .. }) => {
                let text = " Search by repo or file. Empty search clears it.";
                lines.push(paint(Style::DIM, text));
                lines.push(keys(&[("Enter", "keep"), ("Esc", "cancel")]));
            }
            None if self.help => {
                lines.push(keys(&[
                    ("e/s/a", "preset"),
                    ("n", "clear"),
                    ("z", "undo"),
                    ("?", "back"),
                ]));
                lines.push(keys(&[
                    ("↑/↓", "move"),
                    ("PgUp/PgDn", "page"),
                    ("Home/End", "jump"),
                    ("u", "case"),
                ]));
            }
            None => {
                lines.push(keys(&[
                    ("↑/↓", "move"),
                    ("Space", "pick"),
                    ("Enter", "review"),
                    ("/", "search"),
                ]));
                lines.push(keys(&[
                    ("i", "details"),
                    ("u", "case"),
                    ("l", "folder"),
                    ("?", "keys"),
                    ("q", "quit"),
                ]));
            }
        }
        lines
    }

    /// Draws the row of candidate `i`.
    ///
    fn row(
        &self,
        i: usize,
        current: bool,
        model_width: usize,
        build_width: usize,
        status_width: usize,
    ) -> String {
        let candidate = &self.candidates[i];
        let mark = if self.selected[i] { "[x]" } else { "[ ]" };
        let full_id = candidate.model().id();
        let compact = status_width == COMPACT_STATUS_WIDTH;
        let id = if compact {
            full_id.split_once('/').map_or(full_id, |(_, name)| name)
        } else {
            full_id
        };
        let id = clip(id, model_width);
        let pad = " ".repeat(model_width - id.chars().count());
        let build = format!(
            "  {:<build_width$}",
            clip_left(&build_label(candidate), build_width)
        );
        let size = clip(
            &format!("{:.1} GiB", Gib::from_bytes(candidate.bytes() as f64)),
            SIZE_WIDTH,
        );
        let (style, mut status, _) = fit_status(candidate.fit());
        if compact {
            status = match candidate.fit() {
                Some(Fit::Native) => "RAM",
                Some(Fit::SplitWithRam) => "Split RAM",
                Some(Fit::TableOnDisk) => "Disk table",
                Some(Fit::SsdStreaming) => "SSD stream",
                _ => "No fit",
            };
        }
        if current {
            let line =
                format!(" > {mark} {id}{pad}{build}  {size:>SIZE_WIDTH$}  {status:<status_width$}");
            return paint(Style::SELECTED, line);
        }
        let (publisher, name) = match id.split_once('/') {
            Some((publisher, name)) => (format!("{publisher}/"), name),
            None => (String::new(), id.as_str()),
        };
        let (mark, name) = if self.selected[i] {
            (paint(Style::GREEN, mark), paint(Style::BOLD, name))
        } else {
            (paint(Style::DIM, mark), name.to_owned())
        };
        format!(
            "   {mark} {}{name}{pad}{}  {size:>SIZE_WIDTH$}  {}",
            paint(Style::DIM, publisher),
            paint(Style::DIM, build),
            paint(style, format!("{status:<status_width$}"))
        )
    }

    /// Draws the details of candidate `i`: a title with the repo id and
    /// `position`, then the file, how the build runs, the model and how far
    /// its publisher can be trusted.
    fn details(&self, i: usize, position: &str, width: usize) -> [String; 5] {
        let candidate = &self.candidates[i];
        let (model, build) = (candidate.model(), candidate.build());
        let dim = |text: &str| paint(Style::DIM, text);

        // The title is a rule with the repo id on the left and the position
        // on the right: 10 characters of it are rule ends and spaces.
        let id = clip(model.id(), width - position.len() - 13);
        let fill = "─".repeat(width - 10 - id.chars().count() - position.len());
        let title = format!(
            " {} {} {} {} {}",
            dim("──"),
            paint(Style::BOLD, id),
            dim(&fill),
            dim(position),
            dim("──")
        );

        let room = width - DETAIL_INDENT - 1;
        let files = plural(build.files().len(), "file");
        let size = Gib::from_bytes(candidate.bytes() as f64);
        let about_file = format!(" · {} · {files} · {size:.1} GiB", build.format().name());
        let file = clip_left(
            build.file(),
            room.saturating_sub(about_file.chars().count()),
        );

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
        // A repo missing from the refresh still uses its built-in numbers.
        let live = self.popularity.as_ref().and_then(|popularity| {
            model
                .live_popularity(popularity)
                .map(|(likes, credibility)| (likes, credibility, popularity.age()))
        });
        let (likes, credibility, source) = match live {
            Some((likes, credibility, age)) => {
                (likes, credibility, format!("fetched {}", ago(age)))
            }
            None => {
                let source = if model.data_date().is_empty() {
                    "built-in list".to_owned()
                } else {
                    format!("list of {}", model.data_date())
                };
                (model.likes(), model.credibility(), source)
            }
        };
        let about_model = format!(
            "{separator}{} · {likes} likes ({source})",
            model.category().name()
        );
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
            detail("File", Style::BOLD, &file, &about_file, room),
            detail("Runs", style, how, &about_run, room),
            detail("Model", Style::YELLOW, essential, &about_model, room),
            detail(
                "Trust",
                trust_style,
                &format!("credibility {}", credibility.name()),
                &format!(" · {publisher}{gated}"),
                room,
            ),
        ]
    }
}

/// Matches a nonempty, lowercased query against the repo, build name and
/// actual repo-relative paths. ASCII metadata needs no lowercase copy.
fn matches_query(candidate: &Candidate<'_>, query: &str) -> bool {
    let contains = |text: &str| {
        if text.is_ascii() {
            text.as_bytes()
                .windows(query.len())
                .any(|window| window.eq_ignore_ascii_case(query.as_bytes()))
        } else {
            text.to_lowercase().contains(query)
        }
    };
    let build = candidate.build();
    contains(candidate.model().id())
        || contains(build.file())
        || build.files().iter().any(|file| contains(file.path()))
}

/// Formats a rough time in the past, such as `5 min ago`.
fn ago(age: Duration) -> String {
    match age.as_secs() {
        0 => "just now".to_owned(),
        seconds @ 1..60 => format!("{seconds} sec ago"),
        seconds @ 60..3_600 => format!("{} min ago", seconds / 60),
        seconds @ 3_600..86_400 => format!("{} h ago", seconds / 3_600),
        86_400..172_800 => "1 day ago".to_owned(),
        seconds => format!("{} days ago", seconds / 86_400),
    }
}

/// Formats one line of the details: a label, a text in `style` and a dim
/// rest. The line is cut to `room` characters after the label.
fn detail(label: &str, style: Style, head: &str, rest: &str, room: usize) -> String {
    let head = clip(head, room);
    let rest = clip(rest, room - head.chars().count());
    let label = format!(" {label:<width$} ", width = DETAIL_INDENT - 2);
    format!(
        "{}{}{}",
        paint(Style::DIM, label),
        paint(style, head),
        paint(Style::DIM, rest)
    )
}

/// Formats a line of key help: each key in bold, followed by what it does.
fn keys(pairs: &[(&str, &str)]) -> String {
    let parts: Vec<String> = pairs
        .iter()
        .map(|(key, effect)| format!("{} {}", paint(Style::BOLD, key), paint(Style::DIM, effect)))
        .collect();
    format!(" {}", parts.join("  "))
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
    if width == 0 {
        return String::new();
    }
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
/// In either editor, letters are text and not commands.
pub(crate) fn action(key: KeyEvent, editing: bool) -> Option<Action> {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return (key.code == KeyCode::Char('c')).then_some(Action::Interrupt);
    }
    if editing {
        return match key.code {
            KeyCode::Char(c) if !c.is_control() => Some(Action::Insert(c)),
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
        KeyCode::Char('z') => Some(Action::Undo),
        KeyCode::Char('i') => Some(Action::Details),
        KeyCode::Char('?') => Some(Action::Help),
        KeyCode::Char('u') => Some(Action::NextUseCase),
        KeyCode::Char('f') => Some(Action::ToggleFit),
        KeyCode::Char('l') => Some(Action::EditLocation),
        KeyCode::Char('/') => Some(Action::EditSearch),
        KeyCode::Enter => Some(Action::Accept),
        KeyCode::Esc | KeyCode::Char('q') => Some(Action::Cancel),
        _ => None,
    }
}

/// Shows the screen until the user requests a review or leaves.
///
/// `free` returns the free space of a download location. It is called at
/// the start and each time the user changes the location. `start_refresh`
/// is called after the list is first drawn. Its request is polled while
/// pending, so new popularity numbers appear without a keypress.
///
/// # Errors
///
/// Returns an error when the terminal cannot be read or written.
pub fn run<'a>(
    screen: &mut Screen,
    state: &mut State<'_>,
    free: impl Fn(&OsStr) -> Option<Gib>,
    refresh: &mut Option<Refresh<'a>>,
    start_refresh: impl FnOnce(Option<&Popularity>) -> Option<Refresh<'a>>,
) -> io::Result<Flow> {
    let mut start_refresh = Some(start_refresh);
    state.set_free(free(state.location()));
    'draw: loop {
        let (width, height) = Screen::size()?;
        // The window may have a new size.
        state.scroll(state.page(width, height));
        screen.draw(&state.render(width, height))?;
        if fits(width, height)
            && refresh.is_none()
            && let Some(start) = start_refresh.take()
        {
            *refresh = start(state.popularity.as_ref());
        }

        while let Some(pending) = refresh.as_mut() {
            match pending.poll() {
                Poll::Ready(popularity) => {
                    *refresh = None;
                    if let Some(popularity) = popularity {
                        state.popularity = Some(popularity);
                        continue 'draw;
                    }
                }
                Poll::Pending if event::poll(POPULARITY_POLL)? => break,
                Poll::Pending => {}
            }
        }
        // A terminal event other than a key, such as a resize, only redraws.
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
        let location = (action == Action::Accept && matches!(state.edit, Some(Edit::Location(_))))
            .then(|| state.location().to_owned());
        if state.detail_view(width, height) {
            match action {
                Action::Details | Action::Cancel => state.details = Some(false),
                Action::Interrupt => return Ok(Flow::Interrupt),
                _ => {}
            }
            continue;
        }
        if action == Action::Details {
            state.details = Some(!state.show_details(width, height));
            continue;
        }
        match state.apply(action, state.page(width, height)) {
            Flow::Continue => {}
            flow => return Ok(flow),
        }
        if location.is_some_and(|location| state.location() != location) {
            state.set_free(free(state.location()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;
    use oracle_core::catalogue::Catalogue;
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
             lab/a-model-with-a-very-long-name-that-does-not-fit-the-column-of-a-narrow-window,whole repo,config/b.json,0,\n",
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
            UseCase::All,
            "Test machine",
            OsStr::new("~/models"),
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
    fn the_screen_starts_empty_and_space_toggles_one_build() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        assert!(picked(&state).is_empty());

        assert_eq!(state.apply(Action::Toggle, 5), Flow::Continue);
        assert_eq!(picked(&state), ["sec/one"]);
        state.apply(Action::Down, 5);
        state.apply(Action::Toggle, 5);
        assert_eq!(picked(&state), ["sec/one", "gen/three"]);
        state.apply(Action::Toggle, 5);
        assert_eq!(picked(&state), ["sec/one"]);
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
        // Nothing is selected, so Enter does not open a review.
        assert_eq!(state.apply(Action::Accept, 5), Flow::Continue);
        state.apply(Action::Toggle, 5);
        assert_eq!(state.apply(Action::Accept, 5), Flow::Download);
        assert_eq!(state.apply(Action::Cancel, 5), Flow::Quit);
        assert_eq!(state.apply(Action::Interrupt, 5), Flow::Interrupt);
    }

    #[test]
    fn the_use_case_filters_the_list_without_dropping_hidden_selections() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Select(Preset::All), 5);
        state.apply(Action::NextUseCase, 5);
        let lines = state.render(100, 20).join("\n");
        assert!(lines.contains("[security]"));
        assert!(lines.contains("sec/two") && !lines.contains("gen/four"));
        assert!(lines.contains("5 builds, 15.0 GiB (3 hidden)"));

        state.apply(Action::NextUseCase, 5);
        assert_eq!(picked(&state).len(), 5);
        let lines = state.render(100, 20).join("\n");
        assert!(lines.contains("[coding]") && lines.contains("gen/four"));
        assert!(lines.contains("(2 hidden)"));
        state.apply(Action::Clear, 5);
        state.apply(Action::Undo, 5);
        assert_eq!(picked(&state).len(), 5);
    }

    #[test]
    fn search_filters_live_by_repo_build_name_and_constituent_path() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        let page = state.page(MIN_WIDTH, 24);
        state.apply(Action::Toggle, page);

        for (query, found) in [
            ("GeN/", "build 1 of 2"),
            ("TWO.GGUF", "build 1 of 1"),
            ("WHOLE REPO", "build 1 of 1"),
            ("CONFIG/B.JSON", "build 1 of 1"),
        ] {
            state.apply(Action::EditSearch, page);
            for c in query.chars() {
                state.apply(Action::Insert(c), page);
            }
            let lines = state.render(MIN_WIDTH, 24).join("\n");
            assert!(lines.contains(found), "{query}: {lines}");
            assert!(lines.contains("1 build, 1.0 GiB (1 hidden)"));
            assert_eq!(picked(&state), ["sec/one"]);
            if query == "GeN/" {
                assert_eq!(state.apply(Action::Accept, page), Flow::Continue);
                assert!(state.render(MIN_WIDTH, 24)[4].contains(query));
                state.apply(Action::EditSearch, page);
                for _ in query.chars() {
                    state.apply(Action::Delete, page);
                }
                state.apply(Action::Accept, page);
            } else {
                assert_eq!(state.apply(Action::Cancel, page), Flow::Continue);
            }
            assert!(state.render(MIN_WIDTH, 24)[4].contains("no filter"));
        }
        assert_eq!(picked(&state), ["sec/one"]);
    }

    #[test]
    fn cancelling_search_restores_the_query_and_presets_only_select_shown_builds() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        let page = state.page(MIN_WIDTH, 24);
        state.apply(Action::Toggle, page);
        state.apply(Action::EditSearch, page);
        for c in "gen/".chars() {
            state.apply(Action::Insert(c), page);
        }
        state.apply(Action::Accept, page);
        state.apply(Action::EditSearch, page);
        state.apply(Action::Insert('z'), page);
        assert!(
            state
                .render(MIN_WIDTH, 24)
                .join("\n")
                .contains("No builds match")
        );
        state.apply(Action::Cancel, page);
        state.apply(Action::Select(Preset::All), page);
        assert_eq!(picked(&state), ["sec/one", "gen/three", "gen/four"]);
        state.apply(Action::Clear, page);
        assert!(picked(&state).is_empty());
    }

    #[test]
    fn fits_in_memory_requires_native_fit_and_combines_with_other_filters() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        let page = state.page(MIN_WIDTH, 24);
        state.apply(Action::ToggleFit, page);
        let lines = state.render(MIN_WIDTH, 24).join("\n");
        assert!(lines.contains("full RAM: on"));
        assert!(lines.contains("build 1 of 1") && lines.contains("sec/one"));
        state.apply(Action::Select(Preset::All), page);
        assert_eq!(picked(&state), ["sec/one"]);

        state.apply(Action::EditSearch, page);
        state.apply(Action::Insert('g'), page);
        state.apply(Action::Insert('e'), page);
        state.apply(Action::Insert('n'), page);
        state.apply(Action::Accept, page);
        assert!(
            state
                .render(MIN_WIDTH, 24)
                .join("\n")
                .contains("No builds match")
        );
        state.apply(Action::ToggleFit, page);
        assert!(
            state
                .render(MIN_WIDTH, 24)
                .join("\n")
                .contains("build 1 of 2")
        );
        state.apply(Action::NextUseCase, page);
        state.apply(Action::Select(Preset::All), page);
        assert_eq!(picked(&state), ["sec/one"]);
        assert!(
            state
                .render(MIN_WIDTH, 24)
                .join("\n")
                .contains("No builds match")
        );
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
        assert!(state.render(100, 20)[1].contains("~/modelq_"));
        state.apply(Action::Cancel, 5);
        assert_eq!(state.location(), OsStr::new("~/models"));

        state.apply(Action::EditLocation, 5);
        for c in "/2".chars() {
            state.apply(Action::Insert(c), 5);
        }
        assert_eq!(state.apply(Action::Accept, 5), Flow::Continue);
        assert_eq!(state.location(), OsStr::new("~/models/2"));
        assert!(!state.is_editing());
        // Ctrl-C in the editor stops the command, as in the list.
        state.apply(Action::EditLocation, 5);
        assert_eq!(state.apply(Action::Interrupt, 5), Flow::Interrupt);
    }

    #[test]
    fn editing_a_location_uses_native_text_not_the_rendered_label() {
        use std::os::unix::ffi::OsStrExt;

        let location = OsStr::new("/disk/with\ttab ");
        let mut state = State::new(Vec::new(), UseCase::All, "", location, None);
        state.apply(Action::EditLocation, 5);
        assert!(!state.render(100, 20)[1].contains('\t'));
        state.apply(Action::Accept, 5);
        assert_eq!(state.location(), location);

        state.apply(Action::EditLocation, 5);
        for c in "/next ".chars() {
            state.apply(Action::Insert(c), 5);
        }
        state.apply(Action::Accept, 5);
        assert_eq!(state.location(), OsStr::new("/disk/with\ttab /next "));

        let location = OsStr::from_bytes(b"/disk/non-utf8-\xff");
        let mut state = State::new(Vec::new(), UseCase::All, "", location, None);
        state.apply(Action::EditLocation, 5);
        state.apply(Action::Accept, 5);
        assert_eq!(state.location(), location);
    }

    #[test]
    fn the_header_shows_the_device_the_location_and_the_total() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.set_free(Some(Gib::new(3.5)));
        state.apply(Action::Select(Preset::Essential), 10);
        let lines = state.render(100, 24);
        assert_eq!(lines.len(), 24);
        assert!(lines[0].contains("sea-oracle / Browse") && lines[0].ends_with("Test machine"));
        assert_eq!(lines[1], " Location  ~/models  3.5 GiB free");
        // Browse does not warn from the catalogue size; Review considers existing files.
        assert!(lines[2].contains("2 builds, 4.0 GiB") && !lines[2].contains("free space"));
        assert!(lines[3].contains("[all]") && lines[3].contains("full RAM: off"));
        assert_eq!(lines[4], " Search    no filter");
        assert!(lines.iter().all(|line| line.chars().count() <= 100));
        state.apply(Action::Clear, 5);
        state.apply(Action::Accept, 5);
        assert!(state.render(MIN_WIDTH, 24)[2].contains("Select a build with Space"));
    }

    #[test]
    fn the_list_is_grouped_and_a_wide_window_has_the_build_column() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Select(Preset::Essential), 10);
        state.apply(Action::Down, 10);
        let lines = state.render(100, 24);
        let columns: Vec<&str> = lines[5].split_whitespace().collect();
        assert_eq!(columns, ["MODEL", "BUILD", "DISK", "FIT"]);
        assert_eq!(lines[6], " Essential models that run  2 of 2 selected");
        // The columns of a window of 100: 37 for the model, 22 for the
        // build, 10 for the size.
        assert_eq!(
            lines[7].trim_end(),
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
        assert!(lines[11].trim_end().ends_with("4.0 GiB  SSD streaming"));
        assert_eq!(lines[12], " Models that do not run  0 of 1 selected");
        assert!(lines[13].trim_end().ends_with(&format!(
            "{:<22}  {:>10}  does not run",
            "safetensors files", "5.0 GiB"
        )));
        assert_eq!(lines[14], "");

        // Compact rows keep the variant and disk size, not the publisher prefix.
        let narrow = state.render(MIN_WIDTH, 24);
        assert!(narrow[5].contains("BUILD"));
        assert!(narrow[7].starts_with("   [x] one") && !narrow[7].contains("sec/"));
        assert!(narrow[7].trim_end().ends_with("1.0 GiB  RAM"));
        let wide = state.render(SIDE_BY_SIDE, 16);
        assert!(wide[6..11].iter().any(|line| line.contains("│ File")));
        assert!(wide.iter().all(|line| line.chars().count() < SIDE_BY_SIDE));
    }

    #[test]
    fn the_details_describe_the_build_under_the_cursor() {
        let catalogue = catalogue();
        let saved = saved();
        let mut state = state(&catalogue, &saved);
        state.apply(Action::Down, 10);
        let lines = state.render(100, 24);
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
        assert_eq!(lines[22], " ↑/↓ move  Space pick  Enter review  / search");

        // The last build does not run, is not essential and has two files.
        state.apply(Action::Last, 10);
        let lines = state.render(100, 24);
        assert_eq!(
            lines[17],
            " File   whole repo · safetensors · 2 files · 5.0 GiB"
        );
        assert_eq!(lines[18], " Runs   not on the device of this list");
        assert_eq!(lines[19], " Model  stock · 5 likes (built-in list)");
    }

    #[test]
    fn an_age_is_given_in_the_unit_that_suits_it() {
        let ages = [
            (0, "just now"),
            (59, "59 sec ago"),
            (60, "1 min ago"),
            (3_599, "59 min ago"),
            (3_600, "1 h ago"),
            (86_399, "23 h ago"),
            (86_400, "1 day ago"),
            (172_800, "2 days ago"),
        ];
        for (seconds, text) in ages {
            assert_eq!(ago(Duration::from_secs(seconds)), text);
        }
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
        let live = Popularity::load(&path);
        std::fs::remove_dir_all(&folder).unwrap();

        let catalogue = catalogue();
        let saved = saved();
        let mut state = State::new(
            select::candidates(&catalogue, &saved),
            UseCase::All,
            "Test machine",
            OsStr::new("~/models"),
            live,
        );
        state.apply(Action::Down, 10);
        let lines = state.render(100, 24);
        assert!(lines[19].starts_with(" Model  essential · uncensored · 150 likes (fetched "));
        assert_eq!(
            lines[20],
            " Trust  credibility medium · publisher not verified"
        );
        // A model without live numbers keeps those of the catalogue.
        state.apply(Action::Up, 10);
        let lines = state.render(100, 24);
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
        let lines = state.render(MIN_WIDTH, 24);
        assert!(lines[13].contains("a-model-…"));
        assert!(lines[16].contains('…') && lines[16].ends_with(" build 5 of 5 ──"));
        assert!(lines.iter().all(|line| line.chars().count() <= MIN_WIDTH));
        assert!(state.render(40, 24)[0].contains("too small"));
        assert!(state.render(100, MIN_HEIGHT - 1)[0].contains("too small"));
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
    fn keys_are_commands_in_the_list_and_text_in_editors() {
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(action(key(KeyCode::Char(' ')), false), Some(Action::Toggle));
        assert_eq!(action(key(KeyCode::Char('q')), false), Some(Action::Cancel));
        assert_eq!(
            action(key(KeyCode::Char('/')), false),
            Some(Action::EditSearch)
        );
        assert_eq!(
            action(key(KeyCode::Char('f')), false),
            Some(Action::ToggleFit)
        );
        assert_eq!(
            action(key(KeyCode::Char('/')), true),
            Some(Action::Insert('/'))
        );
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
