//! End-to-end black-box specs for validated D-Bus, GTK4, and accessibility reliability fixes:
//! 1. `press_control(name=...)` persists scanned control IDs on disambiguation/no-match errors
//!    so an immediate follow-up `press_control(id=...)` works without re-calling `controls`.
//! 2. `press_control(id=...)` inside `batch` re-checks live enabled/sensitive state when the
//!    cached snapshot says disabled (e.g. a Save/Submit button enabled by filling a field in
//!    an earlier step), while genuinely disabled controls are still refused.
//! 3. Isolated per-screen D-Bus mirrors only a strict allowlist of safe local data services
//!    (`dconf`, `evolution-data-server` Sources/Calendar/AddressBook with `SystemdService=`
//!    stripped), keeps `org.freedesktop.secrets`/`keyring`/`UserPrompter0`/`gvfs` blocked,
//!    and scopes `portal-config` `XDG_CONFIG_HOME` to `xdg-desktop-portal` rather than the
//!    whole session bus.
//! 4. Isolated screens disable GTK4/GTK3 toolkit animations via `<screen>/gtk-config` prepended
//!    to `XDG_CONFIG_DIRS` (without clobbering `XDG_CONFIG_HOME`).
//! 5. Native AT-SPI `controls` and `read_screen` scope to the topmost active showing in-window
//!    `ROLE_DIALOG` / `ROLE_ALERT` (e.g. GTK4/libadwaita `AdwDialog`), filtering occluded
//!    background widgets just like web `aria-modal` dialogs.
#![forbid(unsafe_code)]

#[path = "../spec26/mod.rs"]
mod spec26;

use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use spec26::Agent;
use spec26::web::Page;

fn has_program(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|d| d.join(name).is_file())
}

fn has_dbus_daemon() -> bool {
    Command::new("dbus-daemon")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn has_pygobject_gtk4() -> bool {
    Command::new("python3")
        .args([
            "-c",
            "import gi; gi.require_version('Gtk', '4.0'); from gi.repository import Gtk",
        ])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn find_control_id(listed: &str, needle: &str) -> Option<u32> {
    listed
        .lines()
        .find(|line| line.contains(needle))
        .and_then(|line| line.split_whitespace().next())
        .and_then(|tok| tok.parse::<u32>().ok())
}

fn parse_ids_in_error(msg: &str) -> Vec<u32> {
    let mut ids = Vec::new();
    for tok in msg.split(|c: char| !(c.is_ascii_digit() || c == '#')) {
        if let Some(rest) = tok.strip_prefix('#')
            && let Ok(id) = rest.parse::<u32>()
        {
            ids.push(id);
        }
    }
    ids
}

fn write_executable(path: &Path, content: &str) -> PathBuf {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}

// ---------------------------------------------------------------------------
// 1. press_control(name=...) persists IDs on disambiguation & miss errors
// ---------------------------------------------------------------------------

#[test]
fn press_control_name_disambiguation_persists_control_ids() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }

    a.web.page(
        "/dup-names",
        Page::html(
            r#"<!doctype html>
<html><head><title>Duplicate Names</title></head>
<body style="font-family:sans-serif;padding:24px;background:#fff;color:#111">
  <p id="status">IDLE</p>
  <button id="first" onclick="document.getElementById('status').textContent='FIRST_CLICKED'">Apply</button>
  <button id="second" onclick="document.getElementById('status').textContent='SECOND_CLICKED'">Apply</button>
  <button id="other" onclick="document.getElementById('status').textContent='OTHER_CLICKED'">Reset</button>
</body></html>"#,
        ),
    );

    // Navigate directly without calling `controls` first so the cache starts empty.
    a.shim.open(&a.web.url("/dup-names"));

    // Call press_control(name="Apply"): must fail with multi-match listing `#id1, #id2`.
    let multi = a.shim.call("press_control", json!({"name": "Apply"}));
    assert!(
        multi.is_error(),
        "expected multi-match error for duplicate 'Apply': {}",
        multi.raw
    );
    let ids = parse_ids_in_error(&multi.text());
    assert!(
        ids.len() >= 2,
        "expected at least 2 control IDs in disambiguation error, got: {}",
        multi.text()
    );

    // Immediately call press_control(id=ids[1]) WITHOUT calling `controls` first.
    let second_id = ids[1];
    let pressed = a.shim.call("press_control", json!({"id": second_id}));
    assert!(
        !pressed.is_error(),
        "follow-up press_control(id={second_id}) failed after multi-match error (cache not persisted): {}",
        pressed.raw
    );
    let read = a.shim.ok("read_screen", json!({})).text();
    assert!(
        read.contains("SECOND_CLICKED"),
        "expected second Apply button click to take effect, got:\n{read}"
    );
}

