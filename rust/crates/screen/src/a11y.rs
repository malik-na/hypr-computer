//! Accessibility client for the isolated screen:
//! - Chromium DevTools (`Accessibility.getFullAXTree`) when the front window is
//!   the session's browser.
//! - AT-SPI2 over the screen's private accessibility bus for native apps (Qt,
//!   GTK, Electron) with reconnectable D-Bus connection, DFS order, and GTK4
//!   window-relative coordinate fallback.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use domain::limits::is_browser;
use ports::{
    Action, Button, Control, ControlTarget, InputGate, Point, PressedControl, ScreenError,
};
use serde_json::{Value, json};
use tokio::time::timeout;
use zbus::{Connection, OwnedObjectPath};

use crate::SIZE;
use crate::browser::Tab;
use crate::devtools::DevTools;
use crate::process::ScreenChild;

const REGISTRY_DEST: &str = "org.a11y.atspi.Registry";
const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE_IFACE: &str = "org.a11y.atspi.Accessible";
const COMPONENT_IFACE: &str = "org.a11y.atspi.Component";
const ACTION_IFACE: &str = "org.a11y.atspi.Action";
const TEXT_IFACE: &str = "org.a11y.atspi.Text";
const EDITABLE_TEXT_IFACE: &str = "org.a11y.atspi.EditableText";

const WALK_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_NODES: usize = 500;
const MAX_ATSPI_NODES: usize = 1500;
const MAX_DEPTH: usize = 32;
const MAX_VALUE_CHARS: usize = 160;
const MAX_READ_BYTES: usize = 16 * 1024;
const MAX_CDP_BOUNDS: usize = 80;

// AT-SPI2 state bits & role codes (atspi-constants.h).
const STATE_ACTIVE: u32 = 1;
const STATE_DEFUNCT: u32 = 6;
const STATE_EDITABLE: u32 = 7;
const STATE_ENABLED: u32 = 8;
const STATE_EXPANDED: u32 = 10;
const STATE_MODAL: u32 = 16;
const STATE_SELECTED: u32 = 23;
const STATE_SENSITIVE: u32 = 24;
const STATE_SHOWING: u32 = 25;
const STATE_VISIBLE: u32 = 30;
const STATE_LABELS: &[(u32, &str)] = &[
    (12, "focused"),
    (4, "checked"),
    (23, "selected"),
    (10, "expanded"),
    (20, "pressed"),
];

const ROLE_ALERT: u32 = 2;
const ROLE_CHECK_MENU_ITEM: u32 = 8;
const ROLE_DIALOG: u32 = 16;
const ROLE_FRAME: u32 = 23;
const ROLE_MENU: u32 = 33;
const ROLE_MENU_BAR: u32 = 34;
const ROLE_MENU_ITEM: u32 = 35;
const ROLE_PASSWORD_TEXT: u32 = 40;
const ROLE_POPUP_MENU: u32 = 41;
const ROLE_RADIO_MENU_ITEM: u32 = 45;
const ROLE_WINDOW: u32 = 69;
const ROLE_APPLICATION: u32 = 75;
const ROLE_DOCUMENT_TEXT: u32 = 94;
const ROLE_DOCUMENT_WEB: u32 = 95;

#[derive(Default)]
pub(crate) struct A11yCache {
    front_pid: Option<u32>,
    tab_session: Option<String>,
    entries: Vec<CachedControl>,
}

#[derive(Clone, Copy)]
struct PageViewport {
    dpr: f64,
    vw: f64,
    vh: f64,
    cx: f64,
    cy: f64,
}

impl Default for PageViewport {
    fn default() -> Self {
        Self {
            dpr: 1.0,
            vw: f64::from(SIZE.0),
            vh: f64::from(SIZE.1),
            cx: 0.0,
            cy: 0.0,
        }
    }
}

#[derive(Clone)]
struct CachedControl {
    control: Control,
    enabled: bool,
    backend: ControlBackend,
}

#[derive(Clone)]
enum ControlBackend {
    AtSpi {
        bus: String,
        path: OwnedObjectPath,
        has_action: bool,
        has_editable: bool,
    },
    Cdp {
        session: String,
        backend_node_id: i64,
        viewport: PageViewport,
        in_child_frame: bool,
    },
}

struct RoleMeta {
    name: &'static str,
    interactive: bool,
    value: bool,
    text: bool,
    non_interactive_text: bool,
}

fn role_meta(role: u32) -> RoleMeta {
    let m = |name, interactive, value, text, non_interactive_text| RoleMeta {
        name,
        interactive,
        value,
        text,
        non_interactive_text,
    };
    match role {
        43 => m("push button", true, false, true, false),
        62 => m("toggle button", true, false, false, false),
        7 => m("check box", true, false, false, false),
        44 => m("radio button", true, false, false, false),
        11 => m("combo box", true, true, false, false),
        79 | 61 => m("text", true, true, false, false),
        ROLE_PASSWORD_TEXT => m("password text", true, false, false, false),
        88 => m("link", true, false, true, false),
        33 => m("menu", true, false, false, false),
        35 => m("menu item", true, false, true, false),
        8 => m("check menu item", true, false, false, false),
        45 => m("radio menu item", true, false, false, false),
        37 => m("page tab", true, false, true, false),
        32 => m("list item", true, false, true, false),
        91 => m("tree item", true, false, true, false),
        51 => m("slider", true, false, false, false),
        52 => m("spin button", true, true, false, false),
        29 => m("label", false, false, true, true),
        83 => m("heading", false, false, true, true),
        73 => m("paragraph", false, false, true, true),
        116 => m("static", false, false, true, true),
        _ => m("control", false, false, false, false),
    }
}

async fn require_gate(gate: &dyn InputGate) -> Result<(), ScreenError> {
    if gate.ask(false).await {
        Ok(())
    } else {
        Err(ScreenError("the input was stopped".to_owned()))
    }
}

fn fill_actions(at: Option<Point>, new_text: &str, enter: bool) -> Vec<Action> {
    let mut actions = Vec::with_capacity(5);
    if let Some(at) = at {
        actions.push(Action::Click {
            at,
            button: Button::Left,
            count: 1,
        });
    }
    actions.push(Action::Key("ctrl+a".to_owned()));
    actions.push(Action::Key("BackSpace".to_owned()));
    if !new_text.is_empty() {
        actions.push(Action::Type(new_text.to_owned()));
    }
    if enter {
        actions.push(Action::Key("Return".to_owned()));
    }
    actions
}

fn secret_err(control: &Control) -> ScreenError {
    ScreenError(format!(
        "refusing to fill password/secret field #{} ({:?}); ask the user to enter it",
        control.id, control.name
    ))
}

impl ScreenChild {
    pub(crate) fn clear_a11y_cache(&self) {
        if let Ok(mut cache) = self.a11y.lock() {
            cache.front_pid = None;
            cache.tab_session = None;
            cache.entries.clear();
        }
    }

    pub(crate) async fn list_controls(
        &self,
        find: Option<String>,
        role: Option<String>,
    ) -> Result<Option<Vec<Control>>, ScreenError> {
        let Some((front_pid, tab_session, entries)) = self.scan_controls().await? else {
            return Ok(None);
        };
        let find_lc = find.as_deref().map(str::to_lowercase);
        let filtered: Vec<Control> = entries
            .iter()
            .map(|e| &e.control)
            .filter(|c| {
                role.as_deref().is_none_or(|r| role_matches(&c.role, r))
                    && find_lc.as_deref().is_none_or(|q| {
                        c.name.to_lowercase().contains(q)
                            || c.value
                                .as_deref()
                                .is_some_and(|v| v.to_lowercase().contains(q))
                    })
            })
            .cloned()
            .collect();
        if let Ok(mut cache) = self.a11y.lock() {
            cache.front_pid = front_pid;
            cache.tab_session = tab_session;
            cache.entries = entries;
        }
        Ok(Some(filtered))
    }

    pub(crate) async fn read_screen_text(&self) -> Result<Option<String>, ScreenError> {
        if let Some((devtools, tab)) = self.front_browser_tab().await?
            && let Some(lines) = cdp_read_text(&devtools, &tab).await
        {
            return Ok(format_lines(lines));
        }
        let Some((conn, app_bus, app_path)) = self.front_accessible().await? else {
            return Ok(None);
        };
        let lines = timeout(WALK_TIMEOUT, collect_text(&conn, app_bus, app_path))
            .await
            .unwrap_or_default();
        Ok(format_lines(lines))
    }

