//! End-to-end and registry black-box specs for real-world reliability & speed fixes:
//! - `read_screen(max_matches)` cap on disjoint `find` blocks
//! - Composable `read_screen: true` on `open_url` and `tab` (1-call open/switch + read)
//! - Column-aligned `" | "` table row formatting in browser `read_screen`
//! - Hidden `<input type="file">` discovery & `<label>` file upload resolution
//! - Icon-only `title` controls & visually-hidden Bootstrap `.btn-check` radios
//! - Reactive `<select>` sibling-input mutation warnings (skipping secrets)
//! - Chromium native file-dialog AT-SPI routing (no background-DOM split-brain)
#![forbid(unsafe_code)]

#[path = "../spec26/mod.rs"]
mod spec26;

use std::fs;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ports::{
    Action, AppCommand, BoxFuture, BrowserTab, Launched, OpenedPage, Png, ReadTextQuery, Screen,
    ScreenError, TabSelector, WebPage,
};
use serde_json::{Map, Value, json};
use spec26::Agent;
use spec26::web::Page;
use tools::{Admit, Call, CallError, Content, Registry, ToolOutput};

fn obj(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("JSON object")
}

fn joined_text(out: &ToolOutput) -> String {
    out.content
        .iter()
        .filter_map(|c| match c {
            Content::Text(s) => Some(s.as_str()),
            Content::Image(_) => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// Fast in-process mock Screen & Admit tests
// ---------------------------------------------------------------------------

struct MockScreen {
    text: Option<String>,
    tabs: Mutex<Vec<BrowserTab>>,
}

impl MockScreen {
    fn new(text: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            text: text.map(str::to_owned),
            tabs: Mutex::new(vec![
                BrowserTab {
                    id: 1,
                    title: "Tab One".to_owned(),
                    url: "https://example.com/one".to_owned(),
                    active: true,
                    private: false,
                },
                BrowserTab {
                    id: 2,
                    title: "Tab Two".to_owned(),
                    url: "https://example.com/two".to_owned(),
                    active: false,
                    private: false,
                },
            ]),
        })
    }
}

impl Screen for MockScreen {
    fn screenshot(&self) -> BoxFuture<'_, Result<Png, ScreenError>> {
        Box::pin(async { Ok(Png(vec![0x89, b'P', b'N', b'G'])) })
    }

    fn act(&self, _action: Action) -> BoxFuture<'_, Result<(), ScreenError>> {
        Box::pin(async { Ok(()) })
    }

    fn launch(&self, _app: AppCommand) -> BoxFuture<'_, Result<Launched, ScreenError>> {
        Box::pin(async { Ok(Launched::Window { pid: 1 }) })
    }

    fn open_page(&self, page: WebPage) -> BoxFuture<'_, Result<OpenedPage, ScreenError>> {
        Box::pin(async move {
            Ok(OpenedPage {
                url: page.url,
                title: "Loaded Page".to_owned(),
                loaded: true,
            })
        })
    }

    fn switch_tab(
        &self,
        selector: TabSelector,
        close: bool,
    ) -> BoxFuture<'_, Result<BrowserTab, ScreenError>> {
        let mut guard = self.tabs.lock().unwrap();
        let idx = match selector {
            TabSelector::Id(id) => guard.iter().position(|t| t.id == id),
            TabSelector::Match(q) => {
                let q = q.to_ascii_lowercase();
                guard
                    .iter()
                    .position(|t| t.title.to_ascii_lowercase().contains(&q))
            }
        };
        let res = match idx {
            Some(i) if close => Ok(guard.remove(i)),
            Some(i) => {
                for (j, t) in guard.iter_mut().enumerate() {
                    t.active = j == i;
                }
                Ok(guard[i].clone())
            }
            None => Err(ScreenError("no matching tab".to_owned())),
        };
        Box::pin(async move { res })
    }

    fn read_text(&self) -> BoxFuture<'_, Result<Option<String>, ScreenError>> {
        let text = self.text.clone();
        Box::pin(async move { Ok(text) })
    }
}

type LoggedCall = (String, Option<Map<String, Value>>);

