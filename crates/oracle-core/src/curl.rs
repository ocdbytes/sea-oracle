//! Running `curl`, which makes every HTTP request of the crate.
//!
//! A request is written as a `curl` config and given to `curl` on its
//! standard input, so that no value appears on its command line, where
//! other users of the machine could read it from the process list. Every
//! value goes through `quoted` or `request`, which keep it on one line of
//! the config.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::task::Poll;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::Watch;
use crate::download::DownloadError;

/// The process ids of the `curl` processes that run now, for [`stop_all`].
static RUNNING: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Locks the list of the `curl` processes that run now.
fn running() -> MutexGuard<'static, Vec<u32>> {
    // The list stays valid when a thread panicked while it held the lock.
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Removes the process `id` from the list of [`stop_all`], after it ended.
fn forget(id: u32) {
    running().retain(|running| *running != id);
}

/// Stops every `curl` process that runs now.
///
/// The program calls it before it ends on a signal that is sent to it
/// alone, such as SIGTERM from `kill PID`. Its `curl` would otherwise go on
/// writing into the location after the lock of the location is released.
pub fn stop_all() {
    // ponytail: an id is removed just after its process is reaped, so a
    // signal in that moment could reach a new process with the same id.
    // Reap under the lock if that ever matters.
    let ids = running().clone();
    stop(&ids);
}

/// Sends SIGTERM to the processes `ids`. `kill` is built into the shell, as
/// for the live screen.
fn stop(ids: &[u32]) {
    if ids.is_empty() {
        return;
    }
    let _ = Command::new("sh")
        .args(["-c", "kill -TERM \"$@\"", "sh"])
        .args(ids.iter().map(u32::to_string))
        .status();
}

/// The time between two reports of
/// [`Progress::Received`](crate::download::Progress::Received).
const POLL: Duration = Duration::from_millis(250);

/// The oldest version of `curl` that the downloads work with: 7.75. `curl`
/// has `--parallel` since 7.66 and the `exitcode` value of `--write-out`
/// since 7.75 (curl manual).
pub(crate) const NEEDED: (u32, u32) = (7, 75);

/// Returns what an exit code of `curl` means, for the codes that a download
/// meets most often (curl manual, "EXIT CODES").
pub(crate) fn reason(code: i32) -> Option<&'static str> {
    Some(match code {
        6 => "the host name was not found",
        7 => "no connection to the host",
        18 => "the transfer ended before the file was complete",
        23 => "the file could not be written; is the disk full?",
        28 => "time-out",
        35 | 60 => "the TLS connection failed",
        56 => "the connection was lost",
        _ => return None,
    })
}

/// Quotes `text` as a value in a `curl` config file.
///
/// `curl` reads its config line by line, so a line break in a value would
/// end the value and start another option. Inside double quotes, `curl`
/// reads the sequences `\\`, `\"`, `\t`, `\n`, `\r` and `\v` (curl manual,
/// `--config`). A backslash, a quote and the three white-space characters
/// are written as these sequences.
pub(crate) fn quoted(text: &str) -> String {
    let mut value = String::with_capacity(text.len() + 2);
    value.push('"');
    for character in text.chars() {
        match character {
            '\\' => value.push_str("\\\\"),
            '"' => value.push_str("\\\""),
            '\n' => value.push_str("\\n"),
            '\r' => value.push_str("\\r"),
            '\t' => value.push_str("\\t"),
            other => value.push(other),
        }
    }
    value.push('"');
    value
}

/// Returns the `curl` config lines that fetch the address `url` into the
/// file `output`.
pub(crate) fn request(url: &str, output: &Path) -> String {
    format!(
        "url = {}\noutput = {}\n",
        quoted(url),
        quoted(&output.to_string_lossy())
    )
}

/// Starts `curl` with `config` on its standard input and its standard
/// output in a pipe.
fn spawn(config: &str) -> Result<Child, DownloadError> {
    spawn_config(&mut Command::new("curl"), config, Stdio::piped())
}

fn spawn_config(
    command: &mut Command,
    config: &str,
    stdout: Stdio,
) -> Result<Child, DownloadError> {
    // `-q` first: `curl` then does not read `~/.curlrc`, whose options could
    // change the output parsed here.
    let mut child = command
        .args(["-q", "--config", "-"])
        .stdin(Stdio::piped())
        .stdout(stdout)
        .spawn()
        .map_err(DownloadError::CurlMissing)?;
    running().push(child.id());
    if let Some(mut stdin) = child.stdin.take() {
        // A failed write means curl has exited. Its exit code reports why.
        let _ = stdin.write_all(config.as_bytes());
    }
    Ok(child)
}

