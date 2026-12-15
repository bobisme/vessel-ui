//! Box-drawing and block characters drawn as geometry on the cell grid.
//!
//! Font glyphs for these rarely meet their neighbors once a cell is scaled to
//! an arbitrary size: lines leave gaps between rows and rounded corners do not
//! line up with the edges they join. Drawing them from the cell rectangle
//! makes borders continuous at every font size.

use crate::gpu::Quad;

type Rgba = [f32; 4];

/// Arms of a line character: (up, right, down, left); 0 none, 1 light,
/// 2 heavy.
const LINES: [[u8; 4]; 76] = [
    [0, 1, 0, 1], // ─
    [0, 2, 0, 2], // ━
    [1, 0, 1, 0], // │
    [2, 0, 2, 0], // ┃
    [0, 1, 0, 1], // ┄ (dashed: handled separately)
    [0, 2, 0, 2], // ┅
    [1, 0, 1, 0], // ┆
    [2, 0, 2, 0], // ┇
    [0, 1, 0, 1], // ┈
    [0, 2, 0, 2], // ┉
    [1, 0, 1, 0], // ┊
    [2, 0, 2, 0], // ┋
    [0, 1, 1, 0], // ┌
    [0, 2, 1, 0], // ┍
    [0, 1, 2, 0], // ┎
    [0, 2, 2, 0], // ┏
    [0, 0, 1, 1], // ┐
    [0, 0, 1, 2], // ┑
    [0, 0, 2, 1], // ┒
    [0, 0, 2, 2], // ┓
    [1, 1, 0, 0], // └
    [1, 2, 0, 0], // ┕
    [2, 1, 0, 0], // ┖
    [2, 2, 0, 0], // ┗
    [1, 0, 0, 1], // ┘
    [1, 0, 0, 2], // ┙
    [2, 0, 0, 1], // ┚
    [2, 0, 0, 2], // ┛
    [1, 1, 1, 0], // ├
    [1, 2, 1, 0], // ┝
    [2, 1, 1, 0], // ┞
    [1, 1, 2, 0], // ┟
    [2, 1, 2, 0], // ┠
    [2, 2, 1, 0], // ┡
    [1, 2, 2, 0], // ┢
    [2, 2, 2, 0], // ┣
    [1, 0, 1, 1], // ┤
    [1, 0, 1, 2], // ┥
    [2, 0, 1, 1], // ┦
    [1, 0, 2, 1], // ┧
    [2, 0, 2, 1], // ┨
    [2, 0, 1, 2], // ┩
    [1, 0, 2, 2], // ┪
    [2, 0, 2, 2], // ┫
    [0, 1, 1, 1], // ┬
    [0, 1, 1, 2], // ┭
    [0, 2, 1, 1], // ┮
    [0, 2, 1, 2], // ┯
    [0, 1, 2, 1], // ┰
    [0, 1, 2, 2], // ┱
    [0, 2, 2, 1], // ┲
    [0, 2, 2, 2], // ┳
    [1, 1, 0, 1], // ┴
    [1, 1, 0, 2], // ┵
    [1, 2, 0, 1], // ┶
    [1, 2, 0, 2], // ┷
    [2, 1, 0, 1], // ┸
    [2, 1, 0, 2], // ┹
    [2, 2, 0, 1], // ┺
    [2, 2, 0, 2], // ┻
    [1, 1, 1, 1], // ┼
    [1, 1, 1, 2], // ┽
    [1, 2, 1, 1], // ┾
    [1, 2, 1, 2], // ┿
    [2, 1, 1, 1], // ╀
    [1, 1, 2, 1], // ╁
    [2, 1, 2, 1], // ╂
    [2, 1, 1, 2], // ╃
    [2, 2, 1, 1], // ╄
    [1, 1, 2, 2], // ╅
    [1, 2, 2, 1], // ╆
    [2, 2, 1, 2], // ╇
    [1, 2, 2, 2], // ╈
    [2, 1, 2, 2], // ╉
    [2, 2, 2, 1], // ╊
    [2, 2, 2, 2], // ╋
];

