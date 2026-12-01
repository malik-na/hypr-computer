//! #196 prototype: compares the five matching methods on the captured corpus.
//! `analyze <corpus-dir>` prints markdown tables; `sheet <corpus-dir> <out-dir>` writes contact sheets.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Instant;

struct Pair {
    app: String,
    class: String,
    sub: String,
    id: String,
    note: String,
    target: String,
    /// The group it is scored in (see `group_of`).
    group: &'static str,
    a: Vec<u8>,
    b: Vec<u8>,
}

fn load_png(p: &Path) -> Vec<u8> {
    let mut r = png::Decoder::new(fs::File::open(p).unwrap()).read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (64, 64));
    buf.truncate(info.buffer_size());
    buf
}

fn load(dir: &Path) -> Vec<Pair> {
    let mut v = Vec::new();
    for app in ["web", "term"] {
        let m = fs::read_to_string(dir.join(format!("manifest-{app}.tsv"))).unwrap();
        for line in m.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let id = f[4];
            let a = load_png(&dir.join(app).join(format!("{id}-ref.png")));
            let b = load_png(&dir.join(app).join(format!("{id}-cand.png")));
            let group = group_of(f[0], f[1], f[2], a == b);
            v.push(Pair { app: f[0].into(), class: f[1].into(), sub: f[2].into(), id: id.into(), note: f[5].into(), target: f[3].into(), group, a, b });
        }
    }
    v
}

/// Scoring groups. `hover` is a pointer-state flip on the web page (the reference has the pointer
/// on the target and the candidate does not, or the reverse), which really does change the pixels.
/// `blind` is a pair labelled different/loading whose two crops are byte-identical: nothing in the
/// crop changed, so no method can tell; it is listed and left out of the scoring.
fn group_of(app: &str, class: &str, sub: &str, identical: bool) -> &'static str {
    match (class, sub) {
        ("same", s) if app == "web" && s.starts_with("hover") => "hover",
        ("same", _) => "same",
        ("minor", "text") => "minor-text",
        ("minor", _) => "minor-shift",
        ("different", _) if identical => "blind",
        ("loading", _) if identical => "blind",
        ("different", _) => "different",
        _ => "loading",
    }
}

const GROUPS: [&str; 6] = ["same", "hover", "minor-text", "minor-shift", "different", "loading"];
/// Weight of each group's error rate in the cost used to pick a tolerance (hover is reported only).
const WEIGHTS: [f64; 6] = [1.0, 0.0, 0.5, 0.5, 1.0, 1.0];
fn expects_match(g: &str) -> bool {
    matches!(g, "same" | "hover" | "minor-text" | "minor-shift")
}

// ------------------------------------------------------------------ methods

fn exact(a: &[u8], b: &[u8]) -> f64 {
    if a == b { 0.0 } else { 1.0 }
}

/// Fraction of pixels where any channel differs by more than `t`.
fn pixfrac(a: &[u8], b: &[u8], t: u8) -> f64 {
    let mut n = 0;
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if (0..4).any(|i| p[i].abs_diff(q[i]) > t) {
            n += 1;
        }
    }
    n as f64 / 4096.0
}

/// Mean absolute difference over R, G, B (0..255).
fn mad(a: &[u8], b: &[u8]) -> f64 {
    let mut s = 0u64;
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        for i in 0..3 {
            s += p[i].abs_diff(q[i]) as u64;
        }
    }
    s as f64 / (4096.0 * 3.0)
}

fn grey(a: &[u8]) -> Vec<f32> {
    a.chunks_exact(4).map(|p| (299.0 * p[0] as f32 + 587.0 * p[1] as f32 + 114.0 * p[2] as f32) / 1000.0).collect()
}

