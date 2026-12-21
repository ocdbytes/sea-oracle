use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::Cancellation;
use super::publish::{Phase, apply_with};
use super::*;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("sea-oracle-setup-test-{}-{n}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot prepare fixture: {error}"),
            }
        }
    }

    fn review(&self, clients: Vec<Client>) -> Result<Plan> {
        plan_with(request(clients), &|path| Ok(path.to_owned()), &|name| {
            if name == "HOME" {
                Some(self.0.as_os_str().to_owned())
            } else {
                None
            }
        })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn request(clients: Vec<Client>) -> Request {
    Request {
        transport: Transport::Tailscale,
        url: "https://inference.example.ts.net".to_owned(),
        clients,
        engine: Engine::LlamaCpp,
        alias: "fixture-local".to_owned(),
        context_window: 8192,
        max_output_tokens: 1024,
        auth: Auth::TokenEnv("LOCAL_TOKEN".to_owned()),
        provider_id: "sea-oracle".to_owned(),
        ca_cert: None,
        omp_profile: None,
    }
}

#[test]
fn origin_validation_does_not_accept_normalized_credentials_paths_or_addresses() {
    for input in [
        "https://@machine.ts.net/",
        "https://machine.ts.net/path/..",
        "https://machine.ts.net/v1",
        "https://host.ts.net:0",
        "https://machine.ts.net?",
        "https://machine.ts.net.evil.example",
        "https://ts.net",
        "https://machine.ts.net\\",
        " https://machine.ts.net",
        "https://machine.ts.net,localhost.ts.net",
        "https://machine%2Cother.ts.net",
    ] {
        assert!(tailscale_origin(input).is_err(), "{input}");
    }
    for input in [
        "http://127.1:8080",
        "http://localhost:8080",
        "http://127.0.0.1",
    ] {
        assert!(origin(Transport::Loopback, input).is_err(), "{input}");
    }
    assert_eq!(
        origin(Transport::Wifi, "https://192.168.1.4:8080/").unwrap(),
        "https://192.168.1.4:8080"
    );
}

#[test]
fn explicitly_empty_omp_profile_overrides_pi_profile_and_uses_existing_yaml() {
    let scratch = Scratch::new();
    let agent = scratch.0.join(".omp/agent");
    fs::create_dir_all(&agent).unwrap();
    fs::write(agent.join("models.yaml"), "# retain\n").unwrap();
    let plan = plan_with(
        request(vec![Client::Omp]),
        &|path| Ok(path.to_owned()),
        &|name| match name {
            "HOME" => Some(scratch.0.as_os_str().to_owned()),
            "OMP_PROFILE" => Some("".into()),
            "PI_PROFILE" => Some("other-profile".into()),
            _ => None,
        },
    )
    .unwrap();
    assert_eq!(plan.omp_profile(), "default");
    assert_eq!(
        plan.candidates()[0].path(),
        agent.canonicalize().unwrap().join("models.yaml")
    );
}

#[test]
fn changing_the_omp_extension_after_review_refuses_the_entire_batch() {
    let scratch = Scratch::new();
    let agent = scratch.0.join(".omp/agent");
    fs::create_dir_all(&agent).unwrap();
    let fallback = agent.join("models.yaml");
    fs::write(&fallback, "# retain\n").unwrap();
    let plan = scratch
        .review(vec![Client::ClaudeCode, Client::Omp])
        .unwrap();
    let claude = scratch.0.join(".claude");
    assert!(!claude.exists());
    let primary = agent.join("models.yml");
    fs::write(&primary, "# new preferred file\n").unwrap();
    let error = plan
        .apply(&scratch.0.join("oracle"), &Cancellation::default())
        .unwrap_err()
        .to_string();
    assert!(error.contains("Harness settings changed since review"));
    assert_eq!(fs::read_to_string(fallback).unwrap(), "# retain\n");
    assert_eq!(
        fs::read_to_string(primary).unwrap(),
        "# new preferred file\n"
    );
    assert!(!claude.exists());
}

#[test]
fn a_retargeted_parent_symlink_cannot_publish_an_approved_config() {
    let scratch = Scratch::new();
    let first = scratch.0.join("first");
    let second = scratch.0.join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let claude = scratch.0.join(".claude");
    symlink(&first, &claude).unwrap();
    let plan = scratch.review(vec![Client::ClaudeCode]).unwrap();
    assert_eq!(
        plan.candidates()[0].path(),
        first.canonicalize().unwrap().join("sea-oracle.json")
    );
    fs::remove_file(&claude).unwrap();
    symlink(&second, &claude).unwrap();
    assert!(
        plan.apply(&scratch.0.join("oracle"), &Cancellation::default())
            .is_err()
    );
    assert!(!first.join("sea-oracle.json").exists());
    assert!(!second.join("sea-oracle.json").exists());
}

#[test]
fn pi_and_omp_can_initialize_an_empty_shared_agent_directory() {
    let scratch = Scratch::new();
    let agent = scratch.0.join("shared");
    let review = || {
        plan_with(
            request(vec![Client::Pi, Client::Omp]),
            &|path| Ok(path.to_owned()),
            &|name| (name == "PI_CODING_AGENT_DIR").then(|| agent.as_os_str().to_owned()),
        )
    };
    review()
        .unwrap()
        .apply(&scratch.0.join("oracle"), &Cancellation::default())
        .unwrap();
    assert!(agent.join("models.yml").is_file());
    assert!(agent.join("models.json").is_file());
    assert!(!review().unwrap().has_changes());
}

#[test]
fn applying_replaces_pi_without_changing_mode_and_is_a_no_op_on_second_review() {
    let scratch = Scratch::new();
    let agent = scratch.0.join(".pi/agent");
    fs::create_dir_all(&agent).unwrap();
    let pi = agent.join("models.json");
    fs::write(
        &pi,
        r#"{"providers":{"custom":{"baseUrl":"https://invalid.example/v1"}}}"#,
    )
    .unwrap();
    fs::set_permissions(&pi, fs::Permissions::from_mode(0o640)).unwrap();
    let oracle = scratch.0.join("oracle");
    let clients = vec![Client::ClaudeCode, Client::Pi, Client::Omp];
    scratch
        .review(clients.clone())
        .unwrap()
        .apply(&oracle, &Cancellation::default())
        .unwrap();
    let result: Value = serde_json::from_str(&fs::read_to_string(&pi).unwrap()).unwrap();
    assert_eq!(
        result["providers"]["custom"]["baseUrl"],
        "https://invalid.example/v1"
    );
    assert_eq!(result["providers"]["sea-oracle"]["apiKey"], "$LOCAL_TOKEN");
    assert_eq!(
        fs::metadata(&pi).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(!scratch.review(clients).unwrap().has_changes());
}

fn setup_pi(scratch: &Scratch) -> PathBuf {
    let path = scratch.0.join(".pi/agent/models.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "{\"providers\":{}}\n").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    path
}

fn recoveries(path: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(path.parent().unwrap()) else {
        return Vec::new();
    };
    entries
        .map(|entry| entry.unwrap().path())
        .filter(|entry| {
            entry
                .file_name()
                .unwrap()
                .as_encoded_bytes()
                .starts_with(b".sea-oracle-recovery-")
        })
        .map(|dir| dir.join("displaced-settings"))
        .collect()
}

fn interrupt(cancel: &Cancellation) {
    cancel.flag().store(15, Ordering::Relaxed);
}

#[test]
fn replacement_restores_the_actual_file_displaced_after_the_last_check() {
    let scratch = Scratch::new();
    let path = setup_pi(&scratch);
    let plan = scratch.review(vec![Client::Pi]).unwrap();
    let edited = "{\"providers\":{\"operator\":{}}}\n";
    let err = apply_with(
        &plan,
        &scratch.0.join("oracle"),
        &Cancellation::default(),
        |phase, path| {
            if phase == Phase::BeforePublish {
                let editor_temp = path.with_file_name("editor-save.json");
                fs::write(&editor_temp, edited).unwrap();
                fs::rename(editor_temp, path).unwrap();
            }
        },
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("Harness settings changed since review")
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    assert!(recoveries(&path).is_empty());
}

#[test]
fn a_new_file_appearing_at_publish_time_is_not_clobbered() {
    let scratch = Scratch::new();
    let plan = scratch.review(vec![Client::ClaudeCode]).unwrap();
    let path = plan.candidates()[0].path();
    let edited = "{\"model\":\"operator\"}\n";
    let err = apply_with(
        &plan,
        &scratch.0.join("oracle"),
        &Cancellation::default(),
        |phase, path| {
            if phase == Phase::BeforePublish {
                fs::write(path, edited).unwrap();
            }
        },
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("Harness settings changed since review")
    );
    assert_eq!(fs::read_to_string(path).unwrap(), edited);
    assert!(recoveries(path).is_empty());
}

#[test]
fn replacement_rollback_preserves_an_edit_entering_after_its_last_check() {
    let scratch = Scratch::new();
    let path = setup_pi(&scratch);
    let original = fs::metadata(&path).unwrap();
    let plan = scratch.review(vec![Client::Pi]).unwrap();
    let cancel = Cancellation::default();
    let edited = "{\"providers\":{\"operator\":{}}}\n";
    let err = apply_with(
        &plan,
        &scratch.0.join("oracle"),
        &cancel,
        |phase, path| match phase {
            Phase::Published => interrupt(&cancel),
            Phase::BeforeRollback => fs::write(path, edited).unwrap(),
            _ => {}
        },
    )
    .unwrap_err();

    let restored = fs::metadata(&path).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "{\"providers\":{}}\n");
    assert_eq!(
        (restored.dev(), restored.ino()),
        (original.dev(), original.ino())
    );
    let saved = recoveries(&path);
    assert_eq!(saved.len(), 1);
    assert_eq!(fs::read_to_string(&saved[0]).unwrap(), edited);
    assert_eq!(err.signal(), Some(15));
    assert!(
        err.to_string()
            .contains(saved[0].canonicalize().unwrap().to_str().unwrap())
    );
}

#[test]
fn rollback_keeps_the_original_inode_recoverable_when_the_published_path_changes() {
    let scratch = Scratch::new();
    let path = setup_pi(&scratch);
    let original = fs::metadata(&path).unwrap();
    let plan = scratch.review(vec![Client::Pi]).unwrap();
    let cancel = Cancellation::default();
    let edited = "{\"providers\":{\"operator\":{}}}\n";
    let err = apply_with(&plan, &scratch.0.join("oracle"), &cancel, |phase, path| {
        if phase == Phase::Published {
            fs::write(path, edited).unwrap();
            interrupt(&cancel);
        }
    })
    .unwrap_err();

    assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    let saved = recoveries(&path);
    assert_eq!(saved.len(), 1);
    let recovered = fs::metadata(&saved[0]).unwrap();
    assert_eq!(
        (recovered.dev(), recovered.ino()),
        (original.dev(), original.ino())
    );
    assert_eq!(
        fs::read_to_string(&saved[0]).unwrap(),
        "{\"providers\":{}}\n"
    );
    assert_eq!(err.signal(), Some(15));
    assert!(
        err.to_string()
            .contains(saved[0].canonicalize().unwrap().to_str().unwrap())
    );
}

#[test]
fn rollback_of_a_new_path_never_unlinks_an_unrelated_edit() {
    let scratch = Scratch::new();
    let plan = scratch.review(vec![Client::ClaudeCode]).unwrap();
    let path = plan.candidates()[0].path();
    let cancel = Cancellation::default();
    let displaced_edit = "{\"model\":\"first-editor\"}\n";
    let latest_edit = "{\"model\":\"second-editor\"}\n";
    let err = apply_with(
        &plan,
        &scratch.0.join("oracle"),
        &cancel,
        |phase, path| match phase {
            Phase::Published => interrupt(&cancel),
            Phase::BeforeRollback => fs::write(path, displaced_edit).unwrap(),
            Phase::RollbackCaptured => fs::write(path, latest_edit).unwrap(),
            _ => {}
        },
    )
    .unwrap_err();

    assert_eq!(fs::read_to_string(path).unwrap(), latest_edit);
    let saved = recoveries(path);
    assert_eq!(saved.len(), 1);
    assert_eq!(fs::read_to_string(&saved[0]).unwrap(), displaced_edit);
    assert_eq!(err.signal(), Some(15));
    assert!(err.to_string().contains(saved[0].to_str().unwrap()));
}

#[test]
fn interruption_at_staging_or_before_publish_leaves_no_harness_files() {
    for stop in [Phase::Staged, Phase::BeforePublish] {
        let scratch = Scratch::new();
        let plan = scratch
            .review(vec![Client::ClaudeCode, Client::Pi])
            .unwrap();
        let cancel = Cancellation::default();
        let err = apply_with(&plan, &scratch.0.join("oracle"), &cancel, |phase, _| {
            if phase == stop {
                interrupt(&cancel);
            }
        })
        .unwrap_err();

        assert_eq!(err.signal(), Some(15));
        assert!(!scratch.0.join(".claude").exists());
        assert!(!scratch.0.join(".pi").exists());
    }
}

#[test]
fn interruption_after_the_first_publish_restores_it_and_stops_the_batch() {
    let scratch = Scratch::new();
    let path = setup_pi(&scratch);
    let original = fs::metadata(&path).unwrap();
    let plan = scratch
        .review(vec![Client::Pi, Client::ClaudeCode])
        .unwrap();
    let cancel = Cancellation::default();
    let err = apply_with(&plan, &scratch.0.join("oracle"), &cancel, |phase, path| {
        if phase == Phase::Published {
            assert!(fs::read_to_string(path).unwrap().contains("sea-oracle"));
            interrupt(&cancel);
        }
    })
    .unwrap_err();

    let restored = fs::metadata(&path).unwrap();
    assert_eq!(
        (
            restored.dev(),
            restored.ino(),
            restored.uid(),
            restored.gid(),
            restored.mode()
        ),
        (
            original.dev(),
            original.ino(),
            original.uid(),
            original.gid(),
            original.mode()
        )
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), "{\"providers\":{}}\n");
    assert!(recoveries(&path).is_empty());
    assert!(!scratch.0.join(".claude").exists());
    assert_eq!(err.signal(), Some(15));
}

#[cfg(target_os = "macos")]
#[test]
fn publishing_preserves_the_existing_acl() {
    let scratch = Scratch::new();
    let path = setup_pi(&scratch);
    let output = |path: &Path| {
        let result = std::process::Command::new("/bin/ls")
            .args(["-ledn", "--"])
            .arg(path)
            .output()
            .unwrap();
        assert!(result.status.success());
        let listing = String::from_utf8(result.stdout).unwrap();
        listing.split_once('\n').unwrap().1.to_owned()
    };
    assert!(
        std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone allow read"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let acl = output(&path);
    assert!(!acl.is_empty());
    let old = fs::metadata(&path).unwrap();

    scratch
        .review(vec![Client::Pi])
        .unwrap()
        .apply(&scratch.0.join("oracle"), &Cancellation::default())
        .unwrap();

    assert_eq!(output(&path), acl);
    let new = fs::metadata(&path).unwrap();
    assert_eq!(
        (new.uid(), new.gid(), new.mode()),
        (old.uid(), old.gid(), old.mode())
    );
    assert!(fs::read_to_string(&path).unwrap().contains("sea-oracle"));
}

#[cfg(target_os = "linux")]
#[test]
fn publishing_preserves_the_existing_acl() {
    use rustix::fs::{self as at, XattrFlags};

    let scratch = Scratch::new();
    let path = setup_pi(&scratch);
    let name = "system.posix_acl_access";
    let mut acl = 2_u32.to_le_bytes().to_vec();
    // Linux's POSIX ACL xattr: user owner, named user, group owner, mask, other.
    for (tag, permissions, id) in [
        (1_u16, 6_u16, u32::MAX),
        (2, 4, 65534),
        (4, 4, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        acl.extend(tag.to_le_bytes());
        acl.extend(permissions.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    at::setxattr(&path, name, &acl, XattrFlags::empty()).unwrap();
    let old = fs::metadata(&path).unwrap();

    scratch
        .review(vec![Client::Pi])
        .unwrap()
        .apply(&scratch.0.join("oracle"), &Cancellation::default())
        .unwrap();

    let mut preserved = [0; 128];
    let len = at::getxattr(&path, name, preserved.as_mut_slice()).unwrap();
    assert_eq!(&preserved[..len], acl.as_slice());
    let new = fs::metadata(&path).unwrap();
    assert_eq!(
        (new.uid(), new.gid(), new.mode()),
        (old.uid(), old.gid(), old.mode())
    );
    assert!(fs::read_to_string(&path).unwrap().contains("sea-oracle"));
}
