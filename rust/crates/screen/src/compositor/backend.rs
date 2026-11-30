//! What renders the screen, and the picture it renders into. The picture is
//! kept between renders, so a render redraws only what changed.

use std::error::Error;

use smithay::backend::allocator::Fourcc;
use smithay::backend::renderer::Offscreen;
use smithay::backend::renderer::pixman::PixmanRenderer;
use smithay::reexports::pixman;

use crate::state::{HEIGHT, WIDTH};

pub enum Backend {
    /// In software, on the CPU.
    Pixman {
        renderer: PixmanRenderer,
        target: pixman::Image<'static, 'static>,
    },
}

impl Backend {
    pub fn pixman() -> Result<Backend, Box<dyn Error>> {
        let mut renderer = PixmanRenderer::new()?;
        let target = renderer.create_buffer(Fourcc::Argb8888, (WIDTH, HEIGHT).into())?;
        Ok(Backend::Pixman { renderer, target })
    }
}