    pub(crate) async fn press_a11y_control(
        &self,
        target: ControlTarget,
        text: Option<String>,
        enter: bool,
        gate: &dyn InputGate,
    ) -> Result<PressedControl, ScreenError> {
        let chosen = match target {
            ControlTarget::Id(id) => {
                // Sync active browser tab and fail fast if a JS dialog is open
                // (also clears stale cached IDs when the active tab changed).
                let _ = self.front_browser_tab().await?;
                let current_front = self.status().await?.front;
                self.a11y
                    .lock()
                    .ok()
                    .and_then(|c| {
                        (c.front_pid == current_front)
                            .then(|| c.entries.iter().find(|e| e.control.id == id).cloned())
                            .flatten()
                    })
                    .ok_or_else(|| {
                        ScreenError(format!(
                            "no control #{id} for the current front window; call `controls` first"
                        ))
                    })?
            }
            ControlTarget::Name(query) => {
                let Some((front_pid, tab_session, entries)) = self.scan_controls().await? else {
                    return Err(ScreenError(
                        "the front app exposes no accessibility controls; use `click` or `type`"
                            .to_owned(),
                    ));
                };
                if gate.stopped() {
                    return Err(ScreenError("the input was stopped".to_owned()));
                }
                let matched = match_by_name(&entries, &query)?;
                if let Ok(mut cache) = self.a11y.lock() {
                    cache.front_pid = front_pid;
                    cache.tab_session = tab_session;
                    cache.entries = entries;
                }
                matched
            }
        };

        if !chosen.enabled {
            return Err(ScreenError(format!(
                "control #{} ({} {:?}) is disabled",
                chosen.control.id, chosen.control.role, chosen.control.name
            )));
        }
        if chosen.control.role == "slider" {
            return Err(ScreenError(format!(
                "control #{} ({:?}) is a slider; click it to focus and use arrow keys",
                chosen.control.id, chosen.control.name
            )));
        }
        if text.is_some() && chosen.control.secret {
            return Err(secret_err(&chosen.control));
        }

        match chosen.backend {
            ControlBackend::Cdp {
                session,
                backend_node_id,
                viewport,
                ..
            } => {
                self.press_cdp_control(
                    &chosen.control,
                    &session,
                    backend_node_id,
                    viewport,
                    text,
                    enter,
                    gate,
                )
                .await
            }
            ControlBackend::AtSpi {
                bus,
                path,
                has_action,
                has_editable,
            } => {
                self.press_atspi_control(
                    &chosen.control,
                    &bus,
                    &path,
                    has_action,
                    has_editable,
                    text,
                    enter,
                    gate,
                )
                .await
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn press_cdp_control(
        &self,
        control: &Control,
        session: &str,
        backend_node_id: i64,
        viewport: PageViewport,
        text: Option<String>,
        enter: bool,
        gate: &dyn InputGate,
    ) -> Result<PressedControl, ScreenError> {
        let Some((devtools, tab)) = self.front_browser_tab().await? else {
            return Err(ScreenError(
                "the browser is no longer the front window; call `controls` again".to_owned(),
            ));
        };
        if tab.session != session {
            return Err(ScreenError(
                "the active browser tab changed; call `controls` again".to_owned(),
            ));
        }
        if text.is_some() {
            match cdp_check_password_node(&devtools, session, backend_node_id).await? {
                PasswordCheck::Gone => return Err(stale_control_err(control.id)),
                PasswordCheck::Password => return Err(secret_err(control)),
                PasswordCheck::Regular => {}
            }
        }

        require_gate(gate).await?;

        // Handle `<option>` selection or filling a `<select>` without leaving a
        // dangling native dropdown popup open.
        if matches!(control.role.as_str(), "combo box" | "list item") {
            match cdp_inspect_select_or_option(&devtools, session, backend_node_id, text.as_deref())
                .await
            {
                SelectAction::Gone => return Err(stale_control_err(control.id)),
                SelectAction::Error(msg) => return Err(ScreenError(msg)),
                SelectAction::ReadyToApply => {
                    let watch = self.watch_navigation().await;
                    let before = self.status().await?.commits;
                    let summary = cdp_apply_select_or_option(
                        &devtools,
                        session,
                        backend_node_id,
                        control,
                        text.as_deref(),
                    )
                    .await?;
                    let _ = self.settled_since(before, gate).await;
                    if let Some(watch) = watch {
                        let _ = self.follow_navigation(watch, gate).await;
                    }
                    return Ok(PressedControl { summary });
                }
                SelectAction::NotSelect => {}
            }
        }

        // Verify live node connectivity, scroll out from under any sticky header
        // if occluded, and compute exact top-level screen coordinates (including
        // across same-origin iframes). Never fall back to stale cached coordinates.
        let target = cdp_prepare_target(&devtools, session, backend_node_id, viewport).await;

        if let Some(new_text) = text {
            match target {
                TargetStatus::Gone => return Err(stale_control_err(control.id)),
                TargetStatus::Ready(at) => {
                    self.act_batch_and_settle(fill_actions(Some(at), &new_text, enter), gate)
                        .await?;
                }
                TargetStatus::Occluded | TargetStatus::NoBounds => {
                    require_gate(gate).await?;
                    devtools
                        .call(
                            "DOM.focus",
                            json!({"backendNodeId": backend_node_id}),
                            Some(session),
                        )
                        .await
                        .map_err(|e| {
                            ScreenError(format!(
                                "couldn't focus control #{} ({:?}): {e}; call `controls` again",
                                control.id, control.name
                            ))
                        })?;
                    self.act_batch_and_settle(fill_actions(None, &new_text, enter), gate)
                        .await?;
                }
            }
            let suffix = if enter { " and pressed Return" } else { "" };
            return Ok(PressedControl {
                summary: format!(
                    "Filled {} {:?} (#{}, {} chars){suffix}.",
                    control.role,
                    control.name,
                    control.id,
                    new_text.chars().count()
                ),
            });
        }

        match target {
            TargetStatus::Gone => Err(stale_control_err(control.id)),
            TargetStatus::Ready(at) => {
                self.act_and_settle(
                    Action::Click {
                        at,
                        button: Button::Left,
                        count: 1,
                    },
                    gate,
                )
                .await?;
                Ok(PressedControl {
                    summary: format!(
                        "Clicked {} {:?} (#{}) at ({}, {}).",
                        control.role, control.name, control.id, at.x, at.y
                    ),
                })
            }
            TargetStatus::Occluded | TargetStatus::NoBounds => {
                require_gate(gate).await?;
                let watch = self.watch_navigation().await;
                let before = self.status().await?.commits;
                if !cdp_dom_click(&devtools, session, backend_node_id).await {
                    let why = if matches!(target, TargetStatus::Occluded) {
                        "is occluded by another element and couldn't be activated"
                    } else {
                        "has no visible bounds and couldn't be activated"
                    };
                    return Err(ScreenError(format!(
                        "control #{} ({} {:?}) {why}",
                        control.id, control.role, control.name
                    )));
                }
                let _ = self.settled_since(before, gate).await;
                if let Some(watch) = watch {
                    let _ = self.follow_navigation(watch, gate).await;
                }
                Ok(PressedControl {
                    summary: format!(
                        "Pressed {} {:?} (#{}) via browser.",
                        control.role, control.name, control.id
                    ),
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn press_atspi_control(
        &self,
        control: &Control,
        bus: &str,
        path: &OwnedObjectPath,
        has_action: bool,
        has_editable: bool,
        text: Option<String>,
        enter: bool,
        gate: &dyn InputGate,
    ) -> Result<PressedControl, ScreenError> {
        let conn = self.connect_a11y().await?;

        if let Some(new_text) = text {
            if let Some(conn) = &conn
                && dbus_call(conn, bus, path.as_str(), ACCESSIBLE_IFACE, "GetRole")
                    .await
                    .and_then(|m| m.body().deserialize::<u32>())
                    .ok()
                    == Some(ROLE_PASSWORD_TEXT)
            {
                return Err(secret_err(control));
            }
            let before = self.status().await?.commits;
            let mut via_a11y = false;
            if has_editable && let Some(conn) = &conn {
                require_gate(gate).await?;
                via_a11y = set_editable_text(conn, bus, path, &new_text).await;
            }
            if via_a11y {
                if enter {
                    self.act_and_settle(Action::Key("Return".to_owned()), gate)
                        .await?;
                } else {
                    let _ = self.settled_since(before, gate).await;
                }
            } else {
                let Some(at) = control.center else {
                    return Err(ScreenError(format!(
                        "couldn't fill control #{} ({:?}): it isn't editable over AT-SPI and has no screen bounds",
                        control.id, control.name
                    )));
                };
                self.act_batch_and_settle(fill_actions(Some(at), &new_text, enter), gate)
                    .await?;
            }
            let via = if via_a11y {
                "via AT-SPI"
            } else {
                "via click and typing"
            };
            let suffix = if enter { " and pressed Return" } else { "" };
            return Ok(PressedControl {
                summary: format!(
                    "Filled {} {:?} (#{}, {} chars) {via}{suffix}.",
                    control.role,
                    control.name,
                    control.id,
                    new_text.chars().count()
                ),
            });
        }

        let before = self.status().await?.commits;
        if has_action && let Some(conn) = &conn {
            require_gate(gate).await?;
            if do_action_zero(conn, bus, path).await {
                let _ = self.settled_since(before, gate).await;
                return Ok(PressedControl {
                    summary: format!(
                        "Pressed {} {:?} (#{}) via AT-SPI.",
                        control.role, control.name, control.id
                    ),
                });
            }
        }
        let Some(at) = control.center else {
            return Err(ScreenError(format!(
                "control #{} ({} {:?}) has no AT-SPI action and no screen bounds to click",
                control.id, control.role, control.name
            )));
        };
        self.act_and_settle(
            Action::Click {
                at,
                button: Button::Left,
                count: 1,
            },
            gate,
        )
        .await?;
        Ok(PressedControl {
            summary: format!(
                "Clicked {} {:?} (#{}) at ({}, {}).",
                control.role, control.name, control.id, at.x, at.y
            ),
        })
    }

    async fn front_browser_tab(&self) -> Result<Option<(Arc<DevTools>, Tab)>, ScreenError> {
        let Some(front) = self.status().await.ok().and_then(|s| s.front) else {
            return Ok(None);
        };
        if !self.apps.of(front).is_some_and(|app| is_browser(&app)) {
            return Ok(None);
        }
        let mut guard = self.browser.lock().await;
        let Some(browser) = guard.as_mut() else {
            return Ok(None);
        };
        let Some((devtools, tab, dialog)) = browser.sync_active_tab().await else {
            return Ok(None);
        };
        drop(guard);
        if let Ok(mut cache) = self.a11y.lock()
            && cache.tab_session.as_deref() != Some(tab.session.as_str())
        {
            cache.front_pid = None;
            cache.tab_session = None;
            cache.entries.clear();
        }
        if let Some(dialog) = dialog {
            return Err(ScreenError(dialog.agent_message()));
        }
        Ok(Some((devtools, tab)))
    }

    async fn connect_a11y(&self) -> Result<Option<Connection>, ScreenError> {
        let bus = self.ensure_bus().await;
        let Some(addr) = bus.a11y_address.as_deref() else {
            return Ok(None);
        };
        let mut slot = bus.a11y_conn.lock().await;
        if let Some(conn) = slot.as_ref() {
            return Ok(Some(conn.clone()));
        }
        let Ok(conn) = zbus::connection::Builder::address(addr).build().await else {
            return Ok(None);
        };
        *slot = Some(conn.clone());
        Ok(Some(conn))
    }

    async fn front_accessible(
        &self,
    ) -> Result<Option<(Connection, String, OwnedObjectPath)>, ScreenError> {
        let front_pid = self.status().await?.front;
        let Some(conn) = self.connect_a11y().await? else {
            return Ok(None);
        };
        let Ok(children) = dbus_call(
            &conn,
            REGISTRY_DEST,
            ROOT_PATH,
            ACCESSIBLE_IFACE,
            "GetChildren",
        )
        .await
        .and_then(|m| m.body().deserialize::<Vec<(String, OwnedObjectPath)>>()) else {
            if let Some(bus) = self.bus.get() {
                *bus.a11y_conn.lock().await = None;
            }
            return Ok(None);
        };
        if let Some(target_pid) = front_pid {
            let mut fallback = None;
            for (bus_name, path) in &children {
                if let Some(pid) = connection_pid(&conn, bus_name).await {
                    if pid == target_pid {
                        return Ok(Some((conn, bus_name.clone(), path.clone())));
                    }
                    if fallback.is_none() && has_ancestor(pid, target_pid) {
                        fallback = Some((bus_name.clone(), path.clone()));
                    }
                }
            }
            return Ok(fallback.map(|(b, p)| (conn, b, p)));
        }
        Ok((children.len() == 1)
            .then(|| children.into_iter().next().map(|(b, p)| (conn, b, p)))
            .flatten())
    }

    async fn scan_controls(
        &self,
    ) -> Result<Option<(Option<u32>, Option<String>, Vec<CachedControl>)>, ScreenError> {
        let front_pid = self.status().await?.front;
        if let Some((devtools, tab)) = self.front_browser_tab().await?
            && let Some(entries) = cdp_scan_controls(&devtools, &tab).await
        {
            return Ok(Some((front_pid, Some(tab.session), entries)));
        }
        let Some((conn, app_bus, app_path)) = self.front_accessible().await? else {
            return Ok(None);
        };
        let found = timeout(WALK_TIMEOUT, collect_controls(&conn, app_bus, app_path))
            .await
            .unwrap_or_default();
        Ok(Some((front_pid, None, found)))
    }
}

fn has_ancestor(mut pid: u32, target: u32) -> bool {
    for _ in 0..4 {
        let Some(parent) = parent_pid(pid) else {
            return false;
        };
        if parent == target {
            return true;
        }
        if parent <= 1 || parent == pid {
            return false;
        }
        pid = parent;
    }
    false
}

fn stale_control_err(id: u32) -> ScreenError {
    ScreenError(format!(
        "Control #{id} is no longer on the page (the page changed); call controls again."
    ))
}

// ---------------------------------------------------------------------------
// Chromium DevTools (CDP) Accessibility Bridge
// ---------------------------------------------------------------------------

struct FrameTreeNodes {
    is_child: bool,
    nodes: Vec<Value>,
}

fn is_same_origin_frame(main_origin: &str, child_origin: &str, child_url: &str) -> bool {
    if child_url == "about:blank"
        || child_url == "about:srcdoc"
        || child_url.starts_with("javascript:")
    {
        return true;
    }
    !main_origin.is_empty()
        && main_origin != "null"
        && main_origin != "://"
        && child_origin == main_origin
}

fn collect_same_origin_child_frames(node: &Value, main_origin: &str, out: &mut Vec<String>) {
    let Some(children) = node["childFrames"].as_array() else {
        return;
    };
    for child in children {
        let frame = &child["frame"];
        let id = frame["id"].as_str().unwrap_or_default();
        let origin = frame["securityOrigin"].as_str().unwrap_or_default();
        let url = frame["url"].as_str().unwrap_or_default();
        if !id.is_empty() && is_same_origin_frame(main_origin, origin, url) {
            out.push(id.to_owned());
            collect_same_origin_child_frames(child, main_origin, out);
        }
    }
}

async fn cdp_same_origin_child_frame_ids(devtools: &DevTools, session: &str) -> Vec<String> {
    let Ok(Ok(reply)) = timeout(
        Duration::from_secs(1),
        devtools.call("Page.getFrameTree", json!({}), Some(session)),
    )
    .await
    else {
        return Vec::new();
    };
    let root = &reply["frameTree"];
    let main_origin = root["frame"]["securityOrigin"].as_str().unwrap_or_default();
    let mut ids = Vec::new();
    collect_same_origin_child_frames(root, main_origin, &mut ids);
    ids
}

async fn cdp_fetch_frame_trees(devtools: &DevTools, session: &str) -> Option<Vec<FrameTreeNodes>> {
    let (main_reply, child_ids) = tokio::join!(
        timeout(
            WALK_TIMEOUT,
            devtools.call("Accessibility.getFullAXTree", json!({}), Some(session)),
        ),
        cdp_same_origin_child_frame_ids(devtools, session),
    );
    let main_nodes = main_reply.ok()?.ok()?["nodes"].as_array().cloned()?;
    let mut trees = Vec::with_capacity(1 + child_ids.len());
    trees.push(FrameTreeNodes {
        is_child: false,
        nodes: main_nodes,
    });
    for frame_id in child_ids.into_iter().take(16) {
        if let Ok(Ok(reply)) = timeout(
            Duration::from_secs(1),
            devtools.call(
                "Accessibility.getFullAXTree",
                json!({"frameId": frame_id}),
                Some(session),
            ),
        )
        .await
            && let Some(nodes) = reply["nodes"].as_array().cloned()
            && !nodes.is_empty()
        {
            trees.push(FrameTreeNodes {
                is_child: true,
                nodes,
            });
        }
    }
    Some(trees)
}

enum ResolveCall {
    Gone,
    Failed,
    Value(Value),
}

async fn cdp_resolve_and_call_args(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
    function_decl: &str,
    arguments: Value,
) -> ResolveCall {
    let resolved = match timeout(
        Duration::from_secs(1),
        devtools.call(
            "DOM.resolveNode",
            json!({"backendNodeId": backend_node_id}),
            Some(session),
        ),
    )
    .await
    {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            let msg = e.0.to_lowercase();
            if msg.contains("no node with given id") || msg.contains("could not find node") {
                return ResolveCall::Gone;
            }
            return ResolveCall::Failed;
        }
        Err(_) => return ResolveCall::Failed,
    };
    let Some(object_id) = resolved["object"]["objectId"].as_str() else {
        return ResolveCall::Gone;
    };
    let mut params = json!({
        "objectId": object_id,
        "functionDeclaration": function_decl,
        "returnByValue": true
    });
    if arguments.is_array() {
        params["arguments"] = arguments;
    }
    let res = timeout(
        Duration::from_secs(1),
        devtools.call("Runtime.callFunctionOn", params, Some(session)),
    )
    .await;
    let _ = devtools
        .call(
            "Runtime.releaseObject",
            json!({"objectId": object_id}),
            Some(session),
        )
        .await;
    let Ok(Ok(res)) = res else {
        return ResolveCall::Failed;
    };
    if res["exceptionDetails"].is_null() {
        ResolveCall::Value(res["result"]["value"].clone())
    } else {
        ResolveCall::Failed
    }
}

async fn cdp_resolve_and_call(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
    function_decl: &str,
) -> Option<Value> {
    match cdp_resolve_and_call_args(
        devtools,
        session,
        backend_node_id,
        function_decl,
        Value::Null,
    )
    .await
    {
        ResolveCall::Value(v) => Some(v),
        ResolveCall::Gone | ResolveCall::Failed => None,
    }
}

async fn cdp_page_meta(devtools: &DevTools, session: &str) -> (PageViewport, HashSet<String>) {
    const JS: &str = r#"(() => {
const pw=[], isS=e=>{if(!e||!e.getAttribute)return false;
const t=(e.getAttribute('type')||'').toLowerCase(), a=(e.getAttribute('autocomplete')||'').toLowerCase();
if(t==='password'||a==='current-password'||a==='new-password'||a==='one-time-code')return true;
try{const s=getComputedStyle(e);return !!(s&&s.webkitTextSecurity&&s.webkitTextSecurity!=='none');}catch(_){return false;}};
const add=(r,e)=>{const ls=[e.getAttribute('aria-label'),e.labels&&e.labels[0]&&e.labels[0].textContent,e.placeholder,e.name,e.id];
const lb=e.getAttribute('aria-labelledby');
if(lb&&r.getElementById)ls.push(lb.trim().split(/\s+/).map(i=>(r.getElementById(i)||{}).textContent||'').join(' '));
for(const l of ls){const s=String(l||'').trim().toLowerCase();if(s)pw.push(s);}};
const walk=r=>{if(!r||!r.querySelectorAll)return;
for(const e of r.querySelectorAll('input,textarea,[contenteditable]'))if(isS(e))add(r,e);
for(const e of r.querySelectorAll('*')){if(e.shadowRoot)walk(e.shadowRoot);
if(e.tagName==='IFRAME')try{if(e.contentDocument)walk(e.contentDocument);}catch(_){}}};
walk(document); const dpr=devicePixelRatio||1;
return {dpr,vw:innerWidth||1280,vh:innerHeight||800,cx:Math.max(0,outerWidth-innerWidth*dpr),cy:Math.max(0,outerHeight-innerHeight*dpr),pw};
})()"#;
    let Ok(Ok(res)) = timeout(
        Duration::from_secs(1),
        devtools.call(
            "Runtime.evaluate",
            json!({"expression": JS, "returnByValue": true}),
            Some(session),
        ),
    )
    .await
    else {
        return (PageViewport::default(), HashSet::new());
    };
    let v = &res["result"]["value"];
    let dpr = v["dpr"]
        .as_f64()
        .filter(|d| d.is_finite() && (0.1..=8.0).contains(d))
        .unwrap_or(1.0);
    let vp = PageViewport {
        dpr,
        vw: v["vw"].as_f64().unwrap_or(f64::from(SIZE.0)),
        vh: v["vh"].as_f64().unwrap_or(f64::from(SIZE.1)),
        cx: v["cx"].as_f64().unwrap_or(0.0),
        cy: v["cy"].as_f64().unwrap_or(0.0),
    };
    let pw = v["pw"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    (vp, pw)
}

enum PasswordCheck {
    Gone,
    Password,
    Regular,
}

async fn cdp_check_password_node(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
) -> Result<PasswordCheck, ScreenError> {
    const JS: &str = r#"function(){try{
if(!this||this.isConnected===false)return 'gone';
const g=Element.prototype.getAttribute, t=(g.call(this,'type')||'').toLowerCase(), a=(g.call(this,'autocomplete')||'').toLowerCase();
if(t==='password'||a==='current-password'||a==='new-password'||a==='one-time-code')return 'password';
const d=Object.getOwnPropertyDescriptor(HTMLInputElement.prototype,'type');
if(d&&d.get&&this instanceof HTMLInputElement&&String(d.get.call(this)||'').toLowerCase()==='password')return 'password';
const s=getComputedStyle(this);
if(s&&s.webkitTextSecurity&&s.webkitTextSecurity!=='none')return 'password';
return 'regular';
}catch(_){return 'password';}}"#;
    match cdp_resolve_and_call_args(devtools, session, backend_node_id, JS, Value::Null).await {
        ResolveCall::Gone => Ok(PasswordCheck::Gone),
        ResolveCall::Value(v) => match v.as_str() {
            Some("gone") => Ok(PasswordCheck::Gone),
            Some("regular") => Ok(PasswordCheck::Regular),
            Some("password") => Ok(PasswordCheck::Password),
            _ => Err(ScreenError(
                "couldn't verify whether the target web field is a password input; call `controls` again"
                    .to_owned(),
            )),
        },
        ResolveCall::Failed => Err(ScreenError(
            "couldn't verify whether the target web field is a password input; call `controls` again"
                .to_owned(),
        )),
    }
}

enum SelectAction {
    Gone,
    NotSelect,
    ReadyToApply,
    Error(String),
}

async fn cdp_inspect_select_or_option(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
    text: Option<&str>,
) -> SelectAction {
    const JS: &str = r#"function(wanted){
if(!this||this.isConnected===false)return {status:'gone'};
const tag=(this.tagName||'').toUpperCase();
if(tag==='OPTION'&&wanted===null){
  const sel=this.closest('select');
  if(!sel)return {status:'not_select'};
  if(this.disabled||sel.disabled)return {status:'err',msg:'option or select is disabled'};
  return {status:'ready'};
}
if(tag==='SELECT'&&wanted!==null){
  if(this.disabled)return {status:'err',msg:'select is disabled'};
  const q=String(wanted).trim().toLowerCase();
  const opts=Array.from(this.options||[]);
  const findOpt=exact=>opts.find(o=>{
    if(o.disabled)return false;
    const t=(o.text||'').trim().toLowerCase();
    const l=(o.label||'').trim().toLowerCase();
    const v=(o.value||'').trim().toLowerCase();
    return exact ? (t===q||l===q||v===q) : (q.length>0&&(t.includes(q)||l.includes(q)||v.includes(q)));
  });
  const m=findOpt(true)||findOpt(false);
  if(!m){
    const avail=opts.slice(0,12).map(o=>JSON.stringify((o.text||o.value||'').trim())).join(', ');
    return {status:'err',msg:'no option matching '+JSON.stringify(wanted)+'; available options: '+avail};
  }
  return {status:'ready'};
}
return {status:'not_select'};
}"#;
    let args = json!([{"value": text}]);
    match cdp_resolve_and_call_args(devtools, session, backend_node_id, JS, args).await {
        ResolveCall::Gone => SelectAction::Gone,
        ResolveCall::Failed => SelectAction::NotSelect,
        ResolveCall::Value(v) => match v["status"].as_str() {
            Some("gone") => SelectAction::Gone,
            Some("ready") => SelectAction::ReadyToApply,
            Some("err") => SelectAction::Error(
                v["msg"]
                    .as_str()
                    .unwrap_or("couldn't select option")
                    .to_owned(),
            ),
            _ => SelectAction::NotSelect,
        },
    }
}

async fn cdp_apply_select_or_option(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
    control: &Control,
    text: Option<&str>,
) -> Result<String, ScreenError> {
    const JS: &str = r#"function(wanted){
if(!this||this.isConnected===false)return {ok:false,gone:true};
const tag=(this.tagName||'').toUpperCase();
if(tag==='OPTION'&&wanted===null){
  const sel=this.closest('select');
  if(!sel)return {ok:false,err:'option has no parent select'};
  if(sel.multiple){this.selected=!this.selected;}
  else{this.selected=true;sel.value=this.value;}
  sel.dispatchEvent(new Event('input',{bubbles:true}));
  sel.dispatchEvent(new Event('change',{bubbles:true}));
  sel.blur();
  return {ok:true,label:(this.label||this.textContent||this.value||'').trim()};
}
if(tag==='SELECT'&&wanted!==null){
  const q=String(wanted).trim().toLowerCase();
  const opts=Array.from(this.options||[]);
  const findOpt=exact=>opts.find(o=>{
    if(o.disabled)return false;
    const t=(o.text||'').trim().toLowerCase();
    const l=(o.label||'').trim().toLowerCase();
    const v=(o.value||'').trim().toLowerCase();
    return exact ? (t===q||l===q||v===q) : (q.length>0&&(t.includes(q)||l.includes(q)||v.includes(q)));
  });
  const m=findOpt(true)||findOpt(false);
  if(!m)return {ok:false,err:'option disappeared'};
  m.selected=true;
  this.value=m.value;
  this.dispatchEvent(new Event('input',{bubbles:true}));
  this.dispatchEvent(new Event('change',{bubbles:true}));
  this.blur();
  return {ok:true,label:(m.text||m.label||m.value||'').trim()};
}
return {ok:false,err:'target is no longer a select or option'};
}"#;
    let args = json!([{"value": text}]);
    match cdp_resolve_and_call_args(devtools, session, backend_node_id, JS, args).await {
        ResolveCall::Gone => Err(stale_control_err(control.id)),
        ResolveCall::Failed => Err(ScreenError(format!(
            "couldn't update select control #{} ({:?}); call `controls` again",
            control.id, control.name
        ))),
        ResolveCall::Value(v) => {
            if v["gone"].as_bool().unwrap_or(false) {
                return Err(stale_control_err(control.id));
            }
            if v["ok"].as_bool().unwrap_or(false) {
                let label = v["label"].as_str().unwrap_or(&control.name);
                Ok(format!(
                    "Selected option {:?} on {} {:?} (#{}).",
                    label, control.role, control.name, control.id
                ))
            } else {
                Err(ScreenError(
                    v["err"]
                        .as_str()
                        .unwrap_or("couldn't select option")
                        .to_owned(),
                ))
            }
        }
    }
}

enum TargetStatus {
    Gone,
    Ready(Point),
    Occluded,
    NoBounds,
}

async fn cdp_prepare_target(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
    vp: PageViewport,
) -> TargetStatus {
    const JS: &str = r#"function(){
if(!this||this.isConnected===false)return {status:'gone'};
const doc=this.ownerDocument, win=doc&&doc.defaultView;
if(!doc||!win)return {status:'gone'};
const getRect=()=>{
  const r=this.getBoundingClientRect();
  return (r&&r.width>0&&r.height>0)?r:null;
};
const isHit=(el,hit)=>{
  if(!hit)return false;
  if(hit===el||el.contains(hit)||hit.contains(el))return true;
  if(el.labels){for(const l of el.labels){if(l===hit||l.contains(hit))return true;}}
  let root=hit.getRootNode&&hit.getRootNode();
  while(root&&root.host){
    if(root.host===el||el.contains(root.host))return true;
    root=root.host.getRootNode&&root.host.getRootNode();
  }
  return false;
};
const toTop=(lx,ly)=>{
  let tx=lx, ty=ly, w=win;
  while(w&&w!==w.top){
    let fe=null;
    try{fe=w.frameElement;}catch(_){break;}
    if(!fe)break;
    const fr=fe.getBoundingClientRect();
    const cs=fe.ownerDocument.defaultView.getComputedStyle(fe);
    tx+=fr.left+(fe.clientLeft||0)+(parseFloat(cs.paddingLeft)||0);
    ty+=fr.top+(fe.clientTop||0)+(parseFloat(cs.paddingTop)||0);
    w=w.parent;
  }
  return {tx,ty};
};
const check=()=>{
  const r=getRect();
  if(!r)return {inView:false,occluded:false,tx:0,ty:0};
  const vx=r.left+r.width*0.5, vy=r.top+r.height*0.5;
  if(vx<0||vy<0||vx>=win.innerWidth||vy>=win.innerHeight){
    return {inView:false,occluded:false,tx:0,ty:0};
  }
  let occ=!isHit(this,doc.elementFromPoint(vx,vy));
  const {tx,ty}=toTop(vx,vy);
  const topW=win.top||win;
  if(tx<0||ty<0||tx>=topW.innerWidth||ty>=topW.innerHeight){
    return {inView:false,occluded:false,tx,ty};
  }
  if(!occ&&win!==win.top){
    try{
      const topHit=win.top.document.elementFromPoint(tx,ty);
      let fe=win.frameElement, ok=false;
      while(fe){
        if(topHit===fe||fe.contains(topHit)){ok=true;break;}
        fe=fe.ownerDocument.defaultView&&fe.ownerDocument.defaultView.frameElement;
      }
      if(!ok&&topHit)occ=true;
    }catch(_){}
  }
  return {inView:true,occluded:occ,tx,ty};
};
let info=check();
if(!info.inView||info.occluded){
  try{this.scrollIntoView({block:'center',inline:'center',behavior:'instant'});}catch(_){}
  if(win!==win.top){
    try{win.frameElement&&win.frameElement.scrollIntoView({block:'center',inline:'center',behavior:'instant'});}catch(_){}
  }
  info=check();
}
if(!info.inView)return {status:'no_bounds'};
if(info.occluded)return {status:'occluded'};
return {status:'ready',vx:info.tx,vy:info.ty};
}"#;
    match cdp_resolve_and_call_args(devtools, session, backend_node_id, JS, Value::Null).await {
        ResolveCall::Gone => TargetStatus::Gone,
        ResolveCall::Failed => TargetStatus::NoBounds,
        ResolveCall::Value(v) => match v["status"].as_str() {
            Some("gone") => TargetStatus::Gone,
            Some("occluded") => TargetStatus::Occluded,
            Some("ready") => {
                let (Some(vx), Some(vy)) = (v["vx"].as_f64(), v["vy"].as_f64()) else {
                    return TargetStatus::NoBounds;
                };
                if !(0.0..vp.vw).contains(&vx) || !(0.0..vp.vh).contains(&vy) {
                    return TargetStatus::NoBounds;
                }
                match point_on_screen(
                    (vx * vp.dpr + vp.cx).round() as i32,
                    (vy * vp.dpr + vp.cy).round() as i32,
                ) {
                    Some(pt) => TargetStatus::Ready(pt),
                    None => TargetStatus::NoBounds,
                }
            }
            _ => TargetStatus::NoBounds,
        },
    }
}

async fn cdp_dom_click(devtools: &DevTools, session: &str, backend_node_id: i64) -> bool {
    cdp_resolve_and_call(
        devtools,
        session,
        backend_node_id,
        "function(){if(this.isConnected===false)return false;if(typeof this.click==='function'){this.click();return true;}return false;}",
    )
    .await
    .and_then(|v| v.as_bool())
    .unwrap_or(false)
}

async fn cdp_node_center(
    devtools: &DevTools,
    session: &str,
    backend_node_id: i64,
    vp: PageViewport,
    in_child_frame: bool,
) -> Option<Point> {
    if in_child_frame {
        const JS: &str = r#"function(){
if(!this||this.isConnected===false)return null;
const doc=this.ownerDocument, win=doc&&doc.defaultView;
if(!doc||!win)return null;
const r=this.getBoundingClientRect();
if(!r||r.width<=0||r.height<=0)return null;
let x=r.left+r.width*0.5, y=r.top+r.height*0.5, w=win;
while(w&&w!==w.top){
  let fe=null;
  try{fe=w.frameElement;}catch(_){break;}
  if(!fe)break;
  const fr=fe.getBoundingClientRect();
  const cs=fe.ownerDocument.defaultView.getComputedStyle(fe);
  x+=fr.left+(fe.clientLeft||0)+(parseFloat(cs.paddingLeft)||0);
  y+=fr.top+(fe.clientTop||0)+(parseFloat(cs.paddingTop)||0);
  w=w.parent;
}
return {vx:x,vy:y};
}"#;
        let v = cdp_resolve_and_call(devtools, session, backend_node_id, JS).await?;
        let (vx, vy) = (v["vx"].as_f64()?, v["vy"].as_f64()?);
        if !(0.0..vp.vw).contains(&vx) || !(0.0..vp.vh).contains(&vy) {
            return None;
        }
        return point_on_screen(
            (vx * vp.dpr + vp.cx).round() as i32,
            (vy * vp.dpr + vp.cy).round() as i32,
        );
    }
    let res = timeout(
        Duration::from_millis(300),
        devtools.call(
            "DOM.getContentQuads",
            json!({"backendNodeId": backend_node_id}),
            Some(session),
        ),
    )
    .await
    .ok()?
    .ok()?;
    let q = res["quads"].as_array()?.first()?.as_array()?;
    if q.len() < 8 {
        return None;
    }
    let xs = [
        q[0].as_f64()?,
        q[2].as_f64()?,
        q[4].as_f64()?,
        q[6].as_f64()?,
    ];
    let ys = [
        q[1].as_f64()?,
        q[3].as_f64()?,
        q[5].as_f64()?,
        q[7].as_f64()?,
    ];
    let (min_x, max_x) = (
        xs.into_iter().fold(f64::INFINITY, f64::min),
        xs.into_iter().fold(f64::NEG_INFINITY, f64::max),
    );
    let (min_y, max_y) = (
        ys.into_iter().fold(f64::INFINITY, f64::min),
        ys.into_iter().fold(f64::NEG_INFINITY, f64::max),
    );
    if max_x <= min_x || max_y <= min_y {
        return None;
    }
    let (vx, vy) = ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5);
    if !(0.0..vp.vw).contains(&vx) || !(0.0..vp.vh).contains(&vy) {
        return None;
    }
    point_on_screen(
        (vx * vp.dpr + vp.cx).round() as i32,
        (vy * vp.dpr + vp.cy).round() as i32,
    )
}

