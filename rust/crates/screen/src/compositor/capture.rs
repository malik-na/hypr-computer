//! Reading the screen: render what is on it, read the pixels back, and
//! encode them as a PNG.

use std::time::Instant;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::element::surface::WaylandSurfaceRenderElement;
use smithay::backend::renderer::gles::GlesRenderer;
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::backend::renderer::{Bind, ExportMem};
use smithay::desktop::space::render_output;
use smithay::utils::Rectangle;

use crate::state::{Backend, HEIGHT, State, WIDTH};

/// What shows where no app has drawn.
const BACKGROUND: [f32; 4] = [0.1, 0.1, 0.1, 1.0];

/// Renders the space into the kept target; whether anything changed.
/// A macro, not a generic fn: the two renderers share no short common bound.
macro_rules! render_into {
    ($renderer:expr, $rty:ty, $target:expr, $output:expr, $space:expr, $damage:expr) => {{
        let renderer = $renderer;
        let mut framebuffer = renderer
            .bind($target)
            .map_err(|e| format!("can't render: {e}"))?;
        let rendered = render_output::<_, WaylandSurfaceRenderElement<$rty>, _, _>(
            $output,
            renderer,
            &mut framebuffer,
            1.0,
            // The target is kept between renders, so only what changed is redrawn.
            1,
            [$space],
            &[],
            $damage,
            BACKGROUND,
        )
        .map_err(|e| format!("can't render: {e:?}"))?;
        rendered.damage.is_some_and(|d| !d.is_empty())
    }};
}

/// The target's pixels in `format`, in the order they come back.
macro_rules! read_back {
    ($renderer:expr, $target:expr, $format:expr) => {{
        let renderer = $renderer;
        let framebuffer = renderer
            .bind($target)
            .map_err(|e| format!("can't read the screen: {e}"))?;
        let mapping = renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size((WIDTH, HEIGHT).into()),
                $format,
            )
            .map_err(|e| format!("can't read the screen: {e}"))?;
        let flipped = smithay::backend::renderer::TextureMapping::flipped(&mapping);
        renderer
            .map_texture(&mapping)
            .map(|bytes| (bytes.to_vec(), flipped))
            .map_err(|e| format!("can't read the screen: {e}"))?
    }};
}

impl State {
    /// The screen as it is now, as a PNG.
    pub fn screenshot(&mut self) -> Result<Vec<u8>, String> {
        if std::env::var_os("HC_SPIKE_FULL").is_some() {
            // Forget what was drawn, so this render redraws the whole screen.
            self.damage = smithay::backend::renderer::damage::OutputDamageTracker::from_output(&self.output);
        }
        let start = Instant::now();
        self.render()?;
        let rendered = start.elapsed();
        // Abgr8888 is R, G, B, A in memory.
        let pixels = self.pixels(Fourcc::Abgr8888)?;
        let read = start.elapsed();
        let png = encode_png(&pixels)?;
        if std::env::var_os("HC_SPIKE_ARGB").is_some() {
            let t = Instant::now();
            match self.pixels(Fourcc::Argb8888) {
                // Argb8888 is B, G, R, A in memory: compare with the RGBA read.
                Ok(bgra) => {
                    let same = bgra.len() == pixels.len()
                        && bgra
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .zip(pixels.as_chunks::<4>().0)
                            .all(|(b, r)| b[0] == r[2] && b[1] == r[1] && b[2] == r[0]);
                    eprintln!("spike: argb8888 readback ok in {:?}, matches rgba swapped: {same}", t.elapsed());
                }
                Err(e) => eprintln!("spike: argb8888 readback failed: {e}"),
            }
        }
        if std::env::var_os("HC_SPIKE_TIMING").is_some() {
            eprintln!(
                "spike: screenshot render {:?} readback {:?} encode {:?}",
                rendered,
                read - rendered,
                start.elapsed() - read
            );
        }
        Ok(png)
    }

    /// Draws what changed on the screen since the last render, and counts
    /// the renders that changed something in `self.frame`.
    pub fn render(&mut self) -> Result<(), String> {
        let State {
            backend,
            output,
            space,
            damage,
            ..
        } = self;
        let changed = match backend {
            Backend::Pixman { renderer, target } => {
                render_into!(renderer, PixmanRenderer, target, output, &*space, damage)
            }
            Backend::Gles { gpus, node, target } => {
                // The MultiRenderer borrows `gpus`, so it is fetched for each render.
                let mut multi = gpus
                    .single_renderer(node)
                    .map_err(|e| format!("can't render: {e:?}"))?;
                let renderer: &mut GlesRenderer = multi.as_mut();
                render_into!(renderer, GlesRenderer, target, output, &*space, damage)
            }
        };
        if changed {
            self.frame += 1;
        }
        Ok(())
    }

    /// The last render's pixels, top row first, in `format`.
    pub fn pixels(&mut self, format: Fourcc) -> Result<Vec<u8>, String> {
        match &mut self.backend {
            Backend::Pixman { renderer, target } => Ok(read_back!(renderer, target, format).0),
            Backend::Gles { gpus, node, target } => {
                let mut multi = gpus
                    .single_renderer(node)
                    .map_err(|e| format!("can't read the screen: {e:?}"))?;
                let renderer: &mut GlesRenderer = multi.as_mut();
                let swap = std::env::var_os("HC_SPIKE_CPU_SWAP").is_some();
                let (mut bytes, flipped) = if format == Fourcc::Argb8888 && swap {
                    let (mut bytes, flipped) = read_back!(renderer, target, Fourcc::Abgr8888);
                    for px in bytes.as_chunks_mut::<4>().0 {
                        px.swap(0, 2);
                    }
                    (bytes, flipped)
                } else {
                    read_back!(renderer, target, format)
                };
                if std::env::var_os("HC_SPIKE_FLIP").is_some() && flipped {
                    let row = WIDTH as usize * 4;
                    let rows: Vec<Vec<u8>> = bytes.chunks(row).rev().map(<[u8]>::to_vec).collect();
                    bytes = rows.concat();
                }
                if std::env::var_os("HC_SPIKE_TIMING").is_some() {
                    eprintln!("spike: gles readback {format:?} flipped()={flipped}");
                }
                Ok(bytes)
            }
        }
    }
}

/// Encodes a whole screen of RGBA pixels as an RGB PNG: the screen is opaque,
/// so alpha would only add bytes.
fn encode_png(rgba: &[u8]) -> Result<Vec<u8>, String> {
    let (width, height) = screen::SIZE;
    let pixels = (width * height) as usize;
    let rgb: Vec<u8> = rgba
        .get(..pixels * 4)
        .ok_or_else(|| {
            format!(
                "read {} bytes of the screen, not {}",
                rgba.len(),
                pixels * 4
            )
        })?
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|[r, g, b, _]| [*r, *g, *b])
        .collect();
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("can't encode the screenshot: {e}"))?;
    writer
        .write_image_data(&rgb)
        .map_err(|e| format!("can't encode the screenshot: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("can't encode the screenshot: {e}"))?;
    Ok(png)
}
