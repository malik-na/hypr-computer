# Specs

Formal models of the stateful parts of the Rust rewrite, written in TLA+ and checked by TLC on every pull request.

A spec describes what a part may do, step by step, and the properties that must hold whatever the order of events. TLC tries every order. When a property can break, it prints the shortest run of events it found that breaks it.

## The rule

**Every stateful part gets a spec here before its code is written.** The spec must come with at least one buggy variant taken from a real bug, and TLC must fail on that variant: a spec that has never caught a bug proves nothing.

For a new part:

1. Write `specs/<Part>.tla` and `specs/<Part>.cfg`. Name the actions the way the Rust events will be named. Keep the constants small enough for TLC to finish in seconds.
2. Add a switch (a `BOOLEAN` constant, `FALSE` in the correct design) for each real bug, used in one place in the spec, next to a comment that says what the bug was.
3. Add `specs/<Bug>.cfg` for each switch: the correct config with only that switch set to `TRUE`. It may use fewer sessions, which keeps the counterexample short. `check.sh` refuses any other difference, so a bug is always checked against the same properties as the correct design.
4. Add one line per config to the list at the bottom of `check.sh`, naming the property each bug must violate.
5. Add the part to this README: what it covers, what it leaves out, and the Rust names.

## Run it

```bash
specs/check.sh
```

It needs Java 11 or newer (`JAVA=/path/to/java` to pick one). It downloads `tla2tools.jar` 1.7.4 once into `specs/.tools/` and checks its SHA-256. It exits non-zero if a correct spec fails, or if a buggy variant passes or fails on a different property than the one it names.

## SessionLifecycle

`SessionLifecycle.tla` models one daemon and its sessions. An agent connects, the daemon starts a screen process for it, verifies that the screen is ready, serves tool calls on it, and tears the session down when the agent's connection closes or the screen fails or crashes. The agent can go away at any moment, including while the screen is still starting.

The model keeps apart what the daemon believes (`session`) and what is true in the world (`conn`, `screen`, `apps`). Both past bugs lived in the gap between the two.

### Properties

| Property | In plain words |
| --- | --- |
| `ToolCallOnlyOnReadyScreen` | A tool call is served only on a screen that is verified ready |
| `NoScreenWithoutSession` | No screen process and no app exists for a session that is gone |
| `NoSessionWithoutAgent` | A session whose agent is gone is being torn down, or is gone too |
| `TeardownAtMostOnce` | Teardown is started at most once per session |
| `DaemonNeverStuck` | Every session always has a next step, and a teardown never waits for the agent |
| `SessionsAreIndependent` | A step of one session, teardown included, never changes another session |
| `ResourcesEventuallyReleased` | Every session that was disconnected or has failed gets its screen and apps removed |
| `StartingSessionBecomesReady` | A session whose agent stays connected, and whose screen neither fails nor crashes, becomes ready |

The last two say that something happens in the end. They hold only under the assumptions in `Fairness`: a screen that is spawning comes up, a screen that is up settles, the daemon's readiness check notices it, and the daemon carries out every teardown step. Nothing is assumed about agents: they may connect, call and disconnect at any time, or never.

### The two bugs it catches

| Config | The real bug | Property it violates |
| --- | --- | --- |
| `HandOffEarly.cfg` | The prototype handed the screen to the agent as soon as its process answered. Focus could still sit on an output with no workspace, and an app launched then never got a window. | `ToolCallOnlyOnReadyScreen` |
| `CleanupDependsOnDyingProcess.cfg` | The Python server removed its display in its own signal handler. When the handler didn't run, the display was left behind. | `ResourcesEventuallyReleased` |

The second switch changes only `Fairness`. That is how TLA+ says who does the cleanup: the daemon kills the process groups itself, so the cleanup is guaranteed. A process that is dying guarantees nothing.

### Reading a counterexample

`check.sh` prints the run that TLC found. For `HandOffEarly`, shortened here to the variables that matter:

```
Error: Invariant ToolCallOnlyOnReadyScreen is violated.
State 2: <Connect>
/\ session = (s1 :> "Starting")      /\ screen = (s1 :> "Spawning")
State 3: <ScreenStarted>
/\ session = (s1 :> "Ready")         /\ screen = (s1 :> "Unsettled")
State 4: <ToolCall>
/\ session = (s1 :> "Ready")         /\ screen = (s1 :> "Unsettled")     /\ apps = (s1 :> "NoWindow")
```

- Each `State` is the world after one step. The name in `< >` is the action that led to it.
- `s1 :> "Ready"` means: for session `s1`, the value is `"Ready"`.
- Read down one variable at a time and look for the step where belief and world part. Here it is state 3: the daemon says `Ready` while the screen is still `Unsettled`.
- A liveness counterexample ends with `Stuttering` (from here on, nothing more has to happen) or `Back to state N` (this loop can repeat for ever). The last state shows what is never cleaned up. For `CleanupDependsOnDyingProcess` it is `session = "TearingDown"` with `screen = "Settled"`: the agent is gone, and its screen stays.
- TLC doesn't name a violated liveness property. `check.sh` proves which one it is by checking that the same config passes without it.