fn cdp_role_label(role: &str) -> Option<&'static str> {
    Some(match role {
        "button" => "push button",
        "link" => "link",
        "textbox" | "searchbox" => "text",
        "combobox" | "ComboBoxSelect" | "PopUpButton" => "combo box",
        "checkbox" => "check box",
        "radio" => "radio button",
        "tab" => "page tab",
        "menuitem" => "menu item",
        "menuitemcheckbox" => "check menu item",
        "menuitemradio" => "radio menu item",
        "slider" => "slider",
        "spinbutton" => "spin button",
        "switch" => "toggle button",
        "option" | "MenuListOption" => "list item",
        "treeitem" => "tree item",
        _ => return None,
    })
}

fn cdp_prop_bool(node: &Value, prop: &str) -> bool {
    node["properties"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["name"] == prop)
        .is_some_and(|p| match &p["value"]["value"] {
            Value::Bool(b) => *b,
            Value::String(s) => {
                s == "true"
                    || s == "mixed"
                    || (prop == "editable" && (s == "plaintext" || s == "richtext"))
            }
            _ => false,
        })
}

fn cdp_subtree_text_preview(node: &Value, by_id: &HashMap<&str, &Value>) -> Option<String> {
    let mut parts = Vec::new();
    let mut stack = vec![node];
    let mut seen = HashSet::new();
    let mut total_chars = 0usize;
    while let Some(cur) = stack.pop() {
        let Some(id) = cur["nodeId"].as_str().filter(|id| seen.insert(*id)) else {
            continue;
        };
        let _ = id;
        if cur["role"]["value"].as_str() == Some("StaticText")
            && let Some(text) = cur["name"]["value"].as_str().map(str::trim)
            && !text.is_empty()
        {
            parts.push(text);
            total_chars += text.chars().count() + 1;
            if total_chars > MAX_VALUE_CHARS {
                break;
            }
        }
        if let Some(children) = cur["childIds"].as_array() {
            for cid in children.iter().rev() {
                if let Some(child) = cid.as_str().and_then(|s| by_id.get(s)) {
                    stack.push(child);
                }
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(truncate_value(&parts.join(" ")))
    }
}

async fn cdp_scan_controls(devtools: &DevTools, tab: &Tab) -> Option<Vec<CachedControl>> {
    let (trees, (viewport, pw_labels)) = tokio::join!(
        cdp_fetch_frame_trees(devtools, &tab.session),
        cdp_page_meta(devtools, &tab.session)
    );
    let trees = trees?;
    let mut raw = Vec::new();
    let mut seen_backend_ids = HashSet::new();
    for frame in &trees {
        let Some(root) = frame.nodes.first() else {
            continue;
        };
        let by_id: HashMap<&str, &Value> = frame
            .nodes
            .iter()
            .filter_map(|n| Some((n["nodeId"].as_str()?, n)))
            .collect();
        let mut stack: Vec<(&Value, bool)> = vec![(root, false)];
        let mut seen_nodes = HashSet::new();
        while let Some((node, in_contenteditable)) = stack.pop() {
            if raw.len() >= MAX_NODES {
                break;
            }
            let Some(nid) = node["nodeId"].as_str().filter(|id| seen_nodes.insert(*id)) else {
                continue;
            };
            let _ = nid;

            let mut child_in_contenteditable = in_contenteditable;
            if !node["ignored"].as_bool().unwrap_or(false) {
                let role_raw = node["role"]["value"].as_str().unwrap_or_default();
                let name = node["name"]["value"]
                    .as_str()
                    .unwrap_or_default()
                    .trim()
                    .to_owned();
                let is_prop_editable = cdp_prop_bool(node, "editable");
                let is_plain_contenteditable = !in_contenteditable
                    && is_prop_editable
                    && matches!(
                        role_raw,
                        "generic" | "GenericContainer" | "Section" | "paragraph"
                    )
                    && (!name.is_empty() || cdp_prop_bool(node, "focusable"));

                let role_opt =
                    cdp_role_label(role_raw).or_else(|| is_plain_contenteditable.then_some("text"));

                if let (Some(role), Some(backend_node_id)) =
                    (role_opt, node["backendDOMNodeId"].as_i64())
                    && seen_backend_ids.insert(backend_node_id)
                {
                    if is_plain_contenteditable {
                        child_in_contenteditable = true;
                    }
                    let editable = matches!(
                        role_raw,
                        "textbox"
                            | "searchbox"
                            | "combobox"
                            | "ComboBoxSelect"
                            | "PopUpButton"
                            | "spinbutton"
                    ) || is_prop_editable;
                    let is_searchbox = role_raw == "searchbox";
                    let secret = editable
                        && (is_secret_editable_name(&name, is_searchbox)
                            || (!name.is_empty() && pw_labels.contains(&name.to_lowercase()))
                            || node["value"]["value"].as_str().is_some_and(|v| {
                                !v.is_empty() && v.chars().all(|c| c == '•' || c == '*')
                            }));
                    let value = (!secret && editable)
                        .then(|| {
                            node["value"]["value"]
                                .as_str()
                                .map(truncate_value)
                                .filter(|v| !v.is_empty())
                                .or_else(|| {
                                    is_plain_contenteditable
                                        .then(|| cdp_subtree_text_preview(node, &by_id))
                                        .flatten()
                                })
                        })
                        .flatten();
                    if !name.is_empty() || value.is_some() || editable || secret {
                        let disabled = cdp_prop_bool(node, "disabled");
                        let mut states: Vec<String> =
                            ["focused", "checked", "selected", "expanded", "pressed"]
                                .into_iter()
                                .filter(|p| cdp_prop_bool(node, p))
                                .map(str::to_owned)
                                .collect();
                        for (flag, label) in [
                            (editable, "editable"),
                            (disabled, "disabled"),
                            (secret, "secret"),
                        ] {
                            if flag {
                                states.push(label.to_owned());
                            }
                        }
                        let id = u32::try_from(raw.len() + 1).unwrap_or(u32::MAX);
                        raw.push(CachedControl {
                            control: Control {
                                id,
                                role: role.to_owned(),
                                name,
                                value,
                                center: None,
                                states,
                                secret,
                            },
                            enabled: !disabled,
                            backend: ControlBackend::Cdp {
                                session: tab.session.clone(),
                                backend_node_id,
                                viewport,
                                in_child_frame: frame.is_child,
                            },
                        });
                    }
                }
            }
            if let Some(children) = node["childIds"].as_array() {
                for cid in children.iter().rev() {
                    if let Some(child) = cid.as_str().and_then(|s| by_id.get(s)) {
                        stack.push((child, child_in_contenteditable));
                    }
                }
            }
        }
    }
    for entry in raw.iter_mut().take(MAX_CDP_BOUNDS) {
        if let ControlBackend::Cdp {
            session,
            backend_node_id,
            viewport,
            in_child_frame,
        } = &entry.backend
        {
            entry.control.center = cdp_node_center(
                devtools,
                session,
                *backend_node_id,
                *viewport,
                *in_child_frame,
            )
            .await;
        }
    }
    Some(raw)
}

async fn cdp_read_text(devtools: &DevTools, tab: &Tab) -> Option<Vec<String>> {
    let (trees, (_, pw_labels)) = tokio::join!(
        cdp_fetch_frame_trees(devtools, &tab.session),
        cdp_page_meta(devtools, &tab.session)
    );
    let trees = trees?;
    let mut lines: Vec<String> = Vec::new();
    let mut seen_backend_ids = HashSet::new();
    for frame in &trees {
        let Some(root) = frame.nodes.first() else {
            continue;
        };
        let by_id: HashMap<&str, &Value> = frame
            .nodes
            .iter()
            .filter_map(|n| Some((n["nodeId"].as_str()?, n)))
            .collect();
        let mut stack = vec![root];
        let mut seen_nodes = HashSet::new();
        while let Some(node) = stack.pop() {
            let Some(nid) = node["nodeId"].as_str().filter(|id| seen_nodes.insert(*id)) else {
                continue;
            };
            let _ = nid;
            let ignored = node["ignored"].as_bool().unwrap_or(false);
            if !ignored {
                let role = node["role"]["value"].as_str().unwrap_or_default();
                let name = node["name"]["value"].as_str().unwrap_or_default().trim();
                let is_editable_input =
                    matches!(role, "textbox" | "searchbox" | "combobox" | "spinbutton")
                        || cdp_prop_bool(node, "editable");
                let is_secret_input = is_editable_input
                    && (is_secret_editable_name(name, role == "searchbox")
                        || (!name.is_empty() && pw_labels.contains(&name.to_lowercase()))
                        || node["value"]["value"].as_str().is_some_and(|v| {
                            !v.is_empty() && v.chars().all(|c| c == '•' || c == '*')
                        }));
                if is_secret_input {
                    // Never descend into a password/secret input's children.
                    continue;
                }
                if matches!(
                    role,
                    "StaticText" | "heading" | "paragraph" | "link" | "button" | "tab" | "menuitem"
                ) {
                    let unique = node["backendDOMNodeId"]
                        .as_i64()
                        .is_none_or(|bid| seen_backend_ids.insert(bid));
                    if unique
                        && !name.is_empty()
                        && !name.chars().all(|c| c == '•')
                        && lines.last().map(String::as_str) != Some(name)
                    {
                        lines.push(name.to_owned());
                    }
                }
            }
            if let Some(children) = node["childIds"].as_array() {
                for cid in children.iter().rev() {
                    if let Some(child) = cid.as_str().and_then(|s| by_id.get(s)) {
                        stack.push(child);
                    }
                }
            }
        }
    }
    Some(lines)
}

// ---------------------------------------------------------------------------
// Native AT-SPI2 Tree Walk (DFS pre-order, direct D-Bus, GTK4 window coords)
// ---------------------------------------------------------------------------

struct NodeInfo {
    role: u32,
    states: Vec<u32>,
    ifaces: Vec<String>,
    name: String,
    children: Vec<(String, OwnedObjectPath)>,
}

async fn fetch_node(conn: &Connection, bus: &str, path: &str) -> Option<NodeInfo> {
    let (role, states, ifaces, name, children) = tokio::join!(
        async {
            dbus_call(conn, bus, path, ACCESSIBLE_IFACE, "GetRole")
                .await?
                .body()
                .deserialize::<u32>()
        },
        async {
            dbus_call(conn, bus, path, ACCESSIBLE_IFACE, "GetState")
                .await?
                .body()
                .deserialize::<Vec<u32>>()
        },
        async {
            dbus_call(conn, bus, path, ACCESSIBLE_IFACE, "GetInterfaces")
                .await?
                .body()
                .deserialize::<Vec<String>>()
        },
        get_name(conn, bus, path),
        async {
            dbus_call(conn, bus, path, ACCESSIBLE_IFACE, "GetChildren")
                .await?
                .body()
                .deserialize::<Vec<(String, OwnedObjectPath)>>()
        },
    );
    Some(NodeInfo {
        role: role.ok()?,
        states: states.unwrap_or_default(),
        ifaces: ifaces.unwrap_or_default(),
        name: name.unwrap_or_default(),
        children: children.unwrap_or_default(),
    })
}

fn is_menu_role(role: u32) -> bool {
    matches!(
        role,
        ROLE_MENU
            | ROLE_MENU_BAR
            | ROLE_MENU_ITEM
            | ROLE_POPUP_MENU
            | ROLE_CHECK_MENU_ITEM
            | ROLE_RADIO_MENU_ITEM
    )
}

fn node_visible(role: u32, states: &[u32], depth: usize) -> bool {
    if has_state(states, STATE_DEFUNCT) {
        return false;
    }
    if depth == 0 {
        return true;
    }
    if is_menu_role(role) {
        return has_state(states, STATE_SHOWING);
    }
    depth == 1
        || matches!(
            role,
            ROLE_APPLICATION
                | ROLE_FRAME
                | ROLE_WINDOW
                | ROLE_DIALOG
                | ROLE_ALERT
                | ROLE_DOCUMENT_WEB
                | ROLE_DOCUMENT_TEXT
        )
        || has_state(states, STATE_SHOWING)
        || has_state(states, STATE_VISIBLE)
}

async fn should_descend_children(conn: &Connection, parent_bus: &str, node: &NodeInfo) -> bool {
    if node.children.is_empty() {
        return false;
    }
    // Unopened menus in LibreOffice/GTK/Qt expose dozens of hidden menu items
    // under each top-level menu bar entry. Only descend when the menu is
    // expanded/selected or its first child is actually showing on screen.
    if matches!(node.role, ROLE_MENU | ROLE_MENU_ITEM)
        && !has_state(&node.states, STATE_EXPANDED)
        && !has_state(&node.states, STATE_SELECTED)
    {
        let (cbus, cpath) = &node.children[0];
        let target_bus = if cbus.is_empty() {
            parent_bus
        } else {
            cbus.as_str()
        };
        let first_showing = dbus_call(
            conn,
            target_bus,
            cpath.as_str(),
            ACCESSIBLE_IFACE,
            "GetState",
        )
        .await
        .and_then(|m| m.body().deserialize::<Vec<u32>>())
        .is_ok_and(|st| has_state(&st, STATE_SHOWING));
        return first_showing;
    }
    true
}

async fn prioritize_app_windows(
    conn: &Connection,
    app_bus: &str,
    children: Vec<(String, OwnedObjectPath)>,
) -> Vec<(String, OwnedObjectPath)> {
    if children.len() <= 1 {
        return children;
    }
    struct WindowEntry {
        idx: usize,
        priority: u8,
        modal_front: bool,
        child: (String, OwnedObjectPath),
    }
    let mut ranked = Vec::with_capacity(children.len());
    for (idx, child) in children.into_iter().enumerate() {
        let target_bus = if child.0.is_empty() {
            app_bus
        } else {
            child.0.as_str()
        };
        let (role_res, state_res) = tokio::join!(
            async {
                dbus_call(
                    conn,
                    target_bus,
                    child.1.as_str(),
                    ACCESSIBLE_IFACE,
                    "GetRole",
                )
                .await?
                .body()
                .deserialize::<u32>()
            },
            async {
                dbus_call(
                    conn,
                    target_bus,
                    child.1.as_str(),
                    ACCESSIBLE_IFACE,
                    "GetState",
                )
                .await?
                .body()
                .deserialize::<Vec<u32>>()
            },
        );
        let role = role_res.unwrap_or(ROLE_WINDOW);
        let states = state_res.unwrap_or_default();
        if has_state(&states, STATE_DEFUNCT) {
            continue;
        }
        let active = has_state(&states, STATE_ACTIVE);
        let modal = has_state(&states, STATE_MODAL);
        let showing = has_state(&states, STATE_SHOWING);
        let is_dialog = matches!(role, ROLE_DIALOG | ROLE_ALERT);
        let modal_front = modal && (active || (showing && is_dialog));
        let priority = if modal && active {
            0
        } else if active && is_dialog {
            1
        } else if modal && showing {
            2
        } else if active {
            3
        } else if showing && is_dialog {
            4
        } else if showing {
            5
        } else {
            6
        };
        ranked.push(WindowEntry {
            idx,
            priority,
            modal_front,
            child,
        });
    }
    if ranked.is_empty() {
        return Vec::new();
    }
    ranked.sort_by(|a, b| a.priority.cmp(&b.priority).then_with(|| b.idx.cmp(&a.idx)));
    if ranked.iter().any(|w| w.modal_front) {
        return ranked
            .into_iter()
            .filter(|w| w.modal_front)
            .map(|w| w.child)
            .collect();
    }
    ranked.into_iter().map(|w| w.child).collect()
}

fn push_children(
    stack: &mut Vec<(String, OwnedObjectPath, usize)>,
    parent_bus: &str,
    children: Vec<(String, OwnedObjectPath)>,
    depth: usize,
) {
    for (cbus, cpath) in children.into_iter().rev() {
        let target = if cbus.is_empty() {
            parent_bus.to_owned()
        } else {
            cbus
        };
        stack.push((target, cpath, depth + 1));
    }
}

async fn collect_controls(
    conn: &Connection,
    root_bus: String,
    root_path: OwnedObjectPath,
) -> Vec<CachedControl> {
    let (mut out, mut stack, mut visited) = (Vec::new(), vec![(root_bus, root_path, 0usize)], 0);
    while let Some((bus, path, depth)) = stack.pop() {
        if visited >= MAX_ATSPI_NODES || out.len() >= MAX_NODES {
            break;
        }
        if depth > MAX_DEPTH {
            continue;
        }
        visited += 1;
        let Some(node) = fetch_node(conn, &bus, path.as_str()).await else {
            continue;
        };
        if !node_visible(node.role, &node.states, depth) {
            continue;
        }
        let has = |iface: &str| node.ifaces.iter().any(|i| i == iface);
        let (has_action, has_editable, has_text, has_component) = (
            has(ACTION_IFACE),
            has(EDITABLE_TEXT_IFACE),
            has(TEXT_IFACE),
            has(COMPONENT_IFACE),
        );
        let meta = role_meta(node.role);
        let editable = has_editable || has_state(&node.states, STATE_EDITABLE);
        let is_container = matches!(
            node.role,
            ROLE_APPLICATION
                | ROLE_FRAME
                | ROLE_WINDOW
                | ROLE_DIALOG
                | ROLE_ALERT
                | ROLE_DOCUMENT_WEB
                | ROLE_DOCUMENT_TEXT
        );
        let interactive = meta.interactive
            || editable
            || (has_action
                && !is_container
                && !meta.non_interactive_text
                && !node.name.trim().is_empty());

        if interactive && depth > 0 {
            let secret = node.role == ROLE_PASSWORD_TEXT
                || (editable && is_secret_editable_name(&node.name, false));
            let value = if has_text && !secret && (editable || meta.value) {
                get_text(conn, &bus, path.as_str())
                    .await
                    .ok()
                    .map(|t| truncate_value(&t))
                    .filter(|t| !t.is_empty())
            } else {
                None
            };
            let center = if has_component {
                get_center(conn, &bus, path.as_str()).await
            } else {
                None
            };
            let enabled =
                has_state(&node.states, STATE_ENABLED) || has_state(&node.states, STATE_SENSITIVE);
            let mut states: Vec<String> = STATE_LABELS
                .iter()
                .filter(|(bit, _)| has_state(&node.states, *bit))
                .map(|(_, label)| (*label).to_owned())
                .collect();
            for (flag, label) in [
                (editable, "editable"),
                (!enabled, "disabled"),
                (secret, "secret"),
            ] {
                if flag {
                    states.push(label.to_owned());
                }
            }
            if !node.name.trim().is_empty() || value.is_some() || editable || secret {
                let id = u32::try_from(out.len() + 1).unwrap_or(u32::MAX);
                out.push(CachedControl {
                    control: Control {
                        id,
                        role: meta.name.to_owned(),
                        name: node.name.trim().to_owned(),
                        value,
                        center,
                        states,
                        secret,
                    },
                    enabled,
                    backend: ControlBackend::AtSpi {
                        bus: bus.clone(),
                        path: path.clone(),
                        has_action,
                        has_editable,
                    },
                });
            }
        }
        if depth == 0 && node.role == ROLE_APPLICATION {
            let ordered = prioritize_app_windows(conn, &bus, node.children).await;
            push_children(&mut stack, &bus, ordered, depth);
        } else if should_descend_children(conn, &bus, &node).await {
            push_children(&mut stack, &bus, node.children, depth);
        }
    }
    out
}

async fn collect_text(
    conn: &Connection,
    root_bus: String,
    root_path: OwnedObjectPath,
) -> Vec<String> {
    let (mut lines, mut stack, mut visited) =
        (Vec::<String>::new(), vec![(root_bus, root_path, 0usize)], 0);
    while let Some((bus, path, depth)) = stack.pop() {
        if visited >= MAX_ATSPI_NODES {
            break;
        }
        if depth > MAX_DEPTH {
            continue;
        }
        visited += 1;
        let Some(node) = fetch_node(conn, &bus, path.as_str()).await else {
            continue;
        };
        let editable = node.ifaces.iter().any(|i| i == EDITABLE_TEXT_IFACE)
            || has_state(&node.states, STATE_EDITABLE);
        if !node_visible(node.role, &node.states, depth)
            || node.role == ROLE_PASSWORD_TEXT
            || (editable && is_secret_editable_name(&node.name, false))
        {
            continue;
        }
        let text = if node.ifaces.iter().any(|i| i == TEXT_IFACE) {
            get_text(conn, &bus, path.as_str())
                .await
                .ok()
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
        } else if role_meta(node.role).text {
            let trimmed = node.name.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        } else {
            None
        };
        if let Some(piece) = text
            && lines.last().map(String::as_str) != Some(piece.as_str())
        {
            lines.push(piece);
        }
        if depth == 0 && node.role == ROLE_APPLICATION {
            let ordered = prioritize_app_windows(conn, &bus, node.children).await;
            push_children(&mut stack, &bus, ordered, depth);
        } else if should_descend_children(conn, &bus, &node).await {
            push_children(&mut stack, &bus, node.children, depth);
        }
    }
    lines
}

// ---------------------------------------------------------------------------
// Shared Matching, Formatting & D-Bus Helpers
// ---------------------------------------------------------------------------

fn normalize_role(s: &str) -> String {
    s.chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_' | '\t'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn role_matches(control_role: &str, filter: &str) -> bool {
    let norm_role = normalize_role(control_role);
    let norm_filter = normalize_role(filter);
    if norm_role.contains(&norm_filter) {
        return true;
    }
    matches!(
        (norm_role.as_str(), norm_filter.as_str()),
        ("text", "textbox" | "searchbox" | "input" | "entry")
            | ("pushbutton", "btn")
            | ("listitem", "option")
    )
}

fn format_lines(lines: Vec<String>) -> Option<String> {
    if lines.is_empty() {
        return None;
    }
    let mut out = String::new();
    for line in lines {
        if !out.is_empty() {
            out.push('\n');
        }
        if out.len() + line.len() > MAX_READ_BYTES {
            out.push_str("… (truncated)");
            break;
        }
        out.push_str(&line);
    }
    Some(out)
}

fn match_by_name(entries: &[CachedControl], query: &str) -> Result<CachedControl, ScreenError> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Err(ScreenError("`name` must not be empty".to_owned()));
    }
    let exact: Vec<&CachedControl> = entries
        .iter()
        .filter(|e| e.control.name.to_lowercase() == q)
        .collect();
    if exact.len() == 1 {
        return Ok(exact[0].clone());
    }
    let matches: Vec<&CachedControl> = if !exact.is_empty() {
        exact
    } else {
        entries
            .iter()
            .filter(|e| e.control.name.to_lowercase().contains(&q))
            .collect()
    };
    match matches.as_slice() {
        [only] => Ok((*only).clone()),
        [] => {
            let available: Vec<String> = entries
                .iter()
                .filter(|e| !e.control.name.is_empty())
                .take(6)
                .map(|e| format!("#{} {:?}", e.control.id, e.control.name))
                .collect();
            let hint = if available.is_empty() {
                "call `controls` to see what is on screen".to_owned()
            } else {
                format!("available controls include: {}", available.join(", "))
            };
            Err(ScreenError(format!(
                "no control matching {query:?}; {hint}"
            )))
        }
        many => {
            let list: Vec<String> = many
                .iter()
                .take(8)
                .map(|e| format!("#{} {} {:?}", e.control.id, e.control.role, e.control.name))
                .collect();
            Err(ScreenError(format!(
                "multiple controls match {query:?}; pass `id` instead: {}",
                list.join(", ")
            )))
        }
    }
}

