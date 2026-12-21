use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use super::{
    Cancellation, Error, Inventory, Result, checked_probe, clean_command, clean_path, download,
    executable, find_on_path, release_metadata,
};

const PINNED_TAG: &str = "b13368";
const RELEASE_DOWNLOAD: &str = "https://github.com/ggml-org/llama.cpp/releases/download";
const TAGS_URL: &str = "https://api.github.com/repos/ggml-org/llama.cpp/releases/tags";
pub(super) const LATEST_URL: &str =
    "https://api.github.com/repos/ggml-org/llama.cpp/releases/latest";
const RELEASE_LIMIT: u64 = 2 * 1024 * 1024;
const POINTER_NAME: &str = "nightly-tag.txt";
const POINTER_LIMIT: u64 = 64;

struct Platform {
    suffix: &'static str,
    pinned_length: u64,
    pinned_sha256: &'static str,
}

fn platform() -> Option<Platform> {
    let (suffix, pinned_length, pinned_sha256) =
        match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", "aarch64") => (
                "macos-arm64",
                17_629_551,
                "615d610946ca893197d29d6fe4fced29db4a65aafc06c6883617902cdf8b066c",
            ),
            ("linux", "x86_64") => (
                "ubuntu-x64",
                24_501_903,
                "20bc773e5520fd593df1cd7f51d9845f4b7e565296fbda940db739727358ba83",
            ),
            ("linux", "aarch64") => (
                "ubuntu-arm64",
                19_904_357,
                "d8d87879ea308f4f3e6bfcd2ed2b913e39da20d1da890958607be6aa51494580",
            ),
            _ => return None,
        };
    Some(Platform {
        suffix,
        pinned_length,
        pinned_sha256,
    })
}

#[derive(Debug)]
pub(super) struct Package {
    tag: String,
    artifact: Artifact,
}

#[derive(Debug)]
struct Artifact {
    filename: String,
    url: String,
    length: u64,
    sha256: String,
}

impl Package {
    pub(super) fn pinned() -> Option<Self> {
        let platform = platform()?;
        let filename = archive_name(PINNED_TAG, platform.suffix);
        Some(Self {
            tag: PINNED_TAG.into(),
            artifact: Artifact {
                url: asset_url(PINNED_TAG, &filename),
                filename,
                length: platform.pinned_length,
                sha256: platform.pinned_sha256.into(),
            },
        })
    }

    pub(super) fn supported() -> bool {
        platform().is_some()
    }

    pub(super) fn latest(cancel: &Cancellation) -> Result<Self> {
        let platform = platform().ok_or_else(|| {
            Error::message("no managed llama.cpp package for this platform; use --engine-bin")
        })?;
        latest_package(platform.suffix, |url, limit| {
            release_metadata(url, limit, cancel)
        })
    }

    pub(super) fn tag(&self) -> &str {
        &self.tag
    }

    pub(super) fn source(&self) -> &str {
        &self.artifact.url
    }

    pub(super) fn sha256(&self) -> &str {
        &self.artifact.sha256
    }

    pub(super) fn stage(
        &self,
        stage: &Path,
        cancel: &Cancellation,
    ) -> Result<(PathBuf, Inventory)> {
        let tar = find_on_path("tar")
            .ok_or_else(|| Error::message("tar was not found on an absolute PATH entry"))?;
        let package = stage.join(&self.artifact.filename);
        download(
            self.source(),
            &package,
            Some(self.artifact.length),
            &self.artifact.sha256,
            cancel,
        )?;
        let root = format!("llama-{}", self.tag);
        let mut list = clean_command(&tar);
        list.current_dir(stage).arg("-tzf").arg(&package);
        let output = checked_probe(&mut list, cancel, "listing the verified llama.cpp archive")?;
        let entries = std::str::from_utf8(&output.stdout)
            .map_err(|_| Error::message("llama.cpp archive lists non-UTF-8 paths"))?;
        if entries.is_empty()
            || !entries
                .split_terminator('\n')
                .all(|entry| valid_archive_entry(&root, entry))
        {
            return Err(Error::message(
                "unsafe entry in the verified llama.cpp archive",
            ));
        }
        let mut extract = clean_command(&tar);
        extract
            .current_dir(stage)
            .arg("-xzf")
            .arg(&package)
            .arg("--no-same-owner")
            .arg("-C")
            .arg(stage);
        checked_probe(
            &mut extract,
            cancel,
            "extracting the verified llama.cpp archive",
        )?;
        let bundle = stage.join(root);
        let inventory = bundle_inventory(&bundle)?;
        let mut command = super::super::launch::llama_command(&bundle.join("llama-server"))?;
        command.arg("--version");
        checked_probe(&mut command, cancel, "starting the managed llama-server")?;
        Ok((bundle, inventory))
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: Option<String>,
    state: Option<String>,
    size: Option<u64>,
    digest: Option<String>,
}

impl Release {
    fn parse(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes)
            .map_err(|_| Error::message("invalid llama.cpp release metadata"))
    }

