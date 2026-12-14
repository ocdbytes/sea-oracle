//! The addresses of Hugging Face and the token that a gated repo needs.
//!
//! A [`Token`] is sent only when the caller passes one. `curl` receives it
//! on standard input and not on its command line, so that other users of
//! the machine cannot read it from the process list.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::curl;
use crate::download::DownloadError;

const HUB: &str = "https://huggingface.co";

/// Percent-encodes `segment`, one part of a path, for an address.
pub(crate) fn encode_segment(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Returns the address of the page of the repo `id` on Hugging Face.
///
/// On the page of a gated repo, a user who is logged in requests access to
/// its files.
#[must_use]
pub fn page(id: &str) -> String {
    let repo: Vec<String> = id.split('/').map(encode_segment).collect();
    format!("{HUB}/{}", repo.join("/"))
}

/// Returns the address of the repo `id` in the API of Hugging Face.
pub(crate) fn api(id: &str) -> String {
    page(id).replacen(HUB, &format!("{HUB}/api/models"), 1)
}

/// A Hugging Face access token.
///
/// The text is never printed: [`fmt::Debug`] shows a placeholder.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// Creates a token from text, with surrounding white space removed.
    ///
    /// Returns `None` when the text is empty or holds a character that
    /// cannot be part of a token, such as a space, a quote or a line break.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let valid = !text.is_empty()
            && text
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\');
        valid.then(|| Self(text.to_owned()))
    }

    /// Finds the token of a user who is logged in to Hugging Face.
    ///
    /// `env` returns the value of an environment variable, and `read`
    /// returns the text of a file. The token is looked up in the order that
    /// the Hugging Face tools use: `HF_TOKEN`, then the file named by
    /// `HF_TOKEN_PATH`, then `token` in the folder `HF_HOME`, which defaults
    /// to `huggingface` in `XDG_CACHE_HOME` or in `~/.cache`.
    #[must_use]
    pub fn detect(
        env: impl Fn(&str) -> Option<String>,
        read: impl Fn(&Path) -> Option<String>,
    ) -> Option<Self> {
        let set = |name: &str| env(name).filter(|value| !value.is_empty());
        if let Some(token) = set("HF_TOKEN").and_then(|text| Self::new(&text)) {
            return Some(token);
        }
        let file = set("HF_TOKEN_PATH").map(PathBuf::from).or_else(|| {
            let home = set("HF_HOME").map(PathBuf::from).or_else(|| {
                let cache = set("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .or_else(|| Some(PathBuf::from(set("HOME")?).join(".cache")))?;
                Some(cache.join("huggingface"))
            })?;
            Some(home.join("token"))
        })?;
        read(&file).and_then(|text| Self::new(&text))
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Token(<hidden>)")
    }
}

/// Returns the `curl` config lines that send `token`, if there is one.
pub(crate) fn auth(token: Option<&Token>) -> String {
    // `oauth2-bearer` is a credential, which curl sends to the first host
    // only. The Hub redirects large files to another host.
    token.map_or_else(String::new, |token| {
        format!("oauth2-bearer = {}\n", curl::quoted(&token.0))
    })
}

/// Asks Hugging Face whether it accepts `token`.
///
/// # Errors
///
/// Returns an error when `curl` cannot run or the server gives an answer
/// other than "accepted" or "not authorized".
pub fn token_is_accepted(token: &Token) -> Result<bool, DownloadError> {
    let url = format!("{HUB}/api/whoami-v2");
    let config = format!(
        "url = {}\nsilent\noutput = {}\nwrite-out = \"%{{http_code}}\"\n{}",
        curl::quoted(&url),
        curl::quoted("/dev/null"),
        auth(Some(token))
    );
    // The config asks curl to write the status code to standard output.
    let output = curl::output(&config)?;
    let status: Option<u16> = String::from_utf8_lossy(&output.stdout).trim().parse().ok();
    match (status, output.status.code()) {
        (Some(200), _) => Ok(true),
        (Some(401), _) => Ok(false),
        (Some(status), _) if status >= 400 => Err(DownloadError::Http { url, status }),
        (_, code) => Err(DownloadError::Curl { url, code }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_validated_and_never_printed() {
        assert!(Token::new("  hf_abcDEF123\n").is_some());
        assert!(Token::new("").is_none());
        assert!(Token::new("two words").is_none());
        assert!(Token::new("quote\"inside").is_none());
        assert!(Token::new("line\nbreak").is_none());
        let token = Token::new("hf_secret").unwrap();
        assert_eq!(format!("{token:?}"), "Token(<hidden>)");
        assert_eq!(auth(Some(&token)), "oauth2-bearer = \"hf_secret\"\n");
        assert_eq!(auth(None), "");
    }

    #[test]
    fn a_repo_has_its_page_and_its_address_in_the_api() {
        assert_eq!(page("sec/cyber"), "https://huggingface.co/sec/cyber");
        assert_eq!(page("a b/c"), "https://huggingface.co/a%20b/c");
        assert_eq!(
            api("sec/cyber"),
            "https://huggingface.co/api/models/sec/cyber"
        );
    }

    #[test]
    fn a_token_is_found_in_the_order_of_the_hugging_face_tools() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        let file = |expected: &'static str| {
            move |path: &Path| (path == Path::new(expected)).then(|| "hf_file\n".to_owned())
        };
        let none = |_: &Path| None;
        let token = |text| Token::new(text);

        let both = env(&[("HF_TOKEN", "hf_env"), ("HOME", "/home/u")]);
        assert_eq!(
            Token::detect(both, file("/home/u/.cache/huggingface/token")),
            token("hf_env")
        );
        let home = env(&[("HOME", "/home/u")]);
        assert_eq!(
            Token::detect(home, file("/home/u/.cache/huggingface/token")),
            token("hf_file")
        );
        let xdg = env(&[("HOME", "/home/u"), ("XDG_CACHE_HOME", "/cache")]);
        assert_eq!(
            Token::detect(xdg, file("/cache/huggingface/token")),
            token("hf_file")
        );
        let hf_home = env(&[("HOME", "/home/u"), ("HF_HOME", "/hf")]);
        assert_eq!(Token::detect(hf_home, file("/hf/token")), token("hf_file"));
        let path = env(&[("HF_HOME", "/hf"), ("HF_TOKEN_PATH", "/secret/t")]);
        assert_eq!(Token::detect(path, file("/secret/t")), token("hf_file"));
        assert_eq!(Token::detect(env(&[("HOME", "/home/u")]), none), None);
        assert_eq!(Token::detect(env(&[]), none), None);
    }
}
