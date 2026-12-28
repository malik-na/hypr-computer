//! Release channels (`stable`, `rc`, `edge`):
//! - Pure `domain::channel` types, SemVer 2.0.0 parsing/ordering, and path helpers.
//! - `install.sh` end-to-end against a local HTTP releases server (stable, rc/--pre,
//!   edge + `build-version`, persisted channel across `--update`, clearing `build-version`
//!   when switching `edge -> stable`, uninstall cleanup, flag validation, and transactional
//!   rollback of the channel file and `build-version` on failed update).
//! - `hypr-computer update` channel validation/forwarding and `hypr-computer version`
//!   formatting for `stable`, `rc`, and `edge` builds.
//! - `scripts/release.sh` syntax, argument validation, `rc` pre-release creation (never
//!   Latest), and `promote` transition from `X.Y.Z-rc.N` to `X.Y.Z` (`--latest`).
//! - `.github/workflows/binaries.yml` rolling `edge` pre-release job contract.
#![forbid(unsafe_code)]

#[path = "../support/mod.rs"]
mod support;

#[path = "../spec40/mod.rs"]
mod spec40;

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use domain::channel::{Channel, SemVer, format_version, pick_latest_rc};
use domain::paths;
use spec40::install::{INSTALL_TIMEOUT, asset_name};
use spec40::{BINARIES, Lab, Ran, repo, workspace_version};

// ---------------------------------------------------------------------------
// 1. Pure domain: Channel, SemVer, paths, format_version
// ---------------------------------------------------------------------------

#[test]
fn channel_default_parse_display_and_saved() {
    assert_eq!(Channel::default(), Channel::Stable);
    assert_eq!(Channel::ALL, [Channel::Stable, Channel::Rc, Channel::Edge]);

    for (raw, expected) in [
        ("stable", Channel::Stable),
        ("rc", Channel::Rc),
        ("edge", Channel::Edge),
    ] {
        assert_eq!(Channel::parse(raw), Ok(expected));
        assert_eq!(raw.parse::<Channel>(), Ok(expected));
        assert_eq!(expected.as_str(), raw);
        assert_eq!(expected.to_string(), raw);
    }

    for bad in ["", "nightly", "beta", "STABLE", "RC", "Edge", " rc", "rc "] {
        assert!(
            Channel::parse(bad).is_err(),
            "channel `{bad}` should be rejected"
        );
    }

    assert_eq!(Channel::parse_saved("stable\n"), Some(Channel::Stable));
    assert_eq!(Channel::parse_saved("  rc \n"), Some(Channel::Rc));
    assert_eq!(Channel::parse_saved("edge"), Some(Channel::Edge));
    assert_eq!(Channel::parse_saved(""), None);
    assert_eq!(Channel::parse_saved("   \n"), None);
    assert_eq!(Channel::parse_saved("nightly\n"), None);
}

#[test]
fn semver_ordering_and_validation() {
    let ordered = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
        "1.2.0-rc.2",
        "1.2.0-rc.10",
        "1.2.0",
        "1.2.1-rc.1",
        "1.7.0-rc.2",
        "1.7.0-rc.10",
        "1.7.0",
        "v2.0.0-rc.1",
        "v2.0.0",
    ];
    let parsed: Vec<SemVer> = ordered
        .iter()
        .map(|s| SemVer::parse(s).unwrap_or_else(|e| panic!("failed to parse {s}: {e}")))
        .collect();
    for pair in parsed.windows(2) {
        assert!(
            pair[0] < pair[1],
            "expected {} < {} in SemVer order",
            pair[0],
            pair[1]
        );
    }

    let mut shuffled = parsed.clone();
    shuffled.reverse();
    shuffled.sort();
    assert_eq!(shuffled, parsed);

    // Optional leading `v` parses identically to bare SemVer.
    assert_eq!(SemVer::parse("v1.2.0-rc.10"), SemVer::parse("1.2.0-rc.10"));
    assert!(SemVer::parse("1.2.0-rc.2").unwrap().is_prerelease());
    assert!(!SemVer::parse("1.2.0").unwrap().is_prerelease());

    // Build metadata is accepted and ignored in precedence equality/ordering.
    let a = SemVer::parse("1.6.0+build.1").unwrap();
    let b = SemVer::parse("1.6.0+build.2").unwrap();
    assert_eq!(a, b);
    assert_eq!(a.build(), Some("build.1"));

    for invalid in [
        "",
        "edge",
        "v1.2",
        "1.2.3.4",
        "01.2.3",
        "1.02.3",
        "1.2.0-rc.01",
        "1.2.0-",
        "1.2.0+",
        "1.2.0-rc..1",
        "vv1.2.0",
        "1.2.0-rc_1",
    ] {
        assert!(
            SemVer::parse(invalid).is_err(),
            "expected `{invalid}` to fail SemVer::parse"
        );
    }

    assert_eq!(
        pick_latest_rc(["edge", "v1.2.0-rc.2", "v1.2.0-rc.10", "v1.1.9"]),
        Some("v1.2.0-rc.10")
    );
    assert_eq!(
        pick_latest_rc(["edge", "v1.2.0-rc.10", "v1.2.0", "v1.2.0-edge.abc1234"]),
        Some("v1.2.0")
    );
    assert_eq!(
        pick_latest_rc(["v1.2.0", "v1.2.1-rc.1", "edge"]),
        Some("v1.2.1-rc.1")
    );
    assert_eq!(pick_latest_rc(["edge", "not-a-version"]), None);
}

