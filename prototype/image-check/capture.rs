//! #196 prototype: captures pairs of 64x64 crops (reference, candidate) around
//! click targets on the project's own agent screen (the real compositor, driven
//! through the daemon and shim as the spec tests do), in a terminal (foot) and
//! on a web page (Chromium, a local static page). Throwaway quality.
//!
//! Run: cargo test -p workspace-tests --test image_check_capture -- --test-threads=1 --nocapture
//! Writes prototype/image-check/corpus/{web,term}/*.png and corpus/manifest-<app>.tsv.
#![forbid(unsafe_code)]
#![allow(dead_code)]

#[path = "../../rust/tests/spec26/mod.rs"]
mod spec26;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serde_json::json;
use spec26::web::Page;
use spec26::{Agent, Image};

const W: i32 = 1280;
const H: i32 = 800;

fn ms(n: u64) {
    sleep(Duration::from_millis(n));
}

/// xorshift, fixed seed: the choices are repeatable, the timing is real.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

// ---------------------------------------------------------------- corpus

struct Out {
    app: &'static str,
    dir: PathBuf,
    manifest: Vec<String>,
    count: HashMap<String, usize>,
}

impl Out {
    fn new(app: &'static str) -> Out {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../prototype/image-check/corpus").join(app);
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Out { app, dir, manifest: Vec::new(), count: HashMap::new() }
    }

