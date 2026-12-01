//! The mismatch check (#196): before a replayed step with a reference
//! image, whether the screen around its target still looks as it did when
//! the step was recorded. Not a tool.
//!
//! The method is the prototype's (`prototype/image-check/RESULTS.md`): the
//! reference's 60×60 centre against the same window now, at the best of the
//! shifts of up to 2 px, a pixel differing if any of R, G, B does, matching
//! when at most 4% of the pixels differ.

use std::time::Duration;

use ports::{BoxFuture, Png, Screen};

use crate::recording::Reference;
use crate::settle::Settle;

/// A reference image's side.
const SIDE: usize = 64;
/// The side of the centre compared.
const CENTRE: usize = 60;
/// Where the centre starts, in x and in y.
const MARGIN: usize = (SIDE - CENTRE) / 2;
/// The largest shift tried, in x and in y.
const SHIFT: usize = 2;
/// Pixels in the centre.
const CENTRE_PIXELS: usize = CENTRE * CENTRE;
/// The most differing pixels that still match: 4% of 3,600.
const MOST_DIFFERING: usize = 144;
/// The wait before the one retry, in settle intervals.
const RETRY_INTERVALS: u32 = 5;
/// Bytes in a 64×64 RGBA image.
const BYTES: usize = SIDE * SIDE * 4;

/// The start of the reason when the second look can't be taken or read.
const CANT_CHECK: &str = "the screen around the target can't be checked: ";

/// What the check found.
pub(crate) enum Check {
    Matches,
    /// It doesn't: why, in words for the agent.
    Differs(String),
}

/// How many pixels of the reference's 60×60 centre differ from the crop's,
/// at the best of the 25 shifts of up to 2 px. Both are 64×64 8-bit RGBA,
/// rows top to bottom ([`Reference::rgba`]'s layout, 16,384 bytes). If
/// either is another length: 3,600, all of them.
pub fn differing(reference: &[u8], crop: &[u8]) -> usize {
    if reference.len() != BYTES || crop.len() != BYTES {
        return CENTRE_PIXELS;
    }
    // No shift first: it is the likeliest best, and every later shift stops
    // counting once it can't beat the best so far.
    let mut best = count(reference, crop, SHIFT, SHIFT, usize::MAX);
    for dy in 0..=2 * SHIFT {
        for dx in 0..=2 * SHIFT {
            if best == 0 {
                return 0;
            }
            if (dx, dy) != (SHIFT, SHIFT) {
                best = best.min(count(reference, crop, dx, dy, best));
            }
        }
    }
    best
}

/// Whether the crop looks as the reference did: never for an image of the
/// wrong size; else the same bytes, or at most 144 pixels differing.
pub fn looks_same(reference: &[u8], crop: &[u8]) -> bool {
    reference.len() == BYTES
        && crop.len() == BYTES
        && (reference == crop || differing(reference, crop) <= MOST_DIFFERING)
}

/// The differing pixels with the reference's centre over the crop at
/// (`dx`, `dy`) (each 0 to 4, 2 being no shift), counted until it reaches
/// `stop`.
fn count(reference: &[u8], crop: &[u8], dx: usize, dy: usize, stop: usize) -> usize {
    let row_bytes = CENTRE * 4;
    let mut n = 0;
    for y in MARGIN..MARGIN + CENTRE {
        let from = (y * SIDE + MARGIN) * 4;
        let to = ((y + dy - SHIFT) * SIDE + MARGIN + dx - SHIFT) * 4;
        let (Some(a), Some(b)) = (
            reference.get(from..from + row_bytes),
            crop.get(to..to + row_bytes),
        ) else {
            return n;
        };
        n += a
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.as_chunks::<4>().0)
            .filter(|(p, q)| p[..3] != q[..3])
            .count();
        if n >= stop {
            return n;
        }
    }
    n
}

/// Whether the screen around a step's target still looks as it did when the
/// step was recorded: one look, and on a mismatch a wait of five settle
/// intervals and one look more. The looks are the replay's own: not calls,
/// so not logged, recorded or shown.
pub(crate) fn check<'a>(
    screen: &'a dyn Screen,
    reference: &'a Reference,
    settle: Settle,
) -> BoxFuture<'a, Check> {
    Box::pin(async move {
        if reference.rgba.len() != BYTES {
            return Check::Differs(wrong_size(reference.rgba.len()));
        }
        if let Ok(crop) = look(screen, reference).await
            && looks_same(&reference.rgba, &crop)
        {
            return Check::Matches;
        }
        tokio::time::sleep(retry_wait(settle.interval)).await;
        match look(screen, reference).await {
            Ok(crop) if looks_same(&reference.rgba, &crop) => Check::Matches,
            Ok(crop) => Check::Differs(differs(differing(&reference.rgba, &crop))),
            Err(why) => Check::Differs(format!("{CANT_CHECK}{why}")),
        }
    })
}

/// The wait between the check's two looks.
fn retry_wait(interval: Duration) -> Duration {
    interval * RETRY_INTERVALS
}

/// Why the step stops when its area still differs after the retry.
fn differs(differing: usize) -> String {
    format!(
        "the screen around the target doesn't look as it did when the workflow was saved \
         ({differing} of {CENTRE_PIXELS} pixels differ; at most {MOST_DIFFERING} may)"
    )
}

/// Why the step stops when its reference image is `len` bytes, not 64×64
/// RGBA.
fn wrong_size(len: usize) -> String {
    format!("the reference image is the wrong size ({len} bytes, not {BYTES}: 64×64 RGBA)")
}

/// The 64×64 window at the reference's place on a screenshot taken now, as
/// RGBA; or why there is none.
async fn look(screen: &dyn Screen, reference: &Reference) -> Result<Vec<u8>, String> {
    let shot = screen.screenshot().await.map_err(|e| e.to_string())?;
    window(&shot, reference.left, reference.top)
        .ok_or_else(|| "the screenshot isn't a PNG that can be read".to_owned())
}

/// The 64×64 window of `shot` with its top-left corner at (`left`, `top`),
/// as RGBA; a pixel off the screen is `0, 0, 0, 0`. Decodes only the rows
/// down to the window's last.
fn window(shot: &Png, left: u32, top: u32) -> Option<Vec<u8>> {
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
    let side = SIDE as u32;
    let mut rgba = vec![0; BYTES];
    let mut put = |row: u32, data: &[u8]| {
        let Some(at) = row.checked_sub(top).filter(|r| *r < side) else {
            return;
        };
        for col in 0..side.min(width.saturating_sub(left)) {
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
            let to = (at as usize * SIDE + col as usize) * 4;
            if let Some(out) = rgba.get_mut(to..to + 4) {
                out.copy_from_slice(&pixel);
            }
        }
    };
    let last = top.saturating_add(side).min(height);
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
    Some(rgba)
}