#[test]
fn paths_channel_and_build_version_files() {
    assert_eq!(
        paths::channel_file(Some(OsStr::new("/tmp/cfg")), Some(OsStr::new("/home/u"))),
        Some(PathBuf::from("/tmp/cfg/hypr-computer/channel"))
    );
    assert_eq!(
        paths::channel_file(None, Some(OsStr::new("/home/u"))),
        Some(PathBuf::from("/home/u/.config/hypr-computer/channel"))
    );
    assert_eq!(
        paths::channel_file(
            Some(OsStr::new("relative/cfg")),
            Some(OsStr::new("/home/u"))
        ),
        Some(PathBuf::from("/home/u/.config/hypr-computer/channel"))
    );
    assert_eq!(paths::channel_file(None, None), None);
    assert_eq!(
        paths::build_version_file(Path::new("/home/u/.local/lib/hypr-computer")),
        PathBuf::from("/home/u/.local/lib/hypr-computer/build-version")
    );
}

#[test]
fn format_version_covers_stable_rc_and_edge() {
    assert_eq!(format_version("1.6.0", None, None), "1.6.0");
    assert_eq!(
        format_version("1.6.0", None, Some(Channel::Stable)),
        "1.6.0"
    );
    assert_eq!(
        format_version("1.6.0", Some("1.6.0-edge.e59af91\n"), Some(Channel::Edge)),
        "1.6.0-edge.e59af91 (edge)"
    );
    assert_eq!(
        format_version("1.6.0", Some("1.6.0-edge.e59af91"), None),
        "1.6.0-edge.e59af91 (edge)"
    );
    assert_eq!(
        format_version("1.7.0-rc.1", None, Some(Channel::Rc)),
        "1.7.0-rc.1 (rc)"
    );
    assert_eq!(format_version("1.7.0-rc.1", None, None), "1.7.0-rc.1 (rc)");
    assert_eq!(
        format_version("1.6.0", None, Some(Channel::Rc)),
        "1.6.0 (rc)"
    );
}

// ---------------------------------------------------------------------------
// 2. Local fake HTTP releases server + install.sh end-to-end tests
// ---------------------------------------------------------------------------

struct FakeReleasesServer {
    addr: SocketAddr,
    api_json: Arc<Mutex<String>>,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeReleasesServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let api_json = Arc::new(Mutex::new("[]".to_owned()));
        let files = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));
        let requests = Arc::new(Mutex::new(Vec::<String>::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let api_clone = Arc::clone(&api_json);
        let files_clone = Arc::clone(&files);
        let reqs_clone = Arc::clone(&requests);
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_clone.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = incoming else {
                    continue;
                };
                serve_one(stream, &api_clone, &files_clone, &reqs_clone);
            }
        });

        Self {
            addr,
            api_json,
            files,
            requests,
            stop,
            handle: Some(handle),
        }
    }

    fn releases_url(&self) -> String {
        format!("http://{}/releases", self.addr)
    }

    fn api_url(&self) -> String {
        format!("http://{}/api/releases?per_page=25", self.addr)
    }

    fn set_api_json(&self, json: serde_json::Value) {
        *self.api_json.lock().unwrap() = json.to_string();
    }

    fn set_file(&self, path: String, bytes: Vec<u8>) {
        self.files.lock().unwrap().insert(path, bytes);
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn clear_requests(&self) {
        self.requests.lock().unwrap().clear();
    }

    /// Packs a release tarball (4 binaries + `install.sh` + optional `build-version`),
    /// serves it under `/releases/download/<tag>/<asset>`, and optionally under
    /// `/releases/latest/download/<asset>`. Returns the staged directory.
    fn publish(
        &self,
        lab: &Lab,
        tag: &str,
        broken: &[&str],
        marker: &str,
        build_version: Option<&str>,
        latest: bool,
    ) -> PathBuf {
        let stage_name = format!("http-stage-{tag}-{marker}");
        let stage = lab.binaries(&stage_name, &[], broken);
        for bin in BINARIES {
            if broken.contains(&bin) {
                continue;
            }
            let p = stage.join(bin);
            let mut bytes = fs::read(&p).unwrap();
            bytes.extend_from_slice(format!("\nrelease {tag} {marker}\n").as_bytes());
            fs::write(&p, bytes).unwrap();
        }
        fs::copy(repo().join("install.sh"), stage.join("install.sh")).unwrap();
        let mut tar_args: Vec<&str> = BINARIES.to_vec();
        tar_args.push("install.sh");
        if let Some(bv) = build_version {
            fs::write(stage.join("build-version"), format!("{bv}\n")).unwrap();
            tar_args.push("build-version");
        }
        let tarball = lab.env.path(&format!("tar-{tag}-{marker}.tar.gz"));
        let status = Command::new("tar")
            .arg("-C")
            .arg(&stage)
            .arg("-czf")
            .arg(&tarball)
            .args(&tar_args)
            .status()
            .unwrap();
        assert!(status.success(), "tar failed for {tag}");
        let bytes = fs::read(&tarball).unwrap();
        let asset = asset_name();
        self.set_file(format!("/releases/download/{tag}/{asset}"), bytes.clone());
        if latest {
            self.set_file(format!("/releases/latest/download/{asset}"), bytes);
        }
        stage
    }
}

impl Drop for FakeReleasesServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn serve_one(
    mut stream: TcpStream,
    api_json: &Arc<Mutex<String>>,
    files: &Arc<Mutex<HashMap<String, Vec<u8>>>>,
    requests: &Arc<Mutex<Vec<String>>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(cloned) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(cloned);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.is_empty() {
        return;
    }
    // Drain request headers until blank line.
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) if line == "\r\n" || line == "\n" => break,
            Ok(_) => {}
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if target.is_empty() {
        return;
    }
    requests.lock().unwrap().push(target.to_owned());
    let path = target.split('?').next().unwrap_or(target);

    if path == "/api/releases" {
        let body = api_json.lock().unwrap().clone();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        if method != "HEAD" {
            let _ = stream.write_all(body.as_bytes());
        }
        let _ = stream.flush();
        return;
    }

    if let Some(body) = files.lock().unwrap().get(path).cloned() {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(header.as_bytes());
        if method != "HEAD" {
            let _ = stream.write_all(&body);
        }
        let _ = stream.flush();
        return;
    }

    let _ = stream
        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = stream.flush();
}

