//! The screen a tool call gets once the guard lets it through. It asks the
//! owner before every input, so a stop reaches an input in progress
//! (`domain::stop`, specs/Stop.tla), and it ends the call for the guard.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use domain::SessionId;
use domain::profiles::ProfileName;
use domain::stop::{Effect, Event};
use ports::{
    Action, AppCommand, BoxFuture, InputGate, Launched, OpenedPage, Png, Screen, ScreenError,
    ScreenProcess, WebPage,
};
use tokio::sync::{mpsc, oneshot};

use super::Msg;
use super::profiles::Browse;
use super::stops::STOPPED_DURING;
use super::takeover::TOOK_OVER;

pub(super) struct Pass {
    id: SessionId,
    /// The call's number in its session.
    call: u64,
    screen: Arc<dyn ScreenProcess>,
    tx: mpsc::UnboundedSender<Msg>,
    /// The call was told to abort: it gives no more input.
    stopped: AtomicBool,
    /// The call has stepped its `Finish` or `Abort`: the session's call in
    /// progress is no longer this one, so it steps nothing more.
    over: AtomicBool,
    /// It waited for the user to hand the screen back.
    took_over: bool,
}

impl Pass {
    pub(super) fn new(
        id: SessionId,
        call: u64,
        screen: Arc<dyn ScreenProcess>,
        tx: mpsc::UnboundedSender<Msg>,
        took_over: bool,
    ) -> Self {
        Self {
            id,
            call,
            screen,
            tx,
            stopped: AtomicBool::new(false),
            over: AtomicBool::new(false),
            took_over,
        }
    }

    /// Steps the call's `event` in the owner's `Stops`; whether it may give
    /// its input. `Effect::Abort` stops the call.
    async fn step(&self, event: fn(SessionId) -> Event<SessionId>) -> bool {
        if self.over.load(Ordering::SeqCst) {
            return false;
        }
        let (reply, answer) = oneshot::channel();
        if self.tx.send(Msg::Input(event(self.id), reply)).is_err() {
            return false;
        }
        let effects = answer.await.unwrap_or_default();
        if effects.contains(&Effect::Abort(self.id)) {
            self.stopped.store(true, Ordering::SeqCst);
        }
        effects.contains(&Effect::Give(self.id))
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// A stopped call has released what it held: it is over.
    async fn abort(&self) {
        if self.is_stopped() {
            self.step(Event::Abort).await;
            self.over.store(true, Ordering::SeqCst);
        }
    }

    /// The profile the session's browser runs on, the call naming
    /// `profile` or none, as the owner decides; or why the page can't open.
    async fn profile(&self, profile: Option<ProfileName>) -> Browse {
        let (reply, answer) = oneshot::channel();
        let stopping = || "hypr-computer's daemon is stopping.".to_owned();
        self.tx
            .send(Msg::Browse(self.id, profile, reply))
            .map_err(|_| stopping())?;
        answer.await.map_err(|_| stopping())?
    }

    fn refused(&self) -> ScreenError {
        ScreenError("the call was stopped".to_owned())
    }
}

impl InputGate for Pass {
    fn ask(&self, holds: bool) -> BoxFuture<'_, bool> {
        let event = if holds { Event::Press } else { Event::Move };
        Box::pin(async move { !self.is_stopped() && self.step(event).await })
    }

    fn released(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.step(Event::Release).await;
        })
    }
}

impl Screen for Pass {
    fn screenshot(&self) -> BoxFuture<'_, Result<Png, ScreenError>> {
        Box::pin(async move {
            if self.is_stopped() {
                return Err(self.refused());
            }
            self.screen.screenshot().await
        })
    }

    fn act(&self, action: Action) -> BoxFuture<'_, Result<(), ScreenError>> {
        Box::pin(async move {
            if self.is_stopped() {
                return Err(self.refused());
            }
            let acted = self.screen.act_gated(action, self).await;
            self.abort().await;
            acted
        })
    }

    /// Starting an app changes the screen as an input does, so it is asked
    /// for as one.
    fn launch(&self, app: AppCommand) -> BoxFuture<'_, Result<Launched, ScreenError>> {
        Box::pin(async move {
            if !self.ask(false).await {
                self.abort().await;
                return Err(self.refused());
            }
            self.screen.launch(app).await
        })
    }

    /// Opening a page changes the screen as an input does, so it is asked
    /// for as one.
    fn open_page(&self, mut page: WebPage) -> BoxFuture<'_, Result<OpenedPage, ScreenError>> {
        Box::pin(async move {
            (page.profile, page.lock) = match self.profile(page.profile).await {
                Ok(Some((name, lock))) => (Some(name), Some(lock)),
                Ok(None) => (None, None),
                Err(why) => return Err(ScreenError(why)),
            };
            if !self.ask(false).await {
                self.abort().await;
                return Err(self.refused());
            }
            self.screen.open_page(page).await
        })
    }

    fn front_app(&self) -> BoxFuture<'_, Option<String>> {
        self.screen.front_app()
    }

    fn end_call(&self) -> BoxFuture<'_, Option<String>> {
        Box::pin(async move {
            // A call that failed holding something can't release it any more:
            // its screen broke.
            for event in [Event::Release, Event::Finish] {
                if !self.is_stopped() {
                    self.step(event).await;
                }
            }
            self.abort().await;
            self.over.store(true, Ordering::SeqCst);
            self.is_stopped().then(|| STOPPED_DURING.to_owned())
        })
    }

    fn note(&self) -> Option<String> {
        self.took_over.then(|| TOOK_OVER.to_owned())
    }
}

impl Drop for Pass {
    /// A call that never ended (its task panicked, or nobody took the pass)
    /// mustn't keep its session's next calls waiting.
    fn drop(&mut self) {
        if !self.over.load(Ordering::SeqCst) {
            let _ = self.tx.send(Msg::Dropped(self.id, self.call));
        }
    }
}