/// Half lines ╴╵╶╷╸╹╺╻╼╽╾╿.
const HALVES: [[u8; 4]; 12] = [
    [0, 0, 0, 1],
    [1, 0, 0, 0],
    [0, 1, 0, 0],
    [0, 0, 1, 0],
    [0, 0, 0, 2],
    [2, 0, 0, 0],
    [0, 2, 0, 0],
    [0, 0, 2, 0],
    [0, 2, 0, 1],
    [1, 0, 2, 0],
    [0, 1, 0, 2],
    [2, 0, 1, 0],
];

/// Cell in pixel edges (already rounded so neighbors tile exactly).
#[derive(Clone, Copy)]
pub struct Cell {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
}

impl Cell {
    fn w(&self) -> f32 {
        self.x1 - self.x0
    }
    fn h(&self) -> f32 {
        self.y1 - self.y0
    }
}

/// Stroke widths for light and heavy lines at a font size.
fn strokes(px: f32) -> (f32, f32) {
    let light = (px * 0.075).round().max(1.0);
    let heavy = (px * 0.15).round().max(light + 1.0);
    (light, heavy)
}

/// Draw `ch` if it is a supported box or block character.
pub fn draw(ch: char, cell: Cell, px: f32, fg: Rgba, bg: Rgba, out: &mut Vec<Quad>) -> bool {
    let c = ch as u32;
    match c {
        0x2504..=0x250B => dashed(c, cell, px, fg, out),
        0x2500..=0x254B => arms(LINES[(c - 0x2500) as usize], cell, px, fg, out),
        0x2574..=0x257F => arms(HALVES[(c - 0x2574) as usize], cell, px, fg, out),
        0x2550..=0x256C if double_arms(c).is_some() => {
            double(double_arms(c).unwrap_or_default(), cell, px, fg, out);
        }
        0x256D..=0x2570 => arc(c, cell, px, fg, out),
        0x2580..=0x259F => block(c, cell, fg, bg, out),
        _ => return false,
    }
    true
}

fn arms(a: [u8; 4], cell: Cell, px: f32, fg: Rgba, out: &mut Vec<Quad>) {
    let (light, heavy) = strokes(px);
    let t = |w: u8| if w == 2 { heavy } else { light };
    let big = a
        .iter()
        .filter(|&&w| w > 0)
        .map(|&w| t(w))
        .fold(0.0, f32::max);
    // The center square every arm reaches across, so joins have no notch.
    let sx = cell.x0 + ((cell.w() - big) / 2.0).floor();
    let sy = cell.y0 + ((cell.h() - big) / 2.0).floor();
    let [up, right, down, left] = a;
    if up > 0 {
        let w = t(up);
        let x = sx + ((big - w) / 2.0).floor();
        out.push(Quad::rect(x, cell.y0, w, sy + big - cell.y0, fg));
    }
    if down > 0 {
        let w = t(down);
        let x = sx + ((big - w) / 2.0).floor();
        out.push(Quad::rect(x, sy, w, cell.y1 - sy, fg));
    }
    if left > 0 {
        let w = t(left);
        let y = sy + ((big - w) / 2.0).floor();
        out.push(Quad::rect(cell.x0, y, sx + big - cell.x0, w, fg));
    }
    if right > 0 {
        let w = t(right);
        let y = sy + ((big - w) / 2.0).floor();
        out.push(Quad::rect(sx, y, cell.x1 - sx, w, fg));
    }
}

fn dashed(c: u32, cell: Cell, px: f32, fg: Rgba, out: &mut Vec<Quad>) {
    let (light, heavy) = strokes(px);
    let i = c - 0x2504;
    let n = if i < 4 { 3.0 } else { 4.0 };
    let w = if i % 2 == 1 { heavy } else { light };
    let horizontal = i % 4 < 2;
    let len = if horizontal { cell.w() } else { cell.h() };
    let step = len / n;
    for k in 0..n as u32 {
        let a = (k as f32 * step + step * 0.2).round();
        let b = ((k as f32 + 1.0) * step - step * 0.2).round();
        if horizontal {
            let y = cell.y0 + ((cell.h() - w) / 2.0).floor();
            out.push(Quad::rect(cell.x0 + a, y, b - a, w, fg));
        } else {
            let x = cell.x0 + ((cell.w() - w) / 2.0).floor();
            out.push(Quad::rect(x, cell.y0 + a, w, b - a, fg));
        }
    }
}

