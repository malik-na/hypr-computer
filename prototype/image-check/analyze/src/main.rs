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
            v.push(Pair {
                app: f[0].into(),
                class: f[1].into(),
                sub: f[2].into(),
                id: id.into(),
                a: load_png(&dir.join(app).join(format!("{id}-ref.png"))),
                b: load_png(&dir.join(app).join(format!("{id}-cand.png"))),
            });
        }
    }
    v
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

/// 1 - the best normalised cross-correlation of the 60x60 centre of `a` against `b` shifted by up to 2 px.
fn ncc(a: &[u8], b: &[u8]) -> f64 {
    let (ga, gb) = (grey(a), grey(b));
    let win = |g: &[f32], ox: usize, oy: usize| -> Vec<f32> { (0..60).flat_map(|y| (0..60).map(move |x| g[(oy + y) * 64 + ox + x])).collect() };
    let wa = win(&ga, 2, 2);
    let ma = wa.iter().sum::<f32>() / 3600.0;
    let va: f32 = wa.iter().map(|v| (v - ma) * (v - ma)).sum();
    let mut best = -1.0f64;
    for dy in -2i32..=2 {
        for dx in -2i32..=2 {
            let wb = win(&gb, (2 + dx) as usize, (2 + dy) as usize);
            let mb = wb.iter().sum::<f32>() / 3600.0;
            let vb: f32 = wb.iter().map(|v| (v - mb) * (v - mb)).sum();
            let s = if va < 1.0 && vb < 1.0 {
                // both flat: a match only if the colour is the same
                if (ma - mb).abs() < 8.0 { 1.0 } else { 0.0 }
            } else if va < 1.0 || vb < 1.0 {
                0.0
            } else {
                let c: f32 = wa.iter().zip(&wb).map(|(p, q)| (p - ma) * (q - mb)).sum();
                (c / (va * vb).sqrt()) as f64 as f32
            };
            best = best.max(s as f64);
        }
    }
    1.0 - best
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
                let mut i = 0;
                let ns = timeit(p, &|_, q| {
                    let r = &refs[(q.id.len() + i) % refs.len()];
                    i += 1;
                    hamming(r, &dhash(&q.b, n))
                });
                ns
            }),
        });
    }
    v.push(Method { name: "NCC, +-2 px shift".into(), unit: "1-ncc", dist: Box::new(ncc), time: Box::new(|p| timeit(p, &|_, q| ncc(&q.a, &q.b))) });
    v
}

// ------------------------------------------------------------------ evaluation

#[derive(Clone, Copy, Default)]
struct Rates {
    same: f64,
    minor: f64,
    diff: f64,
    loading: f64,
}

/// Error rates when "match" means distance <= tol. same/minor: false-mismatch; different/loading: false-match.
fn rates(ds: &[(&Pair, f64)], tol: f64, app: Option<&str>) -> Rates {
    let mut r = Rates::default();
    for (class, slot) in [("same", 0), ("minor", 1), ("different", 2), ("loading", 3)] {
        let sel: Vec<_> = ds.iter().filter(|(p, _)| p.class == class && app.is_none_or(|a| p.app == a)).collect();
        if sel.is_empty() {
            continue;
        }
        let bad = sel.iter().filter(|(_, d)| if slot < 2 { *d > tol } else { *d <= tol }).count();
        let rate = bad as f64 / sel.len() as f64;
        match slot {
            0 => r.same = rate,
            1 => r.minor = rate,
            2 => r.diff = rate,
            _ => r.loading = rate,
        }
    }
    r
}

fn cost(r: &Rates) -> f64 {
    r.same + 0.5 * r.minor + r.diff + r.loading
}

fn pct(x: f64) -> String {
    format!("{:.1}%", 100.0 * x)
}

