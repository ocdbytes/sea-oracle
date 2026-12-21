//! The note of a download that was started and is not complete.

use std::path::Path;

use crate::csv;

/// The file of a download location that names the builds of a download that
/// was started and is not complete.
const PENDING_FILE: &str = "download.pending";

/// Notes in the location `root` that `builds` are being downloaded. A build
/// is given as its repo id and its name.
///
/// # Errors
///
/// Returns the error of the operating system when the file cannot be
/// written.
pub fn save_pending(root: &Path, builds: &[(&str, &str)]) -> std::io::Result<()> {
    let mut text = String::from("model,build_file\n");
    for (model, build) in builds {
        text.push_str(&csv::write_record(&[model, build]));
        text.push('\n');
    }
    std::fs::create_dir_all(root)?;
    crate::write_atomic(&root.join(PENDING_FILE), text.as_bytes())
}

/// Returns the builds of a download into `root` that was started and did
/// not complete.
///
/// A build is given as its repo id and its name. Returns `None` when the
/// location has no note, and no build when the note cannot be read.
#[must_use]
pub fn pending(root: &Path) -> Option<Vec<(String, String)>> {
    let text = std::fs::read_to_string(root.join(PENDING_FILE)).ok()?;
    let build = |row: &csv::Record| {
        Some((
            row.text("model").ok()?.to_owned(),
            row.text("build_file").ok()?.to_owned(),
        ))
    };
    let builds = csv::read(PENDING_FILE, &text)
        .ok()
        .and_then(|rows| rows.iter().map(build).collect());
    Some(builds.unwrap_or_default())
}

/// Removes the note of [`save_pending`] from the location `root`.
pub fn clear_pending(root: &Path) {
    let _ = std::fs::remove_file(root.join(PENDING_FILE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures;

    #[test]
    fn a_download_that_was_started_is_noted_in_its_location() {
        let root = fixtures::temp("pending").join("models");
        let none = pending(&root);
        save_pending(
            &root,
            &[("pub/one", "a, b.gguf"), ("pub/two", "whole repo")],
        )
        .unwrap();
        let noted = pending(&root);
        clear_pending(&root);
        let cleared = pending(&root);
        std::fs::write(root.join(PENDING_FILE), "model\npub/one\n").unwrap();
        let broken = pending(&root);
        std::fs::remove_dir_all(root.parent().unwrap()).unwrap();

        let expected = vec![
            ("pub/one".to_owned(), "a, b.gguf".to_owned()),
            ("pub/two".to_owned(), "whole repo".to_owned()),
        ];
        assert_eq!(noted, Some(expected));
        assert_eq!((none, cleared), (None, None));
        assert_eq!(broken, Some(Vec::new()));
    }
}