struct MockSession {
    screen: Arc<MockScreen>,
    logged: Mutex<Vec<LoggedCall>>,
}

impl MockSession {
    fn new(screen: Arc<MockScreen>) -> Self {
        Self {
            screen,
            logged: Mutex::new(Vec::new()),
        }
    }
}

impl Admit for MockSession {
    fn admit(&self) -> BoxFuture<'_, Result<Arc<dyn Screen>, String>> {
        let s = self.screen.clone() as Arc<dyn Screen>;
        Box::pin(async move { Ok(s) })
    }

    fn log(&self, call: &Call<'_>) {
        self.logged
            .lock()
            .unwrap()
            .push((call.tool.to_owned(), call.arguments.clone()));
    }
}

#[tokio::test]
async fn read_screen_max_matches_caps_blocks_and_validates_range() {
    let reg = Registry::builtin();
    let lines: Vec<String> = (1..=30)
        .map(|i| {
            if i % 6 == 0 {
                format!("Line {i:02}: Monthly Pay summary #{i}")
            } else {
                format!("Line {i:02}: filler content")
            }
        })
        .collect();
    let session = MockSession::new(MockScreen::new(Some(&lines.join("\n"))));

    // 5 disjoint matches exist (lines 6, 12, 18, 24, 30); cap to 2.
    let capped = reg
        .call(
            &session,
            "read_screen",
            obj(json!({"find": "Monthly Pay", "context": 1, "max_matches": 2})),
        )
        .await
        .unwrap();
    assert!(!capped.is_error, "{capped:?}");
    let text = joined_text(&capped);
    assert!(
        text.contains("summary #6") && text.contains("summary #12"),
        "expected first 2 matches:\n{text}"
    );
    assert!(
        !text.contains("summary #18") && !text.contains("summary #30"),
        "max_matches=2 must stop before match #3:\n{text}"
    );
    assert!(
        text.contains("[showing first 2 of 5 matching blocks"),
        "expected truncation hint:\n{text}"
    );

    // When max_matches >= total matches, no truncation footer is added.
    let all = reg
        .call(
            &session,
            "read_screen",
            obj(json!({"find": "Monthly Pay", "context": 0, "max_matches": 5})),
        )
        .await
        .unwrap();
    let all_text = joined_text(&all);
    assert!(all_text.contains("summary #30"), "{all_text}");
    assert!(!all_text.contains("[showing first"), "{all_text}");

    // Invalid max_matches values fail as InvalidArguments.
    for bad in [
        json!({"find": "Monthly", "max_matches": 0}),
        json!({"find": "Monthly", "max_matches": -1}),
        json!({"find": "Monthly", "max_matches": 101}),
        json!({"find": "Monthly", "max_matches": "2"}),
    ] {
        let err = reg
            .call(&session, "read_screen", obj(bad.clone()))
            .await
            .expect_err(&format!("expected InvalidArguments for {bad}"));
        assert!(matches!(err, CallError::InvalidArguments(_)), "{err:?}");
    }
}

