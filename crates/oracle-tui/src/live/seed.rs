//! The seed dashboard. Peer endpoint data stays in this view, never in the log.

use std::fmt::Write;

use oracle_core::torrent::{SeedPhase, SeedTorrent, Seeding};

use super::{Key, Live, Motion, inset, open, safe_line, screen};
use crate::format::{clip, clip_middle, file_size, plural};
use crate::style::{Style, paint};

/// Open the Seed dashboard with repo names in the seeding session's order.
pub fn start_seed(info: Vec<String>, repos: Vec<&str>, on_stop: fn()) -> Option<Live> {
    open("", info, "", Some(Dashboard::new(repos)), on_stop)
}

/// Return whether the Seed dashboard still wants detailed samples.
pub fn seed_active() -> bool {
    screen()
        .as_ref()
        .is_some_and(|session| session.view.seed.is_some())
}

/// Update the Seed dashboard without printing any peer information.
pub fn seed_status(state: Seeding, torrents: Vec<SeedTorrent>) {
    let mut open = screen();
    if let Some(session) = open.as_mut()
        && let Some(seed) = &mut session.view.seed
    {
        seed.update(state, torrents);
        session.draw(false);
    }
}

/// A container for checked files and connection counters, not terminal output.
#[derive(Debug)]
struct Torrent {
    repo: String,
    detail: Option<SeedTorrent>,
    receiving: Vec<bool>,
}

impl Torrent {
    fn update(&mut self, detail: SeedTorrent) {
        self.receiving.clear();
        let mut before = self
            .detail
            .iter()
            .flat_map(|sample| &sample.peers)
            .peekable();
        for peer in &detail.peers {
            while before.peek().is_some_and(|old| old.address < peer.address) {
                before.next();
            }
            self.receiving.push(
                before
                    .peek()
                    .is_some_and(|old| old.address == peer.address && old.uploaded < peer.uploaded),
            );
        }
        self.detail = Some(detail);
    }

    fn phase(&self) -> SeedPhase {
        self.detail.as_ref().map_or(SeedPhase::Queued, |t| t.phase)
    }
}

/// In display order, also used as the scroll position array indices.
const PANES: [Pane; 3] = [Pane::Torrents, Pane::Files, Pane::Peers];
const SIDE_BY_SIDE: usize = 94;
const DIVIDER: &str = " │ ";
// Heading, location, and session totals above; divider and two key rows below.
const CHROME_ROWS: usize = 6;
// Longest numeric IPv6 endpoint, including the scope ID and port.
const ENDPOINT_WIDTH: usize = 58;

