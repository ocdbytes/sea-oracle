use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use super::{
    Cancellation, Error, Inventory, Result, checked_probe, clean_command, download, find_on_path,
    release_metadata,
};

pub(super) const VERSION: &str = "0.32.2";
pub(super) const LATEST_URL: &str = "https://pypi.org/pypi/mlx-lm/json";
const PYPI_METADATA_LIMIT: u64 = 2 * 1024 * 1024;
const PIP_REPORT_LIMIT: u64 = 8 * 1024 * 1024;
const WHEEL_PREFIX: &str = "https://files.pythonhosted.org/packages/";
const PROJECT: &str = "mlx-lm";
const SITE_PACKAGES: &str = "lib/python3.12/site-packages";
pub(super) const VENV_CONFIG: &str = "pyvenv.cfg";
pub(super) const SERVER: &str = "lib/python3.12/site-packages/mlx_lm/server.py";
const PYTHON_REQUIREMENT: &str = "MLX-LM requires native arm64 CPython 3.12 on macOS 15+; install Python from Python.org or Homebrew and put python3.12 on an absolute PATH entry";
const PYTHON_PROBE: &str = r"
import platform, sys
ok = (
    sys.implementation.name == 'cpython'
    and sys.version_info[:2] == (3, 12)
    and platform.machine() == 'arm64'
    and int(platform.mac_ver()[0].split('.')[0] or 0) >= 15
)
sys.exit(0 if ok else 1)
";
const PIP_RESOLVER: &str = include_str!("mlx_resolver.py");

#[derive(Deserialize)]
struct Wheel<'a> {
    #[serde(borrow)]
    url: &'a str,
    filename: &'a str,
    sha256: &'a str,
}

fn safe_version(version: &str) -> bool {
    let number = |part: &str| {
        !part.is_empty()
            && (part.len() == 1 || !part.starts_with('0'))
            && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    let (release, post) = version
        .split_once(".post")
        .map_or((version, None), |(v, n)| (v, Some(n)));
    version.len() <= 48 && release.split('.').all(number) && post.is_none_or(number)
}

fn wheel_filename(url: &str) -> Option<&str> {
    let path = url.strip_prefix(WHEEL_PREFIX)?;
    let filename = path.rsplit_once('/')?.1;
    let stem = filename.strip_suffix(".whl")?;
    if stem.split('-').count() < 5
        || !stem.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        || !path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_-.+".contains(&byte))
        })
    {
        return None;
    }
    Some(filename)
}

fn valid_digest(sha256: &str) -> bool {
    sha256.len() == 64
        && sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn wheels() -> Result<Vec<Wheel<'static>>> {
    let wheels: Vec<Wheel<'_>> = serde_json::from_str(include_str!("../mlx-wheels.json"))
        .map_err(|error| Error::message(format!("invalid bundled MLX wheel lock: {error}")))?;
    let mut names = BTreeSet::new();
    if wheels.is_empty()
        || !wheels.iter().all(|wheel| {
            wheel_filename(wheel.url) == Some(wheel.filename)
                && names.insert(wheel.filename)
                && valid_digest(wheel.sha256)
        })
    {
        return Err(Error::message("invalid artifact in bundled MLX wheel lock"));
    }
    Ok(wheels)
}

#[derive(Deserialize)]
struct ProjectVersion<'a> {
    name: &'a str,
    version: &'a str,
}

#[derive(Deserialize)]
struct LatestRelease<'a> {
    #[serde(borrow)]
    info: ProjectVersion<'a>,
    #[serde(borrow)]
    urls: Vec<ReleaseFile<'a>>,
}

#[derive(Deserialize)]
struct ReleaseFile<'a> {
    packagetype: &'a str,
    filename: &'a str,
    url: &'a str,
    yanked: bool,
    #[serde(borrow)]
    digests: Hashes<'a>,
}

#[derive(Deserialize)]
struct Hashes<'a> {
    sha256: &'a str,
}

fn parse_latest(bytes: &[u8]) -> Result<&str> {
    let release: LatestRelease<'_> = serde_json::from_slice(bytes)
        .map_err(|_| Error::message("invalid PyPI project metadata for MLX-LM"))?;
    let version = release.info.version;
    if release.info.name != PROJECT || !safe_version(version) {
        return Err(Error::message(
            "PyPI did not report a stable MLX-LM release",
        ));
    }
    if !release.urls.iter().any(|file| {
        !file.yanked
            && file.packagetype == "bdist_wheel"
            && wheel_filename(file.url) == Some(file.filename)
            && wheel_id(file.filename) == ("mlx_lm", version)
            && valid_digest(file.digests.sha256)
    }) {
        return Err(Error::message(
            "PyPI did not report a non-yanked wheel for the latest MLX-LM release",
        ));
    }
    Ok(version)
}