fn run_install_http(
    lab: &Lab,
    server: &FakeReleasesServer,
    script: &Path,
    xdg_config: &Path,
    args: &[&str],
) -> Ran {
    let mut cmd = lab.installer_command(Path::new("bash"));
    cmd.env("HYPR_COMPUTER_RELEASES", server.releases_url())
        .env("HYPR_COMPUTER_RELEASES_API", server.api_url())
        .env("XDG_CONFIG_HOME", xdg_config)
        .arg(script)
        .args(args);
    lab.run(cmd, INSTALL_TIMEOUT)
}

fn run_version_cmd(lab: &Lab, program: &Path, xdg_config: &Path) -> Ran {
    let mut cmd = lab.command(program);
    cmd.env("XDG_CONFIG_HOME", xdg_config).arg("version");
    lab.run(cmd, Duration::from_secs(10))
}

#[test]
fn install_sh_stable_channel_ignores_prereleases_and_edge() {
    let lab = Lab::for_installer();
    let server = FakeReleasesServer::start();
    let xdg_config = lab.home().join(".config");

    let stable = server.publish(&lab, "v1.6.0", &[], "stable160", None, true);
    server.publish(&lab, "v1.7.0-rc.10", &[], "rc170", None, false);
    server.publish(
        &lab,
        "edge",
        &[],
        "edge1",
        Some("1.6.0-edge.e59af91"),
        false,
    );
    server.set_api_json(serde_json::json!([
        {"tag_name": "edge", "draft": false, "prerelease": true},
        {"tag_name": "v1.7.0-rc.10", "draft": false, "prerelease": true},
        {"tag_name": "v1.6.0", "draft": false, "prerelease": false}
    ]));

    let ran = run_install_http(
        &lab,
        &server,
        &repo().join("install.sh"),
        &xdg_config,
        &["--yes", "--no-system", "--clients=none"],
    );
    ran.assert_ok("default stable install");

    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(stable.join("hypr-computer-daemon")).unwrap(),
        "default install must pick stable latest, ignoring rc and edge"
    );
    assert!(
        !server.requests().iter().any(|r| r.starts_with("/api/")),
        "stable install must not query releases API: {:?}",
        server.requests()
    );
    assert!(
        !xdg_config.join("hypr-computer/channel").exists(),
        "default install without --channel must not create channel file"
    );
    assert!(!lab.lib().join("build-version").exists());
    assert_eq!(lab.forbidden_calls(), Vec::<String>::new());

    let ver = run_version_cmd(
        &lab,
        &lab.home().join(".local/bin/hypr-computer"),
        &xdg_config,
    );
    ver.assert_ok("hypr-computer version on stable");
    assert_eq!(ver.stdout.trim(), workspace_version());
}

#[test]
fn install_sh_rc_and_pre_pick_highest_semver_across_rc_and_stable() {
    let lab = Lab::for_installer();
    let server = FakeReleasesServer::start();
    let xdg_config = lab.env.path("xdg-config");

    server.publish(&lab, "v1.6.0", &[], "s160", None, true);
    server.publish(&lab, "v1.7.0-rc.2", &[], "rc2", None, false);
    let rc10 = server.publish(&lab, "v1.7.0-rc.10", &[], "rc10", None, false);
    server.publish(&lab, "v9.9.9-rc.1", &[], "draft999", None, false);
    server.publish(
        &lab,
        "edge",
        &[],
        "edge1",
        Some("1.6.0-edge.1111111"),
        false,
    );

    // Out-of-order releases including a draft, edge, nested assets, and tricky body text.
    server.set_api_json(serde_json::json!([
        {
            "tag_name": "v9.9.9-rc.1",
            "draft": true,
            "prerelease": true,
            "body": "draft release"
        },
        {
            "tag_name": "edge",
            "draft": false,
            "prerelease": true,
            "body": "rolling edge"
        },
        {
            "tag_name": "v1.7.0-rc.2",
            "draft": false,
            "prerelease": true,
            "body": "mentions \"tag_name\": \"v8.8.8\" and \"draft\": true in notes",
            "assets": [{"name": "asset.tar.gz", "uploader": {"login": "bot"}}]
        },
        {
            "tag_name": "v1.7.0-rc.10",
            "draft": false,
            "prerelease": true,
            "body": "tenth candidate"
        },
        {
            "tag_name": "v1.6.0",
            "draft": false,
            "prerelease": false,
            "body": "stable"
        }
    ]));

    // Install with --pre (alias for --channel=rc).
    let ran = run_install_http(
        &lab,
        &server,
        &repo().join("install.sh"),
        &xdg_config,
        &["--yes", "--no-system", "--clients=none", "--pre"],
    );
    ran.assert_ok("install --pre");

    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(rc10.join("hypr-computer-daemon")).unwrap(),
        "--pre must pick v1.7.0-rc.10 over v1.7.0-rc.2, v1.6.0, draft v9.9.9-rc.1, and edge"
    );
    assert_eq!(
        fs::read_to_string(xdg_config.join("hypr-computer/channel"))
            .unwrap()
            .trim(),
        "rc"
    );
    assert_eq!(lab.forbidden_calls(), Vec::<String>::new());

    // Now stable v1.7.0 is published: plain --update reads persisted `rc` channel
    // and picks v1.7.0 > v1.7.0-rc.10!
    let stable170 = server.publish(&lab, "v1.7.0", &[], "s170", None, true);
    server.set_api_json(serde_json::json!([
        {"tag_name": "edge", "draft": false, "prerelease": true},
        {"tag_name": "v1.7.0-rc.10", "draft": false, "prerelease": true},
        {"tag_name": "v1.7.0", "draft": false, "prerelease": false},
        {"tag_name": "v1.7.0-rc.2", "draft": false, "prerelease": true}
    ]));
    server.clear_requests();

    let upd1 = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update"],
    );
    upd1.assert_ok("update on persisted rc channel to v1.7.0");
    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(stable170.join("hypr-computer-daemon")).unwrap(),
        "rc channel must prefer stable v1.7.0 over v1.7.0-rc.10"
    );
    assert_eq!(
        fs::read_to_string(xdg_config.join("hypr-computer/channel"))
            .unwrap()
            .trim(),
        "rc"
    );

    // Next, v1.7.1-rc.1 is published: persisted `rc` channel picks v1.7.1-rc.1 > v1.7.0!
    let rc171 = server.publish(&lab, "v1.7.1-rc.1", &[], "rc171", None, false);
    server.set_api_json(serde_json::json!([
        {"tag_name": "edge", "draft": false, "prerelease": true},
        {"tag_name": "v1.7.1-rc.1", "draft": false, "prerelease": true},
        {"tag_name": "v1.7.0", "draft": false, "prerelease": false}
    ]));
    let upd2 = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update"],
    );
    upd2.assert_ok("update on persisted rc channel to v1.7.1-rc.1");
    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(rc171.join("hypr-computer-daemon")).unwrap(),
        "rc channel must upgrade from v1.7.0 to v1.7.1-rc.1"
    );
}

