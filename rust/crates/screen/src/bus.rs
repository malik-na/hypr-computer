//! Private per-screen D-Bus session bus (for the isolated FileChooser portal
//! and AT-SPI discovery) and private AT-SPI accessibility bus.
//!
//! Apps launched on the screen keep `DBUS_SESSION_BUS_ADDRESS` unset and get
//! `XDG_RUNTIME_DIR=<screen>/run`, so standard toolkits (Qt/libdbus, GTK/GDBus,
//! Chromium, AT-SPI) automatically connect to `<screen>/run/bus` without ever
//! reaching the user's real session bus.
//!
//! Neither bus loads `<standard_session_servicedirs/>`: only the exact service
//! files written into the screen's private directory (the FileChooser portal,
//! a narrow allowlist of safe local data daemons such as Evolution Data Server
//! and dconf, and `at-spi2-registryd`) can be activated, and every spawned
//! daemon joins the screen's process group so teardown kills them all cleanly.

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use rustix::process::Pid;
use tokio::process::Command;
use tracing::{debug, warn};
use zbus::interface;

use crate::launch::{USERS_SESSION, WAYLAND_VARS};
use crate::process::ScreenChild;

/// How long to wait for a private `dbus-daemon` socket to appear.
const BUS_WAIT: Duration = Duration::from_secs(2);
const BUS_POLL: Duration = Duration::from_millis(10);
/// Safe local app-data D-Bus services mirrored (with `SystemdService=`
/// stripped) into the screen's private session bus when installed on the host.
/// Password/secret managers (`org.freedesktop.secrets`, `org.gnome.keyring*`,
/// `UserPrompter0`) and FUSE-mounting daemons (`org.gtk.vfs.*`) are excluded.
const APP_DATA_SERVICES: &[&str] = &[
    "ca.desrt.dconf.service",
    "org.gnome.evolution.dataserver.Sources5.service",
    "org.gnome.evolution.dataserver.Calendar8.service",
    "org.gnome.evolution.dataserver.AddressBook10.service",
];
const HOST_DBUS_SERVICES_DIR: &str = "/usr/share/dbus-1/services";

/// What a screen's private buses hold while the screen is alive.
#[derive(Default)]
pub(crate) struct ScreenBus {
    /// Address of the screen's private AT-SPI bus (`unix:path=...`), if up.
    pub(crate) a11y_address: Option<String>,
    /// Cached client connection to the private AT-SPI bus (reconnectable on error).
    pub(crate) a11y_conn: tokio::sync::Mutex<Option<zbus::Connection>>,
    /// Keeps `org.a11y.Bus` and `org.a11y.Status` exported on the private
    /// session bus for the lifetime of the screen.
    _a11y_portal: Option<zbus::Connection>,
}

/// Serves `org.a11y.Bus` on the screen's private session bus, pointing apps
/// at the screen's private AT-SPI bus.
struct A11yBus {
    address: String,
}

#[interface(name = "org.a11y.Bus")]
impl A11yBus {
    fn get_address(&self) -> &str {
        &self.address
    }
}

/// Serves `org.a11y.Status` on the screen's private session bus so Qt, GTK,
/// and browsers publish their accessibility trees without touching the user's
/// desktop settings.
struct A11yStatus;

