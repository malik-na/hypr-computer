//! Waiting for a page the agent's input sent the browser to. The screen
//! keeps still while a slow server answers, so the usual settle would let a
//! click on a link return with the old page on the screen; this follows the
//! navigation over DevTools instead, as `open_url` does.
//!
//! Only while the browser is the app in front, and only in the agent's own
//! tabs (the ones `open_url` opens pages in). Their events are listened to
//! from before the input. Once the screen has settled after it, a round trip
//! to each tab's page lets any navigation the page's handler of the input
//! started be reported; then, if one of them started loading a new document
//! in its main frame (`Page.frameStartedNavigating` of another document, or
//! `Page.frameRequestedNavigation` in the same tab, for a browser that
//! doesn't report the first), the wait goes on until that navigation's
//! `load` (matched by its loader id, or the one of the document that
//! replaced it), until the main frame stops loading without one (a 204, a
//! download), or until `LOAD_TIME` from the input, whichever is first; then
//! two frames to paint and the usual settle. A move within the page loads no
//! document and is not waited for; neither is input that starts nothing.

use std::sync::Arc;
use std::time::Duration;

use domain::limits::is_browser;
use ports::{InputGate, ScreenError};
use serde_json::json;
use tokio::sync::broadcast::{self, error::RecvError, error::TryRecvError};
use tokio::time::{Instant, timeout};

use crate::browser::{LOAD_TIME, PAINT_TIME, TWO_FRAMES, Tab};
use crate::devtools::{CLOSED, DevTools, Event};
use crate::process::ScreenChild;

/// How long a page may take to answer the round trip after the input: a
/// page that is busy (or shows a dialog) just isn't asked any longer.
const ASK_TIME: Duration = Duration::from_millis(250);
/// How often a wait for a load looks whether its call was stopped.
const POLL: Duration = Duration::from_millis(50);

/// The agent's tabs, listened to from before an input.
pub(crate) struct Watch {
    devtools: Arc<DevTools>,
    tabs: Vec<Tab>,
    events: broadcast::Receiver<Event>,
    /// When the wait for a load started by the input ends.
    deadline: Instant,
    /// The navigation being followed, once one started.
    following: Option<Following>,
}

/// A navigation to a new document in a tab's main frame.
struct Following {
    /// Which of the watch's tabs.
    tab: usize,
    /// The loader of the document it loads, once known.
    loader: Option<String>,
    /// It loaded, or ended without a document.
    done: bool,
}

impl ScreenChild {
    /// A watch on the agent's tabs, if the browser is the app in front.
    /// Nothing waits for it: while `open_url` holds the browser, input
    /// isn't watched.
    pub(crate) async fn watch_navigation(&self) -> Option<Watch> {
        let (devtools, tabs) = self.browser.try_lock().ok()?.as_ref()?.tabs()?;
        let front = self.status().await.ok()?.front?;
        if !self.apps.of(front).is_some_and(|app| is_browser(&app)) {
            return None;
        }
        Some(Watch {
            events: devtools.events(),
            devtools,
            tabs,
            deadline: Instant::now() + LOAD_TIME,
            following: None,
        })
    }

    /// After the input `watch` was made for has settled: if it started a
    /// navigation, waits for its load, or until `gate`'s call is stopped,
    /// then for the new page to be on the screen. A load that doesn't come
    /// in time is no error: the screen shows what there is.
    pub(crate) async fn follow_navigation(
        &self,
        mut watch: Watch,
        gate: &dyn InputGate,
    ) -> Result<(), ScreenError> {
        watch.catch_up();
        for tab in &watch.tabs {
            let _ = watch
                .devtools
                .call_within(
                    ASK_TIME,
                    "Runtime.evaluate",
                    json!({"expression": "0"}),
                    Some(&tab.session),
                )
                .await;
        }
        watch.catch_up();
        let Some(tab) = watch.following.as_ref().map(|f| f.tab) else {
            return Ok(());
        };
        watch.wait(gate).await;
        if let Some(tab) = watch.tabs.get(tab) {
            let paint = watch.devtools.call(
                "Runtime.evaluate",
                json!({"expression": TWO_FRAMES, "awaitPromise": true}),
                Some(&tab.session),
            );
            // A page that can't paint now still gets its turn.
            let _ = timeout(PAINT_TIME, paint).await;
        }
        self.settled(gate).await
    }
}

impl Watch {
    /// Follows the events so far.
    fn catch_up(&mut self) {
        loop {
            match self.events.try_recv() {
                Ok(event) => self.follow(&event),
                Err(TryRecvError::Lagged(_)) => {}
                Err(TryRecvError::Empty | TryRecvError::Closed) => return,
            }
        }
    }

    /// Follows the events until the navigation is done, the deadline, or
    /// `gate`'s call is stopped.
    async fn wait(&mut self, gate: &dyn InputGate) {
        while !self.following.as_ref().is_some_and(|f| f.done) && !gate.stopped() {
            let left = self.deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            match timeout(left.min(POLL), self.events.recv()).await {
                Ok(Ok(event)) => self.follow(&event),
                Ok(Err(RecvError::Lagged(_))) | Err(_) => {}
                Ok(Err(RecvError::Closed)) => return,
            }
        }
    }

    /// Takes in what `event` says about the tabs' main frames.
    fn follow(&mut self, event: &Event) {
        if event.method == CLOSED {
            if let Some(following) = &mut self.following {
                following.done = true;
            }
            return;
        }
        let Some(tab) = self
            .tabs
            .iter()
            .position(|t| event.session.as_deref() == Some(t.session.as_str()))
        else {
            return;
        };
        let main = self.tabs.get(tab).map(|t| t.target.as_str());
        let params = &event.params;
        let in_main = |frame: &serde_json::Value| frame.as_str() == main;
        let ours = self.following.as_mut().filter(|f| f.tab == tab);
        match event.method.as_str() {
            "Page.frameStartedNavigating"
                if in_main(&params["frameId"])
                    && !matches!(
                        params["navigationType"].as_str(),
                        Some("sameDocument" | "historySameDocument")
                    ) =>
            {
                self.following = Some(Following {
                    tab,
                    loader: params["loaderId"].as_str().map(str::to_owned),
                    done: false,
                });
            }
            "Page.frameRequestedNavigation"
                if in_main(&params["frameId"]) && params["disposition"] == "currentTab" =>
            {
                self.following = Some(Following {
                    tab,
                    loader: None,
                    done: false,
                });
            }
            // The document that came of it, or of one that replaced it.
            "Page.frameNavigated" if in_main(&params["frame"]["id"]) => {
                if let (Some(following), Some(loader)) =
                    (ours, params["frame"]["loaderId"].as_str())
                {
                    following.loader = Some(loader.to_owned());
                }
            }
            "Page.lifecycleEvent" if in_main(&params["frameId"]) && params["name"] == "load" => {
                if let Some(following) = ours
                    && following
                        .loader
                        .as_deref()
                        .is_some_and(|loader| params["loaderId"] == loader)
                {
                    following.done = true;
                }
            }
            // Done loading, with a new document or none.
            "Page.frameStoppedLoading" if in_main(&params["frameId"]) => {
                if let Some(following) = ours {
                    following.done = true;
                }
            }
            _ => {}
        }
    }
}