/// Pure double-line characters ═ ║ ╔ ╗ ╚ ╝ ╠ ╣ ╦ ╩ ╬ as (up, right, down,
/// left) arm presence.
fn double_arms(c: u32) -> Option<[bool; 4]> {
    Some(match c {
        0x2550 => [false, true, false, true],
        0x2551 => [true, false, true, false],
        0x2554 => [false, true, true, false],
        0x2557 => [false, false, true, true],
        0x255A => [true, true, false, false],
        0x255D => [true, false, false, true],
        0x2560 => [true, true, true, false],
        0x2563 => [true, false, true, true],
        0x2566 => [false, true, true, true],
        0x2569 => [true, true, false, true],
        0x256C => [true, true, true, true],
        _ => return None,
    })
}

/// Each double arm is two parallel strokes `o` either side of the center.
/// A stroke stops where a perpendicular arm cuts through it, and an outer
/// stroke turns the corner at `center ∓ o`, so the inner and outer outlines
/// stay nested.
fn double(a: [bool; 4], cell: Cell, px: f32, fg: Rgba, out: &mut Vec<Quad>) {
    let (t, _) = strokes(px);
    let o = t + (px * 0.06).round().max(1.0);
    let cx = cell.x0 + (cell.w() / 2.0).floor();
    let cy = cell.y0 + (cell.h() / 2.0).floor();
    let [up, right, down, left] = a;
    let half = t / 2.0;

    // Spans along one axis for a stroke on the `cut` side of center: a
    // perpendicular arm on that side splits it; without one it runs straight
    // through, or turns the corner on the far side when only one arm exists.
    let spans = |lo: f32, hi: f32, c: f32, neg: bool, pos: bool, cut: bool| {
        let mut v = Vec::new();
        if cut {
            if neg {
                v.push((lo, c - o + half));
            }
            if pos {
                v.push((c + o - half, hi));
            }
        } else if neg && pos {
            v.push((lo, hi));
        } else if pos {
            // An uncut stroke is the outer one: it reaches the far stroke.
            v.push((c - o - half, hi));
        } else if neg {
            v.push((lo, c + o + half));
        }
        v
    };

    if left || right {
        // Upper stroke is cut by an up arm; lower by a down arm.
        for (y, cut) in [(cy - o, up), (cy + o, down)] {
            for (x0, x1) in spans(cell.x0, cell.x1, cx, left, right, cut) {
                out.push(Quad::rect(x0, y - half, x1 - x0, t, fg));
            }
        }
    }
    if up || down {
        for (x, cut) in [(cx - o, left), (cx + o, right)] {
            for (y0, y1) in spans(cell.y0, cell.y1, cy, up, down, cut) {
                out.push(Quad::rect(x - half, y0, t, y1 - y0, fg));
            }
        }
    }
}