/// Box-filter resize of a 64x64 grey image to w x h.
fn resize(g: &[f32], w: usize, h: usize) -> Vec<f32> {
    let mut out = vec![0f32; w * h];
    for oy in 0..h {
        for ox in 0..w {
            let (x0, x1) = (ox as f32 * 64.0 / w as f32, (ox + 1) as f32 * 64.0 / w as f32);
            let (y0, y1) = (oy as f32 * 64.0 / h as f32, (oy + 1) as f32 * 64.0 / h as f32);
            let (mut s, mut wt) = (0.0, 0.0);
            let mut y = y0.floor() as usize;
            while (y as f32) < y1 {
                let wy = (y as f32 + 1.0).min(y1) - (y as f32).max(y0);
                let mut x = x0.floor() as usize;
                while (x as f32) < x1 {
                    let wx = (x as f32 + 1.0).min(x1) - (x as f32).max(x0);
                    s += g[y * 64 + x] * wx * wy;
                    wt += wx * wy;
                    x += 1;
                }
                y += 1;
            }
            out[oy * w + ox] = s / wt;
        }
    }
    out
}

/// dHash: grey, resized to (n+1) x n, one bit per horizontal neighbour pair (left > right).
fn dhash(a: &[u8], n: usize) -> Vec<u64> {
    let r = resize(&grey(a), n + 1, n);
    let mut bits = vec![0u64; (n * n).div_ceil(64)];
    for y in 0..n {
        for x in 0..n {
            if r[y * (n + 1) + x] > r[y * (n + 1) + x + 1] {
                let i = y * n + x;
                bits[i / 64] |= 1 << (i % 64);
            }
        }
    }
    bits
}

fn hamming(a: &[u64], b: &[u64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x ^ y).count_ones()).sum::<u32>() as f64
}

/// Best over shifts of +-2 px of `f(a window, b window)` on the common 60x60 centre.
fn best_shift(a: &[u8], b: &[u8], f: impl Fn(&[u8], &[u8], usize, usize, usize, usize) -> f64) -> f64 {
    let mut best = f64::MAX;
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            best = best.min(f(a, b, 2, 2, (2 + dx) as usize, (2 + dy) as usize));
        }
    }
    best
}

fn win_pixfrac(a: &[u8], b: &[u8], ax: usize, ay: usize, bx: usize, by: usize, t: u8) -> f64 {
    let mut n = 0;
    for y in 0..60 {
        let (ra, rb) = (&a[((ay + y) * 64 + ax) * 4..][..240], &b[((by + y) * 64 + bx) * 4..][..240]);
        for (p, q) in ra.chunks_exact(4).zip(rb.chunks_exact(4)) {
            if (0..3).any(|i| p[i].abs_diff(q[i]) > t) {
                n += 1;
            }
        }
    }
    n as f64 / 3600.0
}

fn win_mad(a: &[u8], b: &[u8], ax: usize, ay: usize, bx: usize, by: usize) -> f64 {
    let mut s = 0u64;
    for y in 0..60 {
        let (ra, rb) = (&a[((ay + y) * 64 + ax) * 4..][..240], &b[((by + y) * 64 + bx) * 4..][..240]);
        for (p, q) in ra.chunks_exact(4).zip(rb.chunks_exact(4)) {
            for i in 0..3 {
                s += p[i].abs_diff(q[i]) as u64;
            }
        }
    }
    s as f64 / (3600.0 * 3.0)
}

/// 1 - the best normalised cross-correlation of the 60x60 centre of `a` against `b` shifted by up to 2 px.
fn ncc(a: &[u8], b: &[u8]) -> f64 {
    let (ga, gb) = (grey(a), grey(b));
    let stats = |g: &[f32], ox: usize, oy: usize| -> (f32, f32) {
        let mut s = 0.0;
        for y in 0..60 {
            s += g[(oy + y) * 64 + ox..][..60].iter().sum::<f32>();
        }
        let m = s / 3600.0;
        let mut v = 0.0;
        for y in 0..60 {
            v += g[(oy + y) * 64 + ox..][..60].iter().map(|x| (x - m) * (x - m)).sum::<f32>();
        }
        (m, v)
    };
    let (ma, va) = stats(&ga, 2, 2);
    let mut best = -1.0f32;
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            let (bx, by) = ((2 + dx) as usize, (2 + dy) as usize);
            let (mb, vb) = stats(&gb, bx, by);
            let sc = if va < 1.0 && vb < 1.0 {
                // both flat: a match only if the colour is the same
                if (ma - mb).abs() < 8.0 { 1.0 } else { 0.0 }
            } else if va < 1.0 || vb < 1.0 {
                0.0
            } else {
                let mut c = 0.0;
                for y in 0..60 {
                    let (ra, rb) = (&ga[(2 + y) * 64 + 2..][..60], &gb[(by + y) * 64 + bx..][..60]);
                    c += ra.iter().zip(rb).map(|(p, q)| (p - ma) * (q - mb)).sum::<f32>();
                }
                c / (va * vb).sqrt()
            };
            best = best.max(sc);
        }
    }
    1.0 - best as f64
}