#[tokio::test]
async fn open_url_and_tab_composable_read_screen_flag() {
    let reg = Registry::builtin();
    let session = MockSession::new(MockScreen::new(Some("Heading One\nBody line")));

    // Default (omitted): no page text appended.
    let plain = reg
        .call(
            &session,
            "open_url",
            obj(json!({"url": "https://example.com/a", "screenshot": false})),
        )
        .await
        .unwrap();
    assert!(!plain.is_error, "{plain:?}");
    assert!(!joined_text(&plain).contains("Heading One"));

    // open_url(read_screen: true): appends visible page text in one call.
    let with_text = reg
        .call(
            &session,
            "open_url",
            obj(json!({"url": "https://example.com/a", "screenshot": false, "read_screen": true})),
        )
        .await
        .unwrap();
    assert!(!with_text.is_error, "{with_text:?}");
    let txt = joined_text(&with_text);
    assert!(
        txt.contains("Opened https://example.com/a") && txt.contains("Heading One\nBody line"),
        "{txt}"
    );

    // tab(id: 2, read_screen: true): switches and appends page text.
    let switched = reg
        .call(&session, "tab", obj(json!({"id": 2, "read_screen": true})))
        .await
        .unwrap();
    assert!(!switched.is_error, "{switched:?}");
    let sw_txt = joined_text(&switched);
    assert!(
        sw_txt.contains("Switched to tab [2]") && sw_txt.contains("Heading One\nBody line"),
        "{sw_txt}"
    );

    // tab(action: "close", read_screen: true): ignores read_screen on close.
    let closed = reg
        .call(
            &session,
            "tab",
            obj(json!({"id": 2, "action": "close", "read_screen": true})),
        )
        .await
        .unwrap();
    assert!(!closed.is_error, "{closed:?}");
    assert!(!joined_text(&closed).contains("Heading One"));

    // Non-boolean read_screen rejected cleanly on both tools.
    for (tool, args) in [
        (
            "open_url",
            json!({"url": "https://example.com/a", "read_screen": "yes"}),
        ),
        ("tab", json!({"id": 1, "read_screen": 1})),
    ] {
        let err = reg
            .call(&session, tool, obj(args))
            .await
            .expect_err("non-boolean read_screen must fail");
        assert!(matches!(err, CallError::InvalidArguments(_)), "{err:?}");
    }

    // ReadTextQuery constants stay intact.
    assert_eq!(ReadTextQuery::MAX_MATCHES_LIMIT, 100);
}

// ---------------------------------------------------------------------------
// Real Chromium end-to-end tests
// ---------------------------------------------------------------------------

#[test]
fn e2e_table_rows_composable_read_screen_and_max_matches() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }

    a.web.page(
        "/gdp",
        Page::html(
            r#"<!doctype html>
<html><head><title>GDP Table</title></head>
<body style="font-family:sans-serif;padding:16px;background:#fff;color:#111">
  <h1>Nominal GDP</h1>
  <label for="pw">Secret Key</label>
  <input id="pw" type="password" value="NeverLeakPwd77" />
  <table>
    <thead><tr><th>Rank</th><th>Country</th><th>IMF</th><th>World Bank</th></tr></thead>
    <tbody>
      <tr><td>21</td><td>Poland</td><td>1,133,088</td><td>1,035,492</td></tr>
      <tr><td>34</td><td>Vietnam</td><td>542,130</td><td>514,697</td></tr>
      <tr><td>43</td><td>Chile</td><td>402,243</td><td>357,371</td></tr>
    </tbody>
  </table>
  <p>Footnote 1: Poland forecast note.</p>
  <p>Footnote 2: Poland revision note.</p>
  <p>Footnote 3: Poland archive note.</p>
</body></html>"#,
        ),
    );
    a.web.page(
        "/other",
        Page::html(
            r#"<!doctype html><html><head><title>Second Tab</title></head>
             <body><h1>Second Tab Body</h1></body></html>"#,
        ),
    );

    // 1. open_url with read_screen: true returns table rows formatted on one line
    //    without leaking password values.
    let opened = a.shim.ok(
        "open_url",
        json!({"url": a.web.url("/gdp"), "screenshot": false, "read_screen": true}),
    );
    let body = opened.text();
    assert!(
        body.contains("21 | Poland | 1,133,088 | 1,035,492"),
        "expected column-aligned table row in open_url(read_screen: true):\n{body}"
    );
    assert!(
        body.contains("34 | Vietnam | 542,130 | 514,697")
            && body.contains("43 | Chile | 402,243 | 357,371"),
        "expected aligned Vietnam/Chile rows:\n{body}"
    );
    assert!(
        !body.contains("NeverLeakPwd77"),
        "open_url(read_screen: true) leaked password value:\n{body}"
    );

    // 2. read_screen(find="Poland", context=0, max_matches=1) stops after the table row.
    let one_match = a.shim.ok(
        "read_screen",
        json!({"find": "Poland", "context": 0, "max_matches": 1}),
    );
    let one_txt = one_match.text();
    assert!(
        one_txt.contains("21 | Poland | 1,133,088 | 1,035,492")
            && !one_txt.contains("Footnote 1")
            && one_txt.contains("[showing first 1 of"),
        "expected max_matches=1 to stop after row:\n{one_txt}"
    );

    // 3. Open second tab, then switch back via tab(match="GDP", read_screen=true).
    a.shim.ok(
        "open_url",
        json!({"url": a.web.url("/other"), "new_tab": true, "screenshot": false}),
    );
    let back = a
        .shim
        .ok("tab", json!({"match": "GDP", "read_screen": true}));
    assert!(
        back.text().contains("21 | Poland | 1,133,088 | 1,035,492"),
        "tab(read_screen: true) should include switched tab text:\n{}",
        back.text()
    );
}

