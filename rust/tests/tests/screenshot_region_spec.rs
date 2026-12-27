//! Cropped region `screenshot(region)` black-box specification:
//! schema, bounds validation, coordinate anchor text, full-screen compatibility,
//! `ports::Screen::screenshot_region` default fallback cropping, read-only access,
//! and pixel-for-pixel parity with slicing a full `screenshot()` on both Pixman
//! and GLES (catching any GLES Y-flip or stride/offset bugs).
#![forbid(unsafe_code)]

#[path = "../spec38/mod.rs"]
mod spec38;
#[path = "../support/mod.rs"]
mod support;
#[path = "../view_support/mod.rs"]
mod view_support;

use std::path::Path;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ports::{Action, AppCommand, BoxFuture, Launched, Png, Screen, ScreenError};
use serde_json::{Map, Value, json};
use spec38::{BLUE, RED, RENDERER, daemon_with, gpu_leg, report_in};
use support::app::App;
use support::{Daemon, Env, Image, Shim, agent, hypr_computer, text};
use tools::{Admit, CallError, Content, Registry};
use view_support::probe::{Probe, Quadrants};

const QUADRANTS: Quadrants = [
    [0xd0, 0x20, 0x20], // top-left: red
    [0x20, 0xb0, 0x30], // top-right: green
    [0x20, 0x40, 0xd0], // bottom-left: blue
    [0xe0, 0xc0, 0x20], // bottom-right: yellow
];

fn path(s: &str) -> &Path {
    Path::new(s)
}

fn anchor_line(x: u32, y: u32, w: u32, h: u32) -> String {
    format!(
        "Region ({x}, {y}, {w}×{h}) of 1280×800; add ({x}, {y}) to local pixels for screen coords."
    )
}

fn decode_region_result(result: &Value) -> (String, Image) {
    assert_ne!(
        result["isError"],
        json!(true),
        "region screenshot failed: {result}"
    );
    let content = result["content"]
        .as_array()
        .unwrap_or_else(|| panic!("missing content array: {result}"));
    let images: Vec<&Value> = content.iter().filter(|b| b["type"] == "image").collect();
    assert_eq!(
        images.len(),
        1,
        "expected exactly one image block in {result}"
    );
    let block = images[0];
    assert_eq!(block["mimeType"], "image/png", "{block}");
    let png = STANDARD
        .decode(block["data"].as_str().expect("base64 image data"))
        .expect("valid base64");
    (text(result), Image::from_png(&png))
}

fn assert_region_matches_full(
    shim: &mut Shim,
    full: &Image,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    what: &str,
) {
    let result = shim.call(
        "screenshot",
        json!({"region": {"x": x, "y": y, "width": w, "height": h}}),
    );
    let (anchor, crop) = decode_region_result(&result);
    assert_eq!(
        anchor,
        anchor_line(x, y, w, h),
        "{what}: unexpected anchor text"
    );
    assert_eq!(
        (crop.width, crop.height),
        (w, h),
        "{what}: crop dimensions mismatch"
    );
    for dy in 0..h {
        for dx in 0..w {
            let got = crop.pixel(dx, dy);
            let want = full.pixel(x + dx, y + dy);
            assert_eq!(
                got,
                want,
                "{what}: pixel mismatch at local ({dx}, {dy}) / screen ({}, {})",
                x + dx,
                y + dy
            );
        }
    }
}

fn assert_all_test_regions(shim: &mut Shim, full: &Image, renderer: &str) {
    assert_eq!((full.width, full.height), (1280, 800));
    assert_eq!(full.pixel(100, 100), QUADRANTS[0], "{renderer}: top-left");
    assert_eq!(full.pixel(1180, 100), QUADRANTS[1], "{renderer}: top-right");
    assert_eq!(
        full.pixel(100, 700),
        QUADRANTS[2],
        "{renderer}: bottom-left"
    );
    assert_eq!(
        full.pixel(1180, 700),
        QUADRANTS[3],
        "{renderer}: bottom-right"
    );

    for (label, x, y, w, h) in [
        ("top-left asymmetric", 100, 100, 320, 200),
        ("four-quadrant center", 580, 350, 140, 120),
        ("odd unaligned center", 623, 381, 37, 29),
        ("min top-left corner", 0, 0, 16, 16),
        ("min bottom-right corner", 1264, 784, 16, 16),
        ("full screen via region", 0, 0, 1280, 800),
    ] {
        assert_region_matches_full(shim, full, x, y, w, h, &format!("{renderer} {label}"));
    }
}