type Dist = Box<dyn Fn(&[u8], &[u8]) -> f64>;

struct Method {
    name: String,
    unit: &'static str,
    dist: Dist,
    /// Time of one replay-time comparison (reference side precomputed where that is natural), ns.
    time: Box<dyn Fn(&[Pair]) -> f64>,
}

fn timeit(pairs: &[Pair], f: &dyn Fn(usize, &Pair) -> f64) -> f64 {
    let mut sink = 0.0;
    for (i, p) in pairs.iter().enumerate() {
        sink += f(i, p); // warm up
    }
    let start = Instant::now();
    let mut n = 0u64;
    while start.elapsed().as_millis() < 400 {
        for (i, p) in pairs.iter().enumerate() {
            sink += f(i, p);
            n += 1;
        }
    }
    let ns = start.elapsed().as_nanos() as f64 / n as f64;
    if sink == f64::MIN { println!("{sink}"); }
    ns
}

fn methods() -> Vec<Method> {
    let mut v: Vec<Method> = Vec::new();
    v.push(Method { name: "exact bytes".into(), unit: "0/1", dist: Box::new(exact), time: Box::new(|p| timeit(p, &|_, q| exact(&q.a, &q.b))) });
    for t in [0u8, 2, 4, 8, 16, 24, 32, 48, 64] {
        v.push(Method {
            name: format!("pixels differing by >{t}"),
            unit: "fraction of 4096",
            dist: Box::new(move |a, b| pixfrac(a, b, t)),
            time: Box::new(move |p| timeit(p, &|_, q| pixfrac(&q.a, &q.b, t))),
        });
    }
    v.push(Method { name: "mean abs diff".into(), unit: "0..255", dist: Box::new(mad), time: Box::new(|p| timeit(p, &|_, q| mad(&q.a, &q.b))) });
    for n in [8usize, 16] {
        v.push(Method {
            name: format!("dHash {n}x{n} ({} bits)", n * n),
            unit: "bits",
            dist: Box::new(move |a, b| hamming(&dhash(a, n), &dhash(b, n))),
            // replay compares the candidate against a hash stored with the step
            time: Box::new(move |p| {
                let refs: Vec<Vec<u64>> = p.iter().map(|q| dhash(&q.a, n)).collect();
                timeit(p, &|i, q| hamming(&refs[i], &dhash(&q.b, n)))
            }),
        });
    }
    for t in [0u8, 4, 8, 16, 32] {
        v.push(Method {
            name: format!("pixels >{t}, best of +-2 px shift"),
            unit: "fraction of 3600",
            dist: Box::new(move |a, b| best_shift(a, b, |a, b, ax, ay, bx, by| win_pixfrac(a, b, ax, ay, bx, by, t))),
            time: Box::new(move |p| timeit(p, &|_, q| best_shift(&q.a, &q.b, |a, b, ax, ay, bx, by| win_pixfrac(a, b, ax, ay, bx, by, t)))),
        });
    }
    v.push(Method {
        name: "mean abs diff, best of +-2 px shift".into(),
        unit: "0..255",
        dist: Box::new(|a, b| best_shift(a, b, win_mad)),
        time: Box::new(|p| timeit(p, &|_, q| best_shift(&q.a, &q.b, win_mad))),
    });
    v.push(Method { name: "NCC, +-2 px shift".into(), unit: "1-ncc", dist: Box::new(ncc), time: Box::new(|p| timeit(p, &|_, q| ncc(&q.a, &q.b))) });
    v
}

