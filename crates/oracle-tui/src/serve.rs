//! The dashboard observes and controls the same per-user jobs as the CLI.

mod view;

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};
use std::process::Stdio;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use oracle_core::serve::jobs::{Health, Jobs, Observation, Operation, Phase};

use crate::Result;
use crate::tui::Screen;

const TICK: Duration = Duration::from_millis(100);
const REFRESH: Duration = Duration::from_secs(2);
const LOG_LINES: u16 = 200;
const LOG_BYTES: usize = 64 * 1024;

type Report<T> = std::result::Result<T, String>;

/// How the operator closed the dashboard.
pub enum Exit {
    /// The operator pressed q or Esc.
    Quit,
    /// The operator pressed Ctrl-C.
    Interrupted,
}

/// Run the full-screen dashboard in an interactive terminal.
///
/// Closing the view does not change any jobs. An explicitly requested action
/// already in progress finishes after the terminal is restored.
pub fn run(jobs: Jobs) -> Result<Exit> {
    let mut screen = Screen::open()?;
    let mut dashboard = Dashboard::new(jobs);
    let result = dashboard.run(&mut screen);
    drop(screen);
    // Do not leave a restart halfway through when its view is closed.
    let pending = dashboard.change.finish();
    let exit = result?;
    if let Some(result) = pending {
        let (message, failed) = action_report(result);
        if failed {
            return Err(view::safe(&message).into_owned().into());
        }
    }
    Ok(exit)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Start,
    Stop,
    Restart,
    Remove,
    Enable,
    Disable,
}

impl Choice {
    fn title(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
            Self::Remove => "Remove…",
            Self::Enable => "Enable at login",
            Self::Disable => "Disable at login",
        }
    }

    fn login(self) -> bool {
        matches!(self, Self::Enable | Self::Disable)
    }

    fn confirm(self) -> Option<&'static str> {
        match self {
            Self::Stop => Some("Stop the current server? Login startup is unchanged."),
            Self::Restart => Some("Stop and start the server? Login startup is unchanged."),
            Self::Remove => Some("Unregister and stop? Model, engine and retained logs stay."),
            _ => None,
        }
    }

    fn operation(self) -> Operation {
        match self {
            Self::Start => Operation::Start,
            Self::Stop => Operation::Stop,
            Self::Restart => Operation::Restart,
            Self::Remove => Operation::Remove,
            Self::Enable => Operation::Enable,
            Self::Disable => Operation::Disable,
        }
    }

    fn result(self) -> &'static str {
        match self {
            Self::Start => "Start requested",
            Self::Stop => "Stopped",
            Self::Restart => "Restart requested",
            Self::Remove => "Removed",
            Self::Enable => "Login startup enabled",
            Self::Disable => "Login startup disabled",
        }
    }
}

#[derive(Default)]
enum Panel {
    #[default]
    Main,
    Details(usize),
    Actions {
        target: Arc<Observation>,
        choices: Vec<Choice>,
        active: usize,
    },
    Confirm {
        target: Arc<Observation>,
        choice: Choice,
    },
}

struct Row {
    job: Arc<Observation>,
    health: Option<Report<Health>>,
    probed: Option<Instant>,
}

impl Row {
    fn same_backend(&self, next: &Observation) -> bool {
        let previous = &self.job.status;
        let current = &next.status;
        self.job.local_probe.is_some()
            && next.local_probe.is_some()
            && previous.name == current.name
            && previous.endpoint == current.endpoint
            && previous.manager.pid == current.manager.pid
            && previous.model == current.model
            && previous.executable == current.executable
            && previous.version == current.version
    }

    fn choices(&self) -> impl Iterator<Item = Choice> {
        use Choice::{Disable, Enable, Remove, Restart, Start, Stop};
        let manager = &self.job.status.manager;
        [Start, Stop, Restart, Remove, Enable, Disable]
            .into_iter()
            .filter(move |choice| {
                if matches!(
                    manager.phase,
                    Phase::Drifted | Phase::Unavailable | Phase::Unknown
                ) {
                    return false;
                }
                match choice {
                    Start => {
                        manager.phase == Phase::Failed
                            || manager.phase == Phase::Stopped && manager.autostart.is_some()
                    }
                    Stop | Restart => matches!(manager.phase, Phase::Starting | Phase::Running),
                    Remove => true,
                    Enable => manager.autostart == Some(false),
                    Disable => manager.autostart == Some(true),
                }
            })
    }
}