### Rust names

The Rust state machine is one pure function, `domain::lifecycle::step(state, event) -> (state, Option<Effect>)`: each action emits at most one effect. It holds only `session`. The other variables are the world, as the adapters see it.

| `session` in the spec | Rust |
| --- | --- |
| `"Absent"` | `SessionState::Absent`: the state a new session id starts in. A session that reaches it again is dropped; ids are never reused |
| `"Starting"` | `SessionState::Starting` |
| `"Verifying"` | `SessionState::Verifying` |
| `"Ready"` | `SessionState::Ready` |
| `"TearingDown"` | `SessionState::TearingDown` |

| Action in the spec | Rust event | State change | Effects |
| --- | --- | --- | --- |
| `Connect` | `Event::Connect` | none → `Starting` | `Effect::SpawnScreen` |
| `ScreenStarted` | `Event::ScreenStarted` | `Starting` → `Verifying`. `TearingDown` stays | `Effect::VerifyScreen`. None in `TearingDown` |
| `ScreenSettles` | none: the world | | |
| `ScreenReady` | `Event::ScreenReady`, sent only after the readiness check passed | `Verifying` → `Ready` | none |
| `ScreenFailed` | `Event::ScreenFailed`: no start, or no pass, in time | `Starting`, `Verifying` → `TearingDown` | `Effect::Teardown` |
| `ScreenCrashed` | `Event::ScreenCrashed`: the process exited on its own | `Starting`, `Verifying`, `Ready` → `TearingDown` | `Effect::Teardown` |
| `ToolCall` | `Event::ToolCall` | `Ready` stays | `Effect::ServeToolCall`. In any other state, the state stays and the effect is `Effect::RejectToolCall` |
| `Disconnect` | `Event::Disconnect` | `Starting`, `Verifying`, `Ready` → `TearingDown`. `TearingDown` stays | `Effect::Teardown`. None in `TearingDown` |
| `ScreenStopped`, `AppsStopped` | none: the world. This is what `Effect::Teardown` does | | |
| `TeardownDone` | `Event::TeardownDone`, sent only after the screen process and the apps are seen to be gone | `TearingDown` → `Absent` | `Effect::CloseConnection`, harmless if the agent already disconnected |

- `teardowns` counts `Effect::Teardown` per session.
- An event that the spec doesn't allow in a state changes nothing and emits no effect, except a reply to the caller. Examples: `ToolCall` before `Ready` (`Effect::RejectToolCall`), `ScreenCrashed` during `TearingDown`, any event for a session that is gone.
- `Effect::Teardown` must not depend on the screen process or the agent doing anything. That is the `CleanupDependsOnDyingProcess` bug.

`rust/crates/domain/tests/lifecycle_spec.rs` property-tests `step` against the invariants above, over random orders of events; it fails on both buggy variants when they are put back into `step`.

### Left out

- **Take-over, stop and the notification.** Each gets its own spec. Take-over and stop attach at `ToolCall`: both add a condition under which a `Ready` session doesn't serve. The notification attaches at `ScreenReady` (it appears) and `TeardownDone` (it goes away).
- **The daemon's own start and exit.** The model has one daemon that is always there.
- **The delay between an event and the daemon seeing it.** A closed connection and an exited process are reported by the kernel, so each is one step here. A tool call that arrives in between fails with an error and isn't served.
- **What a tool call does.** Every call is the worst case for a screen that isn't ready: it launches an app.
- **Restarting a screen.** A screen that fails or crashes ends its session. The agent connects again and gets a new one.
- **Shared names.** Display names, runtime folders and browser profiles are assumed to be unique per session.
- **A limit on sessions.** `Sessions` is the number of slots in the model, not a limit of the daemon.

## Stop

`Stop.tla` models the user stopping agents and letting them go on. `hypr-computer stop` stops every agent, and every agent that connects until `hypr-computer resume`. `hypr-computer stop <agent>` stops one, and `hypr-computer resume <agent>` resumes one. A stopped agent's tool calls are refused, screenshots included, with "Stopped by the user", and its screen stays so the user can look at it.

Tool calls arrive at any time, and a stop can arrive in the middle of one. The dangerous call is one that holds a button or key down across several inputs, like a drag: a press, moves, a release. The model gives each session at most one call at a time, which is admitted, may press, may move up to `Moves` times with the button held, and releases.

The session lifecycle is `SessionLifecycle`'s; here a session is only gone (`"Absent"`) or open with a ready screen (`"Open"`), and the spec attaches at its `ToolCall`.

### Properties

