# #196 prototype: does the 64x64 area around a target still match its reference?

Throwaway prototype on branch `prototype/image-check`. Kept as a primary source; not for merging.

## Answer

Compare the reference crop and the candidate crop pixel by pixel on their 60x60 centres, trying every shift of up to 2 px in x and y, and take the best alignment. A pixel differs if any of R, G, B differs at all (threshold 0). The distance is the lowest fraction of differing pixels over the 25 shifts. **Match when that fraction is at most 4% (144 of 3600 pixels).**

| class (375 pairs, 2 apps) | error at 4% | what it is |
|---|---|---|
| same (54) | 0% false mismatch | caret blink, redraw, reload, timing, pointer off or on a non-hover target |
| minor, 1 px shift (50) | 0% false mismatch | web: page really moved 1 px; terminal: crop offset by 1 px (see caveats) |
| minor, a few digits changed (44) | 20.5% false mismatch (9 of 44) | 3 to 4 changed glyphs in a 64x64 area; 5% would pass 2.3% of them (see below) |
| different (99) | 0% false match | button moved 24 to 100 px, other text on the element, another page |
| loading (116) | 0% false match | content not drawn yet, skeleton boxes, spinners |
| web hover flipped (12) | 50% false mismatch | pointer on the target in one image and not the other: a real change, see "Pointer" |

Time per comparison: about 83 microseconds in a release build (this version is not optimised: 25 full passes with no early exit; stopping once the count passes the budget would cut it several times). Byte-identical crops take 0.2 microseconds, so check equality first. A screenshot costs tens of milliseconds, so speed does not choose the method.

The tolerance comes from the gap in the data. The largest distance among same pairs is 2.5%; the smallest among different pairs whose crops visibly differ is 5.2%; the smallest among loading pairs is 11%. 4% sits in the gap, nearer the same side only because a stop is cheap and a wrong click is not. 5% would pass 97.7% of the digit-change pairs but leaves 0.2 points to the nearest different pair (5.17%), so it is not robust. 2% rejects 7.4% of same pairs.

The pixel threshold 0 is what the data likes best, but the corpus cannot test a record on one renderer and a replay on another (GPU against software output differ in rasterising, see spec38). If that can happen, use a per-channel threshold of 8 instead: on this corpus it behaves the same on every real difference (a 4% tolerance leaves 0% on same, shift, loading, and 4.5% on digit changes), and the margin to the nearest real different pair shrinks from 5.2% to 4.5%.

A tolerance chosen on the web pairs alone (4.2%) gives 0% on same, shift, different and loading on the terminal pairs (15% on digit changes); one chosen on the terminal pairs alone (4.9%) gives 0% on all of those on the web pairs (apart from hover). The two apps agree.

## Corpus

The real agent screen: the project's own 1280x800 compositor, started by the daemon, driven through the shim exactly as the spec tests do (`rust/tests/spec26` harness: `launch_app` for foot, `open_url` for Chromium, `move`, `click`, `type`, `screenshot`). Each reference and candidate is a 64x64 RGBA crop (alpha 255) of a full screenshot, in `corpus/<app>/<class>-<n>-{ref,cand}.png`; `corpus/manifest-<app>.tsv` lists app, class, kind, target, id, note.

- Web: a local static HTML page served by the test's own HTTP server (loopback, no internet). Six targets: an input with autofocus (caret), a button with `:hover`, a link with `:hover`, a heading, a paragraph, a checkbox label. Each target has a small badge of digits near it.
- Terminal: foot (cursor blink on) running a small python program that draws a fixed screen (prompt with caret, an error line, a reverse-video button, a progress bar, a table). Five targets. Cells are 6x15 px, so a 64x64 crop holds about 10 columns by 4 rows.
- The target is the crop centre. Pairs per app and class:

| | web | terminal |
|---|---|---|
| same | 24 (+12 hover flipped) | 30 |
| minor | 24 digits, 30 shift | 20 digits, 20 shift |
| different | 54 (30 moved, 6 label, 18 page) | 45 (25 moved, 5 label, 15 page) |
| loading | 66 (30 slow script, 36 skeleton) | 50 (30 partial, 20 spinner) |