    fn asset(&self, filename: &str) -> Result<Option<Artifact>> {
        let mut matches = self.assets.iter().filter(|asset| asset.name == filename);
        let Some(asset) = matches.next() else {
            return Ok(None);
        };
        let invalid = || Error::message(format!("invalid llama.cpp release asset {filename}"));
        let url = asset_url(&self.tag_name, filename);
        if matches.next().is_some()
            || asset.state.as_deref() != Some("uploaded")
            || asset.browser_download_url.as_deref() != Some(url.as_str())
        {
            return Err(invalid());
        }
        let length = asset.size.filter(|size| *size > 0).ok_or_else(invalid)?;
        let sha256 = asset
            .digest
            .as_deref()
            .and_then(|digest| digest.strip_prefix("sha256:"))
            .filter(|digest| {
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
            .ok_or_else(invalid)?;
        Ok(Some(Artifact {
            filename: filename.into(),
            url,
            length,
            sha256: sha256.into(),
        }))
    }
}

fn latest_package(suffix: &str, fetch: impl Fn(&str, u64) -> Result<Vec<u8>>) -> Result<Package> {
    let stable = Release::parse(&fetch(LATEST_URL, RELEASE_LIMIT)?)?;
    if stable.draft || stable.prerelease || !valid_release_tag(&stable.tag_name) {
        return Err(Error::message(
            "invalid llama.cpp stable release tag or status",
        ));
    }
    if let Some(artifact) = stable.asset(&archive_name(&stable.tag_name, suffix))? {
        return Ok(Package {
            tag: stable.tag_name,
            artifact,
        });
    }
    let no_package = || {
        Error::message(
            "the latest stable llama.cpp release has no supported package; use --engine-bin",
        )
    };
    let pointer = stable.asset(POINTER_NAME)?.ok_or_else(no_package)?;
    if pointer.length > POINTER_LIMIT {
        return Err(Error::message(
            "invalid llama.cpp nightly-tag pointer length",
        ));
    }
    let bytes = fetch(&pointer.url, pointer.length)?;
    let tag = pointer_tag(&pointer, &bytes)?;
    // The stable release explicitly selects this build. Do not discover or follow another nightly.
    let release = Release::parse(&fetch(&format!("{TAGS_URL}/{tag}"), RELEASE_LIMIT)?)?;
    if release.draft || release.tag_name != tag {
        return Err(Error::message(
            "llama.cpp release does not match its stable pointer",
        ));
    }
    let artifact = release
        .asset(&archive_name(tag, suffix))?
        .ok_or_else(no_package)?;
    Ok(Package {
        tag: release.tag_name,
        artifact,
    })
}

fn pointer_tag<'a>(pointer: &Artifact, bytes: &'a [u8]) -> Result<&'a str> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if bytes.len() as u64 != pointer.length
        || !Sha256::digest(bytes)
            .iter()
            .flat_map(|&b| [HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]])
            .eq(pointer.sha256.bytes())
    {
        return Err(Error::message(
            "llama.cpp nightly-tag pointer failed length or SHA-256 verification",
        ));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| Error::message("invalid llama.cpp nightly-tag pointer"))?;
    let tag = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .unwrap_or(text);
    if !valid_build_tag(tag) {
        return Err(Error::message("invalid llama.cpp nightly-tag pointer"));
    }
    Ok(tag)
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

fn valid_build_tag(tag: &str) -> bool {
    tag.len() <= POINTER_LIMIT as usize && tag.strip_prefix('b').is_some_and(digits)
}

fn valid_release_tag(tag: &str) -> bool {
    valid_build_tag(tag)
        || (tag.len() <= POINTER_LIMIT as usize
            && tag.strip_prefix('v').is_some_and(|version| {
                let mut parts = version.split('.');
                (0..3).all(|_| parts.next().is_some_and(digits)) && parts.next().is_none()
            }))
}

fn archive_name(tag: &str, suffix: &str) -> String {
    format!("llama-{tag}-bin-{suffix}.tar.gz")
}