| Property | In plain words |
| --- | --- |
| `NoCallServedWhileStopped` | Once a session's stop has reached the daemon, and until it is resumed, no call of it is let through and its screen gets no input from it but the release of what it holds |
| `StoppedMeansReleased` | When `hypr-computer stop` answers, the session has no call in progress and holds no button or key |
| `OnlyInputHolds` | Only a call that is giving input holds a button or key |
| `StoppedScreenStays` | A session is open exactly while its screen is up: stopping never takes the screen away |
| `RunningSessionServes` | A running session with nothing in progress serves its next call: resume makes it serve again |
| `SessionsAreIndependent` | A step of one session, stopping and resuming it included, never changes another; only stop and resume of all change several |
| `StopAllHoldsForNewAgents` | While `hypr-computer stop` (all) is in force, an agent that connects starts stopped: it can't get out of a stop by reconnecting |
| `OnlyDisconnectEndsScreen` | A screen goes only when its agent's connection closes |
| `StopTakesEffect` | `hypr-computer stop` always answers: a stopping session becomes stopped, unless it is resumed or ends first |
| `StoppedInputIsReleased` | An input in progress ends released when its session is stopped |

The last two hold under the assumptions in `Fairness`: a call in progress ends (the screen finishes it without waiting for the agent), a stopped call releases what it holds, and a stopping session whose call is over becomes stopped. Nothing is assumed about agents and the user.

### The bug it catches

| Config | The real bug | Property it violates |
| --- | --- | --- |
| `CheckStopOnlyAtStart.cfg` | Until v0.6, the Python server's drag checked the stop file once, before pressing. A stop during the drag let it move on to its end with the button held. Fixed by re-checking at every step and releasing in `finally`. | `NoCallServedWhileStopped` |

TLC's counterexample: an agent connects, a call is admitted (`ToolCall`), the user runs `hypr-computer stop` (`StopAll`: `run` becomes `"Stopping"` but `call` stays `"Admitted"`), and the call presses anyway (`Press`: `held` becomes `TRUE` and `served` records it).

### Rust names

The Rust state machine is `domain::stop::Stops<K>`, keyed by session id, with one pure `step(&mut self, Event<K>) -> Vec<Effect<K>>`; the top of `rust/crates/domain/tests/stop.rs` documents it in full. It holds `run` (`Run`), `call` (`Call`) and `stopNew` (`stop_new()`). `session` and `screen` are the lifecycle's, `held` and `moved` are the world; `served` is the model's record of a violation.

| Action in the spec | Rust event | Effect |
| --- | --- | --- |
| `Connect`, `Disconnect` | `Event::Connect`, `Event::Disconnect`, at the lifecycle's: a new session is `Stopped` while stop-all is in force | none |
| `ToolCall` | `Event::ToolCall`, from the guard, `Registry::call` | `Effect::Admit`, or `Effect::Refuse` ("Stopped by the user") for a session that isn't running |
| `Press`, `Move` | `Event::Press`, `Event::Move`, asked before each input; a call may give several | `Effect::Give`, or `Effect::Abort` once the call is stopped |
| `Release`, `Finish` | `Event::Release` once nothing is held, `Event::Finish` when the call is done | none, or `Effect::Abort` once the call is stopped |
| `Stop`, `StopAll` | `Event::Stop`, `Event::StopAll`: `hypr-computer stop <agent>`, `hypr-computer stop`; both also stop the call in progress | `Effect::Stopped` for each session with nothing in progress |
| `Abort` | `Event::Abort`, once the stopped call has released what it held | `Effect::Stopped` if its session is stopping |
| `Stopped` | no event of its own: it happens in the step of the `Stop`, `StopAll` or `Abort` that leaves nothing in progress | `Effect::Stopped`: `hypr-computer stop` answers |
| `Resume`, `ResumeAll` | `Event::Resume`, `Event::ResumeAll`: `hypr-computer resume <agent>`, `hypr-computer resume` | none |

Events the spec doesn't allow in a state, and events for a session that is gone, change nothing and emit no effect, except the answers above. `rust/crates/domain/tests/stop_spec.rs` property-tests `step` against every property above, the two liveness ones bounded: a stopped call is told to abort at its next input, and a stopping session is stopped once it reports the release. It fails when the `CheckStopOnlyAtStart` bug is put back into `step`.

### Left out

- **The lifecycle.** Starting screens, readiness and teardown are `SessionLifecycle`'s; a session here is gone or ready.
- **How an agent is named.** `<agent>` picks sessions; the model stops one slot at a time.
- **A stop that outlives the daemon.** The model has one daemon that is always there. A stop is in the daemon's memory; with no daemon, no agent is working.
- **Several calls of one session at once.** The model gives a session one call at a time. With several in flight, each is a call in progress here: a stop stops every one of them.

## TakeOver

`TakeOver.tla` models the user taking over an agent's screen and handing it back. Live views are watch-only. Clicking into one, or `hypr-computer take <agent>`, takes that agent's screen over: the user's pointer and keys go to it, the view shows a banner, and the user's clipboard is shared with it. The agent's tool calls wait meanwhile; they aren't refused. Escape twice in the view, or `hypr-computer give`, hands back: the clipboards part, and a call that waited runs, once.

The danger is in the overlaps. A call can be giving input (a drag, long text) when the user clicks in, and the user's input must then wait for it to end, or the two mix on the screen. The two ways of handing back, and the session ending, must each undo everything the take-over did. The model gives each session at most one call at a time, which either runs (`"Running"`, giving input until it ends) or waits (`"Waiting"`).