// ---------------------------------------------------------------------------
// 2. batch re-checks live enabled state for dynamically enabled buttons
// ---------------------------------------------------------------------------

#[test]
fn batch_rechecks_live_enabled_state_for_dynamically_enabled_button() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }

    a.web.page(
        "/dynamic-save",
        Page::html(
            r#"<!doctype html>
<html><head><title>Dynamic Save</title></head>
<body style="font-family:sans-serif;padding:24px;background:#fff;color:#111">
  <p id="status">UNSAVED</p>
  <label for="title">Event Title</label>
  <input id="title" type="text" value="" oninput="document.getElementById('save').disabled = this.value.trim().length === 0" />
  <button id="save" disabled onclick="document.getElementById('status').textContent='SAVED:' + document.getElementById('title').value">Save Event</button>
  <button id="locked" disabled onclick="document.getElementById('status').textContent='LOCKED_CLICKED'">Always Disabled</button>
</body></html>"#,
        ),
    );

    a.shim.open(&a.web.url("/dynamic-save"));

    // Snapshot controls while Save Event is still [disabled].
    let listed = a.shim.ok("controls", json!({})).text();
    let title_id = find_control_id(&listed, "Event Title")
        .unwrap_or_else(|| panic!("missing Event Title in:\n{listed}"));
    let save_id = find_control_id(&listed, "Save Event")
        .unwrap_or_else(|| panic!("missing Save Event in:\n{listed}"));
    let locked_id = find_control_id(&listed, "Always Disabled")
        .unwrap_or_else(|| panic!("missing Always Disabled in:\n{listed}"));
    assert!(
        listed
            .lines()
            .any(|l| l.contains("Save Event") && l.contains("disabled")),
        "expected Save Event to start [disabled]:\n{listed}"
    );

    // Truly disabled button must still be refused.
    let still_disabled = a.shim.call("press_control", json!({"id": locked_id}));
    assert!(
        still_disabled.is_error() && still_disabled.text().contains("disabled"),
        "truly disabled button should still fail with disabled error: {}",
        still_disabled.raw
    );

    // In one batch: fill Event Title (enables Save Event), then press Save Event by cached ID.
    let batched = a.shim.call(
        "batch",
        json!({
            "screenshot": false,
            "steps": [
                {"action": "press_control", "id": title_id, "text": "Republic Day"},
                {"action": "press_control", "id": save_id}
            ]
        }),
    );
    assert!(
        !batched.is_error(),
        "batch failed on dynamically enabled Save Event button: {}",
        batched.raw
    );

    let after = a.shim.ok("read_screen", json!({})).text();
    assert!(
        after.contains("SAVED:Republic Day"),
        "expected dynamically enabled Save Event click to save event, got:\n{after}"
    );
}

// ---------------------------------------------------------------------------
// 3 & 4. Isolated D-Bus allowlist (EDS/dconf, no secrets/gvfs) + GTK config
// ---------------------------------------------------------------------------

