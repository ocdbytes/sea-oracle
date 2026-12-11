//! The current likes and download counts of the repos, from Hugging Face.
//!
//! `data/models.csv` holds the numbers of the day it was written. The
//! selection screen of `download` shows the likes and the credibility of a
//! model, so this module reads the numbers again:
//!
//! - [`current`] returns the numbers of the models of a catalogue. It uses
//!   the numbers saved on this machine while they are younger than
//!   [`MAX_AGE`], and asks Hugging Face otherwise.
//! - [`Catalogue::with_popularity`] puts the numbers into a catalogue.
//!
//! Only likes and all-time downloads are fetched, and no token is sent. A
//! fetch that fails never stops a command: the caller keeps the numbers it
//! has. `models.md` section 13.9 gives the rules and their basis.

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::catalogue::Catalogue;
use crate::csv;
use crate::download;

/// How long saved numbers are used before they are fetched again.
///
/// A fetch is one request per model, and Hugging Face allows an address
/// without a login 500 requests in 5 minutes. The numbers are therefore not
/// fetched on every run.
pub const MAX_AGE: Duration = Duration::from_secs(60 * 60);

/// The seconds that `curl` gives one request.
const TIME_LIMIT: u32 = 10;
/// The requests that run at the same time. With all of them started
/// together, the whole fetch ends within about [`TIME_LIMIT`] seconds.
const PARALLEL: u32 = 100;

/// The name of the saved numbers in an error of the CSV reader.
const FILE: &str = "likes.csv";
const HEADER: &str = "model,likes,downloads_all_time";

/// The likes and all-time downloads of repos, as Hugging Face reported them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Popularity {
    /// The repo id, the likes and the all-time downloads of each repo.
    numbers: Vec<(String, u64, u64)>,
    fetched: SystemTime,
}

impl Popularity {
    /// Returns how long ago the numbers were fetched.
    pub fn age(&self) -> Duration {
        self.fetched.elapsed().unwrap_or_default()
    }

    /// Returns the likes and the all-time downloads of the repo `id`, when
    /// Hugging Face reported them.
    pub(crate) fn numbers(&self, id: &str) -> Option<(u64, u64)> {
        self.numbers
            .iter()
            .find(|(repo, ..)| repo == id)
            .map(|(_, likes, downloads)| (*likes, *downloads))
    }

    /// Returns true while the numbers are younger than [`MAX_AGE`].
    fn is_fresh(&self) -> bool {
        // A time in the future means the clock was changed. The numbers
        // are then fetched again.
        self.fetched.elapsed().is_ok_and(|age| age < MAX_AGE)
    }