#[test]
fn install_sh_edge_persists_channel_installs_build_version_and_switches_back_to_stable() {
    let lab = Lab::for_installer();
    let server = FakeReleasesServer::start();
    let xdg_config = lab.env.path("xdg-config");

    let edge1 = server.publish(
        &lab,
        "edge",
        &[],
        "edge1",
        Some("1.6.0-edge.e59af91"),
        false,
    );
    let stable = server.publish(&lab, "v1.6.0", &[], "stable160", None, true);

    // 1. Fresh install on edge channel.
    let ran = run_install_http(
        &lab,
        &server,
        &repo().join("install.sh"),
        &xdg_config,
        &["--yes", "--no-system", "--clients=none", "--channel=edge"],
    );
    ran.assert_ok("install --channel=edge");

    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(edge1.join("hypr-computer-daemon")).unwrap()
    );
    assert_eq!(
        fs::read_to_string(lab.lib().join("build-version"))
            .unwrap()
            .trim(),
        "1.6.0-edge.e59af91"
    );
    assert_eq!(
        fs::read_to_string(xdg_config.join("hypr-computer/channel"))
            .unwrap()
            .trim(),
        "edge"
    );
    let link = lab.home().join(".local/bin/hypr-computer");
    let v1 = run_version_cmd(&lab, &link, &xdg_config);
    v1.assert_ok("version on edge 1");
    assert_eq!(v1.stdout.trim(), "1.6.0-edge.e59af91 (edge)");

    // 2. Newer edge build: plain --update follows persisted `edge` channel.
    let edge2 = server.publish(
        &lab,
        "edge",
        &[],
        "edge2",
        Some("1.6.0-edge.abcdef0"),
        false,
    );
    let upd = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update"],
    );
    upd.assert_ok("update on persisted edge channel");
    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(edge2.join("hypr-computer-daemon")).unwrap()
    );
    assert_eq!(
        fs::read_to_string(lab.lib().join("build-version"))
            .unwrap()
            .trim(),
        "1.6.0-edge.abcdef0"
    );
    let v2 = run_version_cmd(&lab, &link, &xdg_config);
    v2.assert_ok("version on edge 2");
    assert_eq!(v2.stdout.trim(), "1.6.0-edge.abcdef0 (edge)");

    // 3. Switch back to stable: clears stale build-version and persists `stable`.
    let sw = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update", "--channel=stable"],
    );
    sw.assert_ok("switch edge -> stable");
    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(stable.join("hypr-computer-daemon")).unwrap()
    );
    assert!(
        !lab.lib().join("build-version").exists(),
        "switching edge -> stable must remove stale $LIB/build-version"
    );
    assert_eq!(
        fs::read_to_string(xdg_config.join("hypr-computer/channel"))
            .unwrap()
            .trim(),
        "stable"
    );
    let v3 = run_version_cmd(&lab, &link, &xdg_config);
    v3.assert_ok("version after switching back to stable");
    assert_eq!(v3.stdout.trim(), workspace_version());

    // 4. Uninstall removes the saved channel file cleanly.
    let un = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--uninstall", "--yes"],
    );
    un.assert_ok("uninstall after channel install");
    assert!(
        !xdg_config.join("hypr-computer/channel").exists(),
        "--uninstall must remove saved channel file"
    );
}

#[test]
fn install_sh_rejects_invalid_channel_and_conflicting_flags() {
    let lab = Lab::for_installer();
    let server = FakeReleasesServer::start();
    let xdg_config = lab.env.path("xdg-config");
    let script = repo().join("install.sh");

    let cases: &[&[&str]] = &[
        &["--yes", "--channel=nightly"],
        &["--yes", "--channel="],
        &["--yes", "--channel"],
        &["--yes", "--channel=rc", "--ref=v1.6.0"],
        &["--yes", "--pre", "--ref=v1.6.0"],
        &["--yes", "--channel=edge", "--pre"],
        &["--uninstall", "--yes", "--channel=rc"],
        &["--uninstall", "--yes", "--pre"],
    ];
    for args in cases {
        let ran = run_install_http(&lab, &server, &script, &xdg_config, args);
        assert_eq!(
            ran.code,
            Some(2),
            "install.sh {args:?} should exit 2\n{}",
            ran.said()
        );
    }
    assert!(
        !xdg_config.join("hypr-computer/channel").exists(),
        "rejected invocations must not write channel file"
    );
}

