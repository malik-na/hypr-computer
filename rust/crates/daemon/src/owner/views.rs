//! Live views: each session's screen opens as a window on the user's desktop
//! once the screen is ready and the agent has said its name, [`LIMIT`] at a
//! time, and `hypr-computer watch` takes the user to them.

use std::sync::Arc;

use domain::SessionId;
use domain::control::Reply;
use domain::view::{Effect, Event, LIMIT, title};
use ports::ScreenProcess;
use tokio::sync::oneshot;
use tracing::{info, warn};

use super::{News, State};

impl State {
    pub(super) fn introduce(&mut self, id: SessionId, name: String) {
        if let Some(live) = self.sessions.data_mut(id) {
            live.name = Some(name);
        }
        self.step_view(Event::Named(id));
    }

    /// Steps the views with `event` (`domain::view`, specs/Views.tla) and
    /// does what that says.
    pub(super) fn step_view(&mut self, event: Event<SessionId>) {
        for effect in self.views.step(event) {
            match effect {
                Effect::Open(id) => self.open_view(id),
                Effect::Wait(id) => warn!(
                    "{id}: no live view: at most {LIMIT} agents are shown at once; it gets one \
                     when another agent's session ends"
                ),
            }
        }
    }

    /// Opens session `id`'s view, placed first, and steps the views with how
    /// that went.
    fn open_view(&mut self, id: SessionId) {
        let Some(live) = self.sessions.data_mut(id) else {
            return;
        };
        let (Some(name), Some(screen)) = (&live.name, &live.screen) else {
            self.view_opened(id, Err("its session has no screen".to_owned()));
            return;
        };
        let title = title(name, id);
        let (screen, desktop) = (screen.clone(), self.desktop.clone());
        self.report(id, async move {
            // Placed first, so it never opens in the user's way.
            let opened = match desktop.place_views().await {
                Ok(()) => screen.open_view(title).await.map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            News::View(opened)
        });
    }

    pub(super) fn view_opened(&mut self, id: SessionId, opened: Result<(), String>) {
        match opened {
            Ok(()) => {
                info!("{id}: live view open");
                self.step_view(Event::Opened(id));
            }
            Err(why) => {
                warn!("{id}: no live view: {why}");
                if let Some(live) = self.sessions.data_mut(id) {
                    live.view_failed = Some(why);
                }
                self.step_view(Event::Failed(id));
            }
        }
    }

    /// `hypr-computer watch`: takes the user to the views, and says whose
    /// they are. A view the desktop lost (it restarted, or the user closed
    /// the window) opens again first: opening an open view changes nothing.
    pub(super) fn watch(&self, reply: oneshot::Sender<Reply>) {
        let shown = self.views.shown();
        let shown: Vec<(String, Arc<dyn ScreenProcess>)> = self
            .sessions
            .iter()
            .filter(|(id, _)| shown.contains(id))
            .filter_map(|(id, live)| Some((title(live.name.as_ref()?, id), live.screen.clone()?)))
            .collect();
        if shown.is_empty() {
            let _ = reply.send(Reply::Refused(self.nothing_to_watch()));
            return;
        }
        let waiting = self.views.waiting().len();
        let desktop = self.desktop.clone();
        tokio::spawn(async move {
            if desktop.place_views().await.is_ok() {
                for (title, screen) in &shown {
                    if let Err(e) = screen.open_view(title.clone()).await {
                        warn!("{title}: its live view didn't open again: {e}");
                    }
                }
            }
            let titles: Vec<String> = shown.into_iter().map(|(title, _)| title).collect();
            let answer = match desktop.show_views().await {
                Ok(place) => Reply::Done(format!(
                    "Showing {} on {place}.{}",
                    and_list(&titles),
                    not_shown(waiting)
                )),
                Err(e) => Reply::Refused(format!("Can't show the agents' screens: {e}.")),
            };
            let _ = reply.send(answer);
        });
    }

    fn nothing_to_watch(&self) -> String {
        if self.sessions.open_count() == 0 {
            return "No agent is working, so there is nothing to watch.".to_owned();
        }
        let failed = self
            .sessions
            .iter()
            .find_map(|(_, live)| live.view_failed.clone());
        match failed {
            Some(why) => format!("No agent's screen can be shown: {why}."),
            None => "No agent's screen is ready to watch yet.".to_owned(),
        }
    }
}

/// "a", "a and b", "a, b and c".
pub(super) fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the user isn't shown, if anything.
fn not_shown(waiting: usize) -> String {
    match waiting {
        0 => String::new(),
        1 => format!(" 1 more agent isn't shown: at most {LIMIT} are shown at once."),
        n => format!(" {n} more agents aren't shown: at most {LIMIT} are shown at once."),
    }
}