    /// Reads the numbers saved at `path`. Their age is the age of the file.
    ///
    /// Returns `None` when the file is missing or does not hold numbers.
    fn load(path: &Path) -> Option<Self> {
        let fetched = std::fs::metadata(path).ok()?.modified().ok()?;
        let text = std::fs::read_to_string(path).ok()?;
        let numbers = csv::read(FILE, &text)
            .ok()?
            .iter()
            .map(|row| {
                Some((
                    row.text("model").ok()?.to_owned(),
                    row.parse("likes").ok()?,
                    row.parse("downloads_all_time").ok()?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        (!numbers.is_empty()).then_some(Self { numbers, fetched })
    }

    /// Writes the numbers to `path`, and creates its folder when needed.
    fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut text = format!("{HEADER}\n");
        for (id, likes, downloads) in &self.numbers {
            let record = [id.as_str(), &likes.to_string(), &downloads.to_string()];
            text.push_str(&csv::write_record(&record));
            text.push('\n');
        }
        crate::write_atomic(path, text.as_bytes())
    }
}

/// Reads the answers of Hugging Face from `text`, which holds one JSON
/// object per repo in any order.
///
/// An object without an id and both numbers is left out. That covers the
/// answer for a repo that is gone and a refused request.
fn parse(text: &str) -> Vec<(String, u64, u64)> {
    // `curl` writes the answers of parallel requests to one stream. An
    // answer is a JSON object without an object inside, so it ends at the
    // first `}`. Two answers that were mixed do not parse and are dropped.
    text.split('}')
        .filter_map(|object| {
            let answer: Value = serde_json::from_str(&format!("{object}}}")).ok()?;
            Some((
                answer["id"].as_str()?.to_owned(),
                answer["likes"].as_u64()?,
                answer["downloadsAllTime"].as_u64()?,
            ))
        })
        .collect()
}

/// Asks Hugging Face for the numbers of every model of `catalogue`.
///
/// Returns `None` when no model was answered: `curl` is missing, the machine
/// is offline, or Hugging Face refuses the requests.
fn fetch(catalogue: &Catalogue) -> Option<Popularity> {
    // `globoff` keeps `curl` from reading the brackets as a range.
    let mut config = format!(
        "silent\ngloboff\nparallel\nparallel-max = {PARALLEL}\n\
         connect-timeout = {TIME_LIMIT}\nmax-time = {TIME_LIMIT}\n"
    );
    for model in catalogue.models() {
        let url = format!(
            "{}?expand[]=likes&expand[]=downloadsAllTime",
            download::api(model.id())
        );
        config.push_str(&format!("url = {}\n", download::quoted(&url)));
    }
    let output = download::curl_output(&config).ok()?;
    let mut numbers = parse(&String::from_utf8_lossy(&output.stdout));
    numbers.retain(|(id, ..)| catalogue.model(id).is_some());
    (!numbers.is_empty()).then(|| Popularity {
        numbers,
        fetched: SystemTime::now(),
    })
}

/// Applies the rule of [`current`] to the numbers saved at `path`.
///
/// `fetch` asks Hugging Face. It is a parameter so that the rule is tested
/// without a network.
fn resolve(path: &Path, fetch: impl FnOnce() -> Option<Popularity>) -> Option<Popularity> {
    let saved = Popularity::load(path);
    if saved.as_ref().is_some_and(Popularity::is_fresh) {
        return saved;
    }
    match fetch() {
        Some(live) => {
            // A failed save costs one more fetch on the next run.
            let _ = live.save(path);
            Some(live)
        }
        None => saved,
    }
}

/// Returns the current numbers of the models of `catalogue`.
///
/// The numbers saved at `path` are returned while they are younger than
/// [`MAX_AGE`]. Otherwise Hugging Face is asked, and its answers replace the
/// saved numbers. `on_fetch` is called before that, because the requests can
/// take seconds. When Hugging Face answers for no model, the saved numbers
/// are returned at any age.
///
/// Returns `None` when there are no numbers at all. The caller then keeps
/// the numbers of the catalogue, as it does for each model that is missing
/// from the result.
pub fn current(catalogue: &Catalogue, path: &Path, on_fetch: impl FnOnce()) -> Option<Popularity> {
    resolve(path, || {
        on_fetch();
        fetch(catalogue)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::Credibility;
    use crate::fixtures::{BUILDS, SUPPORT};

    /// Returns numbers for the repo `a/b` that were fetched just now.
    fn live(likes: u64, downloads: u64) -> Popularity {
        Popularity {
            numbers: vec![("a/b".to_owned(), likes, downloads)],
            fetched: SystemTime::now(),
        }
    }

    #[test]
    fn answers_are_read_and_incomplete_ones_are_left_out() {
        let text = "{\"_id\":\"6a7\",\"id\":\"Qwen/Qwen3.8-27B\",\"likes\":21365,\
                    \"downloadsAllTime\":26469106}{\"error\":\"Repository not found\"}\n\
                    {\"_id\":\"1\",\"id\":\"a/b\",\"downloadsAllTime\":7,\"likes\":0}\
                    {\"_id\":\"2\",\"id\":\"no/likes\",\"likes\":null,\"downloadsAllTime\":7}\
                    {\"_id\":\"3\",\"id\":\"mixed/one\",\"likes\":21{\"_id\":\"4\",\
                    \"id\":\"mixed/two\",\"likes\":5,\"downloadsAllTime\":7}\
                    365,\"downloadsAllTime\":9}<html>429</html>";
        assert_eq!(
            parse(text),
            [
                ("Qwen/Qwen3.8-27B".to_owned(), 21365, 26_469_106),
                ("a/b".to_owned(), 0, 7)
            ]
        );
        assert!(parse("").is_empty());
    }

    #[test]
    fn saved_numbers_are_used_while_fresh_and_when_the_fetch_fails() {
        let folder = crate::fixtures::temp("likes");
        let path = folder.join("likes.csv");
        let _ = std::fs::remove_dir_all(&folder);

        // Without saved numbers, a failed fetch gives nothing.
        assert_eq!(resolve(&path, || None), None);
        // A fetch that succeeds is saved, and the folder is created.
        let fetched = resolve(&path, || Some(live(5, 7))).unwrap();
        assert_eq!(fetched.numbers("a/b"), Some((5, 7)));
        // Fresh numbers are used without a fetch.
        let saved = resolve(&path, || panic!("fresh numbers were fetched again")).unwrap();
        assert_eq!(saved.numbers("a/b"), Some((5, 7)));
        assert_eq!(saved.numbers("other/repo"), None);

        // Old numbers are fetched again. They are kept when the fetch fails.
        let old = SystemTime::now() - 2 * MAX_AGE;
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old).unwrap();
        let kept = resolve(&path, || None).unwrap();
        assert_eq!(kept.numbers("a/b"), Some((5, 7)));
        assert!(kept.age() >= MAX_AGE);
        let fresh = resolve(&path, || Some(live(6, 8))).unwrap();
        assert_eq!(fresh.numbers("a/b"), Some((6, 8)));
        assert!(Popularity::load(&path).unwrap().is_fresh());

        // A file that does not hold numbers counts as no file.
        std::fs::write(&path, "model,likes\na/b,many\n").unwrap();
        assert_eq!(resolve(&path, || None), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn live_numbers_replace_the_likes_and_the_credibility_of_a_model() {
        let models = "model,family,arch,essential,credibility,likes,category,notes,\
                      one_build_file,data_date\n\
                      a/b,f,moe,,medium,999,stock,,,2026-12-11\n\
                      c/d,f,moe,,low,5,stock,,,2026-12-11\n";
        let builds = format!("{BUILDS}a/b,b.gguf,gguf,1,0,rev1\nc/d,d.gguf,gguf,1,0,rev2\n");
        let catalogue = Catalogue::from_csv(models, &builds, "engine\n", SUPPORT)
            .unwrap()
            .with_popularity(&live(1_000, 6_200_000));
        let [changed, kept] = catalogue.models() else {
            panic!("expected two models");
        };
        assert_eq!((changed.likes(), changed.is_live()), (1_000, true));
        assert_eq!(changed.credibility(), Credibility::High);
        assert_eq!(changed.revision(), "rev1");
        // A model without live numbers keeps those of the catalogue.
        assert_eq!((kept.likes(), kept.is_live()), (5, false));
        assert_eq!(kept.credibility(), Credibility::Low);
        assert_eq!(kept.data_date(), "2026-12-11");
    }
}