async fn dbus_call(
    conn: &Connection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
) -> zbus::Result<zbus::Message> {
    conn.call_method(Some(dest), path, Some(iface), method, &())
        .await
}

async fn get_name(conn: &Connection, dest: &str, path: &str) -> zbus::Result<String> {
    let val: zbus::OwnedVariant = conn
        .call_method(
            Some(dest),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(ACCESSIBLE_IFACE, "Name"),
        )
        .await?
        .body()
        .deserialize()?;
    String::try_from(val)
}

async fn get_text(conn: &Connection, dest: &str, path: &str) -> zbus::Result<String> {
    conn.call_method(
        Some(dest),
        path,
        Some(TEXT_IFACE),
        "GetText",
        &(0i32, -1i32),
    )
    .await?
    .body()
    .deserialize()
}

async fn get_center(conn: &Connection, dest: &str, path: &str) -> Option<Point> {
    // WINDOW (1) first: hypr-computer-screen places the active window at (0, 0),
    // so WINDOW coords are exact screen coords on GTK4 Wayland (where SCREEN (0)
    // returns bogus (0, 0, w, h) -> (w/2, h/2)). Fall back to SCREEN (0).
    for coord_type in [1u32, 0u32] {
        let Ok(msg) = conn
            .call_method(
                Some(dest),
                path,
                Some(COMPONENT_IFACE),
                "GetExtents",
                &coord_type,
            )
            .await
        else {
            continue;
        };
        if let Ok((x, y, w, h)) = msg.body().deserialize::<(i32, i32, i32, i32)>()
            && w > 0
            && h > 0
            && let Some(pt) = point_on_screen(x.saturating_add(w / 2), y.saturating_add(h / 2))
        {
            return Some(pt);
        }
    }
    None
}

