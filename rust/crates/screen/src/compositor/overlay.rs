//! Live-view visual overlay: a crisp agent pointer reticle and smooth 60fps
//! expanding click/scroll ripple rings rendered exclusively on click-through
//! subsurfaces of the user's live-view window.
//!
//! Because this lives entirely on the desktop live-view client (above
//! `picture.surface` and below `banner.strips`), it is architecturally
//! impossible to pollute agent screenshots, never intercepts user input, stays
//! hidden until the agent first moves/clicks (so idle mirror tests see exact
//! pixels), and hides automatically whenever the user takes over the screen.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::FileExt;
use std::time::{Duration, Instant};

use ports::{Button, Point};
use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::QueueHandle;
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_shm, wl_subcompositor, wl_subsurface, wl_surface,
};

use crate::state::{HEIGHT, State, WIDTH};

/// Cursor sprite dimensions (pixels) and tip hotspot offset.
const CURSOR_SIZE: i32 = 36;
const CURSOR_BYTES: usize = (CURSOR_SIZE * CURSOR_SIZE * 4) as usize;
const HOTSPOT_X: i32 = 8;
const HOTSPOT_Y: i32 = 6;

/// Ripple effect sprite dimensions (pixels, centered on action point).
const RIPPLE_SIZE: i32 = 128;
const RIPPLE_BYTES: usize = (RIPPLE_SIZE * RIPPLE_SIZE * 4) as usize;
const RIPPLE_DURATION: Duration = Duration::from_millis(420);

/// Buffer release indices for the double-buffered ripple surface (after
/// `view.rs`'s 0/1 frame buffers and 2/3 solid pixels).
pub const RIPPLE_BUF_BASE: usize = 4;

/// Shared memory size: 2 cursor sprites (idle + pressed) + 2 ripple frames.
const OVERLAY_MEM_BYTES: usize = 2 * CURSOR_BYTES + 2 * RIPPLE_BYTES;

/// Colour (R, G, B) of a ripple ring by action kind.
#[derive(Clone, Copy)]
pub enum PulseKind {
    LeftClick,
    RightClick,
    DoubleOrDrag,
    Scroll,
}

impl PulseKind {
    fn rgb(self) -> (f32, f32, f32) {
        match self {
            PulseKind::LeftClick => (0.20, 0.85, 1.00),  // crisp cyan
            PulseKind::RightClick => (0.76, 0.45, 1.00), // soft violet
            PulseKind::DoubleOrDrag => (0.25, 0.95, 0.65), // emerald
            PulseKind::Scroll => (1.00, 0.72, 0.22),     // warm amber
        }
    }
}

/// Active click/scroll ripple state.
#[derive(Clone, Copy)]
struct Ripple {
    at: Point,
    kind: PulseKind,
    started: Instant,
}

/// Agent pointer & ripple state tracked on `State`, independent of whether a
/// live view is currently open.
#[derive(Default)]
pub struct AgentOverlay {
    cursor: Option<Point>,
    pressed: bool,
    ripple: Option<Ripple>,
}

impl AgentOverlay {
    pub fn is_animating(&self) -> bool {
        self.ripple.is_some()
    }
}

/// Live-view Wayland surfaces for the agent cursor & ripple overlay.
pub struct ViewOverlay {
    memory: File,
    window_surface: wl_surface::WlSurface,
    cursor_surface: wl_surface::WlSurface,
    cursor_place: wl_subsurface::WlSubsurface,
    cursor_bufs: [wl_buffer::WlBuffer; 2],
    cursor_attached: bool,
    cursor_pos: Option<(i32, i32)>,
    ripple_surface: wl_surface::WlSurface,
    ripple_place: wl_subsurface::WlSubsurface,
    ripple_bufs: [wl_buffer::WlBuffer; 2],
    ripple_busy: [bool; 2],
    ripple_attached: bool,
    ripple_pos: Option<(i32, i32)>,
    scratch: Vec<u8>,
}

