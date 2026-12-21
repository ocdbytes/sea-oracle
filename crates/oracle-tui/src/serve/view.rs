use std::borrow::Cow;
use std::fmt::Write;
use std::ops::Range;

use oracle_core::serve::jobs::{Health, Phase};

use super::{Dashboard, LOG_LINES, Panel, Row};
use crate::style::{Style, paint};
use crate::tui::{heading, single_line};

const BODY: usize = 2;
const WIDE: usize = 92;

pub(super) struct Layout {
    width: usize,
    height: usize,
    end: usize,
    row_height: usize,
    jobs_top: usize,
    details_top: usize,
    logs_top: usize,
    split: usize,
    log_only: bool,
    log_x: usize,
    log_width: usize,
    wrapped_logs: Vec<(usize, Range<usize>)>,
    detail_lines: Vec<String>,
    pub(super) interactive: bool,
    pub(super) job_rows: usize,
    pub(super) log_rows: usize,
    pub(super) log_last: usize,
    pub(super) detail_last: usize,
    pub(super) modal_rows: usize,
}

impl Layout {
    pub(super) fn new(screen: &Dashboard, width: usize, height: usize) -> Self {
        let interactive = width >= 26 && height >= 9;
        let end = height.saturating_sub(3);
        let row_height = if width >= WIDE { 1 } else { 3 };
        let jobs_top = BODY + if width >= WIDE { 2 } else { 1 };
        let log_only = screen.logs_focused && (width < 64 || height < 18);
        let body_rows = end.saturating_sub(jobs_top);
        let job_budget = if log_only {
            0
        } else if width >= WIDE {
            body_rows
                .saturating_sub(6)
                .max(body_rows / 2)
                .min(body_rows * 2 / 3)
        } else {
            (body_rows / 2).max(row_height).min(body_rows)
        };
        let job_rows = screen.rows.len().min(job_budget / row_height);
        let details_top = jobs_top + job_rows * row_height + 1;
        let split = if width >= WIDE { width / 2 } else { 0 };
        let logs_top = if log_only {
            BODY
        } else if split > 0 {
            details_top
        } else {
            (details_top + 1 + end.saturating_sub(details_top + 3).min(6)).min(end)
        };
        let log_only = log_only || screen.logs_focused && logs_top + 1 >= end;
        let logs_top = if log_only { BODY } else { logs_top };
        let log_rows = end.saturating_sub(logs_top + 1);
        let log_x = if split > 0 && !log_only { split + 1 } else { 2 };
        let log_width = width.saturating_sub(log_x + 2);
        let mut wrapped_logs = Vec::new();
        let mut log_last = 0;
        if interactive
            && (screen.logs_focused || screen.logs.paused)
            && matches!(screen.panel, Panel::Main)
            && let Some(Ok(lines)) = &screen.logs.lines
        {
            for (i, line) in lines.iter().enumerate() {
                if line.is_empty() {
                    wrapped_logs.push((i, 0..0));
                } else {
                    wrapped_logs.extend(wrap_ranges(line, log_width).map(|range| (i, range)));
                }
            }
            log_last = wrapped_logs.len().saturating_sub(log_rows);
        }
        let modal_rows = end.saturating_sub(BODY + 1);
        let detail_lines = if interactive && matches!(screen.panel, Panel::Details(_)) {
            screen
                .selected()
                .map(|row| {
                    detail_fields(row)
                        .into_iter()
                        .flat_map(|field| wrap(&field, width.saturating_sub(4)))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let detail_last = detail_lines.len().saturating_sub(modal_rows);
        Self {
            width,
            height,
            end,
            row_height,
            jobs_top,
            details_top,
            logs_top,
            split,
            log_only,
            log_x,
            log_width,
            wrapped_logs,
            detail_lines,
            interactive,
            job_rows,
            log_rows,
            log_last,
            detail_last,
            modal_rows,
        }
    }
}

pub(super) fn draw(screen: &Dashboard, layout: &Layout) -> Vec<String> {
    let mut frame = Frame {
        layout,
        lines: vec![String::new(); layout.height],
        columns: vec![0; layout.height],
    };
    if layout.height > 0 && layout.width > 0 {
        let status = if !screen.loaded {
            "Native supervisor".to_owned()
        } else {
            let running = screen
                .rows
                .iter()
                .filter(|row| row.job.status.manager.phase == Phase::Running)
                .count();
            format!("{running} running / {} jobs", screen.rows.len())
        };
        frame.lines[0] = heading("Serve jobs", &status, layout.width);
    }
    if !layout.interactive {
        frame.line(2, "Enlarge terminal · q Close", Style::DIM);
        return frame.lines;
    }
    match &screen.panel {
        Panel::Main => overview(&mut frame, screen),
        Panel::Details(offset) => details(&mut frame, screen, *offset),
        Panel::Actions {
            target,
            choices,
            active,
        } => {
            frame.line(
                BODY,
                &format!("Actions · {}", target.status.name),
                Style::CYAN,
            );
            let first = window(*active, choices.len(), layout.modal_rows);
            for (i, choice) in choices
                .iter()
                .enumerate()
                .skip(first)
                .take(layout.modal_rows)
            {
                let (marker, style) = if i == *active {
                    (">", Style::CYAN)
                } else {
                    (" ", Style::PLAIN)
                };
                let group = if choice.login() { "Login" } else { "Service" };
                frame.line(
                    BODY + 1 + i - first,
                    &format!("{marker} {group} / {}", choice.title()),
                    style,
                );
            }
            frame.footer("↑↓ Choose  Enter Select", "Backspace Back  q Close");
        }
        Panel::Confirm { target, choice } => {
            frame.line(
                BODY,
                &format!("Confirm · {}", target.status.name),
                Style::YELLOW,
            );
            for (i, line) in wrap(
                choice.confirm().expect("confirmation for action"),
                layout.width - 4,
            )
            .iter()
            .take(layout.modal_rows)
            .enumerate()
            {
                frame.line(BODY + 1 + i, line, Style::PLAIN);
            }
            frame.footer("y Confirm  n Cancel", "q Close");
        }
    }
    frame.lines
}

fn overview(frame: &mut Frame<'_>, screen: &Dashboard) {
    let layout = frame.layout;
    if let Some(row) = screen.selected() {
        if !layout.log_only {
            jobs(frame, screen);
            if layout.details_top < layout.end {
                let width = if layout.split > 0 {
                    layout.split - 3
                } else {
                    layout.width - 4
                };
                frame.cell(2, layout.details_top, width, "SELECTED JOB", Style::CYAN);
                let last = if layout.split > 0 {
                    layout.end
                } else {
                    layout.logs_top
                };
                let fields = detail_fields(row);
                let mut y = layout.details_top + 1;
                for field in fields {
                    for line in wrap(&field, width) {
                        if y >= last {
                            break;
                        }
                        frame.cell(2, y, width, &line, Style::PLAIN);
                        y += 1;
                    }
                    if y >= last {
                        break;
                    }
                }
            }
        }
        if layout.logs_top < layout.end {
            logs(frame, screen, row);
        }
        let focus = match (screen.logs_focused, screen.logs.paused) {
            (false, _) => "↑↓ Select job",
            (true, false) => "↑↓ Scroll  p Pause",
            (true, true) => "↑↓ Scroll  p / End Live",
        };
        let actions = screen.can_act() && row.choices().next().is_some();
        let keys = match (layout.width < 42, actions) {
            (true, true) => "q Exit Tab a Act i Info",
            (true, false) => "q Exit Tab i Info",
            (false, true) => "Tab Focus  a Actions  i Info  q Close",
            (false, false) => "Tab Focus  i Info  q Close",
        };
        frame.footer(focus, keys);
    } else {
        let message = if screen.list_error.is_some() {
            "Could not read serving jobs. Retrying…"
        } else if screen.loaded {
            "No serving jobs defined."
        } else {
            "Reading serving jobs…"
        };
        frame.line(BODY, message, Style::BOLD);
        if screen.loaded && screen.list_error.is_none() {
            frame.line(BODY + 1, "Free speech. Local control.", Style::DIM);
            for (i, line) in wrap(
                "To add a stopped job: sea-oracle serve job create NAME MODEL",
                layout.width - 4,
            )
            .iter()
            .take(layout.end.saturating_sub(BODY + 2))
            .enumerate()
            {
                frame.line(BODY + 2 + i, line, Style::DIM);
            }
        }
        frame.footer("", "q / Esc Close");
    }
    if let Some(error) = &screen.list_error {
        frame.line(
            layout.end,
            &format!("Job snapshot unavailable: {error}"),
            Style::YELLOW,
        );
    } else if let Some((notice, error)) = &screen.notice {
        frame.line(
            layout.end,
            notice,
            if *error { Style::RED } else { Style::CYAN },
        );
    }
}

fn jobs(frame: &mut Frame<'_>, screen: &Dashboard) {
    let layout = frame.layout;
    let title = format!(
        "{} JOBS  {} / {}",
        if screen.logs_focused { " " } else { ">" },
        screen.selected + 1,
        screen.rows.len()
    );
    frame.line(
        BODY,
        &title,
        if screen.logs_focused {
            Style::DIM
        } else {
            Style::CYAN
        },
    );
    let first = window(screen.selected, screen.rows.len(), layout.job_rows);
    if layout.width >= WIDE {
        let remaining = layout.width - 61;
        let name = remaining / 3 + 7;
        let model = remaining - name;
        let model_x = 3 + name;
        let engine_x = model_x + model;
        let bind_x = engine_x + 10;
        let os_x = bind_x + 22;
        let http_x = os_x + 12;
        let columns = [
            (3, name),
            (model_x, model),
            (engine_x, 10),
            (bind_x, 22),
            (os_x, 12),
            (http_x, 13),
        ];
        for ((x, width), label) in columns
            .into_iter()
            .zip(["JOB", "MODEL", "ENGINE", "BIND", "OS PHASE", "HTTP"])
        {
            frame.cell(x, BODY + 1, width - 1, label, Style::DIM);
        }
        for (i, row) in screen
            .rows
            .iter()
            .enumerate()
            .skip(first)
            .take(layout.job_rows)
        {
            let y = layout.jobs_top + i - first;
            let status = &row.job.status;
            let model = status
                .model
                .file_name()
                .unwrap_or(status.model.as_os_str())
                .to_string_lossy();
            let bind = format!(
                "{}{}",
                row.job.bind,
                if exposure(row) == "Loopback" {
                    ""
                } else {
                    " *"
                }
            );
            let (http, health_style) = health(row);
            let (marker, style) = selection(i == screen.selected);
            frame.cell(1, y, 1, marker, Style::CYAN);
            for ((x, width), (value, style)) in columns.into_iter().zip([
                (status.name.as_str(), style),
                (&model, style),
                (&status.engine, Style::DIM),
                (&bind, Style::DIM),
                (
                    &status.manager.phase.to_string(),
                    phase_style(status.manager.phase),
                ),
                (http, health_style),
            ]) {
                frame.cell(x, y, width - 1, value, style);
            }
        }
    } else {
        for (i, row) in screen
            .rows
            .iter()
            .enumerate()
            .skip(first)
            .take(layout.job_rows)
        {
            let y = layout.jobs_top + (i - first) * layout.row_height;
            let status = &row.job.status;
            let model = status
                .model
                .file_name()
                .unwrap_or(status.model.as_os_str())
                .to_string_lossy();
            let (http, style) = health(row);
            let (marker, selected) = selection(i == screen.selected);
            frame.line(y, &format!("{marker} {} / {model}", status.name), selected);
            let phase = format!("OS {}", status.manager.phase);
            frame.cell(4, y + 1, 14, &phase, phase_style(status.manager.phase));
            frame.cell(19, y + 1, layout.width - 20, &format!("HTTP {http}"), style);
            frame.line(
                y + 2,
                &format!(
                    "  {} {}{}",
                    status.engine,
                    row.job.bind,
                    if exposure(row) == "Loopback" {
                        ""
                    } else {
                        " *"
                    }
                ),
                Style::DIM,
            );
        }
    }
}

fn selection(selected: bool) -> (&'static str, Style) {
    if selected {
        (">", Style::CYAN)
    } else {
        (" ", Style::PLAIN)
    }
}

fn phase_style(phase: Phase) -> Style {
    match phase {
        Phase::Running => Style::GREEN,
        Phase::Stopped => Style::DIM,
        Phase::Failed | Phase::Drifted => Style::RED,
        _ => Style::YELLOW,
    }
}

fn health(row: &Row) -> (&'static str, Style) {
    match &row.health {
        Some(Ok(Health::Ready)) => ("ready", Style::GREEN),
        Some(Ok(Health::NotReady)) => ("not ready", Style::YELLOW),
        Some(Ok(Health::Unreachable)) => ("unreachable", Style::RED),
        Some(Err(_)) => ("check error", Style::YELLOW),
        _ => ("unchecked", Style::DIM),
    }
}

fn exposure(row: &Row) -> &'static str {
    if row.job.status.endpoint.starts_with("https://") {
        "Wi-Fi TLS bind"
    } else if !row.job.bind.ip().is_loopback() {
        "Non-loopback bind"
    } else if row.job.tailscale_url.is_some() {
        "Tailnet allowed (loopback bind)"
    } else {
        "Loopback"
    }
}

fn detail_fields(row: &Row) -> Vec<String> {
    let status = &row.job.status;
    let (http, _) = health(row);
    let login = match status.manager.autostart {
        Some(true) => "enabled",
        Some(false) => "disabled",
        None => "unknown",
    };
    let mut fields = vec![
        format!("Endpoint  {}", status.endpoint),
        format!("Network   {}", exposure(row)),
        format!("OS phase  {}", status.manager.phase),
        format!("HTTP      {http}"),
        format!("Login     {login}"),
    ];
    if let Some(origin) = &row.job.tailscale_url {
        fields.push(format!("Tailnet   {origin} (not probed)"));
    }
    fields.extend([
        format!("Bind      {}", row.job.bind),
        format!("Name      {}", status.name),
        format!("Alias     {}", row.job.alias),
        format!("Model     {}", status.model.display()),
        format!("Engine    {} {}", status.engine, status.version),
        format!("Binary    {}", status.executable.display()),
        format!("Service   {}", status.label),
    ]);
    if status.manager.phase == Phase::Running && row.job.local_probe.is_none() {
        fields.push("Probe     Automatic checks are loopback only".into());
    }
    if let Some(Err(error)) = &row.health {
        fields.push(format!("Probe     {error}"));
    }
    if let Some(pid) = status.manager.pid {
        fields.push(format!("PID       {pid}"));
    }
    if let Some(exit) = status.manager.last_exit {
        fields.push(format!("Last exit {exit}"));
    }
    if let Some(detail) = &status.manager.detail {
        fields.push(format!("Manager   {detail}"));
    }
    fields
}

fn details(frame: &mut Frame<'_>, screen: &Dashboard, offset: usize) {
    let layout = frame.layout;
    if let Some(row) = screen.selected() {
        frame.line(
            BODY,
            &format!("Details · {}", row.job.status.name),
            Style::CYAN,
        );
    }
    for (i, line) in layout
        .detail_lines
        .iter()
        .skip(offset.min(layout.detail_last))
        .take(layout.modal_rows)
        .enumerate()
    {
        frame.line(BODY + 1 + i, line, Style::PLAIN);
    }
    frame.footer("↑↓ Scroll", "Backspace Back  q Close");
}

fn logs(frame: &mut Frame<'_>, screen: &Dashboard, row: &Row) {
    let layout = frame.layout;
    let x = layout.log_x;
    let width = layout.log_width;
    let flag = if screen.logs.paused { "PAUSED" } else { "LIVE" };
    let marker = if screen.logs_focused { ">" } else { " " };
    let title = if layout.log_only {
        format!("{marker} LOGS {flag} / {}", row.job.status.name)
    } else {
        format!("{marker} LOGS {flag} · last {LOG_LINES} lines")
    };
    let y = layout.logs_top;
    frame.cell(
        x,
        y,
        width,
        &title,
        if screen.logs_focused {
            Style::CYAN
        } else {
            Style::DIM
        },
    );
    if layout.log_rows == 0 {
        return;
    }
    let message: &str = match screen.logs.lines.as_ref() {
        None if screen.logs.paused => "Log refresh is paused.",
        None => "Reading retained output…",
        Some(Err(error)) => error,
        Some(Ok(lines)) if lines.is_empty() => "No retained output.",
        Some(Ok(lines)) => {
            if !layout.wrapped_logs.is_empty() {
                let first = layout.log_last - screen.logs.offset.min(layout.log_last);
                for (i, (line, range)) in layout
                    .wrapped_logs
                    .iter()
                    .skip(first)
                    .take(layout.log_rows)
                    .enumerate()
                {
                    frame.cell(
                        x,
                        y + i + 1,
                        width,
                        &lines[*line][range.clone()],
                        Style::PLAIN,
                    );
                }
            } else {
                let first = lines.len().saturating_sub(layout.log_rows);
                for (i, line) in lines[first..].iter().enumerate() {
                    frame.cell(x, y + i + 1, width, line, Style::PLAIN);
                }
            }
            return;
        }
    };
    for (i, line) in wrap(message, width)
        .iter()
        .take(layout.log_rows)
        .enumerate()
    {
        frame.cell(x, y + i + 1, width, line, Style::DIM);
    }
}

fn window(selected: usize, total: usize, rows: usize) -> usize {
    selected
        .saturating_add(1)
        .saturating_sub(rows)
        .min(total.saturating_sub(rows))
}

struct Frame<'a> {
    layout: &'a Layout,
    lines: Vec<String>,
    columns: Vec<usize>,
}

impl Frame<'_> {
    fn cell(&mut self, x: usize, y: usize, width: usize, text: &str, style: Style) {
        let width = width.min(self.layout.width.saturating_sub(x + 1));
        if y >= self.layout.height || width == 0 || text.is_empty() {
            return;
        }
        let text = safe(text);
        let end = cut(&text, width);
        let (text, suffix) = if end == text.len() {
            (text.as_ref(), "")
        } else if width >= 2 {
            (&text[..cut(&text, width - 2)], "…")
        } else {
            ("~", "")
        };
        let line = &mut self.lines[y];
        let column = &mut self.columns[y];
        line.extend(std::iter::repeat_n(' ', x.saturating_sub(*column)));
        write!(line, "{}{suffix}", paint(style, text)).expect("write to String");
        *column = x + text.chars().chain(suffix.chars()).map(cells).sum::<usize>();
    }

