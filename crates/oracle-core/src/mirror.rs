//! Torrent mirrors of the catalogue repos, from the index `pirateface.co`.
//!
//! `download` fetches a large file by BitTorrent first when a torrent holds
//! it. No model card of the catalogue names a torrent, so this module asks a
//! torrent index, each time a download starts.
//!
//! [`lookup`] asks the search path of the index, `/s/ORG+NAME`. It answers
//! in plain text with one line per torrent: the repo, the size, the seeders
//! and the magnet link. The `robots.txt` of the index disallows its `/api`
//! paths, so no request goes there.
//!
//! A repo can be on the index only as a copy: a repo with the same name
//! under another owner. Such a torrent is used too, when the repo itself has
//! no torrent with a seeder.
//!
//! A magnet link holds the info-hash and the trackers of a torrent, and not
//! its file list. The `torrent` module asks peers for the file list, and finds the
//! wanted files in it by path and size.
//!
//! The index is not trusted. A file gets its name only when the downloaded
//! data has the SHA-256 that the catalogue or the record holds
//! (`download::fetch_by_torrent`). An index that lists a wrong torrent costs
//! time, and cannot change which data is accepted.
//!
//! No token is sent to the index. A request that fails gives "no torrent",
//! and never an error: the file is then fetched over HTTPS. `models.md`
//! section 13.11 gives the request and the rules.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{curl, hub};

/// The address of the index.
pub const INDEX: &str = "https://pirateface.co";

/// The seconds that `curl` gives one request to the index. On 2026-12-11 a
/// request took 0.8 to 3.8 seconds, and some got no answer.
const TIME_LIMIT: u32 = 10;
/// The requests that run at the same time.
const PARALLEL: u32 = 8;
/// The largest answer that is read: 1 MiB. The answer for one repo has
/// about 500 bytes for each torrent.
const MAX_ANSWER: u64 = 1024 * 1024;

/// One torrent of a repo, as the index lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mirror {
    /// The repo that the index was asked about.
    repo: String,
    /// The repo id that the index lists the torrent under.
    listed: String,
    seeders: u64,
    magnet: String,
}

impl Mirror {
    /// Returns the repo that the index was asked about.
    pub fn repo(&self) -> &str {
        &self.repo
    }

    /// Returns the repo id that the index lists the torrent under. It is
    /// not [`Mirror::repo`] for a copy of the repo under another owner.
    pub fn listed_as(&self) -> &str {
        &self.listed
    }

    /// Returns the peers that had the whole torrent when the index last
    /// counted them.
    pub fn seeders(&self) -> u64 {
        self.seeders
    }

    /// Returns the magnet link of the torrent.
    pub fn magnet(&self) -> &str {
        &self.magnet
    }
}

/// Returns the torrent to use for `repo` from `mirrors`.
///
/// A torrent with a seeder comes before one without. Then the torrent that
/// is listed under the id of the repo comes before a copy under another
/// owner. Then the torrent with more seeders comes first.
pub fn best<'a>(mirrors: &'a [Mirror], repo: &str) -> Option<&'a Mirror> {
    // ponytail: only this torrent is tried. Try the next ones too if a build
    // is often missing from the first one.
    mirrors
        .iter()
        .filter(|mirror| mirror.repo == repo)
        .max_by_key(|mirror| (mirror.seeders > 0, mirror.listed == repo, mirror.seeders))
}

/// Returns true when the index lists a torrent of `repo` under the id
/// `listed`: the id of the repo, or the name of the repo under another
/// owner.
///
/// A repo with the same name under another owner is taken as a copy of the
/// repo. That is a guess. A file of it is used only when it has the path,
/// the size and the SHA-256 of the file of the repo.
fn lists(listed: &str, repo: &str) -> bool {
    listed == repo
        || matches!(
            (listed.split_once('/'), repo.split_once('/')),
            (Some((_, theirs)), Some((_, ours))) if theirs.eq_ignore_ascii_case(ours)
        )
}