#[test]
fn install_sh_failed_update_rolls_back_channel_file_and_build_version() {
    let lab = Lab::for_installer();
    let server = FakeReleasesServer::start();
    let xdg_config = lab.env.path("xdg-config");

    // Case A: fresh stable install (no channel file), then failed update to broken edge.
    let stable = server.publish(&lab, "v1.6.0", &[], "stable_ok", None, true);
    server.publish(
        &lab,
        "edge",
        &["hypr-computer-daemon"],
        "edge_broken",
        Some("1.6.0-edge.deadbee"),
        false,
    );

    run_install_http(
        &lab,
        &server,
        &repo().join("install.sh"),
        &xdg_config,
        &["--yes", "--no-system", "--clients=none"],
    )
    .assert_ok("initial stable install");

    let failed1 = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update", "--channel=edge"],
    );
    assert!(
        !failed1.success(),
        "broken edge update must fail self-check\n{}",
        failed1.said()
    );
    assert!(
        !xdg_config.join("hypr-computer/channel").exists(),
        "failed update from absent channel file must roll back channel file"
    );
    assert!(
        !lab.lib().join("build-version").exists(),
        "failed edge update must roll back build-version"
    );
    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(stable.join("hypr-computer-daemon")).unwrap(),
        "previous stable binary must be restored"
    );

    // Case B: working edge install, then failed update to broken stable.
    let edge_ok = server.publish(
        &lab,
        "edge",
        &[],
        "edge_ok",
        Some("1.6.0-edge.1111111"),
        false,
    );
    run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update", "--channel=edge"],
    )
    .assert_ok("upgrade to working edge");

    server.publish(
        &lab,
        "v1.6.1",
        &["hypr-computer-daemon"],
        "stable_broken",
        None,
        true,
    );
    let failed2 = run_install_http(
        &lab,
        &server,
        &lab.lib().join("install.sh"),
        &xdg_config,
        &["--update", "--channel=stable"],
    );
    assert!(
        !failed2.success(),
        "broken stable update must fail self-check\n{}",
        failed2.said()
    );
    assert_eq!(
        fs::read_to_string(xdg_config.join("hypr-computer/channel"))
            .unwrap()
            .trim(),
        "edge",
        "failed channel switch must restore previous channel file"
    );
    assert_eq!(
        fs::read_to_string(lab.lib().join("build-version"))
            .unwrap()
            .trim(),
        "1.6.0-edge.1111111",
        "failed edge -> stable switch must restore previous build-version"
    );
    assert_eq!(
        fs::read(lab.lib().join("hypr-computer-daemon")).unwrap(),
        fs::read(edge_ok.join("hypr-computer-daemon")).unwrap(),
        "previous edge binary must be restored"
    );
}

// ---------------------------------------------------------------------------
// 3. CLI `hypr-computer update` & `hypr-computer version`
// ---------------------------------------------------------------------------

fn stub_install_lib(lab: &Lab) -> (PathBuf, PathBuf) {
    let dir = lab.binaries("cli-lib", &[], &[]);
    let record = lab.env.path("cli-install-args");
    fs::write(
        dir.join("install.sh"),
        format!("printf '%s\\n' \"$@\" > '{}'\nexit 0\n", record.display()),
    )
    .unwrap();
    (dir, record)
}