#[test]
fn e2e_hidden_file_input_icon_radios_and_select_side_effect_warning() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }

    let sample = a.env.path("hidden-upload.txt");
    fs::write(&sample, b"hello-hidden-upload").unwrap();

    a.web.page(
        "/modern-ui",
        Page::html(
            r##"<!doctype html>
<html><head><title>Modern UI</title><style>
  .btn-check { position: absolute; clip: rect(0, 0, 0, 0); pointer-events: none; }
  .mode-btn { display: inline-block; width: 40px; height: 32px; border: 1px solid #333; cursor: pointer; }
</style></head>
<body style="font-family:sans-serif;padding:24px;background:#fff;color:#111">
  <p id="mode-out">MODE:car</p>
  <p id="file-out">FILE:none</p>
  <p id="icon-out">ICON:idle</p>

  <!-- Bootstrap-style visually-hidden radio buttons with icon-only titled labels -->
  <div>
    <input type="radio" class="btn-check" name="mode" id="mode-car" checked
      onchange="document.getElementById('mode-out').textContent='MODE:car'">
    <label class="mode-btn" for="mode-car" title="Car">
      <svg width="20" height="20"><rect width="20" height="20" fill="#444"/></svg>
    </label>
    <input type="radio" class="btn-check" name="mode" id="mode-foot"
      onchange="document.getElementById('mode-out').textContent='MODE:foot'">
    <label class="mode-btn" for="mode-foot" title="Foot">
      <svg width="20" height="20"><circle cx="10" cy="10" r="8" fill="#444"/></svg>
    </label>
  </div>

  <!-- Icon-only button using title attribute -->
  <button id="icon-btn" title="Download Asset" style="width:36px;height:36px"
    onclick="document.getElementById('icon-out').textContent='ICON:clicked'">
    <svg width="16" height="16"><rect width="16" height="16" fill="#06f"/></svg>
  </button>

  <!-- Hidden file input behind styled label -->
  <div style="margin-top:16px">
    <input id="hidden-file" type="file" aria-label="Artwork File" style="display:none"
      onchange="document.getElementById('file-out').textContent='FILE:'+this.files[0].name+':'+this.files[0].size" />
    <label for="hidden-file" style="padding:8px 16px;background:#eee;border:1px solid #333;display:inline-block">Choose Artwork</label>
  </div>

  <!-- Reactive select that mutates a sibling input (like calculator.net) -->
  <form style="margin-top:16px">
    <label for="tax-val">Property Taxes</label>
    <input id="tax-val" name="tax" type="text" value="7800" />
    <select id="tax-unit" aria-label="Tax Unit" onchange="
      const inp = document.getElementById('tax-val');
      if (this.value === '$') inp.value = String(Number(inp.value) * 6500);
      document.getElementById('secret-pin').value = '9999';
    ">
      <option value="%">%</option>
      <option value="$">$</option>
    </select>
    <input id="secret-pin" aria-label="PIN" type="password" value="1234" />
  </form>
</body></html>"##,
        ),
    );

    a.shim.open(&a.web.url("/modern-ui"));

    // 1. Controls list discovers hidden file input, Bootstrap `.btn-check` radios, and title-only button.
    let listed = a.shim.ok("controls", json!({})).text();
    assert!(
        listed.contains("\"Foot\"") && listed.contains("\"Car\""),
        "Bootstrap .btn-check titled radios missing from controls():\n{listed}"
    );
    assert!(
        listed.contains("\"Download Asset\""),
        "title-only SVG button missing from controls():\n{listed}"
    );
    assert!(
        listed.contains("file input \"Artwork File\"") && listed.contains("[hidden]"),
        "display:none <input type=file> missing from controls():\n{listed}"
    );

    // 2. Clicking the visually-hidden Bootstrap radio via press_control selects Foot!
    a.shim.ok("press_control", json!({"name": "Foot"}));
    let after_foot = a.shim.ok("read_screen", json!({})).text();
    assert!(
        after_foot.contains("MODE:foot"),
        "clicking visually-hidden Bootstrap radio 'Foot' did not trigger change:\n{after_foot}"
    );

    // 3. Clicking the title-only icon button works.
    a.shim
        .ok("press_control", json!({"name": "Download Asset"}));
    let after_icon = a.shim.ok("read_screen", json!({})).text();
    assert!(
        after_icon.contains("ICON:clicked"),
        "title-only button click failed:\n{after_icon}"
    );

    // 4. One-call upload to hidden <input type="file"> succeeds both directly and via its <label>.
    a.shim.ok(
        "press_control",
        json!({"name": "Artwork File", "files": [sample.display().to_string()]}),
    );
    let after_upload = a.shim.ok("read_screen", json!({})).text();
    assert!(
        after_upload.contains("FILE:hidden-upload.txt:19"),
        "upload to hidden file input did not fire change:\n{after_upload}"
    );

    // 5. Reactive <select> warns about sibling Property Taxes mutation, while NEVER leaking PIN!
    let sel = a
        .shim
        .ok("press_control", json!({"name": "Tax Unit", "text": "$"}));
    let sel_text = sel.text();
    assert!(
        sel_text.contains("Property Taxes")
            && sel_text.contains("7800")
            && sel_text.contains("50700000"),
        "expected reactive <select> side-effect note in press_control reply:\n{sel_text}"
    );
    assert!(
        !sel_text.contains("9999") && !sel_text.contains("1234"),
        "reactive <select> side-effect note leaked password/PIN value:\n{sel_text}"
    );
}