impl ViewOverlay {
    pub fn new(
        compositor: &wl_compositor::WlCompositor,
        subcompositor: &wl_subcompositor::WlSubcompositor,
        shm: &wl_shm::WlShm,
        window: &wl_surface::WlSurface,
        qh: &QueueHandle<State>,
    ) -> Result<Self, String> {
        let memory = File::from(
            memfd_create("hypr-computer-overlay", MemfdFlags::CLOEXEC)
                .map_err(|e| e.to_string())?,
        );
        memory
            .set_len(OVERLAY_MEM_BYTES as u64)
            .map_err(|e| e.to_string())?;
        let idle = rasterize_cursor((0.20, 0.85, 1.00));
        let active = rasterize_cursor((0.25, 0.95, 0.65));
        memory.write_all_at(&idle, 0).map_err(|e| e.to_string())?;
        memory
            .write_all_at(&active, CURSOR_BYTES as u64)
            .map_err(|e| e.to_string())?;

        let pool = shm.create_pool(memory.as_fd(), OVERLAY_MEM_BYTES as i32, qh, ());
        let cursor_bufs = [0usize, 1].map(|i| {
            pool.create_buffer(
                (i * CURSOR_BYTES) as i32,
                CURSOR_SIZE,
                CURSOR_SIZE,
                CURSOR_SIZE * 4,
                wl_shm::Format::Argb8888,
                qh,
                usize::MAX,
            )
        });
        let ripple_bufs = [0usize, 1].map(|i| {
            pool.create_buffer(
                (2 * CURSOR_BYTES + i * RIPPLE_BYTES) as i32,
                RIPPLE_SIZE,
                RIPPLE_SIZE,
                RIPPLE_SIZE * 4,
                wl_shm::Format::Argb8888,
                qh,
                RIPPLE_BUF_BASE + i,
            )
        });
        pool.destroy();

        let make_sub = || {
            let surface = compositor.create_surface(qh, ());
            let place = subcompositor.get_subsurface(&surface, window, qh, ());
            place.set_desync();
            let empty = compositor.create_region(qh, ());
            surface.set_input_region(Some(&empty));
            empty.destroy();
            (surface, place)
        };
        // Ripple below cursor, both above picture and below takeover banner.
        let (ripple_surface, ripple_place) = make_sub();
        let (cursor_surface, cursor_place) = make_sub();

        Ok(Self {
            memory,
            window_surface: window.clone(),
            cursor_surface,
            cursor_place,
            cursor_bufs,
            cursor_attached: false,
            cursor_pos: None,
            ripple_surface,
            ripple_place,
            ripple_bufs,
            ripple_busy: [false; 2],
            ripple_attached: false,
            ripple_pos: None,
            scratch: vec![0; RIPPLE_BYTES],
        })
    }

    pub fn release_buffer(&mut self, index: usize) {
        if let Some(slot) = index.checked_sub(RIPPLE_BUF_BASE)
            && let Some(busy) = self.ripple_busy.get_mut(slot)
        {
            *busy = false;
        }
    }

    pub fn hide(&mut self) {
        if self.cursor_attached {
            self.cursor_surface.attach(None, 0, 0);
            self.cursor_surface.commit();
            self.cursor_attached = false;
            self.cursor_pos = None;
        }
        if self.ripple_attached {
            self.ripple_surface.attach(None, 0, 0);
            self.ripple_surface.commit();
            self.ripple_attached = false;
            self.ripple_pos = None;
        }
    }

    pub fn sync_cursor(
        &mut self,
        fit: ((i32, i32), (i32, i32)),
        cursor: Option<Point>,
        pressed: bool,
        hidden: bool,
    ) {
        if hidden {
            self.hide();
            return;
        }
        let Some(pt) = cursor else {
            return;
        };
        let (vx, vy) = map_point(fit, pt);
        let ((ox, oy), (fw, fh)) = fit;
        let max_x = (ox + fw - CURSOR_SIZE).max(ox);
        let max_y = (oy + fh - CURSOR_SIZE).max(oy);
        let pos = (
            (vx - HOTSPOT_X).clamp(ox, max_x),
            (vy - HOTSPOT_Y).clamp(oy, max_y),
        );
        let moved = self.cursor_pos != Some(pos);
        if moved {
            self.cursor_place.set_position(pos.0, pos.1);
            self.cursor_pos = Some(pos);
        }
        let buf = &self.cursor_bufs[usize::from(pressed)];
        self.cursor_surface.attach(Some(buf), 0, 0);
        self.cursor_surface
            .damage_buffer(0, 0, CURSOR_SIZE, CURSOR_SIZE);
        self.cursor_surface.commit();
        if moved {
            // `wl_subsurface::set_position` is double-buffered on the parent surface.
            self.window_surface.commit();
        }
        self.cursor_attached = true;
    }