The session lifecycle is `SessionLifecycle`'s; here a session is only gone (`"Absent"`) or open with a ready screen (`"Open"`), and the spec attaches at its `ToolCall`, as `Stop` does, independently of it.

### Properties

| Property | In plain words |
| --- | --- |
| `AgentAndUserNeverInterleave` | While the user has the screen, no call of the agent's is giving it input |
| `WaitingOnlyWhileTakenOver` | A call waits only while the screen is taken over: handing back, either way, lets it go on at once |
| `ResumedAtMostOnce` | A call that waited runs once |
| `ClipboardOnlyDuringTakeOver` | The user's clipboard is shared with a screen only while the user has that screen |
| `OneTakeOverAtATime` | One screen at a time is taken over |
| `EndedSessionLeavesNothing` | A session that ended, during a take-over or not, leaves no take-over, no call and no shared clipboard behind |
| `SessionsAreIndependent` | A step of one session never changes another |
| `OnlyTheUserHandsBack` | A take-over ends only by Escape twice, `hypr-computer give`, or the session ending: never by anything the agent does |
| `OnlyTheUserTakesOver` | Only the user's click or `hypr-computer take` takes a screen over |
| `TakeOverTakesEffect` | A click into the view always gets the user the screen, unless they hand back or the session ends first: an agent that keeps calling can't keep the user out |

The last holds under the assumptions in `Fairness`: a running call ends (the screen gives its input without waiting for the agent), and once nothing is in progress the user who clicked in gets the screen. Nothing is assumed about agents and the user; in particular the user may keep a screen for ever, and a waiting call is answered only when they hand back.

### The bugs it catches

| Config | The bug | Property it violates |
| --- | --- | --- |
| `TakeOverMidCall.cfg` | The click takes over at once, while the agent's drag or text is still giving input. The user's pointer and keys land between the agent's inputs, and the agent's drag ends wherever the user moved. The live-view prototype's version of it: the host's pointer leaked into the nested compositor while it hovered the view. | `AgentAndUserNeverInterleave` |
| `AdmitWhileTaking.cfg` | The guard lets calls through until the user actually has the screen. An agent that keeps calling always has a call in progress, so the user's click never takes effect. | `TakeOverTakesEffect` |
| `EscapeForgetsWaitingCall.cfg` | Two code paths hand back; only `hypr-computer give` wakes the waiting call. After Escape twice the agent's call waits for ever. | `WaitingOnlyWhileTakenOver` |
| `ClipboardKeptOnHandBack.cfg` | The clipboards stay joined after the hand-back, so the agent's apps can read what the user copies next: a password, a 2FA code. | `ClipboardOnlyDuringTakeOver` |
| `EndKeepsTakeOver.cfg` | The daemon forgets a session that ends during a take-over, but not that the user took it over. The gone session holds the take-over, and a click into another agent's view does nothing. | `EndedSessionLeavesNothing` |

TLC's counterexample for `TakeOverMidCall`: an agent connects, its call starts running (`ToolCall`), and the user clicks into the view (`TakeOver`): `control` becomes `"User"` while `call` is still `"Running"`.

### Rust names

The Rust state machine is `domain::takeover::TakeOvers<K>`, keyed by session id, with one pure `step(&mut self, Event<K>) -> Vec<Effect<K>>`; the top of `rust/crates/domain/tests/takeover.rs` documents it in full. It holds `control` (`Control`) and `call` (`Call`), and which key the user pressed last, for Escape twice. `session` is the lifecycle's, `clip` is the world: the clipboards are joined from the `TakenOver(k)` effect to the `Given(k)` effect. `resumed` is the model's record.

| Action in the spec | Rust event | Effect |
| --- | --- | --- |
| `Connect`, `Disconnect` | `Event::Connect`, `Event::Disconnect`, at the lifecycle's | `Effect::Given` if the session was taken over |
| `ToolCall` | `Event::ToolCall`, from the guard, `Registry::call` | `Effect::Admit`, or `Effect::Wait` while the screen is taken over |
| `Finish` | `Event::Finish`, when the call has given all its input | `Effect::TakenOver` if the user clicked in meanwhile |
| `TakeOver` | `Event::Click` (the user presses a button in the view while it is watch-only), `Event::Take` (`hypr-computer take <agent>`) | `Effect::TakenOver`, or none until the call in progress ends; `Effect::Given` (and `Effect::Resume`) for another screen taken over first |
| `Granted` | no event of its own: it happens in the step of the `Click`, `Take` or `Finish` that leaves nothing in progress | `Effect::TakenOver`: the banner shows, the clipboards are joined |
| `EscapeTwice` | the second of two `Event::Key(k, Key::Escape)` in a row while the user has the screen | `Effect::Given`, and `Effect::Resume` for a waiting call |
| `Give` | `Event::Give` (`hypr-computer give`) | `Effect::Given`, and `Effect::Resume` for a waiting call |
| none: the user's input | `Event::Click`, `Event::Pointer`, `Event::Key` while the user has the screen | `Effect::Forward`: give it to the screen |

