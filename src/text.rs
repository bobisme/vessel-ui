//! Font loading, per-cluster shaping, and the glyph atlas.
//!
//! Shaping happens once per (text, style) at a reference size; the result is
//! scaled to each pane's font size, so panes of any size share one cache.

use crate::layout::CellEm;
use cosmic_text::{
    Attrs, Buffer, CacheKey, Family, FontSystem, LayoutGlyph, Metrics, Shaping, Style, SwashCache,
    SwashContent, Weight, fontdb,
};
use etagere::{AtlasAllocator, size2};
use std::collections::HashMap;
use std::rc::Rc;

pub const ATLAS_SIZE: u32 = 2048;
const REF_SIZE: f32 = 100.0;
const PREFERRED_FONTS: &[&str] = &[
    "Berkeley Mono",
    "JetBrains Mono",
    "Fira Code",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
    "Liberation Mono",
];

pub const STYLE_BOLD: u8 = 1;
pub const STYLE_ITALIC: u8 = 2;

#[derive(Debug, Clone, Copy)]
pub struct Raster {
    /// Atlas position in pixels.
    pub ax: u32,
    pub ay: u32,
    pub w: u32,
    pub h: u32,
    pub left: i32,
    pub top: i32,
    pub color: bool,
}

pub struct Upload {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug)]
pub struct AtlasFull;

pub struct Text {
    fs: FontSystem,
    swash: SwashCache,
    buffer: Buffer,
    family: Option<String>,
    pub em: CellEm,
    /// Nearly every cell is one char; those skip the string key allocation.
    shaped_char: HashMap<(char, u8), Rc<[LayoutGlyph]>>,
    shaped: HashMap<(Box<str>, u8), Rc<[LayoutGlyph]>>,
    glyphs: HashMap<CacheKey, Option<Raster>>,
    alloc: AtlasAllocator,
    pub uploads: Vec<Upload>,
    /// Set when the atlas was wiped; the texture needs no clearing because
    /// every live glyph is re-uploaded.
    pub generation: u64,
}

impl Text {
    pub fn new(requested: Option<&str>) -> Self {
        let mut fs = FontSystem::new();
        let family = pick_family(&fs, requested);
        log::info!("font: {}", family.as_deref().unwrap_or("<monospace>"));
        let em = cell_em(&mut fs, family.as_deref());
        let buffer = Buffer::new(&mut fs, Metrics::new(REF_SIZE, REF_SIZE * 1.2));
        Self {
            fs,
            swash: SwashCache::new(),
            buffer,
            family,
            em,
            shaped_char: HashMap::new(),
            shaped: HashMap::new(),
            glyphs: HashMap::new(),
            alloc: AtlasAllocator::new(size2(ATLAS_SIZE as i32, ATLAS_SIZE as i32)),
            uploads: Vec::new(),
            generation: 0,
        }
    }

    /// Glyphs for one cell's text, laid out at `REF_SIZE` from x = 0.
    pub fn shape(&mut self, text: &str, style: u8) -> Rc<[LayoutGlyph]> {
        let mut chars = text.chars();
        let single = match (chars.next(), chars.next()) {
            (Some(c), None) => Some(c),
            _ => None,
        };
        let hit = match single {
            Some(c) => self.shaped_char.get(&(c, style)),
            None => self.shaped.get(&(text.into(), style)),
        };
        if let Some(g) = hit {
            return g.clone();
        }
        if self.shaped.len() + self.shaped_char.len() > 50_000 {
            self.shaped.clear();
            self.shaped_char.clear();
        }
        let family = self.family.clone();
        let mut attrs = Attrs::new().family(match &family {
            Some(name) => Family::Name(name),
            None => Family::Monospace,
        });
        if style & STYLE_BOLD != 0 {
            attrs = attrs.weight(Weight::BOLD);
        }
        if style & STYLE_ITALIC != 0 {
            attrs = attrs.style(Style::Italic);
        }
        self.buffer.set_text(text, &attrs, Shaping::Advanced, None);
        self.buffer.shape_until_scroll(&mut self.fs, false);
        let glyphs: Rc<[LayoutGlyph]> = self
            .buffer
            .layout_runs()
            .next()
            .map(|run| run.glyphs.to_vec())
            .unwrap_or_default()
            .into();
        match single {
            Some(c) => self.shaped_char.insert((c, style), glyphs.clone()),
            None => self.shaped.insert((text.into(), style), glyphs.clone()),
        };
        glyphs
    }