/// ╭ ╮ ╯ ╰: a quarter circle joining the two arms, plus straight stubs.
fn arc(c: u32, cell: Cell, px: f32, fg: Rgba, out: &mut Vec<Quad>) {
    let (t, _) = strokes(px);
    let sx = cell.x0 + ((cell.w() - t) / 2.0).floor();
    let sy = cell.y0 + ((cell.h() - t) / 2.0).floor();
    // Centerlines of the vertical and horizontal strokes.
    let (cx, cy) = (sx + t / 2.0, sy + t / 2.0);
    let right = c == 0x256D || c == 0x2570;
    let downward = c == 0x256D || c == 0x256E;
    let reach_x = if right { cell.x1 - cx } else { cx - cell.x0 };
    let reach_y = if downward { cell.y1 - cy } else { cy - cell.y0 };
    let r = reach_x.min(reach_y);
    let dx = if right { 1.0 } else { -1.0 };
    let dy = if downward { 1.0 } else { -1.0 };
    let center = (cx + dx * r, cy + dy * r);

    // The quad spans the quadrant between the two arm ends, plus stroke slack.
    let (qx0, qx1) = if right {
        (cx - t, center.0)
    } else {
        (center.0, cx + t)
    };
    let (qy0, qy1) = if downward {
        (cy - t, center.1)
    } else {
        (center.1, cy + t)
    };
    out.push(Quad::ring(
        qx0,
        qy0,
        qx1 - qx0,
        qy1 - qy0,
        [center.0 - qx0, center.1 - qy0],
        r,
        t,
        fg,
    ));

    // Straight stubs from where the arc ends to the cell edges.
    if right {
        out.push(Quad::rect(center.0, sy, cell.x1 - center.0, t, fg));
    } else {
        out.push(Quad::rect(cell.x0, sy, center.0 - cell.x0, t, fg));
    }
    if downward {
        out.push(Quad::rect(sx, center.1, t, cell.y1 - center.1, fg));
    } else {
        out.push(Quad::rect(sx, cell.y0, t, center.1 - cell.y0, fg));
    }
}