Events the spec doesn't allow in a state, and events for a session that is gone, change nothing and emit no effect. `rust/crates/domain/tests/takeover_spec.rs` property-tests `step` against every property above, `TakeOverTakesEffect` bounded: a session the user clicked into is theirs once its call reports `Finish`. It fails on each of the five bugs when it is put back into `step`.

### Left out

- **The lifecycle.** Starting screens, readiness and teardown are `SessionLifecycle`'s; a session here is gone or ready.
- **Stop.** A stopped session refuses its calls whether or not the user has its screen; `Stop` covers that, and the two attach at `ToolCall` independently.
- **The user's input itself.** The model has no step for it: the user's input reaches the screen exactly while `control` is `"User"`. The Rust state machine says so with `Effect::Forward`. A button or key the user still holds when they hand back is released by the hand-back.
- **Which Escapes count.** Escape twice is one step here. In Rust the first Escape goes to the screen and the second hands back; any other key or click between them starts the count again.
- **Time.** A call may wait as long as the user keeps the screen; an agent's client may give up on it, which is a disconnect or nothing.

## Notice

`Notice.tla` models the notice that tells the user an agent is at work. Each session gets one desktop notification from the notification service on the session bus (`org.freedesktop.Notifications`). It names the agent and says where to watch it, and stays until the user presses OK or Stop. Stop stops that agent and no other, with `Stop`'s stop, as `hypr-computer stop <agent>` does. When the session ends, its notice is replaced by a short-lived "done" notice. When the service fails, or doesn't answer in time, the host desktop shows its own notice instead, which goes away by itself.

The service is another program: it answers when it likes, or never ("Hung"), or fails at once ("Down": no service, or no session bus). It may keep a notification on screen after its sender closes it, as Omarchy's shell does. The daemon asks for the notice once; when the answer is late, it falls back to the host's notice but goes on waiting, so that it can take the service's notice, or replace it with "done" if the session has ended meanwhile.

The session lifecycle is `SessionLifecycle`'s, and the stop is `Stop`'s: here a session is new, open (its agent has said its name) or gone, and `stopped` is only whether the daemon stopped it. Session ids aren't reused, and a session's notice is named by its session.

### Properties

| Property | In plain words |
| --- | --- |
| `AtMostOneNotice` | A session has at most one notice on screen that stays until the user answers it |
| `NoNoticeOutlivesItsSession` | Once a session has ended, its notice is on screen only while the daemon's request to take it off is on its way, or while the daemon still waits for its id to replace it |
| `StopOnlyItsOwn` | Stop on a notice stops its own session and no other |
| `StopOnlyLive` | The daemon stops only a session that is open |
| `UserIsTold` | An open session's notice is shown, by the service or by the host desktop, unless the session ends first |
| `NoticeGoes` | A notice whose session has ended goes, even if its id came late |
| `StopTakesEffect` | Stop on a notice stops its session, unless the session ends first |

The last three hold under the assumptions in `Fairness`: a service that is up shows the notice and one that is down fails (a hung one never does anything), the service's answers and the user's reach the daemon, the daemon's timer fires, and the service replaces or closes a notice when asked. Nothing is assumed about agents and the user.

TLC checks two sessions (about 10,000 states, a second); three take minutes and find nothing more, since sessions only meet through `StopStopsAll`. Each session opens and ends once, so a run can end: the configs set `CHECK_DEADLOCK FALSE`.

### The bugs it catches

| Config | The real bug | Property it violates |
| --- | --- | --- |
| `CloseOnEnd.cfg` | The Python server's first notice (78fb1c2) was closed when the server exited. Omarchy's shell keeps a notification on screen after its sender closes it, until its own time runs out, and the notice's never does. Fixed before v0.8.0 (e92614e) by replacing it with "AI agent done", which expires in 4 s. | `NoNoticeOutlivesItsSession` |
| `ForgetLateAnswer.cfg` | In the Python server (v0.8.0, `close_notice`), a server that exits before notify-send has printed the notice's id only stops notify-send, and the notice, which never expires, stays on screen. | `NoNoticeOutlivesItsSession` |
| `WaitForever.cfg` | The Python server's first notice (78fb1c2) waited for notify-send as long as it took. With no notification service to reach, notify-send doesn't fail but hangs, and no notice appeared. Fixed before v0.8.0 (d2d3d50): 3 s, then Hyprland's notice. | `UserIsTold` |
| `StopStopsAll.cfg` | The Python server's "Stop agent" (v0.8.0) stops every agent, as `hypr-computer stop` does. #29 asks for Stop to affect only its own session. | `StopOnlyItsOwn` |

TLC's counterexamples: `CloseOnEnd`: an agent connects, the service shows its notice and the daemon learns its id, the agent disconnects and the daemon closes the notice, and the service keeps it. `ForgetLateAnswer`: an agent connects and disconnects before the service has taken the Notify call; the service then shows the notice, which nobody will replace. `WaitForever`: an agent connects to a hung service, and nothing happens, ever. `StopStopsAll`: an agent's notice is shown, the user presses Stop, a second agent connects, and the daemon stops both.