fn address_chunk(width: usize) -> usize {
    width.saturating_sub(4).max(1)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pane {
    #[default]
    Torrents,
    Files,
    Peers,
}

#[derive(Debug, Default)]
pub(super) struct Dashboard {
    torrents: Vec<Torrent>,
    state: Seeding,
    focus: Pane,
    positions: [usize; 3],
    addresses: bool,
}

impl Dashboard {
    fn new(repos: Vec<&str>) -> Self {
        Self {
            torrents: repos
                .into_iter()
                .map(|repo| Torrent {
                    repo: safe_line(repo),
                    detail: None,
                    receiving: Vec::new(),
                })
                .collect(),
            ..Self::default()
        }
    }

    fn update(&mut self, state: Seeding, torrents: Vec<SeedTorrent>) {
        self.state = state;
        for detail in torrents {
            self.torrents[detail.index].update(detail);
        }
        for pane in [Pane::Files, Pane::Peers] {
            self.positions[pane as usize] = self.position(pane);
        }
    }

    fn selected(&self) -> Option<(&SeedTorrent, &[bool])> {
        let torrent = self.torrents.get(self.position(Pane::Torrents))?;
        Some((torrent.detail.as_ref()?, &torrent.receiving))
    }

    fn count(&self, pane: Pane) -> usize {
        match pane {
            Pane::Torrents => self.torrents.len(),
            Pane::Files => self.selected().map_or(0, |(t, _)| t.files.len()),
            Pane::Peers => self.selected().map_or(0, |(t, _)| t.peers.len()),
        }
    }

    fn position(&self, pane: Pane) -> usize {
        self.positions[pane as usize].min(self.count(pane).saturating_sub(1))
    }

    pub(super) fn status(&self) -> &'static str {
        if self
            .torrents
            .iter()
            .any(|t| t.phase() == SeedPhase::Checking)
        {
            return "Checking files";
        }
        if self
            .torrents
            .iter()
            .any(|t| t.phase() == SeedPhase::Waiting)
        {
            return "Waiting for file lists";
        }
        if self.torrents.iter().any(|t| t.phase() == SeedPhase::Queued) {
            return "Preparing";
        }
        if self.state.seeded() == 0 && self.torrents.iter().any(|t| t.phase() == SeedPhase::Ready) {
            return "Ready to seed";
        }
        match (self.state.seeded(), self.state.peers()) {
            (0, _) => "No active torrents",
            (_, 0) => "Idle",
            _ => "Seeding",
        }
    }

    fn lines_per_item(&self, pane: Pane, width: usize) -> usize {
        if pane == Pane::Peers && self.addresses {
            1 + ENDPOINT_WIDTH.div_ceil(address_chunk(width))
        } else {
            1
        }
    }

    pub(super) fn apply(&mut self, pressed: Key) -> bool {
        match pressed {
            Key::Focus(reverse) => {
                let step = if reverse { PANES.len() - 1 } else { 1 };
                self.focus = PANES[(self.focus as usize + step) % PANES.len()];
            }
            Key::Addresses => {
                self.addresses = !self.addresses;
                if self.addresses {
                    self.focus = Pane::Peers;
                }
            }
            Key::Scroll(motion) => {
                let (columns, rows) = crossterm::terminal::size().unwrap_or((80, 24));
                let height = usize::from(rows).saturating_sub(CHROME_ROWS);
                let width = usize::from(columns).saturating_sub(2);
                let (width, height) = if width >= SIDE_BY_SIDE {
                    (Self::column_widths(width)[self.focus as usize], height)
                } else {
                    (width, self.heights(height)[self.focus as usize])
                };
                let page = height.saturating_sub(1) / self.lines_per_item(self.focus, width);
                self.scroll(motion, page);
            }
            _ => return false,
        }
        true
    }

    fn scroll(&mut self, motion: Motion, page: usize) {
        let pane = self.focus;
        let before = self.position(pane);
        let selected = motion.position(before, self.count(pane).saturating_sub(1), page);
        self.positions[pane as usize] = selected;
        if pane == Pane::Torrents && selected != before {
            self.positions[Pane::Files as usize] = 0;
            self.positions[Pane::Peers as usize] = 0;
        }
    }

    fn heights(&self, rows: usize) -> [usize; 3] {
        if rows < 6 {
            let mut heights = [0; 3];
            heights[self.focus as usize] = rows;
            return heights;
        }
        let side = ((rows - 2) / 3).max(2);
        let mut heights = [side; 3];
        heights[self.focus as usize] = rows - 2 * side;
        heights
    }

    fn column_widths(width: usize) -> [usize; 3] {
        let usable = width - 2 * DIVIDER.chars().count();
        [usable / 3, usable / 3, usable - 2 * (usable / 3)]
    }

    pub(super) fn body(&self, frame: &mut Vec<String>, location: &str, width: usize, end: usize) {
        frame.push(inset(Style::DIM, clip_middle(location, width)));
        let totals = format!(
            "{}/{} seeded · {} · {} uploaded",
            self.state.seeded(),
            self.torrents.len(),
            plural(self.state.peers() as usize, "peer"),
            file_size(self.state.uploaded())
        );
        frame.push(inset(Style::BOLD, clip(&totals, width)));
        let height = end.saturating_sub(frame.len());
        if width >= SIDE_BY_SIDE {
            let widths = Self::column_widths(width);
            let mut columns =
                PANES.map(|pane| self.panel(pane, widths[pane as usize], height).into_iter());
            let divider = paint(Style::DIM, DIVIDER);
            for _ in 0..height {
                let mut row = String::from(" ");
                for (index, column) in columns.iter_mut().enumerate() {
                    if index > 0 {
                        row.push_str(&divider);
                    }
                    let (style, text) = column.next().expect("one cell per pane row");
                    let pad = widths[index] - text.chars().count();
                    row.push_str(&paint(style, text));
                    let _ = write!(row, "{:pad$}", "");
                }
                frame.push(row);
            }
        } else {
            for (pane, height) in PANES.into_iter().zip(self.heights(height)) {
                for (style, text) in self.panel(pane, width, height) {
                    frame.push(inset(style, text));
                }
            }
        }
    }

    fn panel(&self, pane: Pane, width: usize, rows: usize) -> Vec<(Style, String)> {
        if rows == 0 {
            return Vec::new();
        }
        let selected = self.selected();
        let focused = self.focus == pane;
        let count = self.count(pane);
        let position = self.position(pane);
        let prefix = if focused { "› " } else { "  " };
        let title = match pane {
            Pane::Torrents => format!("Torrents · {count}"),
            Pane::Files => {
                let bytes =
                    selected.map_or(0, |(t, _)| t.files.iter().map(|file| file.bytes).sum());
                format!("Files · {count} · {}", file_size(bytes))
            }
            Pane::Peers => {
                let uploaded = selected.map_or(0, |(t, _)| t.uploaded);
                format!("Peers · {count} · {} up", file_size(uploaded))
            }
        };
        let mut lines = Vec::with_capacity(rows);
        let title_style = if focused { Style::CYAN } else { Style::BOLD };
        lines.push((title_style, clip(&format!("{prefix}{title}"), width)));
        let available = rows - 1;
        let per_item = self.lines_per_item(pane, width);
        let first = position.saturating_sub((available / per_item).max(1) - 1);
        for index in first..count {
            if lines.len() == rows {
                break;
            }
            let mut style = if index == position && (focused || pane == Pane::Torrents) {
                Style::SELECTED
            } else {
                Style::PLAIN
            };
            let mark = if pane == Pane::Torrents && index == position {
                "› "
            } else {
                "  "
            };
            let (text, address) = match (pane, selected) {
                (Pane::Torrents, _) => {
                    let torrent = &self.torrents[index];
                    let label = match torrent.phase() {
                        SeedPhase::Queued => "Queued",
                        SeedPhase::Waiting => "Waiting",
                        SeedPhase::Checking => "Checking",
                        SeedPhase::Ready => "Ready",
                        SeedPhase::Seeding => match &torrent.detail {
                            Some(detail) if !detail.peers.is_empty() => "Seeding",
                            _ => "Idle",
                        },
                        SeedPhase::Unlisted => "No file list",
                        SeedPhase::Rejected => "Rejected",
                    };
                    (with_value(mark, &torrent.repo, label, width), None)
                }
                (Pane::Files, Some((torrent, _))) => {
                    let file = &torrent.files[index];
                    (
                        with_value(mark, &file.path, &file_size(file.bytes), width),
                        None,
                    )
                }
                (Pane::Peers, Some((torrent, receiving))) => {
                    let peer = &torrent.peers[index];
                    let state = if receiving.get(index) == Some(&true) {
                        if style == Style::PLAIN {
                            style = Style::CYAN;
                        }
                        "Receiving"
                    } else {
                        "Idle"
                    };
                    let text = format!(
                        "  Peer {}  {state}  {}",
                        index + 1,
                        file_size(peer.uploaded)
                    );
                    (clip(&text, width), self.addresses.then_some(peer.address))
                }
                _ => unreachable!("file and peer rows need a selected torrent"),
            };
            lines.push((style, text));
            if let Some(address) = address {
                let address = address.to_string();
                let chunk = address_chunk(width);
                for offset in (0..address.len()).step_by(chunk).take(rows - lines.len()) {
                    let part = &address[offset..(offset + chunk).min(address.len())];
                    lines.push((Style::DIM, clip(&format!("    {part}"), width)));
                }
            }
        }
        if available > 0 && count == 0 {
            let empty = match pane {
                Pane::Torrents => "Preparing torrents…",
                Pane::Files => "No checked files",
                Pane::Peers => "No connected peers",
            };
            lines.push((Style::DIM, clip(&format!("  {empty}"), width)));
        }
        lines.resize(rows, (Style::PLAIN, String::new()));
        lines
    }
}