// ------------------------------------------------------------------ evaluation

type Rates = [f64; 6];

/// Error rate per group when "match" means distance <= tol. Groups that expect a match count a
/// distance above tol as an error (false mismatch); the others count a distance <= tol (false match).
fn rates(ds: &[(&Pair, f64)], tol: f64, app: Option<&str>) -> Rates {
    let mut r = [0.0; 6];
    for (i, g) in GROUPS.iter().enumerate() {
        let sel: Vec<_> = ds.iter().filter(|(p, _)| p.group == *g && app.is_none_or(|a| p.app == a)).collect();
        if sel.is_empty() {
            continue;
        }
        let bad = sel.iter().filter(|(_, d)| if expects_match(g) { *d > tol } else { *d <= tol }).count();
        r[i] = bad as f64 / sel.len() as f64;
    }
    r
}

fn cost(r: &Rates) -> f64 {
    r.iter().zip(WEIGHTS).map(|(a, w)| a * w).sum()
}

fn pct(x: f64) -> String {
    format!("{:.1}%", 100.0 * x)
}

fn quant(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * q).round() as usize]
}

fn row(r: &Rates) -> String {
    r.iter().map(|x| pct(*x)).collect::<Vec<_>>().join(" | ")
}

/// (balanced tol, strict tol if any)
fn tolerances(ds: &[(&Pair, f64)]) -> (f64, Option<f64>) {
    let mut cands: Vec<f64> = ds.iter().map(|x| x.1).collect();
    cands.sort_by(|a, b| a.partial_cmp(b).unwrap());
    cands.dedup();
    let (mut best_t, mut best_c) = (cands[0], f64::MAX);
    for &t in &cands {
        let c = cost(&rates(ds, t, None));
        if c < best_c - 1e-12 {
            best_c = c;
            best_t = t;
        }
    }
    let min_bad = ds.iter().filter(|(p, _)| !expects_match(p.group) && p.group != "blind").map(|x| x.1).fold(f64::MAX, f64::min);
    let strict = cands.iter().copied().filter(|t| *t < min_bad).fold(-1.0, f64::max);
    (best_t, if strict >= 0.0 { Some(strict) } else { None })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = Path::new(&args[2]);
    let pairs = load(dir);
    if args[1] == "sheet" {
        return sheet(&pairs, Path::new(&args[3]));
    }
    let mut counts: BTreeMap<(String, &str), usize> = BTreeMap::new();
    for p in &pairs {
        *counts.entry((p.app.clone(), p.group)).or_default() += 1;
    }
    println!("## Corpus\n\n| app | group | pairs |\n|---|---|---|");
    for ((a, c), n) in &counts {
        println!("| {a} | {c} | {n} |");
    }
    println!("\nLeft out as blind (the two crops are byte-identical although the pair was labelled different or loading):");
    for p in pairs.iter().filter(|p| p.group == "blind") {
        println!("- {} {} ({}/{}, {})", p.app, p.id, p.class, p.sub, p.note);
    }
    let ms = methods();
    let scored: Vec<&Pair> = pairs.iter().filter(|p| p.group != "blind").collect();
    println!("\n## Best tolerance per method\n");
    println!("Match means distance <= tolerance. Error rates are false-mismatch for same, hover, minor-text, minor-shift and false-match for different, loading. Balanced tolerance minimises same + 0.5*minor-text + 0.5*minor-shift + different + loading (hover is reported, not scored; ties go to the smallest tolerance). Strict tolerance is the largest with no false match at all.\n");
    println!("| method | unit | balanced tol | {} | strict tol | strict: same | strict: hover | strict: minor-text | strict: minor-shift | ns/compare |", GROUPS.join(" | "));
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut all: Vec<(Vec<(&Pair, f64)>, f64, Option<f64>, f64)> = Vec::new();
    for m in &ms {
        let ds: Vec<(&Pair, f64)> = scored.iter().map(|p| (*p, (m.dist)(&p.a, &p.b))).collect();
        let (bal, strict) = tolerances(&ds);
        let rb = rates(&ds, bal, None);
        let ns = (m.time)(&pairs);
        let strict_cells = match strict {
            Some(t) => {
                let r = rates(&ds, t, None);
                format!("{t:.4} | {} | {} | {} | {}", pct(r[0]), pct(r[1]), pct(r[2]), pct(r[3]))
            }
            None => "none | - | - | - | -".into(),
        };
        println!("| {} | {} | {:.4} | {} | {} | {:.0} |", m.name, m.unit, bal, row(&rb), strict_cells, ns);
        all.push((ds, bal, strict, ns));
    }
    println!("\n## Distance spread per group (min / median / max)\n");
    println!("| method | {} |\n|---|---|---|---|---|---|---|", GROUPS.join(" | "));
    for (m, (ds, ..)) in ms.iter().zip(&all) {
        let mut cells = Vec::new();
        for g in GROUPS {
            let mut v: Vec<f64> = ds.iter().filter(|(p, _)| p.group == g).map(|x| x.1).collect();
            cells.push(format!("{:.3} / {:.3} / {:.3}", quant(&mut v, 0.0), quant(&mut v, 0.5), quant(&mut v, 1.0)));
        }
        println!("| {} | {} |", m.name, cells.join(" | "));
    }
    // Breakdown for the methods with the lowest cost.
    let mut order: Vec<usize> = (0..ms.len()).collect();
    order.sort_by(|a, b| cost(&rates(&all[*a].0, all[*a].1, None)).partial_cmp(&cost(&rates(&all[*b].0, all[*b].1, None))).unwrap());
    println!("\n## Breakdown at the balanced tolerance, three lowest-cost methods and exact bytes\n");
    let mut show: Vec<usize> = order.iter().copied().take(3).collect();
    if !show.contains(&0) {
        show.push(0);
    }
    for i in show {
        let (ds, bal, ..) = &all[i];
        println!("### {} (tol {:.4})\n", ms[i].name, bal);
        println!("| app | {} |\n|---|---|---|---|---|---|---|", GROUPS.join(" | "));
        for app in ["web", "term"] {
            println!("| {app} | {} |", row(&rates(ds, *bal, Some(app))));
        }
        println!("\n| class/kind | pairs | wrong |\n|---|---|---|");
        let mut groups: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
        for (p, x) in ds {
            let e = groups.entry((p.class.clone(), p.sub.clone())).or_default();
            e.0 += 1;
            e.1 += (if expects_match(p.group) { *x > *bal } else { *x <= *bal }) as usize;
        }
        for ((c, s), (n, w)) in &groups {
            println!("| {c}/{s} | {n} | {w} ({}) |", pct(*w as f64 / *n as f64));
        }
        println!("\nMisjudged pairs (group, app, id, target, note, distance):\n");
        for (p, x) in ds {
            if p.group != "hover" && (if expects_match(p.group) { *x > *bal } else { *x <= *bal }) {
                println!("- {} {} {} target {} ({}) d={:.4}", p.group, p.app, p.id, p.target, p.note, x);
            }
        }
        println!();
    }
    for name in ["pixels >0, best of +-2 px shift", "pixels >8, best of +-2 px shift", "pixels >16, best of +-2 px shift", "pixels differing by >0"] {
        let Some(i) = ms.iter().position(|m| m.name == name) else { continue };
        let ds = &all[i].0;
        println!("## Tolerance sweep: {name}\n");
        println!("| tol (fraction of pixels) | {} |\n|---|---|---|---|---|---|---|", GROUPS.join(" | "));
        for t in [0.005, 0.01, 0.02, 0.03, 0.035, 0.04, 0.05, 0.06, 0.08, 0.1] {
            println!("| {t} | {} |", row(&rates(ds, t, None)));
        }
        println!("\nPer app at tol 0.035 (pairs: {} web, {} term):\n", ds.iter().filter(|(p, _)| p.app == "web").count(), ds.iter().filter(|(p, _)| p.app == "term").count());
        println!("| app | {} |\n|---|---|---|---|---|---|---|", GROUPS.join(" | "));
        for app in ["web", "term"] {
            println!("| {app} | {} |", row(&rates(ds, 0.035, Some(app))));
        }
        println!("\nWrong pairs at tol 0.035 by kind:\n");
        let mut kinds: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
        for (p, x) in ds {
            let e = kinds.entry((p.class.clone(), p.sub.clone())).or_default();
            e.0 += 1;
            e.1 += (if expects_match(p.group) { *x > 0.035 } else { *x <= 0.035 }) as usize;
        }
        for ((c, k), (n, w)) in &kinds {
            println!("- {c}/{k}: {w} of {n}");
        }
        {
            let mut v: Vec<f64> = ds.iter().filter(|(p, _)| p.group == "different" && !(p.id == "different-036" || p.id == "different-042") || p.group == "different" && p.app == "term").map(|x| x.1).collect();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            println!("\nsmallest 4 different distances without the two visually identical web pairs (different-036, different-042): {:?}", &v[..4.min(v.len())]);
        }
        for g in ["different", "loading", "same", "minor-text"] {
            let mut v: Vec<f64> = ds.iter().filter(|(p, _)| p.group == g).map(|x| x.1).collect();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let shown: Vec<String> = if expects_match(g) { v.iter().rev().take(8).map(|x| format!("{x:.4}")).collect() } else { v.iter().take(8).map(|x| format!("{x:.4}")).collect() };
            println!("\n{} {g} distances: {}", if expects_match(g) { "largest 8" } else { "smallest 8" }, shown.join(", "));
        }
        println!();
    }
    println!("## Tolerance chosen on one app, tested on the other (three lowest-cost methods)\n");
    println!("| method | tol from web | rates on term at that tol: {g} | tol from term | rates on web at that tol: {g} |", g = GROUPS.join(" / "));
    println!("|---|---|---|---|---|");
    for &i in order.iter().take(3) {
        let ds = &all[i].0;
        let by = |app: &str| -> Vec<(&Pair, f64)> { ds.iter().filter(|(p, _)| p.app == app).cloned().collect() };
        let (web, term) = (by("web"), by("term"));
        let (tw, _) = tolerances(&web);
        let (tt, _) = tolerances(&term);
        println!("| {} | {:.4} | {} | {:.4} | {} |", ms[i].name, tw, row(&rates(&term, tw, None)).replace(" | ", " / "), tt, row(&rates(&web, tt, None)).replace(" | ", " / "));
    }
}