### Rust names

The Rust state machine is `domain::notice::Notices<K, N>`, keyed by session id `K`, with the service's notification ids `N`, and one pure `step(&mut self, Event<K, N>) -> Vec<Effect<K, N>>`; the top of `rust/crates/domain/tests/notice.rs` documents it in full. It holds `notice` (`Notice<N>`, whose `Shown` carries the id); the other variables are the world, or the session's and the stop's.

| Action in the spec | Rust event | Effect |
| --- | --- | --- |
| `Connect` | `Event::Connect(k)`: the session is open and its agent has said its name | `Effect::Show(k)`: ask the service for the notice, and start the timer |
| `Disconnect` | `Event::Disconnect(k)` | `Effect::Done(k, n)` for a notice shown with id `n` |
| `Shown` | `Event::Shown(k, n)`: Notify answered `n` | `Effect::Done(k, n)` if the session has ended |
| `Failed` | `Event::Failed(k)`: Notify failed | `Effect::Host(k)`: the host desktop shows its notice, unless it has |
| `Timeout` | `Event::Timeout(k)`: the timer fired | `Effect::Host(k)` while still asking |
| `Answer` | `Event::Answer(n, a)`: `ActionInvoked(n, "ok" or "stop")`, or `NotificationClosed(n, _)` | `Effect::Stop(k)` for Stop on session `k`'s shown notice: `stop::Event::Stop(k)` |
| `ServiceShows`, `ServiceFails`, `ServiceReplaces`, `ServiceCloses`, `DoneExpires`, `UserAnswers` | the world: the notification service and the user | |

Events the spec doesn't allow in a state, and events for a session that is unknown, change nothing and emit no effect. `rust/crates/domain/tests/notice_spec.rs` property-tests `step` against every property above, playing the service and the user, the liveness ones bounded: once its answer or its timer has come, a session's user has been told, and once every answer has come, no notice of an ended session is left. It fails when any of the four bugs is put back into `step`.

### Left out

- **What the notice says, and the host desktop's notice.** The texts, and how the host desktop shows its notice, are the daemon's; the black-box tests in `rust/tests/spec29/` pin them down.
- **A daemon that dies.** A daemon killed with SIGKILL can't replace its notices. One stopped with SIGTERM ends its sessions first, so their notices are replaced.
- **OK and closing.** They only take the notice away; the model doesn't tell them apart. After either, and after Stop, the session's end shows no "done": there is no notice left to replace.
- **Resume.** A session stopped from its notice is resumed with `hypr-computer resume`, which is `Stop`'s; the notice isn't shown again.

## Limits

`Limits.tla` models the limits the user puts on agents with `hypr-computer allow`, and the block on password managers, which is always on. Out of the box an agent may do anything on its own screen except use a password manager. `hypr-computer allow` limits every agent to the apps it names, to the websites it names, or to looking only (read-only), for a set time (`--for`) or until `hypr-computer allow --off`. Each `allow` replaces the limits before it. A refused call is a tool error that tells the agent to ask the user.

The user sets limits at any time, the clock runs, and agents call tools at any time. The browser's requests go through a proxy in the daemon, and the page it shows can send it anywhere (a redirect, a link, a request of its own). An app on the screen can start a password prompt at any time (gpg starts pinentry), including while a screenshot is being taken.

A tool call is one step here: the guard admits or refuses it, and an admitted call does what it does. `Stop.tla` covers what happens during a call. A screenshot is two steps, its start and its end, so that a window can appear in between.

### Properties

| Property | In plain words |
| --- | --- |
| `CallsKeepToLimits` | Every call the guard admits is one the limits in force at that moment allow: a limit set mid-session applies to the next call |
| `RefusedOnlyIfForbidden` | Every call those limits allow is admitted: no limit refuses more than it says, and an expired limit stops applying |
| `OnlyListedSitesReached` | No request of the browser reaches a site the limits in force don't list: not the page asked for, a redirect from it, nor a request the page makes |
| `PasswordManagerNeverShown` | No screenshot ever holds a password manager's window |
| `PasswordManagerNeverUsed` | No password manager is launched or given input, whatever the user allowed |
| `ReadOnlyOnlyLooks` | In read-only mode an agent only looks |
| `BrowserOnlyThroughOpenUrl` | The browser is started only by `open_url`, pointed at the proxy, never by `launch_app` |
| `NoLimitAllowsAll` | With no limit in force, everything is allowed but a password manager and launching the browser |

The first two together say the guard decides exactly as the limits say. The next four state the rules on their own, so that a mistake in `Permits`, which both sides of the first two share, is still caught. There is no liveness property: every limit is checked when it is used.

### The bugs it catches

