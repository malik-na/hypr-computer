//! A session's recorded steps: every call of an action tool that worked,
//! with its full arguments and, for a targeted one, a small reference image
//! of what its target looked like just before it acted. In memory only, for
//! as long as whoever owns the [`Recording`] (the daemon's session gate)
//! keeps it.

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use ports::{Png, Screen};
use serde_json::{Map, Value};

use crate::args;

/// The most steps a recording keeps: adding one more drops the oldest.
pub(crate) const MAX_STEPS: usize = 1000;

/// The width and height of a reference image, in pixels.
const SIDE: u32 = 64;

/// The tools whose calls that worked are recorded.
const RECORDED: [&str; 8] = [
    "launch_app",
    "click",
    "move",
    "type",
    "key",
    "scroll",
    "drag",
    "open_url",
];

/// One session's recorded steps, oldest first, in memory only.
#[derive(Debug, Default)]
pub struct Recording {
    steps: Mutex<Steps>,
}

#[derive(Debug, Default)]
struct Steps {
    kept: VecDeque<RecordedStep>,
    /// How many steps were ever added.
    added: u64,
}

/// One recorded step.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedStep {
    /// 1 for the session's first recorded step, then 2, 3, …; never reused.
    pub number: u64,
    /// The tool that ran: "click", "type", … (a batch's step: its `action`).
    pub tool: String,
    /// The call's arguments exactly as the tool got them, unredacted.
    pub arguments: Map<String, Value>,
    /// Around the target, for `click`, `scroll` and `drag`; else `None`.
    pub reference: Option<Reference>,
}

/// A 64×64 window of the screen around a step's target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The window's top-left corner on the screen, in pixels.
    pub left: u32,
    pub top: u32,
    /// 64 × 64 pixels, 8-bit RGBA, rows top to bottom: 16,384 bytes.
    pub rgba: Vec<u8>,
}

impl Recording {
    /// Empty.
    pub fn new() -> Self {
        Self::default()
    }

    /// A copy of the steps kept, oldest first.
    pub fn steps(&self) -> Vec<RecordedStep> {
        self.lock().kept.iter().cloned().collect()
    }

    /// Adds a step of `tool` with `arguments`, dropping the oldest if full;
    /// the step's number.
    pub(crate) fn add(
        &self,
        tool: &str,
        arguments: Map<String, Value>,
        reference: Option<Reference>,
    ) -> u64 {
        let mut steps = self.lock();
        steps.added += 1;
        let number = steps.added;
        if steps.kept.len() >= MAX_STEPS {
            steps.kept.pop_front();
        }
        steps.kept.push_back(RecordedStep {
            number,
            tool: tool.to_owned(),
            arguments,
            reference,
        });
        number
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Steps> {
        // A panic while holding the lock leaves the steps whole: each change
        // is one push and at most one pop.
        self.steps.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether a call of `tool` that worked is recorded.
pub(crate) fn records(tool: &str) -> bool {
    RECORDED.contains(&tool)
}

/// The reference image for a call of `tool` with `args`, cut from a
/// screenshot of `screen` taken now; `None` for a tool without a target, or
/// if the screenshot can't be taken or read.
pub(crate) async fn reference(
    tool: &str,
    args: &Map<String, Value>,
    screen: &dyn Screen,
) -> Option<Reference> {
    let (x, y) = match tool {
        "click" | "scroll" => ("x", "y"),
        "drag" => ("x1", "y1"),
        _ => return None,
    };
    let target = args::point(args, x, y).ok()?;
    let shot = screen.screenshot().await.ok()?;
    window(&shot, target.x, target.y)
}

/// The 64×64 window of `shot` centred on (`x`, `y`), moved inward to stay
/// on the screen. Decodes only the rows down to the window's last.
fn window(shot: &Png, x: u32, y: u32) -> Option<Reference> {
    let mut decoder = png::Decoder::new(shot.0.as_slice());
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (width, height, interlaced) = {
        let info = reader.info();
        (info.width, info.height, info.interlaced)
    };
    let channels = match reader.output_color_type().0 {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return None,
    };
    let start = |at: u32, size: u32| at.saturating_sub(SIDE / 2).min(size.saturating_sub(SIDE));
    let (left, top) = (start(x, width), start(y, height));
    let side = SIDE as usize;
    let mut rgba = vec![0; side * side * 4];
    let mut put = |row: u32, data: &[u8]| {
        let Some(at) = row.checked_sub(top).filter(|r| *r < SIDE) else {
            return;
        };
        for col in 0..SIDE.min(width.saturating_sub(left)) {
            let from = (left + col) as usize * channels;
            let Some(px) = data.get(from..from + channels) else {
                return;
            };
            let pixel = match *px {
                [g] => [g, g, g, 255],
                [g, a] => [g, g, g, a],
                [r, g, b] => [r, g, b, 255],
                [r, g, b, a] => [r, g, b, a],
                _ => return,
            };
            let to = (at as usize * side + col as usize) * 4;
            if let Some(out) = rgba.get_mut(to..to + 4) {
                out.copy_from_slice(&pixel);
            }
        }
    };
    let last = top.saturating_add(SIDE).min(height);
    if interlaced {
        let mut frame = vec![0; reader.output_buffer_size()];
        let line = reader.next_frame(&mut frame).ok()?.line_size;
        for row in top..last {
            let from = row as usize * line;
            put(row, frame.get(from..from + line)?);
        }
    } else {
        for row in 0..last {
            let data = reader.next_row().ok()??;
            put(row, data.data());
        }
    }
    Some(Reference { left, top, rgba })
}