pub(super) fn latest_version(cancel: &Cancellation) -> Result<String> {
    let bytes = release_metadata(LATEST_URL, PYPI_METADATA_LIMIT, cancel)?;
    Ok(parse_latest(&bytes)?.to_owned())
}

#[derive(Deserialize)]
struct Report<'a> {
    version: &'a str,
    #[serde(borrow)]
    install: Vec<ReportItem<'a>>,
}

#[derive(Deserialize)]
struct ReportItem<'a> {
    #[serde(borrow)]
    metadata: ProjectVersion<'a>,
    #[serde(borrow)]
    download_info: DownloadInfo<'a>,
    is_direct: bool,
    is_yanked: bool,
    requested: bool,
}

#[derive(Deserialize)]
struct DownloadInfo<'a> {
    url: &'a str,
    #[serde(borrow)]
    archive_info: ArchiveInfo<'a>,
}

#[derive(Deserialize)]
struct ArchiveInfo<'a> {
    #[serde(borrow)]
    hashes: Hashes<'a>,
}

fn canonical_name(name: &str) -> Option<String> {
    if !name.starts_with(|ch: char| ch.is_ascii_alphanumeric())
        || !name.ends_with(|ch: char| ch.is_ascii_alphanumeric())
    {
        return None;
    }
    let mut normalized = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() {
            normalized.push(byte.to_ascii_lowercase().into());
        } else if b"._-".contains(&byte) {
            if !normalized.ends_with('-') {
                normalized.push('-');
            }
        } else {
            return None;
        }
    }
    Some(normalized)
}

fn wheel_id(filename: &str) -> (&str, &str) {
    let mut parts = filename.split('-');
    (
        parts.next().expect("nonempty wheel name"),
        parts.next().expect("version in validated wheel name"),
    )
}

fn report_wheels<'a>(bytes: &'a [u8], version: &str) -> Result<Vec<Wheel<'a>>> {
    let report: Report<'_> = serde_json::from_slice(bytes)
        .map_err(|_| Error::message("invalid pip wheel report; every wheel needs a SHA-256"))?;
    if report.version != "1" {
        return Err(Error::message("unsupported pip wheel report version"));
    }

    let mut wheels = Vec::with_capacity(report.install.len());
    let mut projects = BTreeSet::new();
    for item in report.install {
        let url = item.download_info.url;
        let sha256 = item.download_info.archive_info.hashes.sha256;
        let invalid_wheel =
            || Error::message("pip did not report only verified PyPI wheel sources");
        let filename = wheel_filename(url).ok_or_else(invalid_wheel)?;
        let (distribution, wheel_version) = wheel_id(filename);
        let project = canonical_name(item.metadata.name).ok_or_else(invalid_wheel)?;
        if item.is_direct
            || item.is_yanked
            || !valid_digest(sha256)
            || canonical_name(distribution).as_deref() != Some(project.as_str())
        {
            return Err(invalid_wheel());
        }
        if item.requested != (project == PROJECT)
            || (item.requested && (item.metadata.version != version || wheel_version != version))
        {
            return Err(Error::message(
                "pip resolved an unexpected root MLX-LM release",
            ));
        }
        if !projects.insert(project) {
            return Err(Error::message("pip reported duplicate MLX-LM dependencies"));
        }
        wheels.push(Wheel {
            url,
            filename,
            sha256,
        });
    }
    if !projects.contains(PROJECT) || !projects.contains("mlx") {
        return Err(Error::message(
            "pip did not resolve MLX-LM and its native MLX runtime",
        ));
    }
    Ok(wheels)
}

fn pip_command(python: &Path, stage: &Path) -> Command {
    let mut pip = clean_command(python);
    pip.current_dir(stage)
        .env("PIP_CONFIG_FILE", "/dev/null")
        .args([
            "-I",
            "-m",
            "pip",
            "--isolated",
            "--disable-pip-version-check",
            "--no-input",
        ]);
    pip
}