/// Keep the status/size visible while shortening long paths in the middle.
fn with_value(mark: &str, path: &str, value: &str, width: usize) -> String {
    let available = width.saturating_sub(mark.chars().count() + value.chars().count() + 2);
    clip(
        &format!("{mark}{}  {value}", clip_middle(path, available)),
        width,
    )
}

#[cfg(test)]
mod tests {
    use oracle_core::torrent::{SeedFile, SeedPeer};

    use super::*;
    use crate::live::Screen;

    fn sample(index: usize, peers: &[(u8, u64)]) -> SeedTorrent {
        SeedTorrent {
            index,
            phase: SeedPhase::Seeding,
            files: [SeedFile {
                path: format!("part-{index}.gguf"),
                bytes: 2 * 1024 * 1024,
            }]
            .into(),
            uploaded: peers.iter().map(|(_, bytes)| bytes).sum(),
            peers: peers
                .iter()
                .map(|(id, uploaded)| SeedPeer {
                    address: ([192, 0, 2, *id], 6881).into(),
                    uploaded: *uploaded,
                })
                .collect(),
        }
    }

    fn dashboard() -> Dashboard {
        Dashboard::new(vec!["pub/alpha", "pub/beta"])
    }

    #[test]
    fn seed_panes_stack_and_follow_the_selected_torrent() {
        let mut seed = dashboard();
        seed.update(Seeding::default(), vec![sample(1, &[]), sample(0, &[])]);
        let mut wide = vec![String::new()];
        seed.body(&mut wide, "Location  /models", 110, 13);
        assert!(
            ["Torrents", "Files", "Peers"]
                .into_iter()
                .all(|title| wide[3].contains(title))
        );
        assert!(wide[4].contains("part-0.gguf") && wide[4].contains("2.0 MiB"));
        assert!(!wide.iter().any(|line| line.contains("part-1.gguf")));

        seed.scroll(Motion::Next, 1);
        // A partial sample for alpha cannot replace the selected beta's details.
        seed.update(Seeding::default(), vec![sample(0, &[(1, 1024)])]);
        let mut narrow = vec![String::new()];
        seed.body(&mut narrow, "Location  /models", 48, 11);
        let row = |title: &str| narrow.iter().position(|line| line.contains(title)).unwrap();
        assert!(row("Torrents") < row("Files") && row("Files") < row("Peers"));
        assert!(narrow[row("Files") + 1].contains("part-1.gguf"));
        assert!(!narrow.iter().any(|line| line.contains("part-0.gguf")));
        assert!(narrow.iter().all(|line| line.chars().count() <= 49));
    }

