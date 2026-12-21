//! Review a local download plan; return user decisions to the caller.

use std::io;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use oracle_core::{Gib, hub};

use crate::format::{clip, clip_middle, file_size, gib, plural};
use crate::style::{Style, paint};
use crate::tui::{Screen, heading, single_line};

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Start,
    Back,
    Folder,
    Interrupted,
    Remove(usize),
    ToggleTorrent,
    ToggleUpload,
    ToggleToken,
}

#[derive(Debug)]
pub struct Pick<'a> {
    pub index: usize,
    pub repo: &'a str,
    pub build: &'a str,
    pub visible: bool,
    pub gated: bool,
}

#[derive(Debug)]
pub struct View<'a> {
    pub picks: &'a [Pick<'a>],
    pub location: &'a str,
    pub sizes: Option<(u64, u64)>,
    pub free: Option<Gib>,
    pub problem: Option<&'a str>,
    pub gated_missing: bool,
    pub torrent: bool,
    pub upload: bool,
    pub token: bool,
    pub can_toggle_torrent: bool,
    pub can_toggle_upload: bool,
}

#[derive(Debug, Default)]
pub struct Cursor {
    current: usize,
    offset: usize,
}

const MIN_WIDTH: usize = 60;
const MIN_HEIGHT: usize = 12;
/// Headers and keys, without the highlighted identity or list.
fn fixed_lines(height: usize) -> usize {
    if height == MIN_HEIGHT { 7 } else { 8 }
}

pub fn run(screen: &mut Screen, view: &View<'_>, cursor: &mut Cursor) -> io::Result<Decision> {
    loop {
        let (width, height) = Screen::size()?;
        cursor.current = cursor.current.min(view.picks.len().saturating_sub(1));
        let identity = view.identity(cursor, width, height);
        let page = height
            .saturating_sub(fixed_lines(height) + identity.len())
            .max(1);
        cursor.offset = cursor
            .offset
            .min(cursor.current)
            .min(view.picks.len().saturating_sub(page));
        if cursor.current >= cursor.offset + page {
            cursor.offset = cursor.current + 1 - page;
        }
        screen.draw(&view.render(cursor, width, height, &identity))?;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(Decision::Interrupted);
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            continue;
        }
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
            return Ok(Decision::Back);
        }
        if width < MIN_WIDTH || height < MIN_HEIGHT {
            continue;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => cursor.current = cursor.current.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => cursor.current += 1,
            KeyCode::PageUp => cursor.current = cursor.current.saturating_sub(page),
            KeyCode::PageDown => cursor.current += page,
            KeyCode::Home => cursor.current = 0,
            KeyCode::End => cursor.current = view.picks.len().saturating_sub(1),
            KeyCode::Char('l') => return Ok(Decision::Folder),
            KeyCode::Char(' ') => {
                if let Some(pick) = view.picks.get(cursor.current) {
                    return Ok(Decision::Remove(pick.index));
                }
            }
            KeyCode::Char('t') if view.can_toggle_torrent => return Ok(Decision::ToggleTorrent),
            KeyCode::Char('s') if view.can_toggle_upload => return Ok(Decision::ToggleUpload),
            KeyCode::Char('h') => return Ok(Decision::ToggleToken),
            KeyCode::Enter if view.ready() => return Ok(Decision::Start),
            _ => {}
        }
    }
}

