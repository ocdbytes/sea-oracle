//! The files that a repo holds on Hugging Face now.

use serde_json::Value;

use crate::{curl, hub};

/// The seconds that `curl` waits for a connection.
const CONNECT_LIMIT: u32 = 10;
/// The seconds that `curl` gives one request. A listing has some KiB.
const TIME_LIMIT: u32 = 30;
/// The text that ends the line that `curl` writes after each answer.
const MARK: &str = "sea-oracle-answer";

/// One file of a repo, as Hugging Face lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RemoteFile {
    pub(super) path: String,
    pub(super) bytes: u64,
    /// The SHA-256, which Hugging Face publishes for a file in Git LFS.
    pub(super) sha256: Option<String>,
    /// The Git blob id, which Hugging Face publishes for every file.
    pub(super) git_blob: String,
}

/// The files of a repo on Hugging Face at its newest commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub(super) commit: String,
    modified: String,
    pub(super) files: Vec<RemoteFile>,
}

impl Listing {
    /// Returns the day of the last change of the repo, such as `2026-12-11`.
    pub fn modified(&self) -> &str {
        &self.modified
    }

    /// Reads a listing from the JSON answer of Hugging Face to a request
    /// for a repo with its file list.
    ///
    /// Returns `None` when the text is not such an answer.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let files = value["siblings"]
            .as_array()?
            .iter()
            .map(|file| {
                Some(RemoteFile {
                    path: file["rfilename"].as_str()?.to_owned(),
                    bytes: file["size"].as_u64()?,
                    sha256: file["lfs"]["sha256"].as_str().map(str::to_owned),
                    git_blob: file["blobId"].as_str()?.to_owned(),
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            commit: value["sha"].as_str()?.to_owned(),
            modified: value["lastModified"].as_str()?.get(..10)?.to_owned(),
            files,
        })
    }
}

/// Why the files of a repo could not be listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreachable {
    /// Hugging Face answered with this HTTP status. It answers 401 for a
    /// repo that was removed or made private.
    Refused(u16),
    /// There was no answer, or it was not a list of files.
    NoAnswer,
}

/// Splits the output of `curl` into the status and the body of each answer.
///
/// `curl` writes a line with the status and [`MARK`] after every answer.
fn answers(output: &str) -> Vec<(u16, String)> {
    let mut found = Vec::new();
    let mut body = String::new();
    for line in output.lines() {
        let status = line
            .strip_suffix(MARK)
            .and_then(|status| status.trim().parse().ok());
        match status {
            Some(status) => found.push((status, std::mem::take(&mut body))),
            None => body.push_str(line),
        }
    }
    found
}

/// Asks Hugging Face for the current files of each repo of `repos`.
///
/// The result has one entry per repo, in the same order. The requests are
/// sent without a token. Hugging Face lists the files of a gated repo
/// without one.
#[must_use]
pub fn listings(repos: &[&str]) -> Vec<Result<Listing, Unreachable>> {
    // ponytail: one request after the other on one connection. Send them in
    // parallel, with one output file per repo, when a location holds so many
    // repos that the wait matters.
    let mut config = format!(
        "silent\nlocation\nconnect-timeout = {CONNECT_LIMIT}\nmax-time = {TIME_LIMIT}\n\
         write-out = \"\\n%{{http_code}} {MARK}\\n\"\n"
    );
    for repo in repos {
        let url = format!("{}?blobs=true", hub::api(repo));
        config.push_str(&format!("url = {}\n", curl::quoted(&url)));
    }
    let answers = curl::output(&config)
        .map(|output| answers(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default();
    (0..repos.len())
        .map(|index| match answers.get(index) {
            Some((200, body)) => Listing::parse(body).ok_or(Unreachable::NoAnswer),
            Some((status, _)) if *status >= 300 => Err(Unreachable::Refused(*status)),
            _ => Err(Unreachable::NoAnswer),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::fixtures::{ABC_BLOB, answer};

    #[test]
    fn the_output_of_curl_is_split_into_answers() {
        let output = "{\"a\":1}\n200 sea-oracle-answer\n{\"error\":\"x\"}\n\
                      401 sea-oracle-answer\n\n000 sea-oracle-answer\n";
        assert_eq!(
            answers(output),
            [
                (200, "{\"a\":1}".to_owned()),
                (401, "{\"error\":\"x\"}".to_owned()),
                (0, String::new())
            ]
        );
        assert!(answers("").is_empty());
    }

    #[test]
    fn a_listing_is_read_from_the_answer_of_hugging_face() {
        let text = answer(&[
            ("config.json", 3, ABC_BLOB, None),
            ("a.gguf", 30, "b1", Some("aa")),
        ]);
        let listing = Listing::parse(&text).unwrap();
        assert_eq!(
            (listing.commit.as_str(), listing.modified()),
            ("rev2", "2026-12-10")
        );
        assert_eq!(listing.files.len(), 2);
        assert_eq!(listing.files[0].sha256, None);
        assert_eq!(listing.files[1].sha256.as_deref(), Some("aa"));
        // An answer without a file list is not a listing.
        assert_eq!(Listing::parse("{\"error\":\"Repository not found\"}"), None);
        assert_eq!(Listing::parse("<html>429</html>"), None);
    }
}