/// Fetches engine release data into a staging file. Callers must verify
/// artifacts before use and bound metadata sizes before parsing.
pub(crate) fn artifact<E>(
    command: &mut Command,
    url: &str,
    filename: &Path,
    max_bytes: Option<u64>,
    mut check: impl FnMut() -> Result<(), E>,
) -> Result<Result<(), String>, E> {
    check()?;
    let mut config = format!(
        "silent\nshow-error\nfail\nlocation\nproto = \"=https\"\n\
         proto-redir = \"=https\"\nconnect-timeout = 10\nspeed-limit = 1\n\
         speed-time = 30\nmax-time = 300\n{}",
        request(url, filename)
    );
    if let Some(max_bytes) = max_bytes {
        use std::fmt::Write as _;
        writeln!(config, "max-filesize = {max_bytes}").expect("write to String");
    }
    let mut child = match spawn_config(command, &config, Stdio::null()) {
        Ok(child) => child,
        Err(error) => return Ok(Err(error.to_string())),
    };
    let result = loop {
        if let Err(error) = check() {
            break Err(error);
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                forget(child.id());
                return Ok(if status.success() {
                    Ok(())
                } else {
                    Err(status
                        .code()
                        .and_then(reason)
                        .map_or_else(|| status.to_string(), str::to_owned))
                });
            }
            Err(error) => break Ok(Err(error.to_string())),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    // Do not leave a writer in the staging directory on cancellation or a failed wait.
    let _ = child.kill();
    let _ = child.wait();
    forget(child.id());
    result
}

/// Fetches only the status of a job's checked local health URL. Do not follow
/// redirects, use proxies or inherit credential/CA overrides in `command`.
pub(crate) fn health_status(
    command: &mut Command,
    url: &str,
    ca_cert: Option<&Path>,
) -> Option<u16> {
    let mut config = format!(
        "silent\nproto = \"=http,https\"\nnoproxy = \"*\"\nconnect-timeout = 1\nmax-time = 3\nwrite-out = \"%{{http_code}}\"\n{}",
        request(url, Path::new("/dev/null"))
    );
    if let Some(ca) = ca_cert {
        use std::fmt::Write as _;
        writeln!(config, "cacert = {}", quoted(ca.to_str()?)).expect("write to String");
    }
    command.stderr(Stdio::null());
    let child = spawn_config(command, &config, Stdio::piped()).ok()?;
    let id = child.id();
    let output = child.wait_with_output();
    forget(id);
    let output = output.ok()?;
    let code: u16 = std::str::from_utf8(&output.stdout).ok()?.parse().ok()?;
    (output.status.success() && (100..=599).contains(&code)).then_some(code)
}

/// Runs `curl` with `config` on standard input and returns what it wrote to
/// standard output, with its exit status.
pub(crate) fn output(config: &str) -> Result<std::process::Output, DownloadError> {
    let child = spawn(config)?;
    let id = child.id();
    let output = child.wait_with_output();
    forget(id);
    output.map_err(DownloadError::CurlMissing)
}

/// A read-only request whose output can be collected without blocking the
/// caller. Dropping it stops and reaps curl.
#[derive(Debug)]
pub(crate) struct BackgroundOutput {
    child: Option<Child>,
    reader: Option<JoinHandle<std::io::Result<Vec<u8>>>>,
}

impl BackgroundOutput {
    pub(crate) fn start(config: &str) -> Result<Self, DownloadError> {
        let mut child = spawn(config)?;
        let Some(mut stdout) = child.stdout.take() else {
            unreachable!("curl was spawned with piped stdout");
        };
        let reader = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stdout.read_to_end(&mut bytes)?;
            Ok(bytes)
        });
        Ok(Self {
            child: Some(child),
            reader: Some(reader),
        })
    }

    pub(crate) fn poll(&mut self) -> Poll<Option<Vec<u8>>> {
        let Some(child) = &mut self.child else {
            return Poll::Ready(None);
        };
        if self
            .reader
            .as_ref()
            .is_some_and(|reader| !reader.is_finished())
        {
            return Poll::Pending;
        }
        match child.try_wait() {
            Ok(None) => Poll::Pending,
            Ok(Some(_)) => {
                forget(child.id());
                self.child = None;
                Poll::Ready(
                    self.reader
                        .take()
                        .and_then(|reader| reader.join().ok()?.ok()),
                )
            }
            Err(_) => {
                self.stop();
                Poll::Ready(None)
            }
        }
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
            forget(child.id());
        }
    }
}

