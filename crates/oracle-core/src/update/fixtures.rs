//! Test data that the tests of this folder share.

/// The Git blob id of `abc`.
pub(super) const ABC_BLOB: &str = "f2ba8f84ab5c1bce84a7b441cb1959cfc7093b7f";

/// Returns the JSON answer for a repo with the files `files`: the path,
/// the size, the Git blob id and the SHA-256 of each.
pub(super) fn answer(files: &[(&str, u64, &str, Option<&str>)]) -> String {
    let siblings: Vec<String> = files
        .iter()
        .map(|(path, bytes, blob, sha256)| {
            let lfs = sha256.map_or_else(String::new, |sha256| {
                format!(",\"lfs\":{{\"sha256\":\"{sha256}\",\"size\":{bytes}}}")
            });
            format!("{{\"rfilename\":\"{path}\",\"blobId\":\"{blob}\",\"size\":{bytes}{lfs}}}")
        })
        .collect();
    format!(
        "{{\"id\":\"pub/model\",\"sha\":\"rev2\",\
         \"lastModified\":\"2026-12-10T04:18:18.000Z\",\"siblings\":[{}]}}",
        siblings.join(",")
    )
}