    fn draw_ripple(&mut self, fit: ((i32, i32), (i32, i32)), ripple: Ripple, progress: f32) {
        let Some(slot) = self.ripple_busy.iter().position(|b| !b) else {
            return;
        };
        rasterize_ripple(&mut self.scratch, ripple.kind.rgb(), progress);
        let offset = (2 * CURSOR_BYTES + slot * RIPPLE_BYTES) as u64;
        if self.memory.write_all_at(&self.scratch, offset).is_err() {
            return;
        }
        let (vx, vy) = map_point(fit, ripple.at);
        let ((ox, oy), (fw, fh)) = fit;
        let max_x = (ox + fw - RIPPLE_SIZE).max(ox);
        let max_y = (oy + fh - RIPPLE_SIZE).max(oy);
        let pos = (
            (vx - RIPPLE_SIZE / 2).clamp(ox, max_x),
            (vy - RIPPLE_SIZE / 2).clamp(oy, max_y),
        );
        let moved = self.ripple_pos != Some(pos);
        if moved {
            self.ripple_place.set_position(pos.0, pos.1);
            self.ripple_pos = Some(pos);
        }
        self.ripple_busy[slot] = true;
        self.ripple_surface
            .attach(Some(&self.ripple_bufs[slot]), 0, 0);
        self.ripple_surface
            .damage_buffer(0, 0, RIPPLE_SIZE, RIPPLE_SIZE);
        self.ripple_surface.commit();
        if moved {
            self.window_surface.commit();
        }
        self.ripple_attached = true;
    }

    fn clear_ripple(&mut self) {
        if self.ripple_attached {
            self.ripple_surface.attach(None, 0, 0);
            self.ripple_surface.commit();
            self.ripple_attached = false;
            self.ripple_pos = None;
        }
    }
}

impl State {
    pub fn note_agent_move(&mut self, to: Point) {
        self.overlay.cursor = Some(to);
        self.sync_view_overlay();
    }

    pub fn note_agent_click(&mut self, at: Point, button: Button, count: u32) {
        self.overlay.cursor = Some(at);
        self.overlay.pressed = false;
        let kind = if count > 1 {
            PulseKind::DoubleOrDrag
        } else if button == Button::Right {
            PulseKind::RightClick
        } else {
            PulseKind::LeftClick
        };
        self.overlay.ripple = Some(Ripple {
            at,
            kind,
            started: Instant::now(),
        });
        self.sync_view_overlay();
        self.tick_view_overlay();
    }

    pub fn note_agent_press(&mut self, at: Point) {
        self.overlay.cursor = Some(at);
        self.overlay.pressed = true;
        self.overlay.ripple = Some(Ripple {
            at,
            kind: PulseKind::DoubleOrDrag,
            started: Instant::now(),
        });
        self.sync_view_overlay();
        self.tick_view_overlay();
    }

    pub fn note_agent_release(&mut self, at: Point) {
        self.overlay.cursor = Some(at);
        self.overlay.pressed = false;
        self.sync_view_overlay();
    }

    pub fn note_agent_scroll(&mut self, at: Point) {
        self.overlay.cursor = Some(at);
        self.overlay.ripple = Some(Ripple {
            at,
            kind: PulseKind::Scroll,
            started: Instant::now(),
        });
        self.sync_view_overlay();
        self.tick_view_overlay();
    }

    /// Syncs cursor subsurface position/visibility with the live view.
    pub fn sync_view_overlay(&mut self) {
        let hidden = self.user.has_screen;
        if let Some(view) = &mut self.view
            && view.configured
        {
            view.overlay
                .sync_cursor(view.fit, self.overlay.cursor, self.overlay.pressed, hidden);
        }
    }

    /// Advances the click/scroll ripple animation at 60fps without marking the
    /// offscreen app framebuffer dirty or touching `self.commits`.
    pub fn tick_view_overlay(&mut self) {
        let Some(ripple) = self.overlay.ripple else {
            return;
        };
        let elapsed = ripple.started.elapsed();
        if self.user.has_screen || elapsed >= RIPPLE_DURATION {
            self.overlay.ripple = None;
            if let Some(view) = &mut self.view
                && view.configured
            {
                view.overlay.clear_ripple();
            }
            return;
        }
        let progress = elapsed.as_secs_f32() / RIPPLE_DURATION.as_secs_f32();
        if let Some(view) = &mut self.view
            && view.configured
        {
            view.overlay.draw_ripple(view.fit, ripple, progress);
        }
    }
}

fn map_point(fit: ((i32, i32), (i32, i32)), pt: Point) -> (i32, i32) {
    let ((ox, oy), (fw, fh)) = fit;
    let vx = ox + (i64::from(pt.x) * i64::from(fw) / i64::from(WIDTH)) as i32;
    let vy = oy + (i64::from(pt.y) * i64::from(fh) / i64::from(HEIGHT)) as i32;
    (vx, vy)
}

