//! #193: the daemon records each session's steps in memory (tool, full
//! arguments, a 64×64 reference image around a click's, scroll's or drag's
//! target), writes nothing to disk, and drops them when the session ends.
//! Written from the spec alone; spec193/ says what interface it assumes.
#![forbid(unsafe_code)]

#[path = "../spec193/mod.rs"]
mod spec193;

use spec193::{SIDE, reference_window};

/// A screen whose every pixel says where it is: (x, y, x + y, 255), low bytes.
fn numbered(width: u32, height: u32) -> Vec<u8> {
    (0..height)
        .flat_map(|y| (0..width).flat_map(move |x| [x as u8, y as u8, (x + y) as u8, 255]))
        .collect()
}

/// The pixel at (`col`, `row`) of a reference window.
fn pixel(window: &[u8], col: u32, row: u32) -> [u8; 4] {
    let i = ((row * SIDE + col) * 4) as usize;
    [window[i], window[i + 1], window[i + 2], window[i + 3]]
}

#[test]
fn the_reference_window_is_centred_and_moved_inside_at_the_edges() {
    let (width, height) = (1280, 800);
    let screen = numbered(width, height);
    for ((x, y), corner) in [
        ((640, 400), (608, 368)),
        ((0, 0), (0, 0)),
        ((10, 20), (0, 0)),
        ((1279, 799), (1216, 736)),
        ((1250, 5), (1216, 0)),
    ] {
        let (at, window) = reference_window(width, height, &screen, x, y);
        assert_eq!(at, corner, "target ({x}, {y})");
        assert_eq!(window.len(), (SIDE * SIDE * 4) as usize);
        let (left, top) = at;
        assert_eq!(
            pixel(&window, x - left, y - top),
            [x as u8, y as u8, (x + y) as u8, 255]
        );
    }
}

#[test]
fn a_screen_smaller_than_the_window_leaves_the_rest_empty() {
    let screen = numbered(40, 30);
    let (at, window) = reference_window(40, 30, &screen, 20, 10);
    assert_eq!(at, (0, 0));
    assert_eq!(pixel(&window, 39, 29), [39, 29, 68, 255]);
    assert_eq!(pixel(&window, 40, 0), [0; 4]);
    assert_eq!(pixel(&window, 0, 30), [0; 4]);
}