    /// Rasterize (or fetch) a glyph. `None` means it has no pixels.
    pub fn glyph(&mut self, key: CacheKey) -> Result<Option<Raster>, AtlasFull> {
        if let Some(r) = self.glyphs.get(&key) {
            return Ok(*r);
        }
        let Some(img) = self.swash.get_image_uncached(&mut self.fs, key) else {
            self.glyphs.insert(key, None);
            return Ok(None);
        };
        let (w, h) = (img.placement.width, img.placement.height);
        if w == 0 || h == 0 {
            self.glyphs.insert(key, None);
            return Ok(None);
        }
        // One pixel of padding keeps neighbors out of the sampled area.
        let alloc = self
            .alloc
            .allocate(size2(w as i32 + 1, h as i32 + 1))
            .ok_or(AtlasFull)?;
        let (ax, ay) = (alloc.rectangle.min.x as u32, alloc.rectangle.min.y as u32);
        let color = matches!(img.content, SwashContent::Color);
        let rgba = match img.content {
            SwashContent::Mask => img.data.iter().flat_map(|&a| [255, 255, 255, a]).collect(),
            SwashContent::Color => img.data,
            SwashContent::SubpixelMask => img
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = ((u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2])) / 3) as u8;
                    [255, 255, 255, a]
                })
                .collect(),
        };
        self.uploads.push(Upload {
            x: ax,
            y: ay,
            w,
            h,
            rgba,
        });
        let r = Raster {
            ax,
            ay,
            w,
            h,
            left: img.placement.left,
            top: img.placement.top,
            color,
        };
        self.glyphs.insert(key, Some(r));
        Ok(Some(r))
    }

    pub fn clear_atlas(&mut self) {
        self.glyphs.clear();
        self.alloc.clear();
        self.uploads.clear();
        self.generation += 1;
    }
}

impl Text {
    /// Says so when the requested font isn't installed (we fell back).
    pub fn font_problem(&self, requested: Option<&str>) -> Option<String> {
        let name = requested?;
        (self.family.as_deref() != Some(name)).then(|| format!("font \"{name}\" is not installed"))
    }
}

fn pick_family(fs: &FontSystem, requested: Option<&str>) -> Option<String> {
    let has = |name: &str| {
        fs.db()
            .faces()
            .any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)))
    };
    if let Some(name) = requested {
        if has(name) {
            return Some(name.to_string());
        }
        log::warn!("font {name:?} not found; falling back");
    }
    PREFERRED_FONTS
        .iter()
        .find(|n| has(n))
        .map(|n| (*n).to_string())
}

fn cell_em(fs: &mut FontSystem, family: Option<&str>) -> CellEm {
    let fallback = CellEm {
        advance: 0.6,
        line: 1.2,
        ascent: 0.95,
    };
    let families = [family.map_or(fontdb::Family::Monospace, fontdb::Family::Name)];
    let query = fontdb::Query {
        families: &families,
        weight: fontdb::Weight::NORMAL,
        stretch: fontdb::Stretch::Normal,
        style: fontdb::Style::Normal,
    };
    let Some(id) = fs.db().query(&query) else {
        return fallback;
    };
    let Some(font) = fs.get_font(id, fontdb::Weight::NORMAL) else {
        return fallback;
    };
    let sw = font.as_swash();
    let m = sw.metrics(&[]);
    let upem = f32::from(m.units_per_em.max(1));
    let glyph = sw.charmap().map('M');
    let advance = sw.glyph_metrics(&[]).advance_width(glyph) / upem;
    let ascent = m.ascent / upem;
    let descent = m.descent.abs() / upem;
    let line = ascent + descent + m.leading.max(0.0) / upem;
    if advance <= 0.0 || line <= 0.0 {
        return fallback;
    }
    CellEm {
        advance,
        line,
        ascent,
    }
}

/// Font size used for shaping; scale glyphs by `font_px / REF_SIZE`.
pub const fn ref_size() -> f32 {
    REF_SIZE
}