| Config | The bug | Property it violates |
| --- | --- | --- |
| `HideOnlyBeforeCapture.cfg` | v0.8 (fde9289) painted deny-listed windows black in each screenshot, looking for them when the capture began. A password manager that appeared or moved during the capture was in the picture; e6d3101 fixed it by looking again afterwards. Here, the screen never maps such a window. | `PasswordManagerNeverShown` |
| `ExpiredLimitStillApplies.cfg` | v0.8's `hypr-computer allow --for` (d7f3efe): once the time was up, agents could only read the screen until the user renewed or removed the grant. For v1.0 the owner decided that an expired limit stops applying. | `RefusedOnlyIfForbidden` |
| `LimitsReadAtConnect.cfg` | Not a past bug, the shape #31 warns of: the guard reads the limits once, when the session starts, so a limit set mid-session never applies to it. | `CallsKeepToLimits` |
| `CheckOnlyRequestedUrl.cfg` | Not a past bug, the shape #32 warns of: only the URL given to `open_url` is checked, so a redirect, a link or a page's own request reaches a site that isn't listed. | `OnlyListedSitesReached` |

TLC's counterexample for `HideOnlyBeforeCapture`: an agent launches an app, takes a screenshot (`ToolCall`: `capturing` becomes `TRUE`, `hidden` is `{}`), the app opens its window, starts a password prompt (`Spawn`), whose window maps (`MapWindow`), and the capture ends (`CaptureDone`) with `picture = {"vault"}`.

### Rust names

The rules are `domain::limits`, pure; the top of `rust/crates/domain/tests/limits.rs` documents the API in full. The daemon holds one `Limits` for every agent.

| In the spec | Rust |
| --- | --- |
| `limits` | the daemon's `Limits`, replaced by `Limits::set(&allow, now)` on each `hypr-computer allow` and by `Limits::none()` on `--off`. It survives a restart of the daemon |
| `now` | the time passed to every call of `Limits`; `domain` never reads a clock |
| `InForce`, `InEffect` | `Limits::in_force(now)`; `until` is `Limits::until()` |
| `Permits(Applied, act)`, `Admits` | `Limits::check(action, now)`, asked by the guard (`Registry::call`) at every call, with the limits as they are then |
| `Acts`: `Look`, `Input`, `Launch`, `Open` | `Action::Look`, `Action::Input { app }`, `Action::Launch { program }`, `Action::Open { host }` |
| a refused call | `Err(Refusal)`, whose text the agent gets as a failed tool call |
| `ProxyLets(s)` | `Limits::allows_site(host, now)`, asked by the proxy for every request |
| `Vaults` | `limits::is_password_manager(name)`, on a program's file name and a window's app id |
| `Browser` | `limits::BROWSER`, `"browser"`; `limits::is_browser(program)` for `launch_app` |
| `MapWindow` of a password manager | the screen never maps its window, and ends its app |
| `Fetch`, `PageGoes` | the browser, started with `--proxy-server` pointing at the daemon's proxy and `--proxy-bypass-list=<-loopback>` |

`rust/crates/domain/tests/limits_spec.rs` property-tests `check` and `allows_site` against every property above but `PasswordManagerNeverShown`, over random runs of limits, time and calls; it fails when expiry is ignored, when an expired limit leaves agents read-only, and when the password-manager or browser rule depends on the limits. The black-box tests in `rust/tests/` cover `LimitsReadAtConnect` (a limit set mid-session) and `PasswordManagerNeverShown` (a prompt that appears while screenshots are taken).

### Left out

- **Lists.** The model names one app or one site, or all, and one kind of limit at a time; `limits_spec.rs` covers lists and mixes.
- **What happens during a call.** A limit set while a call is in progress applies to the next call; `Stop.tla` covers stopping a call halfway.
- **Several sessions.** Limits are the same for every agent; one session shows every way a call can go.
- **Programs that ignore the proxy.** Only the agent's browser is started pointed at it (and every app on the screen is told of it, in `http_proxy` and the like). A program that makes its own connections isn't limited, and the docs say so.
- **How a site's name is resolved.** The proxy checks the host the browser asked for, before it resolves it.

## Profiles

`Profiles.tla` models saved, named browser profiles (#33) and the lock that keeps each one to a single session at a time. The user makes a profile with `hypr-computer profile new <name>` and removes it with `hypr-computer profile delete <name>`. An agent uses one by naming it: `open_url {url, profile}`. Without `profile` a session's browser starts fresh, as before. A session's first `open_url` fixes its profile, named or fresh, until the session ends.

The lock matters because Chromium allows one browser per profile folder. A second Chromium started on a folder in use doesn't open a window of its own: it hands its URL to the first one and exits. Without the lock, a second agent's page would open on the first agent's screen, signed in as the first agent.

Two locks keep a profile to one browser. The daemon's table (`holder`) says which session has which profile, and gives the agent a clear refusal. A lock of the operating system's on the profile is held by the session and by the browser it starts, so the kernel frees it only when the last of them is gone. It covers what the table can't see: a browser left running by a daemon that died, and `hypr-computer profile delete` run while no daemon is.

### Properties

| Property | In plain words |
| --- | --- |
| `OneBrowserPerProfile` | At most one browser runs on a profile, counting a dead daemon's browsers that haven't exited yet |
| `NoBrowserOnDeletedProfile` | No browser runs on a profile the user deleted |
| `BrowserOnItsOwnProfile` | A session's browser runs on the session's own profile |
| `HolderChoseIt` | The table gives a profile only to a live session that chose it |
| `OneProfilePerSession` | A session's profile, once fixed, stays until the session ends; only a refused lock unsets it |
| `ProfilesStayUntilDeleted` | A profile goes only when the user deletes it: not when a session ends, nor when the daemon restarts |
| `SessionsAreIndependent` | A step of one session never changes another; only a daemon restart changes several |
| `EndedSessionReleases` | A session that ended releases its profile |
| `OpenAnswers` | Taking a profile's lock always comes to an answer |
| `OrphanedProfileFreed` | A profile a dead daemon's browser was on becomes free again |

The last three hold under the assumptions in `Fairness`: taking a lock ends, the daemon closes an ending session's browser (killing it if it won't close) and then finishes its teardown, and a browser whose screen is gone exits. Nothing is assumed about agents and the user, and the daemon may die at any moment.