fn read_recorded(record: &Path) -> Vec<String> {
    fs::read_to_string(record)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn cli_update_validates_and_forwards_channel_flags() {
    let lab = Lab::new();
    let (dir, record) = stub_install_lib(&lab);
    let cli = dir.join("hypr-computer");

    let valid_cases: &[(&[&str], &[&str])] = &[
        (
            &["update", "--channel=edge", "--restart"],
            &["--update", "--channel=edge", "--restart"],
        ),
        (
            &["update", "--channel", "rc", "--dry-run"],
            &["--update", "--channel=rc", "--dry-run"],
        ),
        (
            &["update", "--pre", "--yes"],
            &["--update", "--channel=rc", "--yes"],
        ),
        (
            &["update", "--channel=stable"],
            &["--update", "--channel=stable"],
        ),
    ];
    for (args, expected) in valid_cases {
        let _ = fs::remove_file(&record);
        let mut cmd = lab.command(&cli);
        cmd.args(*args);
        let ran = lab.run(cmd, Duration::from_secs(10));
        ran.assert_ok(&format!("hypr-computer {args:?}"));
        assert_eq!(
            read_recorded(&record),
            *expected,
            "forwarded args mismatch for {args:?}"
        );
    }

    let invalid_cases: &[&[&str]] = &[
        &["update", "--channel=nightly"],
        &["update", "--channel", "beta"],
        &["update", "--channel"],
        &["update", "--channel=rc", "--ref=v1.6.0"],
        &["update", "--pre", "--ref=v1.6.0"],
        &["update", "--pre", "--channel=edge"],
    ];
    for args in invalid_cases {
        let _ = fs::remove_file(&record);
        let mut cmd = lab.command(&cli);
        cmd.args(*args);
        let ran = lab.run(cmd, Duration::from_secs(10));
        assert_eq!(
            ran.code,
            Some(2),
            "hypr-computer {args:?} should exit 2\n{}",
            ran.said()
        );
        assert!(
            !record.exists(),
            "invalid update args {args:?} must not invoke install.sh"
        );
    }
}

#[test]
fn cli_version_displays_stable_rc_and_edge_builds() {
    let lab = Lab::new();
    let dir = lab.binaries("ver-lib", &[], &[]);
    let bin = lab.home().join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let link = bin.join("hypr-computer");
    std::os::unix::fs::symlink(dir.join("hypr-computer"), &link).unwrap();
    let xdg_config = lab.env.path("ver-xdg-config");

    // 1. Default stable (no build-version, no channel file).
    let ran = run_version_cmd(&lab, &link, &xdg_config);
    ran.assert_ok("version default stable");
    assert_eq!(ran.stdout.trim(), workspace_version());

    // 2. Saved channel = stable -> unchanged output.
    fs::create_dir_all(xdg_config.join("hypr-computer")).unwrap();
    fs::write(xdg_config.join("hypr-computer/channel"), "stable\n").unwrap();
    let ran = run_version_cmd(&lab, &link, &xdg_config);
    ran.assert_ok("version explicit stable");
    assert_eq!(ran.stdout.trim(), workspace_version());

    // 3. Saved channel = rc -> appends (rc).
    fs::write(xdg_config.join("hypr-computer/channel"), "rc\n").unwrap();
    let ran = run_version_cmd(&lab, &link, &xdg_config);
    ran.assert_ok("version rc channel");
    assert_eq!(ran.stdout.trim(), format!("{} (rc)", workspace_version()));

    // 4. Sibling build-version with rc tag.
    fs::write(dir.join("build-version"), "1.7.0-rc.1\n").unwrap();
    let ran = run_version_cmd(&lab, &link, &xdg_config);
    ran.assert_ok("version rc build-version");
    assert_eq!(ran.stdout.trim(), "1.7.0-rc.1 (rc)");

    // 5. Sibling build-version with edge tag (invoked via symlink on PATH).
    fs::write(xdg_config.join("hypr-computer/channel"), "edge\n").unwrap();
    fs::write(dir.join("build-version"), "1.6.0-edge.e59af91\n").unwrap();
    let ran = run_version_cmd(&lab, &link, &xdg_config);
    ran.assert_ok("version edge build-version");
    assert_eq!(ran.stdout.trim(), "1.6.0-edge.e59af91 (edge)");
}

#[test]
fn cli_help_documents_channels() {
    let lab = Lab::new();
    let mut cmd = lab.command(&support::bin("hypr-computer"));
    cmd.arg("--help");
    let ran = lab.run(cmd, Duration::from_secs(10));
    ran.assert_ok("hypr-computer --help");
    assert!(
        ran.stdout.contains("--channel") && ran.stdout.contains("--pre"),
        "help text should document --channel and --pre\n{}",
        ran.said()
    );
}

// ---------------------------------------------------------------------------
// 4. scripts/release.sh (syntax, args, rc, promote) & binaries.yml
// ---------------------------------------------------------------------------

const ARCHES: [(&str, u8); 2] = [("x86_64", 62), ("aarch64", 183)];
const GREEN: &str = "completed\tsuccess";

fn tiny_elf(machine: u8, tag: &str) -> Vec<u8> {
    let mut b = vec![0u8; 64];
    b[..4].copy_from_slice(b"\x7fELF");
    b[4] = 2;
    b[5] = 1;
    b[6] = 1;
    b[16] = 2;
    b[18] = machine;
    b.extend_from_slice(tag.as_bytes());
    b
}

struct StubGh {
    dir: tempfile::TempDir,
}

impl StubGh {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        for sub in ["bin", "artifacts", "uploaded", "runs/rust", "runs/ci"] {
            fs::create_dir_all(dir.path().join(sub)).unwrap();
        }
        let script = format!(
            r#"#!/usr/bin/env bash
d='{d}'
printf '%s\n' "$*" >> "$d/calls"
case "$1 $2" in
  "run list")
    wf=""; sha=""; limit=20; shift 2
    while [ $# -gt 0 ]; do
      case "$1" in
        --workflow) wf=$2; shift ;;
        --commit) sha=$2; shift ;;
        --limit) limit=$2; shift ;;
      esac
      shift
    done
    if [ "$wf" = binaries ]; then echo 4242; exit 0; fi
    head -n "$limit" "$d/runs/$wf/$sha" 2>/dev/null || true
    exit 0 ;;
  "run watch") exit 0 ;;
  "run download")
    shift 2; out=.
    while [ $# -gt 0 ]; do
      case "$1" in
        -D|--dir) out=$2; shift ;;
        --dir=*) out=${{1#*=}} ;;
      esac
      shift
    done
    mkdir -p "$out"
    cp -pr "$d/artifacts/." "$out/"
    exit 0 ;;
  "release create"|"release upload")
    for a in "$@"; do f=${{a%%#*}}; [ -f "$f" ] && cp "$f" "$d/uploaded/"; done
    echo "https://github.com/example/hypr-computer/releases/tag/$3"
    exit 0 ;;
  "release view")
    echo "https://github.com/example/hypr-computer/releases/tag/$3"
    exit 0 ;;
esac
exit 1
"#,
            d = dir.path().display()
        );
        let gh = dir.path().join("bin/gh");
        fs::write(&gh, script).unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();

        for (arch, machine) in ARCHES {
            let art = dir
                .path()
                .join("artifacts")
                .join(format!("hypr-computer-linux-{arch}"));
            fs::create_dir_all(&art).unwrap();
            for bin in BINARIES {
                fs::write(art.join(bin), tiny_elf(machine, &format!("{arch}/{bin}"))).unwrap();
                fs::set_permissions(art.join(bin), fs::Permissions::from_mode(0o644)).unwrap();
            }
        }
        Self { dir }
    }

    fn set_green(&self, sha: &str) {
        for wf in ["rust", "ci"] {
            fs::write(
                self.dir.path().join("runs").join(wf).join(sha),
                format!("{GREEN}\n"),
            )
            .unwrap();
        }
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.dir.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        cmd.env("PATH", path)
            .env_remove("HC_LIVE_REPO")
            .env_remove("GH_TOKEN")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t");
        cmd
    }
}