#[interface(name = "org.a11y.Status")]
impl A11yStatus {
    #[zbus(property)]
    fn is_enabled(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn screen_reader_enabled(&self) -> bool {
        true
    }
}

impl ScreenChild {
    /// Starts the screen's private session bus (FileChooser portal) and
    /// private AT-SPI accessibility bus once, if `dbus-daemon` is available.
    pub(crate) async fn ensure_bus(&self) -> &ScreenBus {
        self.bus
            .get_or_init(|| async { start_buses(&self.dir, &self.socket(), self.group).await })
            .await
    }
}

async fn start_buses(screen_dir: &Path, wayland_socket: &Path, group: Pid) -> ScreenBus {
    let Some(dbus_daemon) = find_program(&["dbus-daemon"], &["/usr/bin/dbus-daemon"]) else {
        debug!("dbus-daemon not found; skipping isolated screen bus");
        return ScreenBus::default();
    };

    let runtime = screen_dir.join("run");
    if let Err(e) = ensure_private_dir(&runtime) {
        warn!("can't create {}: {e}", runtime.display());
        return ScreenBus::default();
    }

    let session_sock = runtime.join("bus");
    let session_addr = format!("unix:path={}", session_sock.display());
    let portal_config = screen_dir.join("portal-config");
    let session_services = screen_dir.join("dbus-services");

    let portal_scoped_exec = match prepare_portal_services(&session_services, &portal_config) {
        Ok(scoped) => scoped,
        Err(e) => {
            warn!("can't prepare isolated portal services: {e}");
            false
        }
    };
    if let Err(e) = prepare_app_services(&session_services) {
        warn!("can't prepare isolated app data services: {e}");
    }

    let session_conf = screen_dir.join("dbus.conf");
    if let Err(e) = write_bus_config(&session_conf, &session_sock, &session_services) {
        warn!("can't write {}: {e}", session_conf.display());
        return ScreenBus::default();
    }

    let env = BusEnv {
        wayland_socket,
        runtime: &runtime,
        portal_config: (!portal_scoped_exec).then_some(portal_config.as_path()),
        bus_addr: &session_addr,
        a11y_addr: None,
        group,
    };
    if let Err(e) = spawn_bus(&dbus_daemon, &session_conf, &session_sock, &env).await {
        warn!("can't start isolated session bus: {e}");
        return ScreenBus::default();
    }

    let (a11y_address, a11y_portal) = start_a11y_bus(
        &dbus_daemon,
        screen_dir,
        wayland_socket,
        &runtime,
        &session_addr,
        group,
    )
    .await;

    ScreenBus {
        a11y_address,
        a11y_conn: tokio::sync::Mutex::new(None),
        _a11y_portal: a11y_portal,
    }
}

async fn start_a11y_bus(
    dbus_daemon: &Path,
    screen_dir: &Path,
    wayland_socket: &Path,
    runtime: &Path,
    session_addr: &str,
    group: Pid,
) -> (Option<String>, Option<zbus::Connection>) {
    let a11y_sock = runtime.join("a11y-bus");
    let a11y_addr = format!("unix:path={}", a11y_sock.display());
    let a11y_services = screen_dir.join("a11y-services");
    if let Err(e) = ensure_private_dir(&a11y_services) {
        warn!("can't create {}: {e}", a11y_services.display());
        return (None, None);
    }

    if let Some(registryd) = find_program(
        &[],
        &[
            "/usr/lib/at-spi2-registryd",
            "/usr/libexec/at-spi2-registryd",
            "/usr/lib/at-spi2-core/at-spi2-registryd",
        ],
    ) {
        let svc = format!(
            "[D-BUS Service]\nName=org.a11y.atspi.Registry\nExec={}\n",
            registryd.display()
        );
        let _ = fs::write(a11y_services.join("org.a11y.atspi.Registry.service"), svc);
    }

    let a11y_conf = screen_dir.join("a11y-dbus.conf");
    if let Err(e) = write_bus_config(&a11y_conf, &a11y_sock, &a11y_services) {
        warn!("can't write {}: {e}", a11y_conf.display());
        return (None, None);
    }

    let env = BusEnv {
        wayland_socket,
        runtime,
        portal_config: None,
        bus_addr: session_addr,
        a11y_addr: Some(&a11y_addr),
        group,
    };
    if let Err(e) = spawn_bus(dbus_daemon, &a11y_conf, &a11y_sock, &env).await {
        warn!("can't start isolated AT-SPI bus: {e}");
        return (None, None);
    }

    // Export org.a11y.Bus and org.a11y.Status on the private session bus so
    // toolkits discover `a11y_addr` and immediately enable accessibility.
    let conn = match zbus::connection::Builder::address(session_addr)
        .name("org.a11y.Bus")
        .serve_at(
            "/org/a11y/bus",
            A11yBus {
                address: a11y_addr.clone(),
            },
        )
        .serve_at("/org/a11y/bus", A11yStatus)
        .build()
        .await
    {
        Ok(conn) => Some(conn),
        Err(e) => {
            warn!("can't serve org.a11y.Bus on screen session bus: {e}");
            None
        }
    };

    (Some(a11y_addr), conn)
}

/// Writes service files and a minimal `portals.conf` that exposes ONLY
/// `org.freedesktop.portal.FileChooser` inside the isolated screen.
/// Returns `true` when `XDG_CONFIG_HOME` was scoped directly in the portal
/// service `Exec=` line so `dbus-daemon` itself does not override
/// `XDG_CONFIG_HOME` for other allowlisted local data services.
fn prepare_portal_services(services_dir: &Path, portal_config: &Path) -> io::Result<bool> {
    ensure_private_dir(services_dir)?;
    let xdp_dir = portal_config.join("xdg-desktop-portal");
    fs::create_dir_all(&xdp_dir)?;

    let Some(portal) = find_program(
        &[],
        &[
            "/usr/lib/xdg-desktop-portal",
            "/usr/libexec/xdg-desktop-portal",
            "/usr/lib/xdg-desktop-portal/xdg-desktop-portal",
        ],
    ) else {
        return Ok(false);
    };

    let mut backends = Vec::new();

    // Prefer Omarchy's Folio file chooser if both binary and portal metadata exist.
    if Path::new("/usr/bin/folio").is_file()
        && Path::new("/usr/share/xdg-desktop-portal/portals/folio.portal").is_file()
    {
        fs::write(
            services_dir.join("org.freedesktop.impl.portal.desktop.folio.service"),
            "[D-BUS Service]\nName=org.freedesktop.impl.portal.desktop.folio\nExec=/usr/bin/folio chooser\n",
        )?;
        backends.push("folio");
    }

    if let Some(gtk_portal) = find_program(
        &[],
        &[
            "/usr/lib/xdg-desktop-portal-gtk",
            "/usr/libexec/xdg-desktop-portal-gtk",
        ],
    ) {
        fs::write(
            services_dir.join("org.freedesktop.impl.portal.desktop.gtk.service"),
            format!(
                "[D-BUS Service]\nName=org.freedesktop.impl.portal.desktop.gtk\nExec={}\n",
                gtk_portal.display()
            ),
        )?;
        backends.push("gtk");
    }

    if backends.is_empty() {
        return Ok(false);
    }

    let (portal_exec, scoped_exec) = match (
        find_program(&["env"], &["/usr/bin/env"]),
        portal_config.to_str(),
    ) {
        (Some(env_bin), Some(cfg_str)) if is_safe_exec_token(cfg_str) => (
            format!(
                "{} XDG_CONFIG_HOME={cfg_str} {}",
                env_bin.display(),
                portal.display()
            ),
            true,
        ),
        _ => (portal.display().to_string(), false),
    };

    fs::write(
        services_dir.join("org.freedesktop.portal.Desktop.service"),
        format!("[D-BUS Service]\nName=org.freedesktop.portal.Desktop\nExec={portal_exec}\n"),
    )?;
    fs::write(
        xdp_dir.join("portals.conf"),
        format!(
            "[preferred]\ndefault=none\norg.freedesktop.impl.portal.FileChooser={};\n",
            backends.join(";")
        ),
    )?;
    Ok(scoped_exec)
}

/// Mirrors the strict allowlist of safe local data D-Bus services from the host
/// into `services_dir`, stripping `SystemdService=` so the private `dbus-daemon`
/// spawns them inside the screen's process group instead of failing without systemd.
fn prepare_app_services(services_dir: &Path) -> io::Result<()> {
    ensure_private_dir(services_dir)?;
    let host_dir = Path::new(HOST_DBUS_SERVICES_DIR);
    for service in APP_DATA_SERVICES {
        let src = host_dir.join(service);
        let contents = match fs::read_to_string(&src) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        let sanitized: String = contents
            .lines()
            .filter(|line| !line.trim_start().starts_with("SystemdService="))
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(services_dir.join(service), sanitized)?;
    }
    Ok(())
}

fn is_safe_exec_token(s: &str) -> bool {
    !s.is_empty()
        && !s
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\' | '\n' | '\r' | '\0'))
}

fn write_bus_config(conf: &Path, socket: &Path, services_dir: &Path) -> io::Result<()> {
    let sock = xml_escape(&socket.to_string_lossy());
    let svcs = xml_escape(&services_dir.to_string_lossy());
    let xml = format!(
        "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\"\n\
         \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
         <busconfig>\n\
           <type>session</type>\n\
           <listen>unix:path={sock}</listen>\n\
           <auth>EXTERNAL</auth>\n\
           <servicedir>{svcs}</servicedir>\n\
           <policy context=\"default\">\n\
             <allow send_destination=\"*\" eavesdrop=\"true\"/>\n\
             <allow eavesdrop=\"true\"/>\n\
             <allow own=\"*\"/>\n\
           </policy>\n\
         </busconfig>\n"
    );
    fs::write(conf, xml)
}

struct BusEnv<'a> {
    wayland_socket: &'a Path,
    runtime: &'a Path,
    portal_config: Option<&'a Path>,
    bus_addr: &'a str,
    a11y_addr: Option<&'a str>,
    group: Pid,
}