impl View<'_> {
    fn ready(&self) -> bool {
        !self.picks.is_empty() && self.problem.is_none()
    }

    /// The compact rows are for navigation. Show the current pick's exact
    /// identity separately, and give gated picks their access URL.
    fn identity(&self, cursor: &Cursor, width: usize, height: usize) -> Vec<String> {
        if width < MIN_WIDTH || height < MIN_HEIGHT {
            return Vec::new();
        }
        let Some(pick) = self.picks.get(cursor.current) else {
            return Vec::new();
        };
        let access = pick.gated.then(|| hub::page(pick.repo));
        let repo = access.as_deref().unwrap_or(pick.repo);
        let columns = width - 2;
        let max_lines = height - fixed_lines(height) - 1;
        let mut lines = Vec::new();
        for mut text in [repo, pick.build] {
            while !text.is_empty() && lines.len() < max_lines {
                if lines.len() + 1 == max_lines {
                    lines.push(paint(Style::BOLD, format!(" {}", clip(text, columns))));
                    break;
                }
                let (line, rest) = text
                    .char_indices()
                    .nth(columns)
                    .map_or((text, ""), |(i, _)| text.split_at(i));
                lines.push(paint(Style::BOLD, format!(" {line}")));
                text = rest;
            }
        }
        lines
    }

    fn render(
        &self,
        cursor: &Cursor,
        width: usize,
        height: usize,
        identity: &[String],
    ) -> Vec<String> {
        let room = width.saturating_sub(1);
        let line = |style, text: &str| paint(style, clip(text, room));
        if width < MIN_WIDTH || height < MIN_HEIGHT {
            return [
                " Window too small to review.",
                " Need 60 columns × 12 rows. Esc Back",
            ]
            .into_iter()
            .take(height)
            .map(|text| line(Style::DIM, text))
            .collect();
        }
        let hidden = self.picks.iter().filter(|pick| !pick.visible).count();
        let status = format!(
            "{} · {hidden} hidden in Browse",
            plural(self.picks.len(), "build")
        );
        let mut lines = vec![heading("Review", &status, width)];
        let sizes = self.sizes.map_or_else(
            || " Could not read the download plan".to_owned(),
            |(total, needed)| {
                format!(
                    " {} estimated to fetch · {} total",
                    file_size(needed),
                    gib(total)
                )
            },
        );
        lines.push(line(Style::BOLD, &sizes));
        let free = self
            .free
            .map_or_else(String::new, |free| format!(" · {free:.1} GiB free"));
        let tail = clip_middle(
            &single_line(self.location),
            room.saturating_sub(free.len() + 10),
        );
        lines.push(line(Style::DIM, &format!(" Location {tail}{free}")));
        let source = if self.torrent {
            "Torrent preferred · HTTPS fallback"
        } else {
            "HTTPS only"
        };
        if height == MIN_HEIGHT {
            lines.push(line(
                if self.torrent {
                    Style::YELLOW
                } else {
                    Style::DIM
                },
                match (self.torrent, self.upload) {
                    (true, true) => " Torrent/HTTPS · share on · peers: IP; index: IP + repos",
                    (true, false) => " Torrent/HTTPS · share off · peers: IP; index: IP + repos",
                    (false, _) => " HTTPS only · no peer uploads or torrent index requests",
                },
            ));
        } else {
            lines.push(line(Style::CYAN, &format!(" Source   {source}")));
            lines.push(line(
                if self.torrent {
                    Style::YELLOW
                } else {
                    Style::DIM
                },
                match (self.torrent, self.upload) {
                    (true, true) => " Sharing on · peers see IP; index sees IP and repo names",
                    (true, false) => " Sharing off · peers see IP; index sees IP and repo names",
                    (false, _) => " No peer uploads or torrent index requests",
                },
            ));
        }
        let (style, note) = if let Some(problem) = self.problem {
            (Style::RED, problem)
        } else if self.picks.is_empty() {
            (Style::YELLOW, "No builds selected. Esc Back")
        } else if self.gated_missing && !self.token {
            (
                Style::YELLOW,
                "Gated files need access and a token. h Allow token",
            )
        } else if self
            .picks
            .get(cursor.current)
            .is_some_and(|pick| pick.gated)
        {
            (
                Style::YELLOW,
                "Request access on the repo page before fetching gated files.",
            )
        } else if self.token {
            (Style::DIM, "Hugging Face token allowed for this download.")
        } else {
            (Style::DIM, "No model file is fetched before Start.")
        };
        lines.push(line(style, &format!(" {}", single_line(note))));
        lines.extend_from_slice(identity);
        let page = height - fixed_lines(height) - identity.len();
        for (i, pick) in self.picks.iter().enumerate().skip(cursor.offset).take(page) {
            let mark = if i == cursor.current { '>' } else { ' ' };
            let gate = if pick.gated { " · gated" } else { "" };
            let hidden = if pick.visible { "" } else { " · hidden" };
            let build = clip_middle(pick.build, (room / 3).max(1));
            let repo = clip(
                pick.repo,
                room.saturating_sub(build.chars().count() + gate.len() + hidden.len() + 6),
            );
            lines.push(line(
                if i == cursor.current {
                    Style::SELECTED
                } else {
                    Style::BOLD
                },
                &format!(" {mark} {repo} · {build}{gate}{hidden}"),
            ));
        }
        lines.resize(height - 2, String::new());
        let start = if self.ready() { "Enter Start   " } else { "" };
        lines.push(line(
            Style::CYAN,
            &format!(" {start}Esc Back   l Folder   Space Remove"),
        ));
        let source_key = if self.can_toggle_torrent {
            "t Source   "
        } else {
            ""
        };
        let sharing_key = if self.can_toggle_upload {
            "s Sharing   "
        } else {
            ""
        };
        let token_key = if self.token {
            "h Disallow token"
        } else {
            "h Allow token"
        };
        lines.push(line(
            Style::DIM,
            &format!(" {source_key}{sharing_key}{token_key}"),
        ));
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_window_disambiguates_the_highlight_without_expanding_the_list() {
        let repo = "JonathanColetti/Qwen3.8-27B-Uncensored-GGUF";
        let files = [
            "Qwen3.8-27B-Uncensored-noMTP-IQ4_XS.gguf",
            "Qwen3.8-27B-Uncensored-IQ4_XS.gguf",
        ];
        let picks: [_; 2] = std::array::from_fn(|index| Pick {
            index,
            repo,
            build: files[index],
            visible: true,
            gated: false,
        });
        let view = View {
            picks: &picks,
            location: "/models",
            sizes: Some((1024, 512)),
            free: None,
            problem: None,
            gated_missing: false,
            torrent: false,
            upload: false,
            token: false,
            can_toggle_torrent: true,
            can_toggle_upload: true,
        };
        for (current, file) in files.into_iter().enumerate() {
            let cursor = Cursor { current, offset: 0 };
            let identity = view.identity(&cursor, MIN_WIDTH, MIN_HEIGHT);
            let rendered = view.render(&cursor, MIN_WIDTH, MIN_HEIGHT, &identity);
            assert_eq!(rendered.len(), MIN_HEIGHT);
            assert!(rendered.iter().any(|line| line.trim() == file));
            assert!(
                !rendered
                    .iter()
                    .any(|line| line.trim() == files[1 - current])
            );
            assert!(rendered.iter().any(|line| line.starts_with(" > ")));
            assert!(
                rendered
                    .iter()
                    .any(|line| line.starts_with("   ") && line.contains("IQ4_XS"))
            );
        }
    }

    #[test]
    fn location_blockers_prevent_start_but_gated_files_only_warn() {
        let repo = "orcarouter/DeepSeek-V4.1-Flash-1017-abliterated-GGUF";
        let picks = [Pick {
            index: 7,
            repo,
            build: "Q4.gguf",
            visible: false,
            gated: true,
        }];
        let mut view = View {
            picks: &picks,
            location: "/models",
            sizes: Some((1024, 512)),
            free: None,
            problem: Some("Not enough disk space."),
            gated_missing: true,
            torrent: true,
            upload: false,
            token: false,
            can_toggle_torrent: true,
            can_toggle_upload: true,
        };
        let cursor = Cursor::default();
        let render = |view: &View<'_>| {
            view.render(
                &cursor,
                MIN_WIDTH,
                MIN_HEIGHT,
                &view.identity(&cursor, MIN_WIDTH, MIN_HEIGHT),
            )
            .join("\n")
        };
        let blocked = render(&view);
        assert!(blocked.contains("Not enough disk space.") && !blocked.contains("Enter Start"));
        assert!(blocked.contains("Q4.gguf · gated · hidden"));
        view.problem = None;
        let gated = render(&view);
        assert!(
            gated.contains("Gated files need access and a token.") && gated.contains("Enter Start")
        );
        let identity = view.identity(&cursor, MIN_WIDTH, MIN_HEIGHT);
        let wrapped_url = identity[..identity.len() - 1]
            .iter()
            .map(|line| line.trim_start())
            .collect::<String>();
        assert_eq!(wrapped_url, format!("https://huggingface.co/{repo}"));
        view.token = true;
        assert!(!render(&view).contains("h Allow token"));
    }
}