How each class was made:
- same: the same screen twice at random delays (caret in either phase), page reloaded or screen redrawn between, pointer on the target or away.
- minor: badge digits next to the target changed (1, 2, 3 and 4 glyphs), or the whole page shifted 1 px.
- different: the six elements moved (+40 px, +24 px down, diagonal, +100 px), other text on the element (the label), or another page (other strings, dark theme, other layout).
- loading: a page still arriving (the click navigates to a page with a parser-blocking script that answers after 6 s, screenshot after 0.5 s or 1.1 s), skeleton boxes with shimmer and with spinners at random phase; in the terminal, blocks not drawn yet and spinner lines.

`sheets/<app>-<class>.png` are contact sheets (reference left, candidate right, 2x) for looking at the data.

## Methods and results

All numbers from `analysis.md` (generated by `analyze/` on the committed corpus on the build machine; `ns/compare` in a release build, hash methods timed as hashing the candidate and comparing with a stored reference hash). "Balanced tolerance" minimises the sum of the class error rates (minor counted at half weight, hover not counted). Distances: pixel methods are the fraction of differing pixels, MAD is 0 to 255, dHash is Hamming bits, NCC is 1 minus the best correlation. Error rates are false mismatch for same, hover and minor, false match for different and loading.

| method | balanced tol | same | hover | minor text | minor shift | different | loading | ns/compare |
|---|---|---|---|---|---|---|---|---|
| exact bytes | 0 | 13.0% | 58.3% | 88.6% | 96.0% | 0.0% | 0.0% | 194 |
| per-pixel diff >0, 64x64 | 4.54% of pixels | 0.0% | 50.0% | 2.3% | 96.0% | 0.0% | 0.0% | 4900 |
| per-pixel diff >16, 64x64 | 3.66% | 0.0% | 33.3% | 2.3% | 96.0% | 2.0% | 0.0% | 5200 |
| mean absolute difference | 4.17 | 0.0% | 33.3% | 2.3% | 96.0% | 4.0% | 0.0% | 1900 |
| dHash 8x8 (64 bits) | 9 bits | 0.0% | 0.0% | 0.0% | 0.0% | 21.2% | 0.0% | 7600 |
| dHash 16x16 (256 bits) | 32 bits | 0.0% | 0.0% | 0.0% | 8.0% | 23.2% | 0.0% | 9100 |
| **per-pixel diff >0, best of +-2 px** | 4.89% | 0.0% | 50.0% | 2.3% | 0.0% | 0.0% | 0.0% | 83000 |
| per-pixel diff >16, best of +-2 px | 3.92% | 0.0% | 33.3% | 2.3% | 0.0% | 2.0% | 0.0% | 91000 |
| mean absolute difference, best of +-2 px | 4.36 | 0.0% | 33.3% | 2.3% | 0.0% | 4.0% | 0.0% | 35000 |
| NCC, +-2 px | 0.102 | 7.4% | 16.7% | 4.5% | 0.0% | 4.0% | 0.0% | 74000 |

(`analysis.md` has every threshold from 0 to 64, strict tolerances, distance spreads per class, per-app and per-kind tables, and the misjudged pairs.) The row in bold is the recommendation, at 4% rather than its balanced 4.89%, for the margin reasons above; at 4% its minor-text error is 20.5%.

What the data says about each:
- **Exact bytes** fails 13% of same pairs on its own (caret blink, hover, sub-pixel anti-aliasing after a reload) and nearly every minor pair. It never false-matches. Useful only as the free fast path.
- **Per-pixel threshold without shift** matches the best method on everything except a 1 px shift, which it rejects 96% of the time: anti-aliased text moves a lot of pixels when it moves a pixel. At 4.5% of pixels, no shift: same 0%, different 0%, loading 0%, 5 microseconds. This is the cheap choice if a 1 px scroll may simply stop the workflow. A per-channel threshold of 8 to 16 gives the same results on real differences (the 2.0% is the two visually identical pairs, finding 4).
- **Mean absolute difference** is a worse separator: it false-matches 4% of different pairs at its best tolerance (two pairs more than the pixel count does; not examined further).
- **dHash** is the most forgiving (0% on same, minor text, 0 to 8% on shift) and the least safe: 21 to 23% of different pairs match. It keeps only the sign of brightness steps, not colours or sizes; the misses were not examined one by one. It does not belong here.
- **NCC with +-2 px** is blind to brightness and contrast by design, and flat crops have no correlation to measure (handled specially in this prototype: flat against flat matches only if the colour is the same). It fails 7.4% of same pairs (cause not examined) and false-matches 4% of different. It is also the slowest.
- **Best of +-2 px shift** is what makes the 1 px scroll pass (0% with every pixel and MAD variant, against 96% without it). Wider shifts were not tried.