async fn spawn_bus(
    dbus_daemon: &Path,
    conf: &Path,
    socket: &Path,
    env: &BusEnv<'_>,
) -> io::Result<()> {
    let mut cmd = Command::new(dbus_daemon);
    for name in USERS_SESSION {
        cmd.env_remove(name);
    }
    cmd.args(["--nofork", "--config-file"])
        .arg(conf)
        .env("WAYLAND_DISPLAY", env.wayland_socket)
        .env("XDG_RUNTIME_DIR", env.runtime)
        .env("DBUS_SESSION_BUS_ADDRESS", env.bus_addr)
        .env("XDG_CURRENT_DESKTOP", "Hyprland")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(env.group.as_raw_nonzero().get());
    if let Some(a11y) = env.a11y_addr {
        cmd.env("AT_SPI_BUS_ADDRESS", a11y);
    }
    if let Some(cfg) = env.portal_config {
        cmd.env("XDG_CONFIG_HOME", cfg);
    }
    for (name, value) in WAYLAND_VARS {
        cmd.env(name, value);
    }
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    while std::os::unix::net::UnixStream::connect(socket).is_err() {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(io::Error::other(format!(
                "dbus-daemon exited ({status}) before creating {}",
                socket.display()
            )));
        }
        if start.elapsed() >= BUS_WAIT {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "{} didn't appear within {}s",
                    socket.display(),
                    BUS_WAIT.as_secs()
                ),
            ));
        }
        tokio::time::sleep(BUS_POLL).await;
    }
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    Ok(())
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => Ok(()),
    }
}

fn find_program(names: &[&str], fixed: &[&str]) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for name in names {
            for dir in std::env::split_paths(&path) {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    fixed.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
