use super::*;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

const HELLO_HASH: &str = "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

fn release(version: &str, target: &str, digest: Option<&str>) -> Release {
    let name = asset_name(target);
    let mut asset =
        self_update::update::ReleaseAsset::new(&name, format!("https://example.com/{name}"));
    if let Some(digest) = digest {
        asset = asset.with_digest(digest);
    }
    Release::builder()
        .version(version)
        .asset(asset)
        .build()
        .unwrap()
}

#[test]
fn update_dialog_keeps_version_comparison_and_actions_visible_after_resize() {
    use crate::i18n::{Language, enter};
    use egui_kittest::kittest::Queryable as _;

    for language in [Language::Chinese, Language::English] {
        let _language = enter(language);
        let mut version = Version::parse(VERSION).unwrap();
        version.patch += 1;
        let updater = Updater {
            status: Status::Available(release(
                &version.to_string(),
                &native_target(),
                Some(HELLO_HASH),
            )),
            show_dialog: true,
            show_check_result: true,
            #[cfg(windows)]
            line: UpdateLine::default(),
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([760., 460.])
            .build_ui_state(|ui, updater| updater.dialog(ui.ctx()), updater);
        for size in [[760., 460.], [320., 340.]] {
            harness.set_size(size.into());
            harness.run();
            let bounds = harness.ctx.content_rect();
            let current = harness.get_by_label(tr!(settings.current_version)).rect();
            let next = harness.get_by_label(tr!(settings.new_version)).rect();
            let later = harness.get_by_label(tr!(settings.later)).rect();
            let install = harness.get_by_label(tr!(settings.download_install)).rect();
            let manual = harness.get_by_label(tr!(settings.manual_download)).rect();
            assert!(
                [current, next, later, install, manual]
                    .into_iter()
                    .all(|rect| bounds.contains_rect(rect))
            );
            assert!(current.right() < next.left());
            assert!(later.right() < install.left());
        }
        harness.get_by_label(tr!(settings.later)).click();
        harness.run();
        assert!(!harness.state().show_dialog);
        assert!(matches!(harness.state().status, Status::Available(_)));
    }
}

#[cfg(windows)]
#[test]
fn update_dialog_switches_between_named_lines() {
    use crate::i18n::{Language, enter};
    use egui_kittest::kittest::Queryable as _;

    let _language = enter(Language::English);
    let updater = Updater {
        status: Status::UpToDate,
        show_dialog: true,
        show_check_result: true,
        line: UpdateLine::default(),
    };
    let mut harness = egui_kittest::Harness::builder()
        .with_context_setup(theme::install)
        .with_size([320., 340.])
        .build_ui_state(
            |ui, updater| {
                updater.dialog_contents(ui);
            },
            updater,
        );
    assert_eq!(harness.state().line, UpdateLine::New);
    harness.get_by_label("Update server").click();
    harness.run();
    harness.get_by_label("Old server").click();
    harness.run();
    assert_eq!(harness.state().line, UpdateLine::Old);
    harness.get_by_label("Update server").click();
    harness.run();
    harness.get_by_label("New server").click();
    harness.run();
    assert_eq!(harness.state().line, UpdateLine::New);
}

#[test]
fn install_dialog_displays_download_progress_and_install_stages() {
    use crate::i18n::{Language, enter};
    use egui_kittest::kittest::Queryable as _;

    let _language = enter(Language::English);
    let (finish, result) = std::sync::mpsc::channel();
    let progress = Arc::new(Mutex::new(InstallProgress::Downloading {
        bytes: 2 * 1024 * 1024,
        total: Some(8 * 1024 * 1024),
    }));
    let updater = Updater {
        status: Status::Installing {
            result,
            progress: Arc::clone(&progress),
            version: "0.9.0".into(),
        },
        show_dialog: true,
        show_check_result: true,
        #[cfg(windows)]
        line: UpdateLine::default(),
    };
    let mut harness = egui_kittest::Harness::<Updater>::builder()
        .with_context_setup(theme::install)
        .with_size([320., 340.])
        .build_ui_state(|ui, updater| updater.dialog(ui.ctx()), updater);
    harness.run_steps(3);
    let bounds = harness.ctx.content_rect();
    for label in ["25%", "2.0 MiB / 8.0 MiB", "New version"] {
        assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
    }
    for (event, label) in [
        (
            InstallProgress::Downloading {
                bytes: 8 * 1024 * 1024,
                total: Some(8 * 1024 * 1024),
            },
            "Verifying update…",
        ),
        (
            InstallProgress::Downloading {
                bytes: 2 * 1024 * 1024,
                total: None,
            },
            "Downloaded 2.0 MiB",
        ),
        (InstallProgress::Applying, "Installing update…"),
    ] {
        *progress.lock().unwrap() = event;
        harness.run_steps(3);
        assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
    }
    finish.send(Ok(Status::Installed("0.9.0".into()))).unwrap();
    let ctx = harness.ctx.clone();
    harness.state_mut().poll(&ctx);
    harness.run_steps(3);
    harness.get_by_label("Update installed");
}

#[test]
fn selects_the_latest_stable_package_for_each_platform() {
    let current = Version::new(0, 2, 5);
    let target = "windows-x86_64";
    let mut releases = vec![
        release("0.2.10", "macos-aarch64", Some(HELLO_HASH)),
        release("0.2.9", "macos-x86_64", Some(HELLO_HASH)),
        release("0.2.5", target, Some(HELLO_HASH)),
        release("0.2.4", target, Some(HELLO_HASH)),
        release("0.3.0-beta.1", target, Some(HELLO_HASH)),
    ];
    assert!(
        select_release(releases.clone(), &current, target)
            .unwrap()
            .is_none()
    );
    releases.extend([
        release("0.2.6", target, Some(HELLO_HASH)),
        release("0.2.8", target, Some(HELLO_HASH)),
        release("0.2.7", target, Some(HELLO_HASH)),
    ]);
    assert_eq!(
        select_release(releases.clone(), &current, target)
            .unwrap()
            .unwrap()
            .version(),
        "0.2.8"
    );
    for (target, expected) in [("macos-aarch64", "0.2.10"), ("macos-x86_64", "0.2.9")] {
        let release = select_release(releases.clone(), &current, target)
            .unwrap()
            .unwrap();
        assert_eq!(release.version(), expected);
        assert_eq!(
            release.assets()[0].name(),
            format!("ra2-map-editor-{target}.zip")
        );
    }
}

#[test]
fn only_accepts_the_complete_package_even_when_executable_assets_are_present() {
    let current = Version::new(0, 2, 5);
    let version = Version::new(0, 2, 6);
    let target = "windows-x86_64";
    let fixed = release(&version.to_string(), target, Some(HELLO_HASH));
    let legacy_name = "ra2-map-editor-v0.2.6-windows-x86_64.exe";
    let legacy =
        self_update::update::ReleaseAsset::new(legacy_name, "https://example.com/older.exe")
            .with_digest(HELLO_HASH);
    let raw = self_update::update::ReleaseAsset::new(
        "ra2-map-editor-windows-x86_64.exe",
        "https://example.com/editor.exe",
    )
    .with_digest(HELLO_HASH);
    for (assets, expected) in [
        (vec![legacy.clone(), raw.clone()], None),
        (
            vec![legacy, raw, fixed.assets()[0].clone()],
            Some("ra2-map-editor-windows-x86_64.zip"),
        ),
    ] {
        let release = Release::builder()
            .version(version.to_string())
            .assets(assets)
            .build()
            .unwrap();
        let selected = select_release(vec![release], &current, target).unwrap();
        assert_eq!(
            selected.as_ref().map(|release| release.assets()[0].name()),
            expected
        );
    }
}

#[test]
fn requires_sha256_and_restricts_http_update_urls() {
    let current = Version::new(0, 2, 5);
    let target = "macos-aarch64";
    assert!(select_release(vec![release("0.2.6", target, None)], &current, target).is_err());
    assert!(
        select_release(
            vec![release("0.2.6", target, Some("sha256:123"))],
            &current,
            target
        )
        .is_err()
    );
    assert!(parse_url(&format!("{WINDOWS_UPDATE_BASE_URL}manifest.json")).is_ok());
    assert!(
        parse_url(&format!(
            "{WINDOWS_UPDATE_BASE_URL}ra2-map-editor-windows-x86_64.exe"
        ))
        .is_ok()
    );
    assert!(parse_url("http://3bbs.top/manifest.json").is_err());
    assert!(parse_url("http://3bbs.top/download/manifest.json").is_err());
    assert!(parse_url("http://3bbs.top:8080/download/manifest.json").is_err());
    assert!(parse_url("http://3bbs.top.example.com/download/manifest.json").is_err());
    assert!(parse_url("http://127.0.0.1:8080/manifest.json").is_ok());
    assert!(parse_url("http://example.com/manifest.json").is_err());
    assert!(parse_url("https://example.com/manifest.json").is_ok());
    assert!(parse_url("https://user:secret@example.com/manifest.json").is_err());
}

#[test]
fn restricts_package_downloads_to_the_sources_transport() {
    let target = native_target();
    for (source, asset, allowed) in [
        (
            "http://127.0.0.1:1234/manifest.json",
            "http://127.0.0.1:1234/update.zip",
            true,
        ),
        (
            "http://127.0.0.1:1234/manifest.json",
            "http://127.0.0.1:1235/update.zip",
            false,
        ),
        (
            "https://example.com/manifest.json",
            "http://127.0.0.1/update.zip",
            false,
        ),
        (
            "https://example.com/manifest.json",
            "https://other.example.com/update.zip",
            true,
        ),
    ] {
        let release = Release::builder()
            .version("999.0.0")
            .asset(
                self_update::update::ReleaseAsset::new(asset_name(&target), asset)
                    .with_digest(HELLO_HASH),
            )
            .build()
            .unwrap();
        assert_eq!(
            select_for_source(vec![release], &Url::parse(source).unwrap()).is_ok(),
            allowed
        );
    }
}

#[test]
fn reads_github_release_assets_for_the_native_target() {
    let mut version = Version::parse(VERSION).unwrap();
    version.patch += 1;
    let name = asset_name(&native_target());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    let asset_url = format!("{api}/repos/owner/editor/releases/assets/1");
    let body = serde_json::json!([{
        "tag_name": format!("v{version}"),
        "created_at": "2026-11-21T00:00:00Z",
        "assets": [{ "name": name, "url": asset_url, "digest": HELLO_HASH }],
    }])
    .to_string();
    let server = std::thread::spawn(move || {
        respond(
            &listener,
            "/repos/owner/editor/releases?per_page=100",
            body.as_bytes(),
        );
    });
    let release = check_github(&api, "owner/editor").unwrap().unwrap();
    assert_eq!(release.version(), version.to_string());
    let asset = &release.assets()[0];
    assert_eq!(asset.download_url(), asset_url);
    assert_eq!(asset.digest(), Some(HELLO_HASH));
    server.join().unwrap();
}

fn respond(listener: &TcpListener, path: &str, payload: &[u8]) {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut request = BufReader::new(&mut stream);
    let mut line = String::new();
    request.read_line(&mut line).unwrap();
    assert_eq!(line.split_whitespace().nth(1), Some(path));
    loop {
        line.clear();
        if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
            break;
        }
    }
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        payload.len()
    )
    .unwrap();
    stream.write_all(payload).unwrap();
}

