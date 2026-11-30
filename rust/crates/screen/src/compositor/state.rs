//! Everything the screen holds, and how it is set up.

use std::error::Error;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use screen::SIZE;
use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::Offscreen;
use smithay::backend::renderer::damage::OutputDamageTracker;
use smithay::backend::drm::{DrmDeviceFd, DrmNode};
use smithay::backend::allocator::gbm::GbmDevice;
use smithay::backend::renderer::gles::{GlesRenderer, GlesTexture};
use smithay::backend::renderer::multigpu::GpuManager;
use smithay::backend::renderer::multigpu::gbm::GbmGlesBackend;
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::utils::DeviceFd;
use smithay::desktop::{PopupManager, Space, Window};
use smithay::input::{Seat, SeatState};
use smithay::output::{Mode, Output, PhysicalProperties, Scale, Subpixel};
use smithay::reexports::calloop::{LoopHandle, LoopSignal};
use smithay::reexports::pixman;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::{ClientData, ClientId, DisconnectReason};
use smithay::utils::Transform;
use smithay::wayland::compositor::{CompositorClientState, CompositorState};
use smithay::wayland::output::OutputManagerState;
use smithay::wayland::selection::data_device::DataDeviceState;
use smithay::wayland::shell::xdg::decoration::XdgDecorationState;
use smithay::wayland::shell::xdg::{ToplevelSurface, XdgShellState};
use smithay::wayland::shm::ShmState;
use smithay::wayland::viewporter::ViewporterState;
use smithay::wayland::xdg_activation::XdgActivationState;

use crate::keymap::Keymap;
use crate::reading::Reading;
use crate::seat::new_seat;
use crate::user::User;
use crate::view::View;

/// The screen's size as Smithay wants it.
pub const WIDTH: i32 = SIZE.0 as i32;
pub const HEIGHT: i32 = SIZE.1 as i32;

pub struct State {
    pub display: DisplayHandle,
    loop_signal: LoopSignal,
    pub loop_handle: LoopHandle<'static, State>,
    started: Instant,
    /// The user's desktop's Wayland socket, if there is one.
    pub desktop: Option<PathBuf>,
    /// The live view, once the daemon has opened it.
    pub view: Option<View>,
    /// How many views were ever opened.
    pub views_opened: u64,
    /// The user taking the screen over from the view.
    pub user: User,

    pub space: Space<Window>,
    pub output: Output,
    /// Every app window, oldest first; one an app brought back to the front
    /// counts as new. Only `shown` is on the screen.
    pub windows: Vec<Window>,
    pub shown: Option<Window>,
    /// New windows that haven't made their first commit: not on the screen
    /// until they are vetted (`vaults.rs`).
    pub pending: Vec<ToplevelSurface>,
    /// How many windows were refused as password managers'.
    pub refused: u64,
    pub popups: PopupManager,
    /// An app drew something since apps were last told to draw again.
    pub dirty: bool,
    /// How many windows have drawn their first picture.
    pub windows_drawn: u64,
    /// How many times apps have drawn, and when they last did.
    pub commits: u64,
    pub last_commit: Instant,
    /// Whether apps have read the agent's input.
    pub reading: Reading,
    /// How many renders changed what is on the screen.
    pub frame: u64,

    /// What renders the screen, and what it is rendered into; the target is
    /// kept, so a render redraws only what changed.
    pub backend: Backend,
    pub damage: OutputDamageTracker,

    pub compositor_state: CompositorState,
    pub xdg_shell_state: XdgShellState,
    pub shm_state: ShmState,
    pub seat_state: SeatState<State>,
    pub data_device_state: DataDeviceState,
    pub seat: Seat<State>,
    pub xdg_activation_state: XdgActivationState,
    /// The keyboard's keymap, to look keys up in.
    pub keymap: Keymap,
    _output_manager_state: OutputManagerState,
    _xdg_decoration_state: XdgDecorationState,
    _viewporter_state: ViewporterState,
}

