//! `screenshot`: what is on the agent's screen now, full screen or cropped
//! to a requested region.

use ports::{BoxFuture, Png, Rect, Screen};
use serde_json::{Map, Value, json};

use crate::args::{self, invalid};
use crate::registry::{CallError, Content, Effect, Tool, ToolOutput, ToolSpec};

const SCREEN_WIDTH: u32 = 1280;
const SCREEN_HEIGHT: u32 = 800;
const MIN_REGION_SIDE: u32 = 16;

pub struct Screenshot;

impl Tool for Screenshot {
    fn name(&self) -> &'static str {
        "screenshot"
    }

    fn spec(&self) -> ToolSpec {
        ToolSpec::new(
            "screenshot",
            "Take a screenshot of your screen. Returns a 1280x800 PNG by default, or pass \
             `region` ({x, y, width, height}) to crop a smaller area (at least 16x16) for \
             higher legibility at lower cost. The screen is yours alone: no one else's \
             windows are on it.",
            json!({
                "type": "object",
                "properties": {
                    "region": {
                        "type": "object",
                        "description": "Optional sub-rectangle of the 1280x800 screen to capture \
                                        (at least 16x16, within 0..1280 x 0..800).",
                        "properties": {
                            "x": {
                                "type": "integer",
                                "minimum": 0,
                                "maximum": SCREEN_WIDTH - MIN_REGION_SIDE,
                                "description": "Left edge in screen pixels (0 to 1264)."
                            },
                            "y": {
                                "type": "integer",
                                "minimum": 0,
                                "maximum": SCREEN_HEIGHT - MIN_REGION_SIDE,
                                "description": "Top edge in screen pixels (0 to 784)."
                            },
                            "width": {
                                "type": "integer",
                                "minimum": MIN_REGION_SIDE,
                                "maximum": SCREEN_WIDTH,
                                "description": "Region width in pixels (16 to 1280; x + width <= 1280)."
                            },
                            "height": {
                                "type": "integer",
                                "minimum": MIN_REGION_SIDE,
                                "maximum": SCREEN_HEIGHT,
                                "description": "Region height in pixels (16 to 800; y + height <= 800)."
                            }
                        },
                        "required": ["x", "y", "width", "height"]
                    }
                }
            }),
        )
    }

    fn effect(&self) -> Effect {
        Effect::Look
    }

    fn call<'a>(
        &'a self,
        screen: &'a dyn Screen,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<ToolOutput, CallError>> {
        Box::pin(async move {
            let Some(region) = parse_region(&args)? else {
                return Ok(match screen.screenshot().await {
                    Ok(png) => ToolOutput {
                        content: vec![Content::Image(png)],
                        is_error: false,
                    },
                    Err(e) => ToolOutput::error(format!("Couldn't take a screenshot: {e}")),
                });
            };
            let png = match screen.screenshot_region(region).await {
                Ok(Some(png)) => png,
                Ok(None) => match screen.screenshot().await {
                    Ok(full) => match crop_png(&full, region) {
                        Ok(cropped) => cropped,
                        Err(why) => {
                            return Ok(ToolOutput::error(format!(
                                "Couldn't crop the screenshot: {why}"
                            )));
                        }
                    },
                    Err(e) => {
                        return Ok(ToolOutput::error(format!(
                            "Couldn't take a screenshot: {e}"
                        )));
                    }
                },
                Err(e) => {
                    return Ok(ToolOutput::error(format!(
                        "Couldn't take a screenshot: {e}"
                    )));
                }
            };
            let anchor = format!(
                "Region ({}, {}, {}×{}) of {SCREEN_WIDTH}×{SCREEN_HEIGHT}; \
                 add ({}, {}) to local pixels for screen coords.",
                region.x, region.y, region.width, region.height, region.x, region.y
            );
            Ok(ToolOutput {
                content: vec![Content::Text(anchor), Content::Image(png)],
                is_error: false,
            })
        })
    }
}