/// Returns true for a magnet link with a v1 info-hash of 40 hex digits.
fn is_magnet(magnet: &str) -> bool {
    let hash = magnet.strip_prefix("magnet:?").and_then(|query| {
        query
            .split('&')
            .find_map(|part| part.strip_prefix("xt=urn:btih:"))
    });
    hash.is_some_and(|hash| hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Reads one line of the answer for `repo`: `LISTED  SIZE  N seeds  MAGNET`.
/// The size is a number with a unit, or `-`.
///
/// Returns `None` for a line that is not a torrent, and for a torrent that
/// is not one of `repo`.
fn mirror_of(line: &str, repo: &str) -> Option<Mirror> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let (&listed, &magnet) = (fields.first()?, fields.last()?);
    // The name is printed, and a control character could change what the
    // terminal shows.
    if !lists(listed, repo) || listed.chars().any(char::is_control) || !is_magnet(magnet) {
        return None;
    }
    let word = fields.iter().position(|field| field.starts_with("seed"))?;
    Some(Mirror {
        repo: repo.to_owned(),
        listed: listed.to_owned(),
        seeders: fields.get(word.checked_sub(1)?)?.parse().ok()?,
        magnet: magnet.to_owned(),
    })
}

/// Reads the answer for `repo`.
///
/// The path is a search, so an answer also lists repos with a similar name.
/// Only the torrents of `repo` and of its copies under another owner are
/// kept.
fn parse(text: &str, repo: &str) -> Vec<Mirror> {
    text.lines()
        .filter_map(|line| mirror_of(line, repo))
        .collect()
}

/// Returns the search words for a repo: its owner and its name.
fn words(repo: &str) -> String {
    repo.split('/')
        .map(hub::encode_segment)
        .collect::<Vec<_>>()
        .join("+")
}

/// Creates a new folder for the answers of one lookup, in the folder for
/// temporary files, and returns it. Returns `None` when it cannot be made.
///
/// On Linux the folder for temporary files is shared by all users. A folder
/// that is already there can belong to another user, who can have put links
/// into it that point at files of this user, which `curl` would then write
/// to. So the folder is made with `create_dir`, which fails for a name that
/// exists, also when the name is a link. The name holds the time in
/// nanoseconds, so that another user cannot take it in advance and so stop
/// every lookup.
fn answer_folder() -> Option<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let name = format!("sea-oracle-index-{}-{nanos}", std::process::id());
    let folder = std::env::temp_dir().join(name);
    std::fs::create_dir(&folder).ok().map(|()| folder)
}

/// Asks the index for the torrents of `repos`, with one request for each
/// repo.
///
/// The caller leaves out the repos that must not use a torrent, so that
/// their names are not sent. The first request that gets no answer ends all
/// of them, so that an index that cannot be reached costs one time limit,
/// and not one for each repo. The repos without an answer have no torrent.
///
/// Returns `None` when the index gave no answer at all, so that the caller
/// does not say that it lists no torrent.
pub fn lookup(repos: &[&str]) -> Option<Vec<Mirror>> {
    lookup_at(INDEX, repos)
}