### The bugs it catches

These are plausible bugs, not past ones: the feature is new.

| Config | The bug | Property it violates |
| --- | --- | --- |
| `TwoSessionsBothAcquire.cfg` | The table is checked when the call arrives but written only after an await, once the lock is taken. Two agents that ask at once both find the profile free. | `OneBrowserPerProfile` |
| `ReleaseAtDisconnect.cfg` | The profile is released as soon as the agent's connection closes, while its browser is still shutting down (writing its cookies). The next session's browser starts on the same folder. | `OneBrowserPerProfile` |
| `LockNotHeldByBrowser.cfg` | The lock lives only in the daemon. When the daemon dies its browser runs on, unlocked, and `hypr-computer profile delete` removes the folder from under it. (The next daemon would also start a second browser on it, a longer run.) | `NoBrowserOnDeletedProfile` |
| `DeleteInUse.cfg` | `hypr-computer profile delete` removes a profile a browser is using. The browser writes some files back, and the "deleted" logins come back half-made. | `NoBrowserOnDeletedProfile` |

TLC's counterexample for `ReleaseAtDisconnect`: agent 1 opens a page in profile `p1` (`Open`, `Acquired`) and disconnects; the table frees `p1` at once (`Disconnect`), agent 2 asks for it (`Open`, `Acquired`), and both sessions' browsers run on `p1`.

### Rust names

The Rust state machine is `domain::profiles::Profiles<K>`, keyed by session id, with one pure `step(&mut self, Event<K>) -> Vec<Effect<K>>`; the top of `rust/crates/domain/tests/profiles.rs` documents it in full, with `ProfileName`, the rule for a profile's name. It holds `uses` (`Uses`, with `acquiring` as `Uses::Acquiring`) and `holder`. `browser`, `orphan` and `exists` are the world: the caller looks on disk for `exists` and passes it in.

| Action in the spec | Rust event | Effect |
| --- | --- | --- |
| `Connect`, `Disconnect` | `Event::Connect`, `Event::Disconnect`, at the lifecycle's | none |
| `OpenNoProfile` | `Event::Open` with no profile, or the session's own | `Effect::Browse` |
| `Open` | `Event::Open` with a profile, the session's first | `Effect::Acquire`: take the OS lock; or `Effect::Refuse` (missing, in use, or the session's profile is another) |
| `Acquired` | `Event::Acquired`: the OS lock is taken | `Effect::Browse` |
| `Busy` | `Event::Busy`: the OS lock is held outside the table | `Effect::Refuse` (in use) |
| `BrowserCloses`, `BrowserStopped` | none: the world | |
| `TeardownDone` | `Event::TeardownDone`, at the lifecycle's, after the browser is seen gone | `Effect::Release`: drop the OS lock |
| `Create` | none: `hypr-computer profile new` makes the folder | |
| `Delete` | `Event::Delete`, when the daemon runs; without a daemon the command only checks the OS lock | `Effect::Delete`, or `Effect::RefuseDelete` while in use |
| `DaemonRestarts`, `OrphanExits` | none: the world. A new daemon starts with a new table | |

`rust/crates/domain/tests/profiles_spec.rs` property-tests `step` against the properties above over random orders of events, daemon restarts included; it fails on `TwoSessionsBothAcquire`, `ReleaseAtDisconnect` and `DeleteInUse` when they are put back into `step`. `LockNotHeldByBrowser` is the caller's (which lock it takes, and who inherits it); the black-box tests of #33 cover it by killing the daemon.

### Left out

- **The lifecycle.** Screens, readiness and teardown are `SessionLifecycle`'s; here a session is gone, open, or ending.
- **Fresh profiles.** Each session's fresh profile is its own folder under its runtime dir, removed with it (#26); nothing is shared, so nothing is locked.
- **What a profile holds.** Cookies, logins and the like are Chromium's. The model only says which browser runs on which folder.
- **Profiles made or deleted by hand.** A folder the user deletes with `rm` while a browser uses it is out of the model's reach, as it is of the daemon's.