## Findings that change the design

1. **Pointer.** The screenshots do not appear to draw the pointer (the screen's capture code has no pointer rendering and none shows in the sheets), so its presence changes nothing by itself. What changes is the hover state of the page under it: a button's colour, a link's colour and underline. A hover flip alters a median 12% of the crop, up to 59%. Record the reference after the step's own move onto the target, and have replay move onto the target and wait for the screen to settle before it compares. Then both sides are in the same state. Without that, hover flips are 50% false mismatches for this method and every other pixel method.
2. **Caret blink and anti-aliasing are small.** Same pairs reach 2.5% differing pixels at worst; most are 0%. Tolerances below 3% reject some of them.
3. **A few changed glyphs in the area sit next to a real difference.** 3 to 4 changed digits give up to 9.8% differing pixels; the smallest real difference in this corpus is 5.2% (a label with other words). No threshold separates them, so replay will sometimes stop on harmless text changes inside the area. That costs one stop and the agent finishes the task; a false match costs a wrong click.
4. **The 64x64 crop cannot see what is outside it.** Two web pairs (target 5, the checkbox label "Email me updates" against "Email me receipts") differ only in words beyond the crop; the two crops look identical. At pixel threshold 0 they land at 6.8% (1 to 2 level differences over many pixels, cause not investigated) and are rejected by luck; with a threshold of 4 or more they match, which is the 2.0% false match in those rows. A larger crop is the only fix.
5. **Loading is easy.** Every loading pair, including skeleton boxes and spinners at random phase, is at least 11% different (smallest 11.0%). Pages that look the same while loading (the previous page still on screen before the new one commits) are not detectable by a crop at all and are not in the data.
6. **Process.** Check byte equality first (0.2 microseconds). On a mismatch compare with the +-2 px window. On a second mismatch after the short wait, stop.

## Caveats

- Samples are correlated: several targets come from one screenshot, and the pages are designed, not found. Rates are indicative with n of about 50 per group (one pair is 2%), not tight bounds.
- The terminal 1 px "shift" is a crop taken 1 px off, not a scroll, because a terminal cannot scroll by a pixel. The web shift is a real page offset.
- The web page uses system fonts rendered by this machine's Chromium; other fonts and sizes anti-alias differently. The corpus has no images, gradients or video; a photo or animation in the area would raise the same-pair distance and is a case to test before the feature ships.
- Chromium and foot rasterise slightly differently on the GPU path (see spec38); everything here ran on the software renderer the test harness uses.
- Wider shifts than 2 px, other crop sizes, and colour-aware hashes were not tried.
- The first capture had two terminal pairs labelled different whose crops were byte-identical (the prompt block had no variant); the capture was fixed and the final corpus has none. An earlier web capture also missed that Chromium's window has an 87 px tab strip and address bar above the page; the harness now finds the page origin from the button.

## Reproduce

`capture.rs` is a test target in `rust/tests/Cargo.toml` (added on this branch only):

```
~/.local/bin/hc-slot prototype/image-check bash -c \
  'cargo test -p workspace-tests --test image_check_capture -- --test-threads=1 --nocapture'
~/.local/bin/hc-slot prototype/image-check bash -c \
  'cd ../prototype/image-check/analyze && cargo run --release -- analyze ../corpus'
```

The capture rewrites `corpus/`. `analyze sheet <corpus> <out>` writes the contact sheets.