#[test]
fn schema_exposes_optional_region_and_keeps_read_only_hint() {
    let env = Env::new();
    let _daemon = Daemon::start(&env);
    let mut shim = Shim::start(&env);
    shim.initialize();

    let list = shim.request("tools/list", json!({}));
    let tools = list["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("tools/list failed: {list}"));
    let shot = tools
        .iter()
        .find(|t| t["name"] == "screenshot")
        .unwrap_or_else(|| panic!("no screenshot tool in {tools:?}"));

    assert_eq!(shot["annotations"]["readOnlyHint"], json!(true));
    let schema = &shot["inputSchema"];
    assert!(
        schema["properties"].get("screenshot").is_none(),
        "screenshot must not take a `screenshot` option: {schema}"
    );
    assert!(
        !schema["required"]
            .as_array()
            .is_some_and(|r| r.contains(&json!("region"))),
        "`region` must be optional: {schema}"
    );

    let region = &schema["properties"]["region"];
    assert_eq!(region["type"], json!("object"), "{region}");
    let required: Vec<&str> = region["required"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    for field in ["x", "y", "width", "height"] {
        assert!(
            required.contains(&field),
            "region.required missing `{field}`: {region}"
        );
        assert_eq!(
            region["properties"][field]["type"],
            json!("integer"),
            "region.{field} must be integer: {region}"
        );
    }
    assert_eq!(region["properties"]["x"]["minimum"], json!(0));
    assert_eq!(region["properties"]["x"]["maximum"], json!(1264));
    assert_eq!(region["properties"]["y"]["minimum"], json!(0));
    assert_eq!(region["properties"]["y"]["maximum"], json!(784));
    assert_eq!(region["properties"]["width"]["minimum"], json!(16));
    assert_eq!(region["properties"]["width"]["maximum"], json!(1280));
    assert_eq!(region["properties"]["height"]["minimum"], json!(16));
    assert_eq!(region["properties"]["height"]["maximum"], json!(800));
}

#[test]
fn omitted_or_null_region_preserves_full_screen_image_only_output() {
    let env = Env::new();
    let _daemon = Daemon::start(&env);
    let mut shim = agent(&env);
    let _app = App::paint(&env, 1, RED, BLUE);

    for args in [json!({}), json!({"region": null})] {
        let result = shim.call("screenshot", args.clone());
        assert_ne!(result["isError"], json!(true), "{args}: {result}");
        let shot = Image::from_result(&result);
        assert_eq!((shot.width, shot.height), (1280, 800), "{args}");
        assert_eq!(shot.pixel(10, 10), RED, "{args}: top half");
        assert_eq!(shot.pixel(10, 790), BLUE, "{args}: bottom half");
    }
}

#[test]
fn invalid_regions_are_rejected_with_clear_errors() {
    let env = Env::new();
    let _daemon = Daemon::start(&env);
    let mut shim = agent(&env);

    let bad_cases = [
        (
            "width below 16",
            json!({"region": {"x": 0, "y": 0, "width": 15, "height": 16}}),
        ),
        (
            "height below 16",
            json!({"region": {"x": 0, "y": 0, "width": 16, "height": 15}}),
        ),
        (
            "zero width",
            json!({"region": {"x": 0, "y": 0, "width": 0, "height": 100}}),
        ),
        (
            "zero height",
            json!({"region": {"x": 0, "y": 0, "width": 100, "height": 0}}),
        ),
        (
            "x + width > 1280",
            json!({"region": {"x": 1265, "y": 0, "width": 16, "height": 16}}),
        ),
        (
            "y + height > 800",
            json!({"region": {"x": 0, "y": 785, "width": 16, "height": 16}}),
        ),
        (
            "x at right edge",
            json!({"region": {"x": 1280, "y": 0, "width": 16, "height": 16}}),
        ),
        (
            "y at bottom edge",
            json!({"region": {"x": 0, "y": 800, "width": 16, "height": 16}}),
        ),
        (
            "wide overflow",
            json!({"region": {"x": 1000, "y": 0, "width": 300, "height": 100}}),
        ),
        (
            "tall overflow",
            json!({"region": {"x": 0, "y": 700, "width": 100, "height": 101}}),
        ),
        (
            "negative x",
            json!({"region": {"x": -1, "y": 0, "width": 100, "height": 100}}),
        ),
        (
            "float x",
            json!({"region": {"x": 10.5, "y": 0, "width": 100, "height": 100}}),
        ),
        (
            "missing height",
            json!({"region": {"x": 0, "y": 0, "width": 100}}),
        ),
        ("string region", json!({"region": "0,0,100,100"})),
        ("array region", json!({"region": [0, 0, 100, 100]})),
    ];

    for (label, args) in bad_cases {
        let resp = shim.request(
            "tools/call",
            json!({"name": "screenshot", "arguments": args}),
        );
        let err = resp
            .get("error")
            .unwrap_or_else(|| panic!("{label}: expected JSON-RPC error, got {resp}"));
        let msg = err["message"].as_str().unwrap_or_default();
        assert!(
            msg.contains("region"),
            "{label}: error message should mention `region`: {resp}"
        );
    }
}

struct GradientScreen(Png);

impl GradientScreen {
    fn new() -> Self {
        let (w, h) = (1280u32, 800u32);
        let mut rgb = Vec::with_capacity((w * h * 3) as usize);
        for y in 0..h {
            for x in 0..w {
                rgb.push((x % 251) as u8);
                rgb.push((y % 251) as u8);
                rgb.push(((x + y) % 251) as u8);
            }
        }
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&rgb)
            .unwrap();
        Self(Png(png))
    }
}

impl Screen for GradientScreen {
    fn screenshot(&self) -> BoxFuture<'_, Result<Png, ScreenError>> {
        let png = self.0.clone();
        Box::pin(async move { Ok(png) })
    }

    fn act(&self, _action: Action) -> BoxFuture<'_, Result<(), ScreenError>> {
        Box::pin(async { Err(ScreenError("unused".to_owned())) })
    }

    fn launch(&self, _app: AppCommand) -> BoxFuture<'_, Result<Launched, ScreenError>> {
        Box::pin(async { Err(ScreenError("unused".to_owned())) })
    }
}