// ------------------------------------------------------------------ contact sheets

fn sheet(pairs: &[Pair], out: &Path) {
    fs::create_dir_all(out).unwrap();
    let mut groups: BTreeMap<(String, String), Vec<&Pair>> = BTreeMap::new();
    for p in pairs {
        groups.entry((p.app.clone(), p.class.clone())).or_default().push(p);
    }
    for ((app, class), ps) in groups {
        let (cols, s) = (6usize, 2usize);
        let cell = 64 * s;
        let rows = ps.len().div_ceil(cols);
        let (w, h) = (cols * (2 * cell + 10), rows * (cell + 6));
        let mut img = vec![90u8; w * h * 3];
        for (i, p) in ps.iter().enumerate() {
            let (cx, cy) = ((i % cols) * (2 * cell + 10), (i / cols) * (cell + 6));
            for (k, src) in [&p.a, &p.b].into_iter().enumerate() {
                for y in 0..cell {
                    for x in 0..cell {
                        let q = &src[((y / s) * 64 + x / s) * 4..];
                        let o = ((cy + y) * w + cx + k * (cell + 2) + x) * 3;
                        img[o..o + 3].copy_from_slice(&q[..3]);
                    }
                }
            }
        }
        let f = fs::File::create(out.join(format!("{app}-{class}.png"))).unwrap();
        let mut e = png::Encoder::new(f, w as u32, h as u32);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&img).unwrap();
    }
}