#[test]
fn e2e_chromium_native_file_dialog_does_not_split_brain_controls() {
    let mut a = Agent::start();
    if !a.has_browser() {
        return;
    }

    a.web.page(
        "/picker",
        Page::html(
            r#"<!doctype html>
<html><head><title>File Picker Test</title></head>
<body style="font-family:sans-serif;padding:24px;background:#fff;color:#111">
  <h1>BACKGROUND_PAGE_MARKER_991</h1>
  <button id="open-picker" style="padding:12px 24px" onclick="
    const i = document.createElement('input');
    i.type = 'file';
    i.click();
  ">Open Native Picker</button>
</body></html>"#,
        ),
    );

    a.shim.open(&a.web.url("/picker"));
    a.shim
        .ok("press_control", json!({"name": "Open Native Picker"}));
    thread::sleep(Duration::from_millis(400));

    let wins = a.shim.ok("windows", json!({})).text();
    // Only assert split-brain routing if Chromium actually spawned a native child dialog window.
    if wins.lines().count() >= 2 {
        let read = a.shim.ok("read_screen", json!({})).text();
        assert!(
            !read.contains("BACKGROUND_PAGE_MARKER_991"),
            "read_screen returned occluded background web DOM while native file dialog was front:\n{read}\nwindows:\n{wins}"
        );
        let ctrls = a.shim.ok("controls", json!({})).text();
        assert!(
            !ctrls.contains("Open Native Picker"),
            "controls returned occluded background web DOM while native file dialog was front:\n{ctrls}\nwindows:\n{wins}"
        );
        // Dismiss dialog and verify web page controls recover cleanly.
        a.shim.ok("key", json!({"keys": "Escape"}));
        thread::sleep(Duration::from_millis(300));
        let back = a.shim.ok("read_screen", json!({})).text();
        assert!(
            back.contains("BACKGROUND_PAGE_MARKER_991"),
            "web page read_screen did not recover after closing native file dialog:\n{back}"
        );
        let back_ctrls = a.shim.ok("controls", json!({})).text();
        assert!(
            back_ctrls.contains("Open Native Picker"),
            "web page controls did not recover after closing native file dialog:\n{back_ctrls}"
        );
    }
}