/// Premultiplied BGRA8888 (Wayland `Argb8888`) pixel helper.
#[inline]
fn premul(r: f32, g: f32, b: f32, a: f32) -> [u8; 4] {
    let a = a.clamp(0.0, 1.0);
    [
        (b.clamp(0.0, 1.0) * a * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * a * 255.0).round() as u8,
        (r.clamp(0.0, 1.0) * a * 255.0).round() as u8,
        (a * 255.0).round() as u8,
    ]
}

/// Renders a crisp glowing pointer sprite (36×36 premultiplied ARGB8888).
fn rasterize_cursor(accent: (f32, f32, f32)) -> Vec<u8> {
    let mut buf = vec![0u8; CURSOR_BYTES];
    // Arrow polygon vertices relative to hotspot (HOTSPOT_X, HOTSPOT_Y).
    let poly: &[(f32, f32)] = &[
        (0.0, 0.0),
        (0.0, 18.0),
        (4.8, 13.8),
        (8.4, 21.0),
        (11.0, 19.6),
        (7.4, 12.6),
        (13.2, 12.2),
    ];
    let size = CURSOR_SIZE as usize;
    for y in 0..size {
        for x in 0..size {
            let px = x as f32 - HOTSPOT_X as f32;
            let py = y as f32 - HOTSPOT_Y as f32;
            let d = sd_polygon(px, py, poly);
            let idx = (y * size + x) * 4;
            let pixel = if d <= -0.5 {
                // Crisp white core
                premul(1.0, 1.0, 1.0, 0.98)
            } else if d <= 1.2 {
                // Dark crisp border for contrast on any light/dark app
                let t = ((d + 0.5) / 1.7).clamp(0.0, 1.0);
                let v = 1.0 - t * 0.90;
                premul(v, v, v, 0.96)
            } else if d <= 5.5 {
                // Soft accent halo
                let falloff = (1.0 - (d - 1.2) / 4.3).powi(2) * 0.55;
                premul(accent.0, accent.1, accent.2, falloff)
            } else {
                [0, 0, 0, 0]
            };
            buf[idx..idx + 4].copy_from_slice(&pixel);
        }
    }
    buf
}

/// Signed distance to a closed 2D polygon (negative inside, positive outside).
fn sd_polygon(px: f32, py: f32, v: &[(f32, f32)]) -> f32 {
    let n = v.len();
    let mut min_d2 = f32::INFINITY;
    let mut sign = 1.0f32;
    let mut j = n - 1;
    for i in 0..n {
        let (ax, ay) = v[j];
        let (bx, by) = v[i];
        let ex = bx - ax;
        let ey = by - ay;
        let wx = px - ax;
        let wy = py - ay;
        let denom = ex * ex + ey * ey;
        let t = if denom > 0.0 {
            ((wx * ex + wy * ey) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = wx - ex * t;
        let dy = wy - ey * t;
        min_d2 = min_d2.min(dx * dx + dy * dy);
        let c1 = py >= ay;
        let c2 = py < by;
        let c3 = ex * wy > ey * wx;
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            sign = -sign;
        }
        j = i;
    }
    sign * min_d2.sqrt()
}

/// Renders one frame of an anti-aliased expanding ripple + inner target ring.
fn rasterize_ripple(buf: &mut [u8], rgb: (f32, f32, f32), t: f32) {
    let ease = 1.0 - (1.0 - t).powi(3);
    let fade = (1.0 - t).powf(1.5);
    let outer_r = 7.0 + 48.0 * ease;
    let outer_w = 2.8 - 1.2 * t;
    let inner_r = 10.0 + 6.0 * ease;
    let center = RIPPLE_SIZE as f32 * 0.5;
    let size = RIPPLE_SIZE as usize;

    for y in 0..size {
        let dy = y as f32 + 0.5 - center;
        let dy2 = dy * dy;
        for x in 0..size {
            let dx = x as f32 + 0.5 - center;
            let dist = (dx * dx + dy2).sqrt();
            let outer_band = (1.0 - ((dist - outer_r).abs() / outer_w).clamp(0.0, 1.0)).powi(2);
            let inner_band = (1.0 - ((dist - inner_r).abs() / 2.2).clamp(0.0, 1.0)) * 0.55;
            let fill_glow = if dist < outer_r {
                (1.0 - dist / outer_r) * 0.14
            } else {
                0.0
            };
            let alpha = ((outer_band * 0.92 + inner_band + fill_glow) * fade).min(0.95);
            let idx = (y * size + x) * 4;
            if alpha > 0.004 {
                buf[idx..idx + 4].copy_from_slice(&premul(rgb.0, rgb.1, rgb.2, alpha));
            } else {
                buf[idx..idx + 4].copy_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
}