#[cfg(not(target_os = "macos"))]
#[test]
fn downloads_from_static_manifest_and_checks_digest_before_replacing() {
    const CHILD_URL: &str = "RA2_UPDATE_TEST_CHILD_URL";
    const MCP_READY: &str = "RA2_UPDATE_TEST_MCP_READY";
    if let Ok(ready) = std::env::var(MCP_READY) {
        fs::write(ready, b"ready").unwrap();
        let mut byte = [0];
        std::io::Read::read(&mut std::io::stdin(), &mut byte).unwrap();
        return;
    }
    if let Ok(url) = std::env::var(CHILD_URL) {
        let release = check_static(&url).unwrap().unwrap();
        let progress = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::clone(&progress);
        let executable = std::env::current_exe().unwrap();
        install(release, &executable, move |event| {
            events.lock().unwrap().push(event);
        })
        .unwrap();
        #[cfg(target_os = "linux")]
        assert_eq!(
            std::env::current_exe().unwrap().parent(),
            executable.parent()
        );
        let events = progress.lock().unwrap();
        assert_eq!(events.last(), Some(&InstallProgress::Applying));
        assert!(events.iter().any(|event| matches!(event, InstallProgress::Downloading { bytes, total: Some(total) } if bytes == total && *bytes > 0)));
        return;
    }
    let package = package_zip(&[("ra2-map-editor", b"hello"), ("ra2-map-mcp", b"new MCP")]);
    let missing_mcp = package_zip(&[("ra2-map-editor", b"hello")]);
    for (body, valid_digest, should_install, existing_mcp) in [
        (package.clone(), true, true, true),
        (package.clone(), true, true, false),
        (b"corrupt".to_vec(), false, false, true),
        (missing_mcp, true, false, true),
        (b"invalid zip".to_vec(), true, false, true),
    ] {
        let mut version = Version::parse(VERSION).unwrap();
        version.patch += 1;
        let name = asset_name(&native_target());
        use sha2::{Digest, Sha256};
        let digest = format!(
            "sha256:{:x}",
            Sha256::digest(if valid_digest { &body } else { &package })
        );
        let manifest = serde_json::json!({
            "schema": 1,
            "releases": [{ "version": version.to_string(), "assets": [{
                "name": name, "url": name, "digest": digest,
            }] }],
        })
        .to_string();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!(
            "http://{}/updates/manifest.json",
            listener.local_addr().unwrap()
        );
        let server = std::thread::spawn(move || {
            respond(&listener, "/updates/manifest.json", manifest.as_bytes());
            respond(&listener, &format!("/updates/{name}"), &body);
        });
        let temp = tempfile::tempdir().unwrap();
        let destination = temp
            .path()
            .join(format!("renamed-editor{}", std::env::consts::EXE_SUFFIX));
        let mcp =
            destination.with_file_name(format!("ra2-map-mcp{}", std::env::consts::EXE_SUFFIX));
        if existing_mcp {
            fs::write(&mcp, b"old MCP").unwrap();
        }
        if should_install {
            // Exercise real in-use editor and MCP images, always from disposable copies.
            fs::copy(std::env::current_exe().unwrap(), &destination).unwrap();
            let mut mcp_child = if existing_mcp {
                fs::copy(std::env::current_exe().unwrap(), &mcp).unwrap();
                let ready = temp.path().join("mcp-ready");
                let child = std::process::Command::new(&mcp)
                    .args(["--exact", "update::tests::downloads_from_static_manifest_and_checks_digest_before_replacing"])
                    .env(MCP_READY, &ready)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn().unwrap();
                let deadline = std::time::Instant::now() + Duration::from_secs(20);
                while !ready.exists() {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "MCP child did not start"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Some(child)
            } else {
                None
            };
            let child = std::process::Command::new(&destination)
                    .args(["--exact", "update::tests::downloads_from_static_manifest_and_checks_digest_before_replacing"])
                    .env(CHILD_URL, &url)
                    .output()
                    .unwrap();
            if let Some(mut mcp_child) = mcp_child.take() {
                assert!(mcp_child.try_wait().unwrap().is_none());
                drop(mcp_child.stdin.take());
                let output = mcp_child.wait_with_output().unwrap();
                assert!(
                    output.status.success(),
                    "{}",
                    String::from_utf8_lossy(&output.stdout)
                );
            }
            assert!(
                child.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
        } else {
            fs::write(&destination, b"original").unwrap();
            let release = check_static(&url).unwrap().unwrap();
            assert!(
                install(release, &destination, |event| {
                    assert_ne!(event, InstallProgress::Applying);
                })
                .is_err()
            );
        }
        #[cfg(windows)]
        assert!(!temp.path().join(".ra2-map-update.lock").exists());
        assert_eq!(
            std::fs::read(destination).unwrap(),
            if should_install {
                b"hello".as_slice()
            } else {
                b"original"
            }
        );
        assert_eq!(
            fs::read(&mcp).unwrap(),
            if should_install {
                b"new MCP".as_slice()
            } else {
                b"old MCP".as_slice()
            }
        );
        server.join().unwrap();
    }
}

#[cfg(not(target_os = "macos"))]
fn package_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
    for (name, data) in files {
        zip.start_file(format!("{name}{}", std::env::consts::EXE_SUFFIX), options)
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}