fn resolve_wheels(
    python: &Path,
    stage: &Path,
    version: &str,
    cancel: &Cancellation,
) -> Result<Vec<u8>> {
    if !safe_version(version) {
        return Err(Error::message("invalid latest MLX-LM version"));
    }
    let report = stage.join("wheel-report.json");
    let mut resolver = clean_command(python);
    resolver
        .current_dir(stage)
        // pip/requests must not look up the operator's ~/.netrc.
        .env("HOME", stage)
        .env("TMPDIR", stage)
        .env("PIP_CONFIG_FILE", "/dev/null")
        .args([
            "-I",
            "-c",
            PIP_RESOLVER,
            "--isolated",
            "--disable-pip-version-check",
            "--no-input",
            "--keyring-provider",
            "disabled",
            "--timeout",
            "30",
            "--retries",
            "1",
            "install",
            "--index-url",
            "https://pypi.org/simple",
            "--no-cache-dir",
            "--only-binary=:all:",
            "--ignore-installed",
            "--dry-run",
            "--report",
        ])
        .arg(&report)
        .arg(format!("{PROJECT}=={version}"));
    checked_probe(
        &mut resolver,
        cancel,
        "resolving PyPI wheels with the native CPython 3.12 venv pip",
    )?;
    let mut bytes = Vec::new();
    File::open(report)?
        .take(PIP_REPORT_LIMIT + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > PIP_REPORT_LIMIT {
        return Err(Error::message("pip wheel report is too large"));
    }
    Ok(bytes)
}

pub(super) fn stage(
    stage: &Path,
    latest: Option<&str>,
    cancel: &Cancellation,
) -> Result<(PathBuf, Inventory)> {
    let python = find_on_path("python3.12").ok_or_else(|| Error::message(PYTHON_REQUIREMENT))?;
    let mut prerequisite = clean_command(&python);
    prerequisite
        .current_dir(stage)
        .args(["-I", "-c", PYTHON_PROBE]);
    checked_probe(&mut prerequisite, cancel, PYTHON_REQUIREMENT)?;

    let venv = stage.join("venv");
    let create_venv = || {
        let mut create = clean_command(&python);
        create
            .current_dir(stage)
            .args(["-I", "-m", "venv", "--copies"])
            .arg(&venv);
        checked_probe(
            &mut create,
            cancel,
            "creating the managed MLX-LM environment",
        )
    };
    let venv_python = venv.join("bin/python");
    let report;
    let locked = if let Some(version) = latest {
        create_venv()?;
        report = resolve_wheels(&venv_python, stage, version, cancel)?;
        report_wheels(&report, version)?
    } else {
        wheels()?
    };
    let wheelhouse = stage.join("wheels");
    fs::create_dir(&wheelhouse)?;
    let mut paths = Vec::with_capacity(locked.len());
    for wheel in locked {
        let path = wheelhouse.join(wheel.filename);
        download(wheel.url, &path, None, wheel.sha256, cancel)?;
        paths.push(path);
    }

    if latest.is_none() {
        create_venv()?;
    }
    let mut pip = pip_command(&venv_python, stage);
    pip.args([
        "install",
        "--no-cache-dir",
        "--no-index",
        "--no-deps",
        "--only-binary=:all:",
    ])
    .args(paths);
    checked_probe(&mut pip, cancel, "installing the verified MLX-LM wheels")?;
    checked_probe(
        pip_command(&venv_python, stage).arg("check"),
        cancel,
        "checking the managed MLX-LM dependencies",
    )?;

    let mut probe = super::super::mlx_command(&venv_python, &stage.join("hf-cache"));
    probe
        .current_dir(stage)
        .args(["--check", latest.unwrap_or(VERSION)]);
    if latest.is_none() {
        probe.arg(VERSION);
    }
    checked_probe(
        &mut probe,
        cancel,
        "checking MLX-LM adapter compatibility and Metal",
    )?;
    let inventory = environment_inventory(&venv)?;
    Ok((venv, inventory))
}

pub(super) fn environment_inventory(venv: &Path) -> Result<Inventory> {
    let mut inventory = Inventory::default();
    for name in ["bin/python", VENV_CONFIG, SERVER] {
        let path = venv.join(name);
        inventory.record(venv, &path, &fs::metadata(&path)?)?;
        if !inventory.contains_nonempty_file(Path::new(name)) {
            return Err(Error::message(format!(
                "missing MLX-LM environment file: {name}"
            )));
        }
    }
    let site = venv.join(SITE_PACKAGES);
    // Retain distribution metadata, package entry points and native modules;
    // bytecode caches are not part of the installed runtime contract.
    record_packages(venv, &site, true, &mut inventory)?;
    inventory.verify(&fs::canonicalize(venv)?)?;
    Ok(inventory)
}

fn record_packages(
    venv: &Path,
    dir: &Path,
    top_level: bool,
    inventory: &mut Inventory,
) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| Error::message("non-UTF-8 MLX-LM package path"))?;
        if name == "__pycache__" {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if top_level {
                inventory.record(venv, &path, &entry.metadata()?)?;
            }
            if name.ends_with(".dist-info") {
                for required in ["METADATA", "RECORD"] {
                    let file = path.join(required);
                    inventory.record(venv, &file, &fs::metadata(&file)?)?;
                }
            } else {
                record_packages(venv, &path, false, inventory)?;
            }
        } else if top_level
            || name == "__init__.py"
            || [".so", ".dylib", ".metallib"]
                .into_iter()
                .any(|suffix| name.ends_with(suffix))
        {
            inventory.record(venv, &path, &fs::metadata(&path)?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const HASH: &str = "aaaabbbbccccddddeeeeffff0000111122223333444455556666777788889999";

    fn release(version: &str) -> Value {
        let filename = format!("mlx_lm-{version}-py3-none-any.whl");
        json!({
            "info": {"name": PROJECT, "version": version},
            "urls": [{"packagetype": "bdist_wheel", "url": format!("{WHEEL_PREFIX}ab/{filename}"),
                "filename": filename, "yanked": false, "digests": {"sha256": HASH}}],
        })
    }

    #[test]
    fn discovery_requires_the_exact_project_and_an_available_stable_wheel() {
        let valid = release("1.2.3");
        let bytes = serde_json::to_vec(&valid).unwrap();
        assert_eq!(parse_latest(&bytes).unwrap(), "1.2.3");
        let post = serde_json::to_vec(&release("1.2.3.post1")).unwrap();
        assert_eq!(parse_latest(&post).unwrap(), "1.2.3.post1");
        for version in ["1.2rc1", "1.2.post", "1.2+local", "1..2", "../1.2", "01.2"] {
            assert!(parse_latest(&serde_json::to_vec(&release(version)).unwrap()).is_err());
        }
        let mut wrong_project = valid.clone();
        wrong_project["info"]["name"] = json!("mlx_lm");
        assert!(parse_latest(&serde_json::to_vec(&wrong_project).unwrap()).is_err());
        let mut yanked = valid;
        yanked["urls"][0]["yanked"] = json!(true);
        assert!(parse_latest(&serde_json::to_vec(&yanked).unwrap()).is_err());
    }

    fn report_item(name: &str, filename: &str, version: &str, requested: bool) -> Value {
        json!({
            "metadata": {"name": name, "version": version},
            "download_info": {"url": format!("{WHEEL_PREFIX}ab/{filename}"),
                "archive_info": {"hashes": {"sha256": HASH}}},
            "is_yanked": false, "is_direct": false, "requested": requested,
        })
    }

    #[test]
    fn report_requires_all_verified_wheels_and_the_requested_root() {
        let valid = json!({"version": "1", "install": [
            report_item("mlx-lm", "mlx_lm-1.2.3-py3-none-any.whl", "1.2.3", true),
            report_item("mlx", "mlx-2.4.0-cp312-cp312-macosx_15_0_arm64.whl", "2.4.0", false),
        ]});
        let encoded = serde_json::to_vec(&valid).unwrap();
        let selected = report_wheels(&encoded, "1.2.3").unwrap();
        assert_eq!(
            selected[1].filename,
            "mlx-2.4.0-cp312-cp312-macosx_15_0_arm64.whl"
        );
        assert_eq!(selected[1].sha256, HASH);
        assert!(report_wheels(&encoded, "1.2.4").is_err());

        for url in [
            format!("{WHEEL_PREFIX}ab/mlx-2.4.0.tar.gz"),
            "https://elsewhere.invalid/mlx-2.4.0-py3-none-any.whl".into(),
            format!("{WHEEL_PREFIX}../mlx-2.4.0-py3-none-any.whl"),
        ] {
            let mut rejected = valid.clone();
            rejected["install"][1]["download_info"]["url"] = json!(url);
            assert!(report_wheels(&serde_json::to_vec(&rejected).unwrap(), "1.2.3").is_err());
        }
        for field in ["is_yanked", "is_direct", "requested"] {
            let mut rejected = valid.clone();
            rejected["install"][1][field] = json!(true);
            assert!(report_wheels(&serde_json::to_vec(&rejected).unwrap(), "1.2.3").is_err());
        }
        let mut missing_hash = valid;
        missing_hash["install"][1]["download_info"]["archive_info"]["hashes"] = json!({});
        assert!(report_wheels(&serde_json::to_vec(&missing_hash).unwrap(), "1.2.3").is_err());
    }
}