impl Drop for BackgroundOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Runs `curl` with `config` on standard input and calls `tick` about four
/// times a second while it runs. Returns what `curl` wrote to standard
/// output and its exit code.
///
/// `tick` returns the bytes that the files of the run have on disk. When
/// that number does not grow for `limit`, `curl` is stopped.
pub(crate) fn watched(
    config: &str,
    limit: Duration,
    mut tick: impl FnMut() -> u64,
) -> Result<Run, DownloadError> {
    let mut child = spawn(config)?;
    // A thread reads the output of curl, so that a full pipe cannot stop
    // curl while this function waits for it.
    let stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut stdout) = stdout {
            // Output that is not text gives no reports, which the caller
            // treats as a failed run.
            let _ = stdout.read_to_string(&mut text);
        }
        text
    });
    let (mut watch, mut stalled) = (Watch::new(limit, Instant::now()), false);
    let status = loop {
        let waited = child.try_wait();
        if !matches!(waited, Ok(None)) {
            forget(child.id());
        }
        match waited.map_err(DownloadError::CurlMissing)? {
            Some(status) => break status,
            None => {
                if watch.is_stalled(tick(), Instant::now()) && !stalled {
                    stalled = child.kill().is_ok();
                }
                std::thread::sleep(POLL);
            }
        }
    };
    Ok(Run {
        stdout: reader.join().unwrap_or_default(),
        exit: status.code(),
        stalled,
    })
}

/// How a run of `curl` ended.
pub(crate) struct Run {
    /// What `curl` wrote to standard output.
    pub(crate) stdout: String,
    /// The exit code, when `curl` ended by itself.
    pub(crate) exit: Option<i32>,
    /// True when `curl` was stopped because no byte arrived.
    pub(crate) stalled: bool,
}

/// Checks that the `curl` of the machine is new enough for the downloads.
/// A version that cannot be read passes.
///
/// # Errors
///
/// Returns [`DownloadError::CurlMissing`] when `curl` cannot be started, and
/// [`DownloadError::CurlTooOld`] when it is older than 7.75.
pub fn check() -> Result<(), DownloadError> {
    let output = Command::new("curl")
        .arg("--version")
        .output()
        .map_err(DownloadError::CurlMissing)?;
    match too_old(&String::from_utf8_lossy(&output.stdout)) {
        Some(version) => Err(DownloadError::CurlTooOld { version }),
        None => Ok(()),
    }
}

/// Returns the version in the output of `curl --version`, such as
/// `curl 7.68.0 (x86_64-pc-linux-gnu) ...`, when it is older than
/// [`NEEDED`].
fn too_old(output: &str) -> Option<String> {
    let version = output.split_whitespace().nth(1)?;
    let mut numbers = version.split('.').map(|number| number.parse::<u32>().ok());
    let found = (numbers.next()??, numbers.next()??);
    (found < NEEDED).then(|| version.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_curl_is_listed_and_can_be_stopped() {
        // A server that takes the connection and never answers.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", server.local_addr().unwrap());
        let mut child = spawn(&format!("url = {}\n", quoted(&url))).unwrap();
        let id = child.id();
        let listed = running().contains(&id);

        // Only this process: other tests run their own `curl` meanwhile.
        stop(&[id]);
        let status = child.wait().unwrap();
        forget(id);

        assert!(listed);
        assert_eq!(status.code(), None, "ended by the signal");
        assert!(!running().contains(&id));
    }

    #[test]
    fn a_value_in_the_config_of_curl_stays_on_one_line() {
        assert_eq!(quoted("C:\\dir\\a \"b\""), "\"C:\\\\dir\\\\a \\\"b\\\"\"");
        assert_eq!(quoted("a\nb\rc\td"), "\"a\\nb\\rc\\td\"");
        let lines = request(
            "https://host.invalid/a",
            Path::new("/dir/a\noutput = /etc/x"),
        );
        assert_eq!(
            lines,
            "url = \"https://host.invalid/a\"\noutput = \"/dir/a\\noutput = /etc/x\"\n"
        );
        assert_eq!(lines.lines().count(), 2);
    }

    #[test]
    fn an_old_curl_is_refused_and_an_unknown_version_passes() {
        let old = "curl 7.68.0 (x86_64-pc-linux-gnu) libcurl/7.68.0 OpenSSL/1.1.1f";
        assert_eq!(too_old(old), Some("7.68.0".to_owned()));
        assert_eq!(too_old("curl 7.75.0 (x86_64) libcurl/7.75.0"), None);
        assert_eq!(too_old("curl 8.7.1 (x86_64-apple-darwin26.0)"), None);
        assert_eq!(too_old("curl 10.0.0"), None);
        assert_eq!(too_old(""), None);
        assert_eq!(too_old("curl unknown"), None);
        assert!(check().is_ok());
        let error = DownloadError::CurlTooOld {
            version: "7.68.0".to_owned(),
        };
        assert_eq!(
            error.to_string(),
            "curl 7.68.0 is too old: version 7.75 or newer is needed"
        );
        let full = DownloadError::Curl {
            url: "u".to_owned(),
            code: Some(23),
        };
        assert_eq!(
            full.to_string(),
            "curl failed with exit code 23 (the file could not be written; is the disk full?) for u"
        );
    }
}