fn point_on_screen(x: i32, y: i32) -> Option<Point> {
    let (ux, uy) = (u32::try_from(x).ok()?, u32::try_from(y).ok()?);
    (ux < SIZE.0 && uy < SIZE.1).then_some(Point { x: ux, y: uy })
}

async fn do_action_zero(conn: &Connection, dest: &str, path: &OwnedObjectPath) -> bool {
    conn.call_method(
        Some(dest),
        path.as_str(),
        Some(ACTION_IFACE),
        "DoAction",
        &0i32,
    )
    .await
    .ok()
    .and_then(|m| m.body().deserialize::<bool>().ok())
    .unwrap_or(false)
}

async fn set_editable_text(
    conn: &Connection,
    dest: &str,
    path: &OwnedObjectPath,
    text: &str,
) -> bool {
    conn.call_method(
        Some(dest),
        path.as_str(),
        Some(EDITABLE_TEXT_IFACE),
        "SetTextContents",
        &text,
    )
    .await
    .ok()
    .and_then(|m| m.body().deserialize::<bool>().ok())
    .unwrap_or(false)
}

async fn connection_pid(conn: &Connection, bus_name: &str) -> Option<u32> {
    conn.call_method(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        Some("org.freedesktop.DBus"),
        "GetConnectionUnixProcessID",
        &bus_name,
    )
    .await
    .ok()?
    .body()
    .deserialize()
    .ok()
}

