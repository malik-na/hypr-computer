//! Settling: after a replayed step, waiting for the screen to stop changing
//! instead of repeating the pauses of the recording. Not a tool.

use std::time::Duration;

use ports::{Png, Screen};
use tokio::time::{Instant, sleep_until};

/// How a replay waits for the screen to settle after each step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settle {
    /// Between two looks at the screen.
    pub interval: Duration,
    /// The longest the wait after one step lasts.
    pub limit: Duration,
}

impl Settle {
    /// The daemon's: 100 ms and 3 s.
    pub const REPLAY: Settle = Settle {
        interval: Duration::from_millis(100),
        limit: Duration::from_secs(3),
    };
}

/// Waits, from now (the step's call just returned), until two looks in a
/// row at `screen` show the same pixels, until `settle.limit` has passed, or
/// until a look fails, whichever comes first. The looks are the replay's
/// own: not calls, so not logged, recorded or shown.
pub(crate) async fn wait(screen: &dyn Screen, settle: Settle) {
    let end = Instant::now() + settle.limit;
    let Some(mut before) = look(screen).await else {
        return;
    };
    loop {
        // Real time, not the sum of the intervals: a slow look counts.
        let next = Instant::now() + settle.interval;
        if next >= end {
            // It hasn't settled: the wait ends at the limit, not before.
            sleep_until(end).await;
            return;
        }
        sleep_until(next).await;
        let Some(now) = look(screen).await else {
            return;
        };
        if now == before {
            return;
        }
        before = now;
    }
}

/// The screen's pixels now: its size and 8-bit samples; `None` if there is
/// no screenshot or it won't decode.
async fn look(screen: &dyn Screen) -> Option<Pixels> {
    let shot = screen.screenshot().await.ok()?;
    decode(&shot)
}

#[derive(PartialEq, Eq)]
struct Pixels {
    width: u32,
    height: u32,
    color: png::ColorType,
    data: Vec<u8>,
}

fn decode(shot: &Png) -> Option<Pixels> {
    let mut decoder = png::Decoder::new(shot.0.as_slice());
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let mut data = vec![0; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut data).ok()?;
    data.truncate(frame.buffer_size());
    Some(Pixels {
        width: frame.width,
        height: frame.height,
        color: frame.color_type,
        data,
    })
}