    #[test]
    fn seed_peer_activity_uses_counter_growth_and_addresses_stay_out_of_events() {
        let mut seed = dashboard();
        seed.update(
            Seeding::default(),
            vec![
                sample(0, &[(1, 2048), (2, 1024), (3, 2048)]),
                sample(1, &[]),
            ],
        );
        seed.update(
            Seeding::default(),
            vec![
                sample(0, &[(1, 2048), (2, 4096), (3, 1024), (4, 4096)]),
                sample(1, &[]),
            ],
        );
        let mut screen = Screen {
            title: String::new(),
            info: vec!["Location  /models".to_owned()],
            hint: String::new(),
            phase: String::new(),
            stage: Vec::new(),
            progress: None,
            seed: Some(seed),
            events: None,
            lines: vec!["Checking the torrent".to_owned()],
        };

        let hidden = screen.frame(110, 25);
        assert!(hidden.iter().any(|row| row.contains("Peers · 4")));
        let row = |id| {
            let label = format!("Peer {id} ");
            hidden.iter().find(|row| row.contains(&label)).unwrap()
        };
        assert!(row(1).contains("Idle") && row(2).contains("Receiving"));
        assert!(row(3).contains("Idle") && row(4).contains("Idle"));
        assert!(!hidden.iter().any(|row| row.contains("192.0.2.")));

        assert!(screen.apply(Key::Addresses));
        let visible = screen.frame(50, 14);
        assert!(visible.iter().any(|row| row.contains("192.0.2.1:6881")));
        assert!(screen.apply(Key::Events));
        let events = screen.frame(50, 14);
        assert!(
            events
                .iter()
                .any(|row| row.contains("Checking the torrent"))
        );
        assert!(!events.iter().any(|row| row.contains("192.0.2.")));
    }
}