fn parent_pid(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn has_state(bits: &[u32], state: u32) -> bool {
    bits.get((state / 32) as usize)
        .is_some_and(|word| word & (1u32 << (state % 32)) != 0)
}

fn has_word(haystack: &str, word: &str) -> bool {
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == word)
}

fn is_secret_editable_name(name: &str, is_searchbox: bool) -> bool {
    if is_searchbox {
        return false;
    }
    let lc = name.to_lowercase();
    if ["search", "filter", "find", "docs", "query"]
        .iter()
        .any(|w| has_word(&lc, w))
    {
        return false;
    }
    [
        "password",
        "passphrase",
        "passcode",
        "secret",
        "api key",
        "apikey",
        "api_key",
        "api-key",
        "access token",
        "auth token",
        "bearer token",
        "private key",
        "credit card",
        "card number",
        "cvv",
        "cvc",
        "pin code",
    ]
    .iter()
    .any(|word| lc.contains(word))
        || has_word(&lc, "pin")
}

fn truncate_value(text: &str) -> String {
    let clean = text.replace('\r', "");
    if clean.chars().count() <= MAX_VALUE_CHARS {
        return clean;
    }
    let mut out: String = clean.chars().take(MAX_VALUE_CHARS).collect();
    out.push('…');
    out
}