fn git_cmd(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn copy_tree(from: &Path, to: &Path) {
    if from.is_dir() {
        fs::create_dir_all(to).unwrap();
        for e in fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            copy_tree(&e.path(), &to.join(e.file_name()));
        }
    } else {
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(from, to).unwrap();
    }
}

struct ReleaseRepo {
    dir: tempfile::TempDir,
}

impl ReleaseRepo {
    fn new(version: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        fs::create_dir_all(work.join("rust")).unwrap();
        git_cmd(dir.path(), &["init", "-q", "--bare", "origin.git"]);
        git_cmd(&work, &["init", "-q", "-b", "main"]);
        for p in ["scripts", "tests/release", ".claude-plugin", "install.sh"] {
            copy_tree(&repo().join(p), &work.join(p));
        }
        let plugin = work.join(".claude-plugin/plugin.json");
        let mut v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&plugin).unwrap()).unwrap();
        v["version"] = version.into();
        fs::write(&plugin, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        fs::write(
            work.join("rust/Cargo.toml"),
            format!("[workspace.package]\nversion = \"{version}\"\n"),
        )
        .unwrap();
        fs::write(
            work.join("rust/Cargo.lock"),
            format!("[[package]]\nname = \"cli\"\nversion = \"{version}\"\n"),
        )
        .unwrap();
        git_cmd(&work, &["add", "-A"]);
        git_cmd(
            &work,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "base",
            ],
        );
        let origin = dir.path().join("origin.git");
        git_cmd(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git_cmd(&work, &["push", "-q", "-u", "origin", "main"]);
        Self { dir }
    }

    fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn head(&self) -> String {
        git_cmd(&self.work(), &["rev-parse", "HEAD"])
    }

    fn origin_tags(&self) -> Vec<String> {
        git_cmd(&self.dir.path().join("origin.git"), &["tag", "--list"])
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect()
    }

    fn show(&self, rev: &str) -> String {
        git_cmd(&self.dir.path().join("origin.git"), &["show", rev])
    }

    fn run_release(&self, gh: &StubGh, args: &[&str], answer: &str) -> Output {
        let mut child = gh
            .command("bash")
            .arg("scripts/release.sh")
            .args(args)
            .current_dir(self.work())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(answer.as_bytes());
        child.wait_with_output().unwrap()
    }
}