fn asset_url(tag: &str, filename: &str) -> String {
    format!("{RELEASE_DOWNLOAD}/{tag}/{filename}")
}

fn valid_archive_entry(root: &str, entry: &str) -> bool {
    let mut segments = entry.trim_end_matches('/').split('/');
    segments.next() == Some(root)
        && segments.all(|part| !matches!(part, "" | "." | "..") && !part.contains(char::is_control))
}

pub(super) fn bundle_inventory(bundle: &Path) -> Result<Inventory> {
    let mut inventory = Inventory::default();
    if !fs::symlink_metadata(bundle)?.is_dir() {
        return Err(Error::message("llama.cpp archive has no bundle directory"));
    }
    verify_tree(bundle, &fs::canonicalize(bundle)?, bundle, &mut inventory)?;
    if !inventory.contains_nonempty_file(Path::new("llama-server"))
        || !executable(&bundle.join("llama-server"))
    {
        return Err(Error::message(
            "llama.cpp archive has no executable root llama-server",
        ));
    }
    Ok(inventory)
}

fn verify_tree(
    bundle: &Path,
    root: &Path,
    directory: &Path,
    inventory: &mut Inventory,
) -> Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        if !clean_path(&path) || meta.permissions().mode() & 0o6000 != 0 {
            return Err(Error::message(
                "unsafe file name or permissions in llama.cpp bundle",
            ));
        }
        if meta.is_symlink() {
            let target = fs::read_link(&path)?;
            if target.is_absolute()
                || !clean_path(&target)
                || !fs::canonicalize(&path)?.starts_with(root)
            {
                return Err(Error::message("llama.cpp bundle symlink escapes its root"));
            }
            inventory.record(bundle, &path, &fs::metadata(&path)?)?;
        } else {
            inventory.record(bundle, &path, &meta)?;
            if meta.is_dir() {
                verify_tree(bundle, root, &path, inventory)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use serde_json::{Value, json};

    use super::super::Stage;
    use super::*;

    const SUFFIX: &str = "ubuntu-x64";
    const BUILD: &str = "b13368";
    const STABLE: &str = "v1.2.0";
    const POINTER_BYTES: &[u8] = b"b13368\n";
    const POINTER_HASH: &str = "751931f6bc040682f10b60f0878e94fb5b0d5d2f410098e70b830c18191aa755";

    fn asset(tag: &str, name: &str) -> Value {
        json!({
            "name": name,
            "browser_download_url": asset_url(tag, name),
            "state": "uploaded",
            "size": POINTER_BYTES.len(),
            "digest": format!("sha256:{POINTER_HASH}"),
        })
    }

    fn release(tag: &str, prerelease: bool, assets: &[Value]) -> Vec<u8> {
        json!({ "tag_name": tag, "draft": false, "prerelease": prerelease, "assets": assets })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn selects_the_exact_stable_release_archive_without_following_its_pointer() {
        let filename = archive_name(STABLE, SUFFIX);
        let stable = release(
            STABLE,
            false,
            &[asset(STABLE, &filename), asset(STABLE, POINTER_NAME)],
        );
        let package = latest_package(SUFFIX, |url, _| {
            assert_eq!(url, LATEST_URL);
            Ok(stable.clone())
        })
        .unwrap();
        assert_eq!(package.tag(), STABLE);
        assert_eq!(package.source(), asset_url(STABLE, &filename));
    }

    #[test]
    fn follows_only_the_verified_build_selected_by_stable() {
        let stable = release(STABLE, false, &[asset(STABLE, POINTER_NAME)]);
        let filename = archive_name(BUILD, SUFFIX);
        let build = release(BUILD, true, &[asset(BUILD, &filename)]);
        let package = latest_package(SUFFIX, |url, limit| {
            if url == LATEST_URL {
                Ok(stable.clone())
            } else if url == asset_url(STABLE, POINTER_NAME) {
                assert_eq!(limit, POINTER_BYTES.len() as u64);
                Ok(POINTER_BYTES.to_vec())
            } else {
                assert_eq!(url, format!("{TAGS_URL}/{BUILD}"));
                Ok(build.clone())
            }
        })
        .unwrap();
        assert_eq!(package.tag(), BUILD);
        assert_eq!(package.source(), asset_url(BUILD, &filename));
        for returned in [
            release("b13369", true, &[]),
            release(BUILD, true, &[asset(BUILD, POINTER_NAME)]),
        ] {
            assert!(
                latest_package(SUFFIX, |url, _| {
                    if url == LATEST_URL {
                        Ok(stable.clone())
                    } else if url == asset_url(STABLE, POINTER_NAME) {
                        Ok(POINTER_BYTES.to_vec())
                    } else {
                        assert_eq!(url, format!("{TAGS_URL}/{BUILD}"));
                        Ok(returned.clone())
                    }
                })
                .is_err()
            );
        }
    }

    #[test]
    fn refuses_missing_ambiguous_or_unverified_release_assets() {
        let filename = archive_name(STABLE, SUFFIX);
        let good = asset(STABLE, &filename);
        for (key, value) in [
            ("browser_download_url", json!("https://example.org/wrong")),
            ("state", json!("new")),
            ("size", json!(0)),
            ("digest", Value::Null),
            (
                "digest",
                json!(format!("sha256:{}", POINTER_HASH.to_uppercase())),
            ),
        ] {
            let mut malformed = good.clone();
            malformed[key] = value;
            let metadata = release(STABLE, false, &[malformed, asset(STABLE, POINTER_NAME)]);
            assert!(
                latest_package(SUFFIX, |url, _| {
                    assert_eq!(url, LATEST_URL);
                    Ok(metadata.clone())
                })
                .is_err(),
                "{key}"
            );
        }
        for metadata in [
            release(
                STABLE,
                false,
                &[asset(STABLE, &archive_name(STABLE, "ubuntu-arm64"))],
            ),
            release(STABLE, false, &[good.clone(), good.clone()]),
            release(STABLE, true, &[good]),
            release("v1.2.0/../b13368", false, &[]),
        ] {
            assert!(
                latest_package(SUFFIX, |url, _| {
                    assert_eq!(url, LATEST_URL);
                    Ok(metadata.clone())
                })
                .is_err()
            );
        }
    }

    #[test]
    fn refuses_an_oversized_tampered_or_unsafe_pointer() {
        let mut oversized = asset(STABLE, POINTER_NAME);
        oversized["size"] = json!(POINTER_LIMIT + 1);
        let metadata = release(STABLE, false, &[oversized]);
        assert!(
            latest_package(SUFFIX, |url, _| {
                assert_eq!(url, LATEST_URL);
                Ok(metadata.clone())
            })
            .is_err()
        );
        let unsafe_body = b"../b13368\n";
        let unsafe_digest: String = Sha256::digest(unsafe_body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        for (pointer, digest) in [
            (&b"b13369\n"[..], POINTER_HASH),
            (&unsafe_body[..], unsafe_digest.as_str()),
        ] {
            let mut asset = asset(STABLE, POINTER_NAME);
            asset["size"] = json!(pointer.len());
            asset["digest"] = json!(format!("sha256:{digest}"));
            let metadata = release(STABLE, false, &[asset]);
            assert!(
                latest_package(SUFFIX, |url, _| {
                    if url == LATEST_URL {
                        Ok(metadata.clone())
                    } else {
                        assert_eq!(url, asset_url(STABLE, POINTER_NAME));
                        Ok(pointer.to_vec())
                    }
                })
                .is_err()
            );
        }
    }

    #[test]
    fn archive_paths_stay_under_the_selected_bundle_root() {
        let root = "llama-v1.2.0";
        assert!(valid_archive_entry(root, "llama-v1.2.0/"));
        assert!(valid_archive_entry(
            root,
            "llama-v1.2.0/lib/file with space"
        ));
        for entry in [
            "/llama-v1.2.0/llama-server",
            "llama-v1.2.0/../elsewhere",
            "llama-b13368/llama-server",
            "llama-v1.2.0/line\r",
        ] {
            assert!(!valid_archive_entry(root, entry), "{entry:?}");
        }
    }

    #[test]
    fn extracted_payload_requires_an_executable_and_contained_symlinks() {
        let stage = Stage::create(&std::env::temp_dir()).unwrap();
        let root = stage.0.join("llama-b13368");
        fs::create_dir(&root).unwrap();
        assert!(
            bundle_inventory(&root)
                .unwrap_err()
                .to_string()
                .contains("no executable")
        );
        let binary = root.join("llama-server");
        fs::write(&binary, b"fixture").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        symlink("llama-server", root.join("contained")).unwrap();
        assert!(bundle_inventory(&root).is_ok());
        fs::write(stage.0.join("outside"), b"outside").unwrap();
        symlink("../outside", root.join("escaped")).unwrap();
        assert!(
            bundle_inventory(&root)
                .unwrap_err()
                .to_string()
                .contains("escapes its root")
        );
    }
}
