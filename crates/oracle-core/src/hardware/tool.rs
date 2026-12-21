//! Running a system tool with a time limit.

use std::ffi::OsStr;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The longest time that a system tool may run. Without a limit, a `df` on
/// a network disk that does not answer never ends.
pub(super) const TOOL_LIMIT: Duration = Duration::from_secs(10);

/// Runs a command and returns its standard output, or `None` when it fails
/// or does not end within `limit`. The command is then killed.
pub(super) fn output_of<S: AsRef<OsStr>>(
    program: &str,
    args: &[S],
    limit: Duration,
) -> Option<String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A thread reads the output, so that a full pipe cannot block the child.
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < limit => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                // Not waited for: a tool that hangs in a system call can
                // outlive the signal.
                let _ = child.kill();
                return None;
            }
        }
    };
    let bytes = reader.join().ok()?.ok()?;
    status
        .success()
        .then(|| String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_is_stopped_at_the_time_limit() {
        let started = Instant::now();
        assert_eq!(
            output_of("sleep", &["30"], Duration::from_millis(100)),
            None
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert_eq!(
            output_of("echo", &["read"], TOOL_LIMIT),
            Some("read\n".to_owned())
        );
        assert_eq!(output_of::<&str>("false", &[], TOOL_LIMIT), None);
        let large = output_of("sh", &["-c", "head -c 300000 /dev/zero"], TOOL_LIMIT);
        assert_eq!(large.map(|text| text.len()), Some(300_000));
    }
}