#[derive(Default)]
struct Logs {
    paused: bool,
    offset: usize,
    generation: u64,
    lines: Option<Report<Vec<String>>>,
}

impl Logs {
    fn reset(&mut self) {
        *self = Self {
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
    }

    fn pause(&mut self, paused: bool) {
        if self.paused != paused {
            self.generation = self.generation.wrapping_add(1);
            self.paused = paused;
        }
        if !paused {
            self.offset = 0;
        }
    }

    fn scroll(&mut self, movement: Scroll, height: usize, last: usize) {
        match movement {
            Scroll::Last => self.pause(false),
            _ => {
                self.pause(true);
                self.offset = movement.toward_start(self.offset, last, height.max(1));
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Scroll {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
}

impl Scroll {
    fn toward_end(self, at: usize, last: usize, page: usize) -> usize {
        match self {
            Self::Up => at.saturating_sub(1),
            Self::Down => at.saturating_add(1),
            Self::PageUp => at.saturating_sub(page),
            Self::PageDown => at.saturating_add(page),
            Self::First => 0,
            Self::Last => last,
        }
        .min(last)
    }

    fn toward_start(self, at: usize, last: usize, page: usize) -> usize {
        last - self.toward_end(last - at.min(last), last, page)
    }
}

fn movement(key: KeyCode) -> Option<Scroll> {
    Some(match key {
        KeyCode::Up | KeyCode::Char('k') => Scroll::Up,
        KeyCode::Down | KeyCode::Char('j') => Scroll::Down,
        KeyCode::PageUp => Scroll::PageUp,
        KeyCode::PageDown => Scroll::PageDown,
        KeyCode::Home => Scroll::First,
        KeyCode::End => Scroll::Last,
        _ => return None,
    })
}

// Work never reads from or writes to the terminal. Only the event loop draws.
struct Task<T> {
    handle: Option<JoinHandle<T>>,
    next: Instant,
}

impl<T: Send + 'static> Task<T> {
    fn new() -> Self {
        Self {
            handle: None,
            next: Instant::now(),
        }
    }

    fn busy(&self) -> bool {
        self.handle.is_some()
    }

    fn due(&self) -> bool {
        !self.busy() && Instant::now() >= self.next
    }

    fn start(&mut self, action: impl FnOnce() -> T + Send + 'static) -> io::Result<()> {
        self.handle = Some(thread::Builder::new().spawn(action)?);
        Ok(())
    }

    fn take(&mut self) -> Option<T> {
        if self.handle.as_ref().is_some_and(JoinHandle::is_finished) {
            self.next = Instant::now() + REFRESH;
            return self.finish();
        }
        None
    }

    fn finish(&mut self) -> Option<T> {
        self.handle.take().map(|handle| {
            handle
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }
}

type Change = (Choice, String, Report<()>);

struct Dashboard {
    jobs: Arc<Jobs>,
    rows: Vec<Row>,
    selected: usize,
    logs_focused: bool,
    panel: Panel,
    logs: Logs,
    list: Task<Report<Vec<Observation>>>,
    probe: Task<(Arc<Observation>, Report<Health>)>,
    tail: Task<(u64, Report<Vec<String>>)>,
    change: Task<Change>,
    loaded: bool,
    list_error: Option<String>,
    notice: Option<(String, bool)>,
}

impl Dashboard {
    fn new(jobs: Jobs) -> Self {
        Self {
            jobs: Arc::new(jobs),
            rows: Vec::new(),
            selected: 0,
            logs_focused: false,
            panel: Panel::Main,
            logs: Logs::default(),
            list: Task::new(),
            probe: Task::new(),
            tail: Task::new(),
            change: Task::new(),
            loaded: false,
            list_error: None,
            notice: None,
        }
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.selected)
    }

    fn replace(&mut self, jobs: Vec<Observation>) {
        let previous = self.selected().map(|row| row.job.status.name.clone());
        let mut old: BTreeMap<_, _> = self
            .rows
            .drain(..)
            .map(|row| (row.job.status.name.clone(), row))
            .collect();
        self.rows.extend(jobs.into_iter().map(|job| {
            let (health, probed) = old
                .remove(&job.status.name)
                .filter(|row| row.same_backend(&job))
                .map_or((None, None), |row| (row.health, row.probed));
            Row {
                job: Arc::new(job),
                health,
                probed,
            }
        }));
        self.selected = self
            .rows
            .iter()
            .position(|row| Some(&row.job.status.name) == previous.as_ref())
            .unwrap_or(self.selected.min(self.rows.len().saturating_sub(1)));
        if self.selected().map(|row| &row.job.status.name) != previous.as_ref() {
            self.selection_changed();
        }
        if self.rows.is_empty() {
            self.logs_focused = false;
        }
    }

    fn selection_changed(&mut self) {
        self.logs.reset();
        self.tail.next = Instant::now();
        self.panel = Panel::Main;
    }

    fn run(&mut self, screen: &mut Screen) -> io::Result<Exit> {
        let mut dirty = true;
        let (width, height) = Screen::size()?;
        let mut layout = view::Layout::new(self, width, height);
        loop {
            dirty |= self.poll()?;
            if dirty {
                let (width, height) = Screen::size()?;
                layout = view::Layout::new(self, width, height);
                screen.draw(&view::draw(self, &layout))?;
                dirty = false;
            }
            if event::poll(TICK)? {
                match event::read()? {
                    Event::Key(key) => match self.key(key, &layout)? {
                        KeyOutcome::Ignore => {}
                        KeyOutcome::Changed => dirty = true,
                        KeyOutcome::Quit => return Ok(Exit::Quit),
                        KeyOutcome::Interrupt => return Ok(Exit::Interrupted),
                    },
                    Event::Resize(_, _) => dirty = true,
                    _ => {}
                }
            }
        }
    }

    fn poll(&mut self) -> io::Result<bool> {
        let mut dirty = false;
        if let Some(result) = self.change.take() {
            self.notice = Some(action_report(result));
            self.list.next = Instant::now();
            self.tail.next = Instant::now();
            dirty = true;
        }
        if let Some(result) = self.list.take() {
            match result {
                Ok(jobs) => {
                    self.loaded = true;
                    self.list_error = None;
                    self.replace(jobs);
                }
                Err(error) => {
                    self.list_error = Some(error);
                    if matches!(self.panel, Panel::Actions { .. } | Panel::Confirm { .. }) {
                        self.panel = Panel::Main;
                    }
                }
            }
            dirty = true;
        }
        if self.list.due() {
            let jobs = Arc::clone(&self.jobs);
            self.list
                .start(move || jobs.observe().map_err(|error| error.to_string()))?;
        }
        if let Some((job, result)) = self.probe.take() {
            self.probe.next = Instant::now();
            if let Some(row) = self.rows.iter_mut().find(|row| row.same_backend(&job)) {
                row.health = Some(result);
                row.probed = Some(Instant::now());
                dirty = true;
            }
        }
        if self.probe.due()
            && self.list_error.is_none()
            && let Some((row, probe)) = self
                .rows
                .iter()
                .filter(|row| row.probed.is_none_or(|at| at.elapsed() >= REFRESH))
                .filter_map(|row| row.job.local_probe.map(|probe| (row, probe)))
                .min_by_key(|(row, _)| row.probed)
        {
            let target = Arc::clone(&row.job);
            self.probe.start(move || {
                let health = probe.check().map_err(|error| error.to_string());
                (target, health)
            })?;
        }
        if let Some((generation, lines)) = self.tail.take() {
            if self.logs.generation != generation {
                self.tail.next = Instant::now();
            } else if self.logs.lines.as_ref() != Some(&lines) {
                self.logs.lines = Some(lines);
                dirty = true;
            }
        }
        if self.tail.due()
            && !self.logs.paused
            && let Some(row) = self.selected()
        {
            let name = row.job.status.name.clone();
            let generation = self.logs.generation;
            let jobs = Arc::clone(&self.jobs);
            self.tail
                .start(move || (generation, read_logs(&jobs, &name)))?;
        }
        Ok(dirty)
    }

    fn can_act(&self) -> bool {
        !self.change.busy() && self.list_error.is_none()
    }

    fn act(&mut self, target: Arc<Observation>, choice: Choice) -> io::Result<()> {
        self.panel = Panel::Main;
        if !self.can_act() {
            return Ok(());
        }
        if !self.selected().is_some_and(|row| {
            row.job.status.name == target.status.name
                && row.job.revision == target.revision
                && row.choices().any(|candidate| candidate == choice)
        }) {
            self.notice = Some(("Job state changed; reopen Actions.".into(), true));
            return Ok(());
        }
        let name = target.status.name.clone();
        self.notice = Some((format!("{} · {name}…", choice.title()), false));
        let revision = target.revision;
        let jobs = Arc::clone(&self.jobs);
        self.change.start(move || {
            let result = jobs
                .operate_reviewed(&name, revision, choice.operation())
                .map_err(|error| error.to_string());
            (choice, name, result)
        })
    }

    fn key(&mut self, key: KeyEvent, layout: &view::Layout) -> io::Result<KeyOutcome> {
        if key.kind == KeyEventKind::Release {
            return Ok(KeyOutcome::Ignore);
        }
        let KeyEvent {
            code, modifiers, ..
        } = key;
        if modifiers.contains(KeyModifiers::CONTROL) && matches!(code, KeyCode::Char('c' | 'C')) {
            return Ok(KeyOutcome::Interrupt);
        }
        if modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) {
            return Ok(KeyOutcome::Ignore);
        }
        if matches!(code, KeyCode::Char('q' | 'Q') | KeyCode::Esc) {
            return Ok(KeyOutcome::Quit);
        }
        if !layout.interactive {
            return Ok(KeyOutcome::Ignore);
        }
        let press = key.kind == KeyEventKind::Press;
        if !press && movement(code).is_none() {
            return Ok(KeyOutcome::Ignore);
        }
        match &mut self.panel {
            Panel::Details(offset) => match code {
                KeyCode::Backspace | KeyCode::Char('i' | 'I') => self.panel = Panel::Main,
                _ => {
                    if let Some(scroll) = movement(code) {
                        *offset = scroll.toward_end(*offset, layout.detail_last, layout.modal_rows);
                    }
                }
            },
            Panel::Actions {
                target,
                choices,
                active,
            } => match code {
                KeyCode::Backspace | KeyCode::Char('a' | 'A') => self.panel = Panel::Main,
                KeyCode::Enter => {
                    let choice = choices[*active];
                    let target = Arc::clone(target);
                    if choice.confirm().is_some() {
                        self.panel = Panel::Confirm { target, choice };
                    } else {
                        self.act(target, choice)?;
                    }
                }
                _ => {
                    if let Some(scroll) = movement(code) {
                        *active = scroll.toward_end(*active, choices.len() - 1, layout.modal_rows);
                    }
                }
            },
            Panel::Confirm { target, choice } => match code {
                KeyCode::Char('y' | 'Y') => {
                    let choice = *choice;
                    let target = Arc::clone(target);
                    self.act(target, choice)?;
                }
                KeyCode::Char('n' | 'N') | KeyCode::Backspace => self.panel = Panel::Main,
                _ => {}
            },
            Panel::Main => match code {
                KeyCode::Tab | KeyCode::BackTab if self.selected().is_some() => {
                    self.logs_focused = !self.logs_focused;
                }
                KeyCode::Char('p' | 'P') if self.logs_focused => {
                    self.logs.pause(!self.logs.paused);
                    self.tail.next = Instant::now();
                }
                KeyCode::Char('i' | 'I') if self.selected().is_some() => {
                    self.panel = Panel::Details(0)
                }
                KeyCode::Char('a' | 'A') if self.can_act() => {
                    if let Some(row) = self.selected() {
                        let choices: Vec<_> = row.choices().collect();
                        if !choices.is_empty() {
                            self.panel = Panel::Actions {
                                target: Arc::clone(&row.job),
                                choices,
                                active: 0,
                            };
                        }
                    }
                }
                _ => {
                    if let Some(scroll) = movement(code) {
                        if self.logs_focused {
                            self.logs.scroll(scroll, layout.log_rows, layout.log_last);
                        } else {
                            let selected = scroll.toward_end(
                                self.selected,
                                self.rows.len().saturating_sub(1),
                                layout.job_rows.max(1),
                            );
                            if selected != self.selected {
                                self.selected = selected;
                                self.selection_changed();
                            }
                        }
                    }
                }
            },
        }
        Ok(KeyOutcome::Changed)
    }
}

#[derive(PartialEq, Eq, Debug)]
enum KeyOutcome {
    Ignore,
    Changed,
    Quit,
    Interrupt,
}

fn action_report((choice, name, report): Change) -> (String, bool) {
    match report {
        Ok(()) => (format!("{}: {name}", choice.result()), false),
        Err(error) => (format!("{} {name}: {error}", choice.title()), true),
    }
}

fn read_logs(jobs: &Jobs, name: &str) -> Report<Vec<String>> {
    let read = || -> Result<_> {
        let mut command = jobs.logs(name, LOG_LINES, false)?;
        let (reader, writer) = io::pipe()?;
        let mut child = command
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer)
            .spawn()?;
        drop(command); // Close the parent's write handles before reading to EOF.
        let lines = retain_logs(reader);
        if lines.is_err() {
            let _ = child.kill();
        }
        let status = child.wait()?;
        let lines = lines?;
        if status.success() {
            Ok(lines)
        } else {
            Err(lines
                .last()
                .filter(|line| !line.is_empty())
                .cloned()
                .unwrap_or_else(|| format!("Log reader exited with {status}"))
                .into())
        }
    };
    read().map_err(|error| error.to_string())
}

fn retain_logs(mut reader: impl Read) -> io::Result<Vec<String>> {
    let mut bytes = VecDeque::new();
    let mut chunk = [0; 8192];
    let mut clipped = false;
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        let excess = (bytes.len() + n).saturating_sub(LOG_BYTES);
        if excess != 0 {
            bytes.drain(..excess);
            clipped = true;
        }
        bytes.extend(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(bytes.make_contiguous());
    let mut lines: Vec<_> = text
        .lines()
        .rev()
        .take(usize::from(LOG_LINES))
        .map(|line| view::safe(line).into_owned())
        .collect();
    if clipped
        && lines.len() < usize::from(LOG_LINES)
        && let Some(first) = lines.last_mut()
    {
        first.insert(0, '…');
    }
    lines.reverse();
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use oracle_core::serve::jobs::{State, Status};

    use super::*;

    fn dashboard(test: &str) -> Dashboard {
        let home = crate::fixtures::temp(test);
        Dashboard::new(Jobs::open(&home).unwrap())
    }

    fn stopped(name: &str) -> Observation {
        Observation {
            revision: [0; 32],
            status: Status {
                name: name.into(),
                label: format!("sea-oracle-{name}"),
                model: PathBuf::from(format!("/models/{name}.gguf")),
                engine: "llama.cpp".into(),
                version: "example".into(),
                executable: "/bin/llama-server".into(),
                endpoint: "http://127.0.0.1:8080".into(),
                manager: State {
                    phase: Phase::Stopped,
                    autostart: Some(false),
                    pid: None,
                    last_exit: None,
                    detail: None,
                },
                health: Health::Unchecked,
            },
            alias: name.into(),
            bind: "127.0.0.1:8080".parse().unwrap(),
            tailscale_url: None,
            local_probe: None,
        }
    }

    #[test]
    fn refreshed_selection_keeps_the_right_logs_and_clears_them_if_removed() {
        let mut screen = dashboard("serve-ui-selection");
        screen.replace(vec![stopped("alpha"), stopped("echo")]);
        screen.selected = 1;
        screen.logs.lines = Some(Ok(vec!["echo output".into()]));
        screen.logs.pause(true);
        screen.replace(vec![stopped("alpha"), stopped("delta"), stopped("echo")]);
        assert_eq!(screen.selected().unwrap().job.status.name, "echo");
        assert!(screen.logs.paused);
        assert_eq!(
            screen.logs.lines.as_ref().unwrap().as_ref().unwrap()[0],
            "echo output"
        );

        screen.replace(vec![stopped("alpha"), stopped("delta")]);
        assert_eq!(screen.selected().unwrap().job.status.name, "delta");
        assert!(screen.logs.lines.is_none());
        assert!(!screen.logs.paused);
    }

    #[test]
    fn enter_and_close_do_not_confirm_removing_a_job() {
        let mut screen = dashboard("serve-ui-confirm");
        screen.replace(vec![stopped("lab")]);
        for key in [
            KeyCode::Char('a'),
            KeyCode::Down,
            KeyCode::Enter,
            KeyCode::Enter,
        ] {
            let layout = view::Layout::new(&screen, 40, 18);
            screen
                .key(KeyEvent::new(key, KeyModifiers::NONE), &layout)
                .unwrap();
        }
        assert!(matches!(
            screen.panel,
            Panel::Confirm {
                choice: Choice::Remove,
                ..
            }
        ));
        let layout = view::Layout::new(&screen, 40, 18);
        let action = screen
            .key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &layout)
            .unwrap();
        assert_eq!(action, KeyOutcome::Quit);
        assert!(!screen.change.busy());
    }

    fn press(screen: &mut Dashboard, code: KeyCode, size: (usize, usize)) -> KeyOutcome {
        let layout = view::Layout::new(screen, size.0, size.1);
        screen
            .key(KeyEvent::new(code, KeyModifiers::NONE), &layout)
            .unwrap()
    }

    #[test]
    fn enlarge_screen_ignores_hidden_actions_but_allows_exit() {
        let mut screen = dashboard("serve-ui-enlarge");
        screen.replace(vec![stopped("lab"), stopped("other")]);
        let full = (26, 9);
        for small in [(25, 9), (26, 8)] {
            let layout = view::Layout::new(&screen, small.0, small.1);
            assert!(
                view::draw(&screen, &layout)
                    .concat()
                    .contains("Enlarge terminal")
            );
            assert_eq!(
                press(&mut screen, KeyCode::Char('a'), small),
                KeyOutcome::Ignore
            );
            assert_eq!(press(&mut screen, KeyCode::Down, small), KeyOutcome::Ignore);
            assert_eq!(press(&mut screen, KeyCode::Tab, small), KeyOutcome::Ignore);
            assert!(matches!(screen.panel, Panel::Main));
            assert_eq!(screen.selected, 0);
            assert!(!screen.logs_focused);

            press(&mut screen, KeyCode::Char('a'), full);
            assert_eq!(
                press(&mut screen, KeyCode::Enter, small),
                KeyOutcome::Ignore
            );
            press(&mut screen, KeyCode::Down, full);
            press(&mut screen, KeyCode::Enter, full);
            assert_eq!(
                press(&mut screen, KeyCode::Char('y'), small),
                KeyOutcome::Ignore
            );
            assert!(!screen.change.busy());
            assert_eq!(press(&mut screen, KeyCode::Esc, small), KeyOutcome::Quit);
            assert_eq!(
                press(&mut screen, KeyCode::Char('q'), small),
                KeyOutcome::Quit
            );
            let layout = view::Layout::new(&screen, small.0, small.1);
            assert_eq!(
                screen
                    .key(
                        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                        &layout,
                    )
                    .unwrap(),
                KeyOutcome::Interrupt
            );
            press(&mut screen, KeyCode::Char('n'), full);
        }
    }

    #[test]
    fn refreshed_job_cannot_replace_the_target_of_an_open_action() {
        let mut screen = dashboard("serve-ui-stale-confirm");
        let full = (40, 18);
        screen.replace(vec![stopped("lab")]);
        press(&mut screen, KeyCode::Char('a'), full);
        press(&mut screen, KeyCode::Down, full);

        let mut replacement = stopped("lab");
        replacement.revision = [1; 32];
        screen.replace(vec![replacement]);
        press(&mut screen, KeyCode::Enter, full);
        press(&mut screen, KeyCode::Char('y'), full);
        assert!(!screen.change.busy());
        let (message, failed) = screen.notice.as_ref().unwrap();
        assert!(*failed && message.contains("reopen Actions"));
    }

    #[test]
    fn unregistered_stopped_jobs_offer_cleanup_not_start() {
        let mut screen = dashboard("serve-ui-unregistered");
        let mut job = stopped("lab");
        job.status.manager.autostart = None;
        screen.replace(vec![job]);
        assert_eq!(
            screen.selected().unwrap().choices().collect::<Vec<_>>(),
            [Choice::Remove]
        );
    }

    #[test]
    fn focused_log_scroll_can_reach_both_ends_of_a_long_line() {
        let mut screen = dashboard("serve-ui-wrapped-logs");
        screen.replace(vec![stopped("lab")]);
        screen.logs_focused = true;
        screen.logs.lines = Some(Ok(vec![format!("BEGIN {} END", "x".repeat(100))]));
        let full = (26, 9);

        press(&mut screen, KeyCode::Home, full);
        let layout = view::Layout::new(&screen, full.0, full.1);
        let rendered = view::draw(&screen, &layout).concat();
        assert!(rendered.contains("BEGIN"));
        assert!(!rendered.contains(" END"));

        press(&mut screen, KeyCode::End, full);
        let layout = view::Layout::new(&screen, full.0, full.1);
        let rendered = view::draw(&screen, &layout).concat();
        assert!(!rendered.contains("BEGIN"));
        assert!(rendered.contains(" END"));
    }

    #[test]
    fn log_byte_and_line_bounds_keep_the_latest_output() {
        let output = format!("{}\nlast output\n", "z".repeat(LOG_BYTES * 2));
        let lines = retain_logs(output.as_bytes()).unwrap();
        assert!(lines[0].starts_with('…'));
        assert!(lines[0].len() <= LOG_BYTES);
        assert_eq!(lines[1], "last output");

        let output = (0..300).map(|n| format!("entry {n}\n")).collect::<String>();
        let lines = retain_logs(output.as_bytes()).unwrap();
        assert_eq!(lines.first().unwrap(), "entry 100");
        assert_eq!(lines.last().unwrap(), "entry 299");
    }
}