fn quant(v: &mut Vec<f64>, q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() - 1) as f64 * q).round() as usize]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = Path::new(&args[2]);
    let pairs = load(dir);
    if args[1] == "sheet" {
        return sheet(&pairs, Path::new(&args[3]));
    }
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for p in &pairs {
        *counts.entry((p.app.clone(), p.class.clone())).or_default() += 1;
    }
    println!("## Corpus\n\n| app | class | pairs |\n|---|---|---|");
    for ((a, c), n) in &counts {
        println!("| {a} | {c} | {n} |");
    }
    let ms = methods();
    println!("\n## Best tolerance per method\n");
    println!("Match means distance <= tolerance. Balanced = tolerance minimising same + 0.5*minor false-mismatch + different + loading false-match rates (ties: smallest). Strict = the largest tolerance with no false match at all.\n");
    println!("| method | unit | balanced tol | same FMis | minor FMis | different FM | loading FM | strict tol | same FMis | minor FMis | ns/compare |");
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    let mut dists_all: Vec<Vec<f64>> = Vec::new();
    for m in &ms {
        let ds: Vec<(&Pair, f64)> = pairs.iter().map(|p| (p, (m.dist)(&p.a, &p.b))).collect();
        dists_all.push(ds.iter().map(|x| x.1).collect());
        let mut cands: Vec<f64> = ds.iter().map(|x| x.1).collect();
        cands.sort_by(|a, b| a.partial_cmp(b).unwrap());
        cands.dedup();
        let (mut best_t, mut best_c) = (cands[0], f64::MAX);
        for &t in &cands {
            let c = cost(&rates(&ds, t, None));
            if c < best_c - 1e-12 {
                best_c = c;
                best_t = t;
            }
        }
        let rb = rates(&ds, best_t, None);
        // strict: largest tolerance below the smallest distance of any different/loading pair
        let min_bad = ds.iter().filter(|(p, _)| p.class == "different" || p.class == "loading").map(|x| x.1).fold(f64::MAX, f64::min);
        let strict_t = cands.iter().copied().filter(|t| *t < min_bad).fold(-1.0, f64::max);
        let rs = if strict_t >= 0.0 { rates(&ds, strict_t, None) } else { Rates { same: 1.0, minor: 1.0, ..Default::default() } };
        let ns = (m.time)(&pairs);
        println!(
            "| {} | {} | {:.4} | {} | {} | {} | {} | {} | {} | {} | {:.0} |",
            m.name, m.unit, best_t, pct(rb.same), pct(rb.minor), pct(rb.diff), pct(rb.loading),
            if strict_t >= 0.0 { format!("{strict_t:.4}") } else { "none".into() }, pct(rs.same), pct(rs.minor), ns
        );
    }
    println!("\n## Distance spread per class (min / median / max), all apps\n");
    println!("| method | same | minor | different | loading |\n|---|---|---|---|---|");
    for (m, d) in ms.iter().zip(&dists_all) {
        let mut cells = Vec::new();
        for class in ["same", "minor", "different", "loading"] {
            let mut v: Vec<f64> = pairs.iter().zip(d).filter(|(p, _)| p.class == class).map(|(_, x)| *x).collect();
            cells.push(format!("{:.3} / {:.3} / {:.3}", quant(&mut v, 0.0), quant(&mut v, 0.5), quant(&mut v, 1.0)));
        }
        println!("| {} | {} |", m.name, cells.join(" | "));
    }
    // Per-app and per-sub breakdown for every method at its balanced tolerance.
    println!("\n## Per app and per kind, at each method's balanced tolerance\n");
    for (m, d) in ms.iter().zip(&dists_all) {
        let ds: Vec<(&Pair, f64)> = pairs.iter().zip(d).map(|(p, x)| (p, *x)).collect();
        let mut cands: Vec<f64> = d.clone();
        cands.sort_by(|a, b| a.partial_cmp(b).unwrap());
        cands.dedup();
        let mut best = (cands[0], f64::MAX);
        for &t in &cands {
            let c = cost(&rates(&ds, t, None));
            if c < best.1 - 1e-12 {
                best = (t, c);
            }
        }
        println!("### {} (tol {:.4})\n", m.name, best.0);
        println!("| group | pairs | wrong |\n|---|---|---|");
        for app in ["web", "term"] {
            let r = rates(&ds, best.0, Some(app));
            println!("| {app} | same/minor/different/loading | FMis {} / {} ; FM {} / {} |", pct(r.same), pct(r.minor), pct(r.diff), pct(r.loading));
        }
        let mut groups: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
        for (p, x) in &ds {
            let e = groups.entry((p.class.clone(), p.sub.clone())).or_default();
            e.0 += 1;
            let wrong = if p.class == "same" || p.class == "minor" { *x > best.0 } else { *x <= best.0 };
            e.1 += wrong as usize;
        }
        for ((c, s), (n, w)) in &groups {
            println!("| {c}/{s} | {n} | {w} ({}) |", pct(*w as f64 / *n as f64));
        }
        println!();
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