#[test]
fn isolated_bus_allows_safe_data_services_and_disables_gtk_animations() {
    if !has_dbus_daemon() {
        eprintln!("SKIPPED: dbus-daemon isn't installed");
        return;
    }
    if !has_program("foot") {
        eprintln!("SKIPPED: foot isn't installed");
        return;
    }

    let mut a = Agent::start();
    let env_dump = a.env.path("app-env.txt");
    let wrapper = write_executable(
        &a.env.path("dump-env-and-run.sh"),
        &format!(
            "#!/bin/sh\nenv > '{}'\nexec foot sh -c 'sleep 1000'\n",
            env_dump.display(),
        ),
    );

    let launched = a
        .shim
        .call("launch_app", json!({"app": wrapper.to_string_lossy()}));
    assert!(!launched.is_error(), "{}", launched.raw);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut dumped = String::new();
    while Instant::now() < deadline {
        if let Ok(s) = fs::read_to_string(&env_dump)
            && s.contains("XDG_RUNTIME_DIR=")
        {
            dumped = s;
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let vars: HashMap<String, String> = dumped
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    let runtime_str = vars
        .get("XDG_RUNTIME_DIR")
        .expect("app env missing XDG_RUNTIME_DIR");
    let runtime = Path::new(runtime_str);
    let screen_dir = runtime.parent().unwrap();
    let services_dir = screen_dir.join("dbus-services");

    // 1. Verify GTK animations config file exists and XDG_CONFIG_DIRS starts with it.
    let gtk4_ini = screen_dir.join("gtk-config/gtk-4.0/settings.ini");
    assert!(
        gtk4_ini.is_file(),
        "missing isolated GTK4 settings.ini at {}",
        gtk4_ini.display()
    );
    let gtk4_cfg = fs::read_to_string(&gtk4_ini).unwrap();
    assert!(
        gtk4_cfg.contains("gtk-enable-animations=0")
            || gtk4_cfg.contains("gtk-enable-animations=false"),
        "expected gtk-enable-animations disabled in {}:\n{gtk4_cfg}",
        gtk4_ini.display()
    );

    let gtk_cfg_dir = screen_dir.join("gtk-config").display().to_string();
    let xdg_dirs = vars.get("XDG_CONFIG_DIRS").cloned().unwrap_or_default();
    assert!(
        xdg_dirs.split(':').next() == Some(gtk_cfg_dir.as_str()),
        "XDG_CONFIG_DIRS must prepend {gtk_cfg_dir}, got: {xdg_dirs:?}"
    );
    assert_ne!(
        vars.get("XDG_CONFIG_HOME").map(String::as_str),
        Some(screen_dir.join("portal-config").to_string_lossy().as_ref()),
        "app XDG_CONFIG_HOME must not be clobbered by portal-config"
    );

    // 2. Verify strict D-Bus allowlist in dbus-services/.
    let service_files: Vec<String> = fs::read_dir(&services_dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    for forbidden in [
        "org.freedesktop.secrets.service",
        "org.gnome.keyring.service",
        "org.gnome.keyring.SystemPrompter.service",
        "org.gnome.keyring.PrivatePrompter.service",
        "org.freedesktop.impl.portal.Secret.service",
        "org.gnome.evolution.dataserver.UserPrompter0.service",
        "org.gtk.vfs.Daemon.service",
        "org.freedesktop.systemd1.service",
    ] {
        assert!(
            !service_files.iter().any(|f| f == forbidden),
            "forbidden service {forbidden} leaked into isolated dbus-services: {service_files:?}"
        );
    }

    for allowlisted in [
        "ca.desrt.dconf.service",
        "org.gnome.evolution.dataserver.Sources5.service",
        "org.gnome.evolution.dataserver.Calendar8.service",
        "org.gnome.evolution.dataserver.AddressBook10.service",
    ] {
        let host_path = Path::new("/usr/share/dbus-1/services").join(allowlisted);
        if host_path.is_file() {
            let mirrored = services_dir.join(allowlisted);
            assert!(
                mirrored.is_file(),
                "expected allowlisted host service {allowlisted} to be mirrored into {}",
                services_dir.display()
            );
            let contents = fs::read_to_string(&mirrored).unwrap();
            assert!(
                !contents.lines().any(|l| l.starts_with("SystemdService=")),
                "mirrored service {allowlisted} must strip SystemdService=:\n{contents}"
            );
        }
    }

    // 3. When gdbus & EDS Calendar8 are installed, verify live activation + secrets refusal + no gvfs mount.
    let bus_addr = format!("unix:path={}", runtime.join("bus").display());
    if has_program("gdbus") {
        let secrets = Command::new("gdbus")
            .args([
                "call",
                "--address",
                &bus_addr,
                "--dest",
                "org.freedesktop.secrets",
                "--object-path",
                "/org/freedesktop/secrets",
                "--method",
                "org.freedesktop.DBus.Peer.Ping",
            ])
            .output()
            .unwrap();
        assert!(
            !secrets.status.success(),
            "org.freedesktop.secrets must stay blocked on isolated screen bus"
        );

        if Path::new("/usr/share/dbus-1/services/org.gnome.evolution.dataserver.Calendar8.service")
            .is_file()
        {
            let cal = Command::new("gdbus")
                .args([
                    "call",
                    "--address",
                    &bus_addr,
                    "--dest",
                    "org.gnome.evolution.dataserver.Calendar8",
                    "--object-path",
                    "/org/gnome/evolution/dataserver/CalendarFactory",
                    "--method",
                    "org.gnome.evolution.dataserver.CalendarFactory.OpenCalendar",
                    "system-calendar",
                ])
                .output()
                .unwrap();
            assert!(
                cal.status.success(),
                "EDS Calendar8 OpenCalendar('system-calendar') failed on isolated screen bus:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&cal.stdout),
                String::from_utf8_lossy(&cal.stderr)
            );
            assert!(
                !runtime.join("gvfs").exists(),
                "gvfs FUSE mount must not be created inside isolated screen runtime dir"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 5. GTK4 in-window ROLE_DIALOG scoping + live AT-SPI disabled re-check
// ---------------------------------------------------------------------------

#[test]
fn gtk4_in_window_dialog_scoping_and_dynamic_enable_in_batch() {
    if !has_dbus_daemon() {
        eprintln!("SKIPPED: dbus-daemon isn't installed");
        return;
    }
    if !has_pygobject_gtk4() {
        eprintln!("SKIPPED: python3 PyGObject GTK4 isn't installed");
        return;
    }

    let mut a = Agent::start();
    let result_file = a.env.path("gtk4-dialog-result.txt");
    let anim_file = a.env.path("gtk4-anim-setting.txt");
    let script = write_executable(
        &a.env.path("gtk4_dialog_app.py"),
        &format!(
            r#"#!/usr/bin/env python3
import gi
gi.require_version("Gtk", "4.0")
from gi.repository import Gtk

class App(Gtk.Application):
    def __init__(self):
        super().__init__(application_id="org.hyprcomputer.test.dialog")

    def do_activate(self):
        settings = Gtk.Settings.get_default()
        with open({anim_path:?}, "w") as f:
            f.write(str(bool(settings.get_property("gtk-enable-animations"))))

        win = Gtk.ApplicationWindow(application=self, title="Main Window")
        win.set_default_size(640, 480)
        overlay = Gtk.Overlay()
        win.set_child(overlay)

        bg_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        bg_label = Gtk.Label(label="BACKGROUND_OCCLUDED_MARKER")
        bg_btn = Gtk.Button(label="Background Action")
        bg_box.append(bg_label)
        bg_box.append(bg_btn)
        overlay.set_child(bg_box)

        # In-window modal sheet using GTK_ACCESSIBLE_ROLE_DIALOG (just like libadwaita AdwDialog).
        dialog = Gtk.Box(
            orientation=Gtk.Orientation.VERTICAL,
            spacing=12,
            accessible_role=Gtk.AccessibleRole.DIALOG,
        )
        dialog.set_halign(Gtk.Align.CENTER)
        dialog.set_valign(Gtk.Align.CENTER)

        heading = Gtk.Label(label="Create Holiday")
        entry = Gtk.Entry()
        entry.update_property([Gtk.AccessibleProperty.LABEL], ["Holiday Title"])
        save_btn = Gtk.Button(label="Save Holiday")
        save_btn.set_sensitive(False)
        locked_btn = Gtk.Button(label="Locked Forever")
        locked_btn.set_sensitive(False)

        def on_changed(e):
            save_btn.set_sensitive(len(e.get_text().strip()) > 0)

        def on_save(_btn):
            with open({res_path:?}, "w") as f:
                f.write("SAVED:" + entry.get_text())
            dialog.set_visible(False)

        entry.connect("changed", on_changed)
        save_btn.connect("clicked", on_save)

        dialog.append(heading)
        dialog.append(entry)
        dialog.append(save_btn)
        dialog.append(locked_btn)
        overlay.add_overlay(dialog)
        win.present()

App().run([])
"#,
            anim_path = anim_file.display().to_string(),
            res_path = result_file.display().to_string(),
        ),
    );

    let launched = a
        .shim
        .call("launch_app", json!({"app": script.to_string_lossy()}));
    assert!(
        !launched.is_error(),
        "launch GTK4 test app failed: {}",
        launched.raw
    );

    // Verify GTK4 saw gtk-enable-animations == False inside the isolated screen.
    let anim_val = fs::read_to_string(&anim_file).unwrap_or_default();
    assert_eq!(
        anim_val.trim(),
        "False",
        "GTK4 gtk-enable-animations must be False inside isolated screen"
    );

    // Wait briefly for AT-SPI tree registration.
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut listed = String::new();
    while Instant::now() < deadline {
        let rep = a.shim.call("controls", json!({}));
        if !rep.is_error() && rep.text().contains("Save Holiday") {
            listed = rep.text();
            break;
        }
        thread::sleep(Duration::from_millis(150));
    }
    assert!(
        listed.contains("Save Holiday") && listed.contains("Holiday Title"),
        "expected dialog controls in controls():\n{listed}"
    );
    assert!(
        !listed.contains("Background Action"),
        "in-window ROLE_DIALOG must filter out occluded background controls:\n{listed}"
    );

    let read = a.shim.ok("read_screen", json!({})).text();
    assert!(
        read.contains("Create Holiday") && !read.contains("BACKGROUND_OCCLUDED_MARKER"),
        "read_screen should scope to active in-window ROLE_DIALOG:\n{read}"
    );

    let title_id = find_control_id(&listed, "Holiday Title").unwrap();
    let save_id = find_control_id(&listed, "Save Holiday").unwrap();
    let locked_id = find_control_id(&listed, "Locked Forever").unwrap();

    // Truly disabled native button stays refused.
    let locked_rep = a.shim.call("press_control", json!({"id": locked_id}));
    assert!(
        locked_rep.is_error() && locked_rep.text().contains("disabled"),
        "truly insensitive GTK4 button must stay refused: {}",
        locked_rep.raw
    );

    // Fill Holiday Title and immediately click Save Holiday in ONE batch (re-checking live AT-SPI state).
    let batched = a.shim.call(
        "batch",
        json!({
            "screenshot": false,
            "steps": [
                {"action": "press_control", "id": title_id, "text": "Republic Day"},
                {"action": "press_control", "id": save_id}
            ]
        }),
    );
    assert!(
        !batched.is_error(),
        "batch failed to click dynamically-enabled GTK4 Save Holiday button: {}",
        batched.raw
    );

    let saved = fs::read_to_string(&result_file).unwrap_or_default();
    assert_eq!(saved, "SAVED:Republic Day");

    // Once the in-window dialog is hidden, background controls & text reappear cleanly.
    let after_controls = a.shim.ok("controls", json!({})).text();
    assert!(
        after_controls.contains("Background Action"),
        "background controls did not reappear after dialog closed:\n{after_controls}"
    );
    let after_read = a.shim.ok("read_screen", json!({})).text();
    assert!(
        after_read.contains("BACKGROUND_OCCLUDED_MARKER"),
        "background text did not reappear after dialog closed:\n{after_read}"
    );
}