fn fmt_output(out: &Output) -> String {
    format!(
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn scripts_pass_bash_syntax_check() {
    for rel in ["install.sh", "scripts/release.sh"] {
        let out = Command::new("bash")
            .arg("-n")
            .arg(repo().join(rel))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "bash -n {rel} failed:\n{}",
            fmt_output(&out)
        );
    }
}

#[test]
fn release_sh_rejects_bad_arguments() {
    let r = ReleaseRepo::new("1.6.0");
    let gh = StubGh::new();
    for args in [
        &[][..],
        &["bogus"][..],
        &["rc", "bogus"][..],
        &["rc", "minor", "extra"][..],
        &["patch", "extra"][..],
        &["promote", "extra"][..],
    ] {
        let out = r.run_release(&gh, args, "y\n");
        assert!(
            !out.status.success(),
            "release.sh {args:?} should fail\n{}",
            fmt_output(&out)
        );
    }
}

#[test]
fn release_sh_rc_requires_green_gates_creates_prerelease_never_latest_and_bumps_rc() {
    // 1. Refused without green rust & ci gates.
    let r = ReleaseRepo::new("1.6.0");
    let gh = StubGh::new();
    let refused = r.run_release(&gh, &["rc"], "y\n");
    assert!(
        !refused.status.success(),
        "rc without green gates must fail\n{}",
        fmt_output(&refused)
    );
    assert!(r.origin_tags().is_empty());

    // 2. With green gates on 1.6.0, `release.sh rc` defaults to minor -> 1.7.0-rc.1.
    gh.set_green(&r.head());
    let rc1 = r.run_release(&gh, &["rc"], "y\n");
    assert!(rc1.status.success(), "rc 1 failed:\n{}", fmt_output(&rc1));
    assert!(r.origin_tags().iter().any(|t| t == "v1.7.0-rc.1"));

    let plugin: serde_json::Value =
        serde_json::from_str(&r.show("v1.7.0-rc.1:.claude-plugin/plugin.json")).unwrap();
    assert_eq!(plugin["version"], "1.7.0-rc.1");
    assert!(
        r.show("v1.7.0-rc.1:rust/Cargo.toml")
            .contains("version = \"1.7.0-rc.1\"")
    );
    assert!(
        r.show("v1.7.0-rc.1:rust/Cargo.lock")
            .contains("version = \"1.7.0-rc.1\"")
    );

    let create_rc1 = gh
        .calls()
        .into_iter()
        .find(|c| c.starts_with("release create v1.7.0-rc.1 "))
        .expect("gh release create v1.7.0-rc.1 was called");
    assert!(
        create_rc1.contains("--prerelease") && create_rc1.contains("--latest=false"),
        "rc release must pass --prerelease --latest=false: {create_rc1}"
    );
    assert!(
        !create_rc1.split_whitespace().any(|w| w == "--latest"),
        "rc release must never mark Latest: {create_rc1}"
    );

    // 3. On 1.7.0-rc.1 with green gates on HEAD, `release.sh rc` bumps to 1.7.0-rc.2.
    gh.set_green(&r.head());
    let rc2 = r.run_release(&gh, &["rc"], "y\n");
    assert!(rc2.status.success(), "rc 2 failed:\n{}", fmt_output(&rc2));
    assert!(r.origin_tags().iter().any(|t| t == "v1.7.0-rc.2"));
    let create_rc2 = gh
        .calls()
        .into_iter()
        .find(|c| c.starts_with("release create v1.7.0-rc.2 "))
        .expect("gh release create v1.7.0-rc.2 was called");
    assert!(create_rc2.contains("--prerelease") && create_rc2.contains("--latest=false"));

    // 4. Explicit `rc patch` and `rc major` from a stable version.
    for (bump, expected_tag) in [("patch", "v1.6.1-rc.1"), ("major", "v2.0.0-rc.1")] {
        let r2 = ReleaseRepo::new("1.6.0");
        let gh2 = StubGh::new();
        gh2.set_green(&r2.head());
        let out = r2.run_release(&gh2, &["rc", bump], "y\n");
        assert!(
            out.status.success(),
            "rc {bump} failed:\n{}",
            fmt_output(&out)
        );
        assert!(
            r2.origin_tags().iter().any(|t| t == expected_tag),
            "expected tag {expected_tag}, got {:?}",
            r2.origin_tags()
        );
    }
}

#[test]
fn release_sh_promote_transitions_rc_to_stable_latest_and_ignores_edge_tag() {
    // 1. Promoting a stable version fails cleanly.
    let stable_repo = ReleaseRepo::new("1.6.0");
    let stable_gh = StubGh::new();
    stable_gh.set_green(&stable_repo.head());
    let bad = stable_repo.run_release(&stable_gh, &["promote"], "y\n");
    assert!(
        !bad.status.success(),
        "promote on stable must fail\n{}",
        fmt_output(&bad)
    );

    // 2. Cut v1.7.0-rc.1 on green base commit A, tag `edge` on HEAD, then promote
    // directly from the version-bump-only RC commit B without re-running rust/ci.
    let r = ReleaseRepo::new("1.6.0");
    let gh = StubGh::new();
    let base_sha = r.head();
    git_cmd(&r.work(), &["tag", "-a", "v1.6.0", "-m", "v1.6.0"]);
    git_cmd(&r.work(), &["push", "-q", "origin", "v1.6.0"]);
    gh.set_green(&base_sha);

    let rc1 = r.run_release(&gh, &["rc"], "y\n");
    assert!(rc1.status.success(), "rc 1 failed:\n{}", fmt_output(&rc1));

    // Place a rolling `edge` tag on HEAD to verify release.sh never picks `edge` as `--notes-start-tag`.
    git_cmd(&r.work(), &["tag", "-f", "edge", "HEAD"]);
    git_cmd(&r.work(), &["push", "-qf", "origin", "refs/tags/edge"]);

    let prom = r.run_release(&gh, &["promote"], "y\n");
    assert!(
        prom.status.success(),
        "promote failed:\n{}",
        fmt_output(&prom)
    );
    assert!(r.origin_tags().iter().any(|t| t == "v1.7.0"));

    let plugin: serde_json::Value =
        serde_json::from_str(&r.show("v1.7.0:.claude-plugin/plugin.json")).unwrap();
    assert_eq!(plugin["version"], "1.7.0");
    assert!(
        r.show("v1.7.0:rust/Cargo.toml")
            .contains("version = \"1.7.0\"")
    );
    assert!(
        r.show("v1.7.0:rust/Cargo.lock")
            .contains("version = \"1.7.0\"")
    );

    let create_stable = gh
        .calls()
        .into_iter()
        .find(|c| c.starts_with("release create v1.7.0 "))
        .expect("gh release create v1.7.0 was called");
    assert!(
        create_stable.split_whitespace().any(|w| w == "--latest"),
        "promoted release must mark --latest: {create_stable}"
    );
    assert!(
        !create_stable.contains("--prerelease"),
        "promoted release must not be a prerelease: {create_stable}"
    );
    assert!(
        !create_stable.contains("--notes-start-tag edge"),
        "release notes start tag must not be `edge`: {create_stable}"
    );
    assert!(
        create_stable.contains("--notes-start-tag v1.6.0"),
        "promoted stable release notes should start from previous stable v1.6.0: {create_stable}"
    );

    // 3. Matching bump kind (`minor` on 1.7.0-rc.2) also promotes to 1.7.0.
    let r3 = ReleaseRepo::new("1.7.0-rc.2");
    let gh3 = StubGh::new();
    gh3.set_green(&r3.head());
    let prom_minor = r3.run_release(&gh3, &["minor"], "y\n");
    assert!(
        prom_minor.status.success(),
        "minor on 1.7.0-rc.2 should promote to 1.7.0:\n{}",
        fmt_output(&prom_minor)
    );
    assert!(r3.origin_tags().iter().any(|t| t == "v1.7.0"));
}

#[test]
fn binaries_workflow_defines_rolling_edge_publish_job() {
    let wf = fs::read_to_string(repo().join(".github/workflows/binaries.yml")).unwrap();
    for needle in [
        "publish-edge:",
        "github.event_name == 'push' && github.ref == 'refs/heads/main'",
        "contents: write",
        "build-version",
        "hypr-computer-linux-x86_64.tar.gz",
        "hypr-computer-linux-aarch64.tar.gz",
        "--prerelease",
        "--latest=false",
    ] {
        assert!(
            wf.contains(needle),
            ".github/workflows/binaries.yml must contain `{needle}`"
        );
    }
}