    fn line(&mut self, y: usize, text: &str, style: Style) {
        self.cell(2, y, self.layout.width.saturating_sub(4), text, style);
    }

    fn footer(&mut self, first: &str, second: &str) {
        let height = self.layout.height;
        self.line(height - 2, first, Style::CYAN);
        self.line(height - 1, second, Style::DIM);
    }
}

pub(super) fn safe(text: &str) -> Cow<'_, str> {
    fn bidi(c: char) -> bool {
        matches!(c, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }
    let line = single_line(text);
    if line.chars().any(bidi) {
        Cow::Owned(
            line.chars()
                .map(|c| if bidi(c) { ' ' } else { c })
                .collect(),
        )
    } else {
        line
    }
}

fn cells(c: char) -> usize {
    if c.is_ascii() { 1 } else { 2 }
}

// Count non-ASCII conservatively as two cells so external text cannot spill
// into another pane, even on a terminal with a wide ambiguous-width setting.
fn cut(text: &str, mut width: usize) -> usize {
    for (i, c) in text.char_indices() {
        let cells = cells(c);
        if cells > width {
            return i;
        }
        width -= cells;
    }
    text.len()
}

fn wrap_ranges(text: &str, width: usize) -> impl Iterator<Item = Range<usize>> {
    let mut end = 0;
    std::iter::from_fn(move || {
        if width < 2 || end == text.len() {
            return None;
        }
        let start = end;
        end += cut(&text[start..], width);
        Some(start..end)
    })
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let text = safe(text);
    wrap_ranges(&text, width)
        .map(|range| text[range].to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_data_cannot_switch_screens_or_create_new_rows() {
        let text = safe("a\x1b[?1049l\u{009b}2J\n\r\t\u{202e}尾");
        assert!(text.starts_with('a') && text.ends_with('尾'));
        assert!(!text.chars().any(char::is_control));
        assert!(!text.contains('\u{202e}'));
        assert_eq!(cut("xx尾", 3), 2);
    }

    #[test]
    fn narrow_details_preserve_every_character_of_the_endpoint() {
        let endpoint = "Endpoint  https://10.100.100.100:8080";
        let lines = wrap(endpoint, 25);
        assert_eq!(lines.concat(), endpoint);
        assert!(lines.iter().all(|line| line.len() <= 25));
    }
}