/// Asks the index at the address `index`, as [`lookup`] does.
fn lookup_at(index: &str, repos: &[&str]) -> Option<Vec<Mirror>> {
    if repos.is_empty() {
        return Some(Vec::new());
    }
    // Each answer goes to its own file. The requests run at the same time,
    // and their answers would be mixed on one stream.
    let folder = answer_folder()?;
    let answer = |number: usize| folder.join(number.to_string());
    let mut config = format!(
        "silent\nlocation\nuser-agent = \"sea-oracle\"\nmax-filesize = {MAX_ANSWER}\n\
         connect-timeout = {TIME_LIMIT}\nmax-time = {TIME_LIMIT}\n\
         parallel\nparallel-max = {PARALLEL}\nfail-early\n"
    );
    for (number, repo) in repos.iter().enumerate() {
        let url = format!("{index}/s/{}", words(repo));
        config.push_str(&curl::request(&url, &answer(number)));
    }
    // What `curl` wrote before it ended is read, whatever its exit code.
    let answered = curl::output(&config).is_ok_and(|output| output.status.success());
    let mirrors = repos
        .iter()
        .enumerate()
        .flat_map(|(number, repo)| {
            let text = std::fs::read(answer(number)).unwrap_or_default();
            parse(&String::from_utf8_lossy(&text), repo)
        })
        .collect::<Vec<_>>();
    let _ = std::fs::remove_dir_all(&folder);
    (answered || !mirrors.is_empty()).then_some(mirrors)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer for `pub/one`, as the index gives it. The search also
    /// finds a repo with a longer name, and a copy of the repo under
    /// another owner. The last lines are not torrents that can be used.
    const ANSWER: &str = "\
pub/one       6.0 GiB  5 seeds  magnet:?xt=urn:btih:4FE4B101834AC0E5A63FBD9EE233A6E191CA6D2E&tr=udp%3A%2F%2Ft.example%3A6969&ws=https%3A%2F%2Fexample%2F
pub/one       -  9 seeds  magnet:?xt=urn:btih:520a31aae88ff86e105c7af8e50a21e468f52b7a&xt=urn:btmh:1220aa&tr=udp%3A%2F%2Ft.example%3A6969
pub/one-more  1.2 GiB  0 seeds  magnet:?xt=urn:btih:c650533da63bc73a2804c8f469762331fdea1de0
copy/ONE      6.0 GiB  30 seeds  magnet:?xt=urn:btih:af466045167a23002f7df328b28fbf4b8aa47039
pub/one       1.0 GiB  many seeds  magnet:?xt=urn:btih:c650533da63bc73a2804c8f469762331fdea1de0
pub/one       1.0 GiB  1 seeds  magnet:?xt=urn:btmh:1220aa
pub/one       1.0 GiB  1 seeds  magnet:?xt=urn:btih:../../outside
pub/one       1.0 GiB  1 seeds
not found
<html>busy</html>
";

    /// Returns a torrent that the index lists under `listed`, for `repo`.
    fn mirror(repo: &str, listed: &str, seeders: u64) -> Mirror {
        let line = format!(
            "{listed}  1.0 GiB  {seeders} seeds  magnet:?xt=urn:btih:{}",
            "ab".repeat(20)
        );
        mirror_of(&line, repo).unwrap()
    }

    #[test]
    fn an_index_that_does_not_answer_is_not_an_index_without_torrents() {
        // A port where nothing listens refuses the connection at once.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        assert_eq!(lookup_at(&address, &["pub/model"]), None);
        assert_eq!(lookup_at(&address, &[]), Some(Vec::new()));
    }
    #[test]
    fn an_answer_is_read_and_other_lines_are_left_out() {
        // Three lines are torrents of the repo: two under its id, one of
        // them without a size, and a copy under another owner. The others
        // have another name, no number of seeders, no v1 info-hash of 40
        // hex digits, or no magnet link.
        let mirrors = parse(ANSWER, "pub/one");
        assert_eq!(mirrors.len(), 3);
        let first = &mirrors[0];
        assert_eq!((first.repo(), first.listed_as()), ("pub/one", "pub/one"));
        assert_eq!(first.seeders(), 5);
        assert!(first.magnet().starts_with("magnet:?xt=urn:btih:4FE4"));
        let copy = &mirrors[2];
        assert_eq!((copy.repo(), copy.listed_as()), ("pub/one", "copy/ONE"));
        // A repo that the answer lists is kept only in its own answer.
        assert_eq!(parse(ANSWER, "pub/one-more").len(), 1);
        assert!(parse(ANSWER, "pub/none").is_empty());
        assert!(parse("", "pub/one").is_empty());
        let magnet = "magnet:?xt=urn:btih:4fe4b101834ac0e5a63fbd9ee233a6e191ca6d2e";
        let line = |owner: &str| format!("{owner}/one  1 GiB  5 seeds  {magnet}");
        assert_eq!(parse(&line("copy"), "pub/one").len(), 1);
        assert!(parse(&line("co\x1b[2Kpy"), "pub/one").is_empty());
        assert!(parse(&line("co\u{9b}py"), "pub/one").is_empty());
    }

    #[test]
    fn a_copy_is_a_repo_with_the_same_name_under_another_owner() {
        assert!(lists("pub/one", "pub/one"));
        assert!(lists("copy/one", "pub/one"));
        assert!(lists("copy/One", "pub/one"));
        // A longer name, a name that holds the owner, and an id without an
        // owner are other repos.
        assert!(!lists("pub/one-more", "pub/one"));
        assert!(!lists("copy/pub-one", "pub/one"));
        assert!(!lists("one", "pub/one"));
    }

    #[test]
    fn a_seeded_torrent_comes_first_then_the_id_of_the_repo() {
        let pick = |mirrors: &[Mirror]| {
            best(mirrors, "pub/one").map(|mirror| (mirror.listed_as().to_owned(), mirror.seeders()))
        };
        let own = |seeders| mirror("pub/one", "pub/one", seeders);
        let copy = |seeders| mirror("pub/one", "copy/one", seeders);
        // The torrent under the id of the repo, although a copy has more
        // seeders.
        assert_eq!(pick(&[copy(30), own(1)]), Some(("pub/one".to_owned(), 1)));
        // A copy with a seeder, when the torrent of the repo has none or
        // is not listed.
        assert_eq!(pick(&[own(0), copy(2)]), Some(("copy/one".to_owned(), 2)));
        assert_eq!(pick(&[copy(2), copy(7)]), Some(("copy/one".to_owned(), 7)));
        // No seeder at all: the torrent under the id of the repo.
        assert_eq!(pick(&[copy(0), own(0)]), Some(("pub/one".to_owned(), 0)));
        // More seeders, among torrents under the id of the repo.
        assert_eq!(pick(&[own(5), own(9)]), Some(("pub/one".to_owned(), 9)));
        // A torrent that was found for another repo is not one of this repo.
        assert_eq!(pick(&[mirror("pub/two", "pub/two", 3)]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn a_repo_id_gives_the_search_words() {
        assert_eq!(words("pub/one model"), "pub+one%20model");
        assert_eq!(lookup(&[]), Some(Vec::new()));
    }

    #[test]
    fn the_answers_go_to_a_folder_that_was_not_there() {
        let (first, second) = (answer_folder().unwrap(), answer_folder().unwrap());
        // A folder that exists is never taken: `create_dir` refuses it.
        let taken = std::fs::create_dir(&first).is_err();
        let made = first.is_dir() && second.is_dir() && first != second;
        for folder in [&first, &second] {
            std::fs::remove_dir(folder).unwrap();
        }
        assert!(taken && made);
    }
}