struct FakeAdmit(Arc<dyn Screen>);

impl Admit for FakeAdmit {
    fn admit(&self) -> BoxFuture<'_, Result<Arc<dyn Screen>, String>> {
        let screen = self.0.clone();
        Box::pin(async move { Ok(screen) })
    }
}

#[tokio::test]
async fn default_screen_trait_fallback_crops_full_screenshot_png() {
    let registry = Registry::builtin();
    let session = FakeAdmit(Arc::new(GradientScreen::new()));

    let mut args = Map::new();
    args.insert(
        "region".to_owned(),
        json!({"x": 103, "y": 217, "width": 37, "height": 29}),
    );
    let output = registry
        .call(&session, "screenshot", args)
        .await
        .expect("region screenshot via default fallback");
    assert!(!output.is_error, "{output:?}");

    let anchor = output
        .content
        .iter()
        .find_map(|c| match c {
            Content::Text(t) => Some(t.as_str()),
            Content::Image(_) => None,
        })
        .expect("coordinate anchor text");
    assert_eq!(anchor, anchor_line(103, 217, 37, 29));

    let png = output
        .content
        .iter()
        .find_map(|c| match c {
            Content::Image(p) => Some(p),
            Content::Text(_) => None,
        })
        .expect("cropped image");
    let crop = Image::from_png(&png.0);
    assert_eq!((crop.width, crop.height), (37, 29));
    for dy in 0..29u32 {
        for dx in 0..37u32 {
            let (sx, sy) = (103 + dx, 217 + dy);
            assert_eq!(
                crop.pixel(dx, dy),
                [(sx % 251) as u8, (sy % 251) as u8, ((sx + sy) % 251) as u8],
                "fallback pixel mismatch at local ({dx}, {dy})"
            );
        }
    }

    // Invalid region through the registry returns InvalidArguments.
    let mut bad = Map::new();
    bad.insert(
        "region".to_owned(),
        json!({"x": 0, "y": 0, "width": 10, "height": 20}),
    );
    let err = registry
        .call(&session, "screenshot", bad)
        .await
        .expect_err("region smaller than 16x16 must fail");
    assert!(matches!(err, CallError::InvalidArguments(_)), "{err:?}");
}