fn parse_region(args: &Map<String, Value>) -> Result<Option<Rect>, CallError> {
    let Some(raw) = args.get("region").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let obj = raw.as_object().ok_or_else(|| {
        invalid(format!(
            "`region` must be an object with x, y, width and height, not {raw}"
        ))
    })?;
    let field = |name: &str| {
        args::coordinate(obj, name).map_err(|e| match e {
            CallError::InvalidArguments(why) => invalid(format!("`region.{name}`: {why}")),
            other => other,
        })
    };
    let x = field("x")?;
    let y = field("y")?;
    let width = field("width")?;
    let height = field("height")?;
    if width < MIN_REGION_SIDE || height < MIN_REGION_SIDE {
        return Err(invalid(format!(
            "`region` must be at least {MIN_REGION_SIDE}x{MIN_REGION_SIDE}, not {width}x{height}"
        )));
    }
    let fits_x = x
        .checked_add(width)
        .is_some_and(|right| right <= SCREEN_WIDTH);
    let fits_y = y
        .checked_add(height)
        .is_some_and(|bottom| bottom <= SCREEN_HEIGHT);
    if !fits_x || !fits_y {
        return Err(invalid(format!(
            "`region` ({x}, {y}, {width}x{height}) exceeds the {SCREEN_WIDTH}x{SCREEN_HEIGHT} screen"
        )));
    }
    Ok(Some(Rect {
        x,
        y,
        width,
        height,
    }))
}

/// Crops `region` out of a full-screen PNG when a [`Screen`] doesn't implement
/// direct region capture.
fn crop_png(shot: &Png, region: Rect) -> Result<Png, String> {
    let mut decoder = png::Decoder::new(shot.0.as_slice());
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("can't decode screenshot: {e}"))?;
    let (img_w, img_h, interlaced) = {
        let info = reader.info();
        (info.width, info.height, info.interlaced)
    };
    let right = region
        .x
        .checked_add(region.width)
        .filter(|&r| r <= img_w)
        .ok_or_else(|| format!("region exceeds screenshot width {img_w}"))?;
    let bottom = region
        .y
        .checked_add(region.height)
        .filter(|&b| b <= img_h)
        .ok_or_else(|| format!("region exceeds screenshot height {img_h}"))?;
    let channels = match reader.output_color_type().0 {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        other => return Err(format!("unsupported screenshot colour type {other:?}")),
    };
    let pixels = (region.width as usize)
        .checked_mul(region.height as usize)
        .ok_or_else(|| "region overflows pixel count".to_owned())?;
    let mut rgb = Vec::with_capacity(pixels * 3);
    let mut append_row = |data: &[u8]| -> Result<(), String> {
        let start = (region.x as usize) * channels;
        let end = (right as usize) * channels;
        let slice = data
            .get(start..end)
            .ok_or_else(|| "screenshot row truncated".to_owned())?;
        for px in slice.chunks_exact(channels) {
            match px {
                [g] | [g, _] => rgb.extend_from_slice(&[*g, *g, *g]),
                [r, g, b] | [r, g, b, _] => rgb.extend_from_slice(&[*r, *g, *b]),
                _ => return Err("unexpected pixel width".to_owned()),
            }
        }
        Ok(())
    };
    if interlaced {
        let mut frame = vec![0; reader.output_buffer_size()];
        let line = reader
            .next_frame(&mut frame)
            .map_err(|e| format!("can't decode screenshot frame: {e}"))?
            .line_size;
        for row in region.y..bottom {
            let from = row as usize * line;
            let row_bytes = frame
                .get(from..from + line)
                .ok_or_else(|| "screenshot frame truncated".to_owned())?;
            append_row(row_bytes)?;
        }
    } else {
        for row in 0..bottom {
            let data = reader
                .next_row()
                .map_err(|e| format!("can't decode screenshot row: {e}"))?
                .ok_or_else(|| "screenshot ended early".to_owned())?;
            if row >= region.y {
                append_row(data.data())?;
            }
        }
    }
    let mut out = Vec::with_capacity((pixels / 4).clamp(4096, 256 * 1024));
    let mut encoder = png::Encoder::new(&mut out, region.width, region.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.set_filter(png::FilterType::Sub);
    encoder.set_adaptive_filter(png::AdaptiveFilterType::NonAdaptive);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("can't encode cropped screenshot: {e}"))?;
    writer
        .write_image_data(&rgb)
        .map_err(|e| format!("can't encode cropped screenshot: {e}"))?;
    writer
        .finish()
        .map_err(|e| format!("can't encode cropped screenshot: {e}"))?;
    Ok(Png(out))
}
