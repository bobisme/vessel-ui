//! Tile layout: every pane keeps its terminal's rows × cols, and its font size
//! is whatever makes that grid fit the tile it is given.

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Shrink by `d` on every side.
    pub fn pad(&self, d: f32) -> Self {
        Self::new(
            self.x + d,
            self.y + d,
            (self.w - 2.0 * d).max(0.0),
            (self.h - 2.0 * d).max(0.0),
        )
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
}

/// Font geometry in ems (multiples of the font size).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellEm {
    pub advance: f32,
    pub line: f32,
    pub ascent: f32,
}

/// Font sizes are snapped down to this step so continuous window resizing
/// reuses rasterized glyphs instead of minting new sizes every frame.
pub const FONT_STEP: f32 = 0.25;
pub const MIN_FONT: f32 = 1.0;

/// Largest font size at which `rows × cols` cells fit in `w × h` pixels.
pub fn fit_font(rows: u16, cols: u16, w: f32, h: f32, em: CellEm) -> f32 {
    let by_w = w / (f32::from(cols.max(1)) * em.advance);
    let by_h = h / (f32::from(rows.max(1)) * em.line);
    let px = by_w.min(by_h);
    ((px / FONT_STEP).floor() * FONT_STEP).max(MIN_FONT)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    /// The whole tile, including chrome.
    pub frame: Rect,
    /// The terminal grid, in the top-left corner below the title bar.
    pub term: Rect,
    pub font_px: f32,
}

/// Lay out panes in a grid, choosing the column count that makes the smallest
/// font as large as possible (ties go to the larger total).
/// `pad` is the margin between a tile's edge (below the title) and its grid.
pub fn grid(
    area: Rect,
    sizes: &[(u16, u16)],
    gap: f32,
    title_h: f32,
    pad: f32,
    em: CellEm,
) -> Vec<Tile> {
    let n = sizes.len();
    if n == 0 {
        return Vec::new();
    }
    let mut best: Option<(f32, f32, Vec<Tile>)> = None;
    for cols in 1..=n {
        let rows = n.div_ceil(cols);
        let tw = (area.w - gap * (cols as f32 + 1.0)) / cols as f32;
        let th = (area.h - gap * (rows as f32 + 1.0)) / rows as f32;
        if tw <= 0.0 || th <= title_h {
            continue;
        }
        let tiles: Vec<Tile> = sizes
            .iter()
            .enumerate()
            .map(|(i, &(r, c))| {
                let frame = Rect::new(
                    area.x + gap + (i % cols) as f32 * (tw + gap),
                    area.y + gap + (i / cols) as f32 * (th + gap),
                    tw,
                    th,
                );
                place(frame, r, c, title_h, pad, em)
            })
            .collect();
        let min = tiles.iter().map(|t| t.font_px).fold(f32::MAX, f32::min);
        let sum: f32 = tiles.iter().map(|t| t.font_px).sum();
        if best
            .as_ref()
            .is_none_or(|(bm, bs, _)| min > *bm || (min == *bm && sum > *bs))
        {
            best = Some((min, sum, tiles));
        }
    }
    best.map(|b| b.2).unwrap_or_default()
}

/// Fit one terminal grid into a tile frame.
pub fn place(frame: Rect, rows: u16, cols: u16, title_h: f32, pad: f32, em: CellEm) -> Tile {
    let body = Rect::new(
        frame.x + pad,
        frame.y + title_h + pad,
        (frame.w - 2.0 * pad).max(1.0),
        (frame.h - title_h - 2.0 * pad).max(1.0),
    );
    let font_px = fit_font(rows, cols, body.w, body.h, em);
    let w = f32::from(cols.max(1)) * em.advance * font_px;
    let h = f32::from(rows.max(1)) * em.line * font_px;
    // Top-left, like a terminal window: any space left over goes to the
    // right and bottom, where it blends into the terminal background.
    let term = Rect::new(body.x.round(), body.y.round(), w, h);
    Tile {
        frame,
        term,
        font_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EM: CellEm = CellEm {
        advance: 0.6,
        line: 1.2,
        ascent: 0.9,
    };

    #[test]
    fn fit_is_limited_by_the_tighter_axis() {
        // 80 cols × 0.6 em = 48 em wide; 24 rows × 1.2 em = 28.8 em tall.
        assert_eq!(fit_font(24, 80, 480.0, 10_000.0, EM), 10.0);
        assert_eq!(fit_font(24, 80, 10_000.0, 288.0, EM), 10.0);
        // Snapped down to the font step.
        assert_eq!(fit_font(24, 80, 490.0, 10_000.0, EM), 10.0);
    }

    #[test]
    fn panes_keep_their_grid_and_differ_in_font_size() {
        let area = Rect::new(0.0, 0.0, 2000.0, 1000.0);
        let tiles = grid(area, &[(24, 80), (50, 200)], 8.0, 20.0, 4.0, EM);
        assert_eq!(tiles.len(), 2);
        assert!(tiles[0].font_px > tiles[1].font_px);
        for (t, (r, c)) in tiles.iter().zip([(24u16, 80u16), (50, 200)]) {
            let cw = EM.advance * t.font_px;
            let ch = EM.line * t.font_px;
            assert!((t.term.w - f32::from(c) * cw).abs() < 1e-3);
            assert!((t.term.h - f32::from(r) * ch).abs() < 1e-3);
            assert!(t.term.x >= t.frame.x && t.term.x + t.term.w <= t.frame.x + t.frame.w + 0.5);
            assert!(t.term.y >= t.frame.y && t.term.y + t.term.h <= t.frame.y + t.frame.h + 0.5);
        }
    }

    #[test]
    fn wide_window_prefers_side_by_side() {
        let area = Rect::new(0.0, 0.0, 2000.0, 600.0);
        let tiles = grid(area, &[(24, 80), (24, 80)], 8.0, 20.0, 4.0, EM);
        assert_eq!(tiles[0].frame.y, tiles[1].frame.y);
    }
}