#[test]
fn pixman_region_capture_matches_full_screenshot_slice_and_allows_read_only() {
    let env = Env::new();
    let daemon = daemon_with(&env, &[(RENDERER, path("pixman"))]);
    let mut shim = agent(&env);

    let _probe = Probe::paint(&env.screen_socket(1), QUADRANTS, "region.probe");
    let full = shim.screenshot();
    assert_all_test_regions(&mut shim, &full, "pixman");

    // Read-only mode must still allow cropped screenshots.
    let ro = hypr_computer(&env, &["allow", "--read-only"]);
    assert!(ro.success, "allow --read-only failed: {}", ro.stderr);
    assert_region_matches_full(&mut shim, &full, 580, 350, 140, 120, "pixman read-only");
    let off = hypr_computer(&env, &["allow", "--off"]);
    assert!(off.success, "allow --off failed: {}", off.stderr);

    let log = daemon.log();
    let report = report_in(&log).unwrap_or_else(|| panic!("no renderer line in:\n{log}"));
    assert!(
        report.starts_with("hypr-computer-screen: renderer pixman ("),
        "{report}"
    );
}

#[test]
fn pixman_hc_test_app_region_straddling_seam_is_upright() {
    let env = Env::new();
    let _daemon = daemon_with(&env, &[(RENDERER, path("pixman"))]);
    let mut shim = agent(&env);

    let _app = App::paint(&env, 1, RED, BLUE);
    let full = shim.screenshot();
    assert_region_matches_full(&mut shim, &full, 100, 300, 320, 200, "pixman hc-test-app");
    let result = shim.call(
        "screenshot",
        json!({"region": {"x": 100, "y": 300, "width": 320, "height": 200}}),
    );
    let (_, crop) = decode_region_result(&result);
    assert_eq!(crop.pixel(0, 0), RED, "top row of region must be RED");
    assert_eq!(crop.pixel(319, 99), RED, "row 99 (y=399) must be RED");
    assert_eq!(crop.pixel(0, 100), BLUE, "row 100 (y=400) must be BLUE");
    assert_eq!(crop.pixel(319, 199), BLUE, "bottom row must be BLUE");
}

#[test]
fn gles_region_capture_matches_full_screenshot_slice_without_y_flip() {
    if !gpu_leg("gles_region_capture_matches_full_screenshot_slice_without_y_flip") {
        return;
    }
    let env = Env::new();
    let daemon = daemon_with(&env, &[(RENDERER, path("gles"))]);
    let mut shim = agent(&env);

    let _probe = Probe::paint(&env.screen_socket(1), QUADRANTS, "region.probe.gles");
    let full = shim.screenshot();
    assert_all_test_regions(&mut shim, &full, "gles");

    // Also verify with hc-test-app straddling the horizontal seam.
    let _app = App::paint(&env, 1, RED, BLUE);
    let app_full = shim.screenshot();
    assert_region_matches_full(&mut shim, &app_full, 100, 300, 320, 200, "gles hc-test-app");

    let log = daemon.log();
    let report = report_in(&log).unwrap_or_else(|| panic!("no renderer line in:\n{log}"));
    assert!(
        report.starts_with("hypr-computer-screen: renderer gles on /"),
        "{report}"
    );
}