fn block(c: u32, cell: Cell, fg: Rgba, bg: Rgba, out: &mut Vec<Quad>) {
    let (w, h) = (cell.w(), cell.h());
    let mut fill = |fx0: f32, fy0: f32, fx1: f32, fy1: f32, color: Rgba| {
        let x0 = cell.x0 + (fx0 * w).round();
        let x1 = cell.x0 + (fx1 * w).round();
        let y0 = cell.y0 + (fy0 * h).round();
        let y1 = cell.y0 + (fy1 * h).round();
        if x1 > x0 && y1 > y0 {
            out.push(Quad::rect(x0, y0, x1 - x0, y1 - y0, color));
        }
    };
    let shade = |a: f32| {
        [
            bg[0] + (fg[0] - bg[0]) * a,
            bg[1] + (fg[1] - bg[1]) * a,
            bg[2] + (fg[2] - bg[2]) * a,
            1.0,
        ]
    };
    // Quadrants: upper-left, upper-right, lower-left, lower-right.
    let quads = |q: [bool; 4], fill: &mut dyn FnMut(f32, f32, f32, f32, Rgba)| {
        let boxes = [
            (0.0, 0.0, 0.5, 0.5),
            (0.5, 0.0, 1.0, 0.5),
            (0.0, 0.5, 0.5, 1.0),
            (0.5, 0.5, 1.0, 1.0),
        ];
        for (on, b) in q.iter().zip(boxes) {
            if *on {
                fill(b.0, b.1, b.2, b.3, fg);
            }
        }
    };
    match c {
        0x2580 => fill(0.0, 0.0, 1.0, 0.5, fg),
        0x2581..=0x2588 => {
            let eighths = (c - 0x2580) as f32;
            fill(0.0, 1.0 - eighths / 8.0, 1.0, 1.0, fg);
        }
        0x2589..=0x258F => {
            let eighths = (0x2590 - c) as f32;
            fill(0.0, 0.0, eighths / 8.0, 1.0, fg);
        }
        0x2590 => fill(0.5, 0.0, 1.0, 1.0, fg),
        0x2591 => fill(0.0, 0.0, 1.0, 1.0, shade(0.25)),
        0x2592 => fill(0.0, 0.0, 1.0, 1.0, shade(0.5)),
        0x2593 => fill(0.0, 0.0, 1.0, 1.0, shade(0.75)),
        0x2594 => fill(0.0, 0.0, 1.0, 0.125, fg),
        0x2595 => fill(0.875, 0.0, 1.0, 1.0, fg),
        0x2596 => quads([false, false, true, false], &mut fill),
        0x2597 => quads([false, false, false, true], &mut fill),
        0x2598 => quads([true, false, false, false], &mut fill),
        0x2599 => quads([true, false, true, true], &mut fill),
        0x259A => quads([true, false, false, true], &mut fill),
        0x259B => quads([true, true, true, false], &mut fill),
        0x259C => quads([true, true, false, true], &mut fill),
        0x259D => quads([false, true, false, false], &mut fill),
        0x259E => quads([false, true, true, false], &mut fill),
        _ => quads([false, true, true, true], &mut fill), // 0x259F
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: Cell = Cell {
        x0: 10.0,
        x1: 20.0,
        y0: 0.0,
        y1: 22.0,
    };

    fn covers(out: &[Quad]) -> (f32, f32, f32, f32) {
        out.iter()
            .fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |b, q| {
                (
                    b.0.min(q.pos[0]),
                    b.1.min(q.pos[1]),
                    b.2.max(q.pos[0] + q.size[0]),
                    b.3.max(q.pos[1] + q.size[1]),
                )
            })
    }

    #[test]
    fn cross_reaches_every_edge() {
        let mut out = Vec::new();
        assert!(draw('┼', CELL, 16.0, [1.0; 4], [0.0; 4], &mut out));
        assert_eq!(covers(&out), (10.0, 0.0, 20.0, 22.0));
    }

    #[test]
    fn table_matches_known_characters() {
        assert_eq!(LINES['┌' as usize - 0x2500], [0, 1, 1, 0]);
        assert_eq!(LINES['┫' as usize - 0x2500], [2, 0, 2, 2]);
        assert_eq!(LINES['╋' as usize - 0x2500], [2, 2, 2, 2]);
        assert_eq!(LINES['┷' as usize - 0x2500], [1, 2, 0, 2]);
    }

    #[test]
    fn rounded_corner_meets_right_and_bottom_edges() {
        let mut out = Vec::new();
        assert!(draw('╭', CELL, 16.0, [1.0; 4], [0.0; 4], &mut out));
        let (_, _, x1, y1) = covers(&out);
        assert_eq!((x1, y1), (20.0, 22.0));
    }

    #[test]
    fn double_corner_strokes_stay_nested() {
        let mut out = Vec::new();
        assert!(draw('╔', CELL, 16.0, [1.0; 4], [0.0; 4], &mut out));
        // Two horizontal and two vertical strokes, all reaching right/bottom.
        assert_eq!(out.len(), 4);
        let (x0, y0, x1, y1) = covers(&out);
        assert_eq!((x1, y1), (20.0, 22.0));
        assert!(
            x0 > 10.0 && y0 > 0.0,
            "outer corner must not touch the far edges"
        );
        // Every corner's outer outline is a closed L: its two outer strokes
        // share their corner pixel box.
        for ch in ['╔', '╗', '╚', '╝'] {
            let mut out = Vec::new();
            draw(ch, CELL, 16.0, [1.0; 4], [0.0; 4], &mut out);
            let (x0, y0, x1, y1) = covers(&out);
            let w = 1.0; // light stroke at 16px
            let corner_x = if ch == '╔' || ch == '╚' {
                x0
            } else {
                x1 - w
            };
            let corner_y = if ch == '╔' || ch == '╗' {
                y0
            } else {
                y1 - w
            };
            let hits = out
                .iter()
                .filter(|q| {
                    q.pos[0] <= corner_x
                        && corner_x < q.pos[0] + q.size[0]
                        && q.pos[1] <= corner_y
                        && corner_y < q.pos[1] + q.size[1]
                })
                .count();
            assert_eq!(hits, 2, "{ch}: outer strokes must meet at the corner");
        }
        // Mixed single/double junctions are left to the font.
        assert!(!draw('╒', CELL, 16.0, [1.0; 4], [0.0; 4], &mut Vec::new()));
    }

    #[test]
    fn lower_blocks_grow_from_the_bottom() {
        let mut out = Vec::new();
        assert!(draw('▄', CELL, 16.0, [1.0; 4], [0.0; 4], &mut out));
        assert_eq!(covers(&out), (10.0, 11.0, 20.0, 22.0));
        out.clear();
        assert!(!draw('a', CELL, 16.0, [1.0; 4], [0.0; 4], &mut out));
    }
}