    fn crop(img: &Image, cx: i32, cy: i32) -> Vec<u8> {
        let x0 = (cx - 32).clamp(0, W - 64);
        let y0 = (cy - 32).clamp(0, H - 64);
        let mut v = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64 {
            for x in 0..64 {
                let p = img.pixel((x0 + x) as u32, (y0 + y) as u32);
                v.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        v
    }

    fn png(path: &Path, rgba: &[u8]) {
        let f = fs::File::create(path).unwrap();
        let mut enc = png::Encoder::new(f, 64, 64);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(rgba).unwrap();
    }

    /// One pair: reference crop of `a` around `ca`, candidate crop of `b` around `cb`.
    #[allow(clippy::too_many_arguments)]
    fn pair(&mut self, class: &str, sub: &str, target: usize, note: &str, a: &Image, ca: (i32, i32), b: &Image, cb: (i32, i32)) {
        let n = self.count.entry(class.to_owned()).or_insert(0);
        *n += 1;
        let id = format!("{class}-{:03}", *n);
        Self::png(&self.dir.join(format!("{id}-ref.png")), &Self::crop(a, ca.0, ca.1));
        Self::png(&self.dir.join(format!("{id}-cand.png")), &Self::crop(b, cb.0, cb.1));
        self.manifest.push(format!("{}\t{class}\t{sub}\t{target}\t{id}\t{note}", self.app));
    }

    fn finish(self) {
        let p = self.dir.parent().unwrap().join(format!("manifest-{}.tsv", self.app));
        fs::write(&p, self.manifest.join("\n") + "\n").unwrap();
        let mut keys: Vec<_> = self.count.iter().collect();
        keys.sort();
        eprintln!("{}: {:?}", self.app, keys);
    }
}

// ---------------------------------------------------------------- web page

/// The six click targets on the page (page pixels = screen pixels).
const T: [(i32, i32); 6] = [(69, 226), (130, 300), (100, 371), (140, 56), (240, 142), (110, 440)];
const AWAY: (i32, i32) = (1200, 780);

#[derive(Clone, Default)]
struct V {
    /// Digits of the little badges beside each target.
    d: u32,
    shift: (i32, i32),
    off: [(i32, i32); 6],
    /// Bit i: element i has other text.
    alt_mask: u8,
    /// 1: every string differs. 2: dark theme. 3: strings differ and things moved.
    page: u8,
    /// A parser-blocking slow script before group s (0..=3).
    slow: Option<u8>,
    /// Skeleton placeholders instead of content (1 plain, 2 shimmer, 3 spinner).
    skel: u8,
}

fn html(v: &V) -> String {
    let dark = v.page == 2;
    let (bg, fg, card) = if dark { ("#1a202c", "#e2e8f0", "#2d3748") } else { ("#f4f6f8", "#1a202c", "#ffffff") };
    let texts = v.page == 1 || v.page == 3;
    let mut off = v.off;
    if v.page == 3 {
        for (i, o) in off.iter_mut().enumerate() {
            *o = (40 + 25 * i as i32, 30 - 12 * i as i32);
        }
    }
    let alt = |i: usize| texts || (v.alt_mask >> i) & 1 == 1;
    let n = 1000 + v.d;
    let mut s = format!(
        "<!doctype html><html><head><meta charset=utf-8><title>Settings</title><style>\
html,body{{margin:0;height:100%;background:{bg};color:{fg};font:16px/22px 'DejaVu Sans',sans-serif}}\
.e{{position:absolute;white-space:nowrap}}\
.b{{position:absolute;background:{card};color:#555;border-radius:9px;padding:0 5px;font-size:12px;line-height:16px;border:1px solid #cbd5e0}}\
input.t{{width:320px;height:36px;box-sizing:border-box;border:1px solid #a0aec0;border-radius:4px;padding:0 8px;font:16px sans-serif;background:{card};color:{fg}}}\
input.t:hover{{border-color:#2b6cb0}}\
button.s{{width:140px;height:40px;border:0;border-radius:4px;background:#2b6cb0;color:#fff;font:600 16px sans-serif}}\
button.s:hover{{background:#1a365d}}\
a.l{{color:#2b6cb0;text-decoration:underline}} a.l:hover{{color:#c05621;text-decoration:none}}\
label.c:hover{{background:#ebf8ff;color:#1a202c}}\
.k{{position:absolute;background:#e2e8f0;border-radius:6px}}\
.sh{{background:linear-gradient(90deg,#e2e8f0 25%,#f7fafc 50%,#e2e8f0 75%);background-size:200% 100%;animation:sh 1.3s linear infinite}}\
@keyframes sh{{from{{background-position:200% 0}}to{{background-position:-200% 0}}}}\
.sp{{position:absolute;width:20px;height:20px;border:3px solid #cbd5e0;border-top-color:#2b6cb0;border-radius:50%;animation:rot .9s linear infinite}}\
@keyframes rot{{to{{transform:rotate(360deg)}}}}\
</style></head><body><div style='position:absolute;left:{}px;top:{}px'>",
        v.shift.0, v.shift.1
    );
    // (left, top, w, h) of each element, for placeholders.
    let boxes: [(i32, i32, i32, i32); 6] = [(60, 208, 320, 36), (60, 280, 140, 40), (60, 360, 100, 22), (60, 36, 300, 40), (60, 120, 520, 44), (60, 430, 160, 22)];
    if v.skel > 0 {
        let cls = if v.skel == 2 { "k sh" } else { "k" };
        for (i, b) in boxes.iter().enumerate() {
            s += &format!("<div class='{cls}' style='left:{}px;top:{}px;width:{}px;height:{}px'></div>", b.0, b.1, b.2, b.3);
            if v.skel == 3 {
                s += &format!("<div class=sp style='left:{}px;top:{}px;animation-delay:-{}ms'></div>", T[i].0 - 10, T[i].1 - 10, 137 * (i as i32 + 1) % 900);
            }
        }
        s += "</div></body></html>";
        return s;
    }
    let badge = |i: usize| format!("<span class=b style='left:{}px;top:{}px'>{n}</span>", T[i].0 + 4 + off[i].0, T[i].1 + 12 + off[i].1);
    let slow = |g: u8| if v.slow == Some(g) { "<script src='/slow.js'></script>".to_owned() } else { String::new() };
    // group 0: heading and paragraph
    s += &slow(0);
    s += &format!(
        "<h1 class=e style='left:{}px;top:{}px;margin:0;font-size:32px;line-height:40px'>{}</h1>{}",
        60 + off[3].0,
        36 + off[3].1,
        if alt(3) { "Billing settings" } else { "Account settings" },
        badge(3)
    );
    s += &format!(
        "<p class=e style='left:{}px;top:{}px;width:520px;margin:0;white-space:normal'>{}</p>{}",
        60 + off[4].0,
        120 + off[4].1,
        if alt(4) {
            "Review your invoices and payment methods. Charges appear on the first day of each month, and receipts are emailed to the owner."
        } else {
            "Update your profile and notification preferences. Changes apply to every device you are signed in on, including phones and tablets."
        },
        badge(4)
    );
    s += &slow(1);
    s += &format!(
        "<input class='e t' autofocus {} style='left:{}px;top:{}px'>{}",
        if alt(0) { "value='Pat Example'" } else { "placeholder='name@example.test'" },
        60 + off[0].0,
        208 + off[0].1,
        badge(0)
    );
    s += &slow(2);
    s += &format!(
        "<button class='e s' style='left:{}px;top:{}px'>{}</button>{}",
        60 + off[1].0,
        280 + off[1].1,
        if alt(1) { "Delete all" } else { "Save changes" },
        badge(1)
    );
    s += &slow(3);
    s += &format!(
        "<a class='e l' href='#' style='left:{}px;top:{}px'>{}</a>{}",
        60 + off[2].0,
        360 + off[2].1,
        if alt(2) { "View account" } else { "View history" },
        badge(2)
    );
    s += &format!(
        "<label class='e c' style='left:{}px;top:{}px'><input type=checkbox checked style='margin:0 6px 0 0;vertical-align:-2px'>{}</label>{}",
        60 + off[5].0,
        430 + off[5].1,
        if alt(5) { "Email me receipts" } else { "Email me updates" },
        badge(5)
    );
    s += "<a class=e href='/L' style='left:1000px;top:700px'>Reports</a>";
    s += "</div></body></html>";
    s
}

struct Web {
    a: Agent,
}

impl Web {
    fn open(&mut self, name: &str, v: &V) {
        let path = format!("/{name}");
        self.a.web.page(&path, Page::html(html(v)));
        let url = self.a.web.url(&path);
        self.a.shim.open(&url);
    }
    fn shot(&mut self) -> Image {
        self.a.shim.screenshot()
    }
    fn mv(&mut self, p: (i32, i32)) {
        self.a.shim.ok("move", json!({"x": p.0, "y": p.1}));
        ms(160);
    }
}

fn web_corpus() {
    let a = Agent::start();
    assert!(a.has_browser(), "needs Chromium");
    let mut w = Web { a };
    let mut out = Out::new("web");
    let mut rng = Rng(0x9e3779b97f4a7c15);
    let base = V::default();

    w.open("base", &base);
    w.mv(AWAY);
    ms(400);
    let a0 = w.shot();
    // The browser window has its own tab strip and address bar above the page:
    // find the page's origin on the screen from the blue button (page 60,280).
    let (mut bx, mut by) = (i32::MAX, i32::MAX);
    for y in 200..H {
        for x in 0..400 {
            if spec26::close(a0.pixel(x as u32, y as u32), [0x2b, 0x6c, 0xb0]) {
                bx = bx.min(x);
                by = by.min(y);
            }
        }
    }
    let (ox, oy) = (bx - 60, by - 280);
    eprintln!("page origin on the screen: {ox},{oy}");
    let tg: Vec<(i32, i32)> = T.iter().map(|p| (p.0 + ox, p.1 + oy)).collect();
    let nav = (1020 + ox, 710 + oy);

    // ---- same: caret blink, pointer presence/hover, timing, a fresh render.
    for t in 0..6 {
        for k in 0..6 {
            let (ra, rb);
            match k {
                0 | 4 => {
                    w.mv(AWAY);
                    ra = w.shot();
                    ms(rng.range(90, 900));
                    rb = w.shot();
                }
                1 => {
                    w.mv(tg[t]);
                    ra = w.shot();
                    w.mv(AWAY);
                    ms(rng.range(0, 700));
                    rb = w.shot();
                }
                2 => {
                    w.mv(AWAY);
                    ra = w.shot();
                    w.mv(tg[t]);
                    ms(rng.range(0, 700));
                    rb = w.shot();
                }
                _ => {
                    w.mv(tg[t]);
                    ra = w.shot();
                    w.open("base", &base);
                    w.mv((tg[t].0 + 1, tg[t].1));
                    ms(rng.range(100, 700));
                    rb = w.shot();
                }
            }
            let sub = ["time", "hover-off", "hover-on", "reload", "time", "reload"][k];
            out.pair("same", sub, t, sub, &ra, tg[t], &rb, tg[t]);
        }
    }

    // ---- minor: badge digits changed, or the page shifted a pixel.
    let minors: Vec<(&str, V)> = vec![
        ("badge-1glyph", V { d: 1, ..base.clone() }),
        ("badge-2glyph", V { d: 37, ..base.clone() }),
        ("badge-3glyph", V { d: 458, ..base.clone() }),
        ("badge-4glyph", V { d: 8765, ..base.clone() }),
        ("shift-0,+1", V { shift: (0, 1), ..base.clone() }),
        ("shift-0,-1", V { shift: (0, -1), ..base.clone() }),
        ("shift-+1,0", V { shift: (1, 0), ..base.clone() }),
        ("shift--1,0", V { shift: (-1, 0), ..base.clone() }),
        ("shift-+1,+1", V { shift: (1, 1), ..base.clone() }),
    ];
    for (name, v) in &minors {
        w.open("minor", v);
        w.mv(AWAY);
        ms(300);
        let b = w.shot();
        for t in 0..6 {
            out.pair("minor", if name.starts_with("badge") { "text" } else { "shift" }, t, name, &a0, tg[t], &b, tg[t]);
        }
    }

    // ---- different: moved, other text on the element, another page.
    let mut diff: Vec<(&str, &str, V)> = Vec::new();
    for (name, d) in [("moved-+40,0", (40, 0)), ("moved-0,+40", (0, 40)), ("moved--30,+30", (-30, 30)), ("moved-+100,0", (100, 0)), ("moved-0,+24", (0, 24))] {
        diff.push((name, "moved", V { off: [d; 6], ..base.clone() }));
    }
    diff.push(("label-changed", "label", V { alt_mask: 0b111111, ..base.clone() }));
    diff.push(("page-other-strings", "page", V { page: 1, ..base.clone() }));
    diff.push(("page-dark", "page", V { page: 2, ..base.clone() }));
    diff.push(("page-other-layout", "page", V { page: 3, ..base.clone() }));
    for (name, sub, v) in &diff {
        w.open("diff", v);
        w.mv(AWAY);
        ms(300);
        let b = w.shot();
        for t in 0..6 {
            out.pair("different", sub, t, name, &a0, tg[t], &b, tg[t]);
        }
    }

    // ---- loading: a page still arriving (a slow blocking script; the click that
    // navigates there returns at once), and skeleton placeholders.
    w.a.web.page("/slow.js", Page { content_type: "text/javascript", body: String::new(), headers: Vec::new(), delay: Duration::from_millis(6000) });
    // elements already rendered before the slow script of group s
    let present: [&[usize]; 4] = [&[], &[3, 4], &[3, 4, 0], &[3, 4, 0, 1]];
    for s in 0..4u8 {
        for rep in 0..2 {
            w.a.web.page("/L", Page::html(html(&V { slow: Some(s), ..base.clone() })));
            w.open("base", &base);
            w.mv(AWAY);
            ms(200);
            w.a.shim.ok("click", json!({"x": nav.0, "y": nav.1}));
            ms(if rep == 0 { 500 } else { 1100 });
            let b = w.shot();
            for t in 0..6 {
                if present[s as usize].contains(&t) {
                    continue; // already on screen: nothing is missing at this target
                }
                out.pair("loading", "partial", t, &format!("slow script before group {s}, {}ms", if rep == 0 { 500 } else { 1100 }), &a0, tg[t], &b, tg[t]);
            }
        }
    }
    for skel in 1..=3u8 {
        for rep in 0..2 {
            w.open("skel", &V { skel, ..base.clone() });
            w.mv(AWAY);
            ms(rng.range(100, 900));
            let b = w.shot();
            for t in 0..6 {
                out.pair("loading", "skeleton", t, &format!("skeleton {skel} #{rep}"), &a0, tg[t], &b, tg[t]);
            }
        }
    }
    out.finish();
}

// ---------------------------------------------------------------- terminal

const TERM_PY: &str = r##"
import sys, termios
ack = sys.argv[1]
fd = sys.stdin.fileno()
a = termios.tcgetattr(fd); a[3] &= ~termios.ECHO; termios.tcsetattr(fd, termios.TCSANOW, a)
o = sys.stdout
def at(r, c, s, attr=""):
    if r >= 1 and c >= 1:
        o.write("\033[%d;%dH%s%s\033[0m" % (r, c, attr, s))
FILL = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega".split()
def dense(page):
    for r in range(1, 41):
        line = ""
        i = r * 7 + page * 3
        while len(line) < 150:
            line += FILL[i % len(FILL)] + " "
            i += 5 + page
        at(r, 1, line[:150], "\033[44;97m" if page == 2 else "")
def render(p):
    page = int(p.get("page", 0)); n = int(p.get("n", 0)); dr = int(p.get("dr", 0)); dc = int(p.get("dc", 0))
    alt = int(p.get("alt", 0)); load = int(p.get("load", -1)); spin = int(p.get("spin", -1))
    o.write("\033[?25l\033[2J\033[H")
    if p.get("cal"):
        for r in range(5, 8): at(r, 1, " " * 40, "\033[7m")
        return
    cur = (4 + dr, 3 + dc)
    if page in (1, 2):
        dense(page); at(20, 3, "$ "); cur = (20, 5)
    else:
        blocks = [4, 11, 18, 25, 32]
        other = alt & 1 or page == 3
        def present(i): return load < 0 or i < load
        def blk(i, f):
            if present(i): f(blocks[i] + dr)
            elif spin >= 0:
                at(blocks[i] + dr, 3 + dc, "loading " + "|/-\\"[(spin + i) % 4] + " " + "..." * (1 + i % 2), "\033[2m")
        def b0(r):
            at(r, 3 + dc, "# " if other else "$ "); at(r + 1, 3 + dc, ("tasks: %d" if other else "jobs: %d") % (100 + n))
        def b1(r):
            at(r, 3 + dc, "ok: found 3 files in config.d/ " if (alt & 2 or page == 3) else "error: file not found: config.toml"); at(r + 1, 3 + dc, "retries left: %d" % (100 + n))
        def b2(r):
            at(r, 6 + dc, " Quit program  " if (alt & 4 or page == 3) else " Save changes ", "\033[7m"); at(r + 1, 6 + dc, "%d pending" % (100 + n))
        def b3(r):
            fill = 16 if (alt & 8 or page == 3) else 10
            at(r, 3 + dc, "progress [" + "#" * fill + "-" * (20 - fill) + "] %d%%" % (fill * 5)); at(r + 1, 20 + dc, "eta %ds" % (100 + n))
        def b4(r):
            alt4 = alt & 16 or page == 3
            at(r, 3 + dc, "HOST      PORT   PROTO" if alt4 else "NAME      SIZE   MODE", "\033[1m")
            at(r + 1, 3 + dc, "db-01     5432   tcp" if alt4 else "main.rs   4096   rw-"); at(r + 2, 3 + dc, "%d files" % (100 + n))
        for i, f in enumerate([b0, b1, b2, b3, b4]): blk(i, f)
        if load >= 0:
            at(2, 3, "Loading " + "|/-\\"[max(spin, 0) % 4] + "  [" + "#" * (load * 4) + " " * (20 - load * 4) + "]")
    o.write("\033[%d;%dH\033[?25h" % cur)
for line in sys.stdin:
    p = dict(kv.split("=", 1) for kv in line.split() if "=" in kv)
    render(p); o.flush()
    open(ack, "w").write(p.get("id", "0"))
"##;

/// The five terminal targets, as (row, col) of a cell (1-based).
const TERM_CELLS: [(i32, i32); 5] = [(4, 3), (11, 12), (18, 13), (25, 23), (33, 12)];

struct Term {
    a: Agent,
    ack: PathBuf,
    id: u32,
    x0: f64,
    y0: f64,
    cw: f64,
    ch: f64,
}

impl Term {
    fn send(&mut self, spec: &str) {
        self.id += 1;
        let want = self.id.to_string();
        let line = format!("{spec} id={}\n", self.id);
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            self.a.shim.ok("type", json!({"text": line}));
            let t = Instant::now() + Duration::from_millis(2500);
            while Instant::now() < t {
                if fs::read_to_string(&self.ack).unwrap_or_default().trim() == want {
                    ms(180);
                    return;
                }
                ms(20);
            }
            assert!(Instant::now() < end, "the terminal script never acknowledged {spec}");
        }
    }
    fn cell(&self, (r, c): (i32, i32)) -> (i32, i32) {
        ((self.x0 + (c - 1) as f64 * self.cw + self.cw / 2.0) as i32, (self.y0 + (r - 5) as f64 * self.ch + self.ch / 2.0) as i32)
    }
    fn shot(&mut self) -> Image {
        self.a.shim.screenshot()
    }
    fn mv(&mut self, p: (i32, i32)) {
        self.a.shim.ok("move", json!({"x": p.0, "y": p.1}));
        ms(160);
    }
}

fn term_corpus() {
    let a = Agent::start();
    let script = a.env.path("term.py");
    fs::write(&script, TERM_PY).unwrap();
    let ack = a.env.path("ack");
    let mut t = Term { a, ack: ack.clone(), id: 0, x0: 0.0, y0: 0.0, cw: 0.0, ch: 0.0 };
    t.a.shim.ok("launch_app", json!({"app": "foot", "args": ["-o", "cursor.blink=yes", "python3", "-u", script.display().to_string(), ack.display().to_string()]}));
    ms(800);
    // Calibrate: a 40x3 block of reverse-video cells at row 5, col 1.
    t.send("cal=1");
    let img = t.shot();
    let bg = img.pixel(1279, 799);
    let (mut l, mut tp, mut r, mut b) = (i32::MAX, i32::MAX, 0, 0);
    for y in 0..400 {
        for x in 0..700 {
            let p = img.pixel(x, y);
            if p.iter().zip(bg).any(|(a, b)| a.abs_diff(b) > 60) {
                let (x, y) = (x as i32, y as i32);
                l = l.min(x);
                tp = tp.min(y);
                r = r.max(x);
                b = b.max(y);
            }
        }
    }
    t.x0 = l as f64;
    t.y0 = tp as f64;
    t.cw = (r - l + 1) as f64 / 40.0;
    t.ch = (b - tp + 1) as f64 / 3.0;
    eprintln!("term cell {}x{} at {},{}", t.cw, t.ch, t.x0, t.y0);

    let mut out = Out::new("term");
    let mut rng = Rng(0xdeadbeefcafef00d);
    let base = "page=0";
    let away = AWAY;
    t.send(base);
    t.mv(away);
    ms(300);
    let a0 = t.shot();
    let cells: Vec<(i32, i32)> = TERM_CELLS.iter().map(|c| t.cell(*c)).collect();

    // ---- same: caret blink (foot blinks its cursor), pointer, timing, a redraw.
    for ti in 0..5 {
        for k in 0..6 {
            let (ra, rb);
            match k {
                0 | 1 => {
                    t.mv(away);
                    ra = t.shot();
                    ms(rng.range(90, 1100));
                    rb = t.shot();
                }
                2 => {
                    t.mv(cells[ti]);
                    ra = t.shot();
                    t.mv(away);
                    ms(rng.range(0, 700));
                    rb = t.shot();
                }
                3 => {
                    t.mv(away);
                    ra = t.shot();
                    t.mv(cells[ti]);
                    ms(rng.range(0, 700));
                    rb = t.shot();
                }
                _ => {
                    t.mv(away);
                    ra = t.shot();
                    t.send(base); // the program redraws the whole screen
                    ms(rng.range(0, 700));
                    rb = t.shot();
                }
            }
            let sub = ["time", "time", "hover-off", "hover-on", "redraw", "redraw"][k];
            out.pair("same", sub, ti, sub, &ra, cells[ti], &rb, cells[ti]);
        }
    }

    // ---- minor: the digits next to the target changed, or a 1 px offset.
    for (name, n) in [("digits-1", 1), ("digits-2", 37), ("digits-3", 458), ("digits-4", 8765)] {
        t.send(&format!("page=0 n={n}"));
        t.mv(away);
        let b = t.shot();
        for ti in 0..5 {
            out.pair("minor", "text", ti, name, &a0, cells[ti], &b, cells[ti]);
        }
    }
    t.send(base);
    t.mv(away);
    let b = t.shot();
    for (name, d) in [("offset-+1,0", (1, 0)), ("offset--1,0", (-1, 0)), ("offset-0,+1", (0, 1)), ("offset-0,-1", (0, -1))] {
        for ti in 0..5 {
            // a terminal cannot scroll by a pixel: the content is shifted by cropping one pixel off
            out.pair("minor", "shift", ti, name, &a0, cells[ti], &b, (cells[ti].0 + d.0, cells[ti].1 + d.1));
        }
    }

    // ---- different: moved, other text on the element, another screen.
    let mut diff: Vec<(&str, &str, String)> = Vec::new();
    for (name, spec) in [("moved-+5col", "page=0 dc=5"), ("moved-+1col", "page=0 dc=1"), ("moved-+1row", "page=0 dr=1"), ("moved-+2row", "page=0 dr=2"), ("moved-+9col", "page=0 dc=9")] {
        diff.push((name, "moved", spec.to_owned()));
    }
    diff.push(("label-changed", "label", "page=0 alt=31".to_owned()));
    diff.push(("page-dense-text", "page", "page=1".to_owned()));
    diff.push(("page-dense-blue", "page", "page=2".to_owned()));
    diff.push(("page-other-strings", "page", "page=3".to_owned()));
    for (name, sub, spec) in &diff {
        t.send(spec);
        t.mv(away);
        let b = t.shot();
        for ti in 0..5 {
            out.pair("different", sub, ti, name, &a0, cells[ti], &b, cells[ti]);
        }
    }

    // ---- loading: part of the screen not drawn yet, or spinners in its place.
    for load in 0..5 {
        for spin in 0..2 {
            let sp = spin * 2 + load % 2;
            t.send(&format!("page=0 load={load} spin={sp}"));
            t.mv(away);
            ms(rng.range(0, 400));
            let b = t.shot();
            for ti in 0..5 {
                if (ti as i32) < load {
                    continue;
                }
                out.pair("loading", "partial", ti, &format!("load={load} spin={sp}"), &a0, cells[ti], &b, cells[ti]);
            }
        }
    }
    for spin in 0..4 {
        t.send(&format!("page=0 load=0 spin={spin}"));
        ms(rng.range(0, 300));
        let b = t.shot();
        for ti in 0..5 {
            out.pair("loading", "spinner", ti, &format!("spinner phase {spin}"), &a0, cells[ti], &b, cells[ti]);
        }
    }
    out.finish();
}

#[test]
fn a_web_corpus() {
    web_corpus();
}

#[test]
fn b_term_corpus() {
    term_corpus();
}