impl State {
    pub fn new(
        display: DisplayHandle,
        loop_signal: LoopSignal,
        loop_handle: LoopHandle<'static, State>,
        desktop: Option<PathBuf>,
    ) -> Result<Self, Box<dyn Error>> {
        let backend = Backend::new()?;

        let output = Output::new(
            "hypr-computer".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "hypr-computer".to_owned(),
                model: "agent screen".to_owned(),
            },
        );
        let mode = Mode {
            size: (WIDTH, HEIGHT).into(),
            refresh: 60_000,
        };
        let _global = output.create_global::<State>(&display);
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Integer(1)),
            Some((0, 0).into()),
        );
        output.set_preferred(mode);
        let mut space = Space::default();
        space.map_output(&output, (0, 0));
        let damage = OutputDamageTracker::from_output(&output);
        let mut seat_state = SeatState::new();
        let seat = new_seat(&mut seat_state, &display)?;

        let mut state = State {
            compositor_state: CompositorState::new::<State>(&display),
            xdg_shell_state: XdgShellState::new::<State>(&display),
            shm_state: ShmState::new::<State>(&display, vec![]),
            seat_state,
            data_device_state: DataDeviceState::new::<State>(&display),
            seat,
            xdg_activation_state: XdgActivationState::new::<State>(&display),
            _output_manager_state: OutputManagerState::new_with_xdg_output::<State>(&display),
            _xdg_decoration_state: XdgDecorationState::new::<State>(&display),
            _viewporter_state: ViewporterState::new::<State>(&display),
            display,
            loop_signal,
            loop_handle,
            started: Instant::now(),
            desktop,
            view: None,
            views_opened: 0,
            user: User::default(),
            space,
            output,
            windows: Vec::new(),
            shown: None,
            pending: Vec::new(),
            refused: 0,
            popups: PopupManager::default(),
            dirty: true,
            windows_drawn: 0,
            commits: 0,
            last_commit: Instant::now(),
            reading: Reading::default(),
            frame: 0,
            backend,
            damage,
            keymap: Keymap::us()?,
        };
        state.send_keymap()?;
        Ok(state)
    }

    pub fn stop(&self) {
        self.loop_signal.stop();
    }

    /// The time for an input event, in milliseconds.
    pub fn time(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    /// Lets the shown app draw its next frame, if it drew since the last one.
    pub fn frame_tick(&mut self) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Some(window) = &self.shown {
            let output = &self.output;
            window.send_frame(
                output,
                self.started.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
        self.space.refresh();
        self.popups.cleanup();
        self.draw_view();
    }
}

/// The GPUs, as Smithay's multi-GPU manager holds them: its `add_node` is
/// where the EGL display is made, so the `unsafe` stays inside Smithay.
pub type Gpus = GpuManager<GbmGlesBackend<GlesRenderer, DrmDeviceFd>>;

/// What renders the screen.
pub enum Backend {
    Pixman {
        renderer: PixmanRenderer,
        target: pixman::Image<'static, 'static>,
    },
    /// GLES on a render node. The renderer lives in `gpus` and is borrowed
    /// from it for each render (`single_renderer`).
    Gles {
        gpus: Gpus,
        node: DrmNode,
        target: GlesTexture,
    },
}

/// The render node used by `HC_RENDERER=gles` unless `HC_RENDER_NODE` names another.
const RENDER_NODE: &str = "/dev/dri/renderD128";

impl Backend {
    /// Pixman, unless `HC_RENDERER=gles`.
    fn new() -> Result<Backend, Box<dyn Error>> {
        if std::env::var("HC_RENDERER").is_ok_and(|r| r == "gles") {
            let path = std::env::var("HC_RENDER_NODE").unwrap_or_else(|_| RENDER_NODE.to_owned());
            let backend = Backend::gles(&path).map_err(|e| format!("can't render with GLES on {path}: {e}"))?;
            eprintln!("hypr-computer-screen: rendering with GLES on {path}");
            return Ok(backend);
        }
        let mut renderer = PixmanRenderer::new()?;
        let target = renderer.create_buffer(Fourcc::Argb8888, (WIDTH, HEIGHT).into())?;
        Ok(Backend::Pixman { renderer, target })
    }

    fn gles(path: &str) -> Result<Backend, Box<dyn Error>> {
        let file = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
        let fd = DrmDeviceFd::new(DeviceFd::from(std::os::fd::OwnedFd::from(file)));
        let node = DrmNode::from_file(&fd)?;
        let gbm = GbmDevice::new(fd)?;
        let mut api = GbmGlesBackend::<GlesRenderer, DrmDeviceFd>::default();
        api.add_node(node, gbm)?;
        let mut gpus = GpuManager::new(api).map_err(|e| format!("{e:?}"))?;
        let target = {
            let mut multi = gpus.single_renderer(&node).map_err(|e| format!("{e:?}"))?;
            let renderer: &mut GlesRenderer = multi.as_mut();
            renderer.create_buffer(Fourcc::Abgr8888, (WIDTH, HEIGHT).into())?
        };
        Ok(Backend::Gles { gpus, node, target })
    }
}

/// What the screen keeps for each app connected to it.
#[derive(Default)]
pub struct ClientState {
    pub compositor: CompositorClientState,
    /// The process that connected, and when it started (`vaults.rs`).
    pub process: OnceLock<(i32, u64)>,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}
