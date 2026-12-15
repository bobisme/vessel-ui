//! Turns the mirrored screens into quads.

use crate::agentbus;
use crate::boxdraw;
use crate::color::{Rgba, hex, mix, oklch};
use crate::gpu::{MODE_COLOR, MODE_MASK, Quad};
use crate::layout::{self, Rect, Tile};
use crate::mirror::{Fidelity, Pane, Shared};
use crate::text::{ATLAS_SIZE, AtlasFull, STYLE_BOLD, STYLE_ITALIC, Text, ref_size};
use crate::theme::Theme;
use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

/// How long the status dot glows after an agent prints something.
const PULSE: Duration = Duration::from_millis(1400);

fn indexed(i: u8, ansi: &[Rgba; 16]) -> Rgba {
    match i {
        0..16 => ansi[i as usize],
        16..232 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * u32::from(v) };
            hex((level(i / 36) << 16) | (level((i / 6) % 6) << 8) | level(i % 6))
        }
        _ => {
            let v = 8 + 10 * u32::from(i - 232);
            hex((v << 16) | (v << 8) | v)
        }
    }
}

fn color(c: vt100::Color, default: Rgba, ansi: &[Rgba; 16]) -> Rgba {
    match c {
        vt100::Color::Default => default,
        vt100::Color::Idx(i) => indexed(i, ansi),
        vt100::Color::Rgb(r, g, b) => {
            hex((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b))
        }
    }
}

pub struct Hit {
    pub id: String,
    pub frame: Rect,
}

pub struct View<'a> {
    pub size: (u32, u32),
    pub scale: f32,
    pub zoom: Option<&'a str>,
    /// Only show agents carrying this label.
    pub filter: Option<&'a str>,
    pub hover: Option<(f32, f32)>,
    pub now: Instant,
}

pub struct Scene {
    pub quads: Vec<Quad>,
    pub hits: Vec<Hit>,
    /// Where each label chip landed, for hover and click.
    pub chip_hits: Vec<(Rect, String)>,
    /// Set when something on screen is still fading and wants more frames.
    pub animating: bool,
    scale: f32,
    now: Option<Instant>,
    /// The label under the pointer: its panes light up, the rest dim.
    spot: Option<String>,
    hues: HashMap<String, f32>,
    pub theme: Theme,
}

/// The agents the grid shows, in server order.
pub fn visible<'a>(shared: &'a Shared, filter: Option<&str>) -> Vec<&'a String> {
    shared
        .order
        .iter()
        .filter(|id| filter.is_none_or(|f| shared.panes[*id].info.labels.iter().any(|l| l == f)))
        .collect()
}

impl Scene {
    pub fn new(theme: Theme) -> Self {
        Self {
            theme,
            quads: Vec::new(),
            hits: Vec::new(),
            chip_hits: Vec::new(),
            animating: false,
            scale: 1.0,
            now: None,
            spot: None,
            hues: HashMap::new(),
        }
    }

    fn hue(&self, label: &str) -> f32 {
        self.hues
            .get(label)
            .copied()
            .unwrap_or_else(|| hue_of(label_slot(label)))
    }

    pub fn pane_at(&self, x: f32, y: f32) -> Option<&str> {
        self.hits
            .iter()
            .find(|h| h.frame.contains(x, y))
            .map(|h| h.id.as_str())
    }

    pub fn chip_at(&self, x: f32, y: f32) -> Option<&str> {
        self.chip_hits
            .iter()
            .find(|(r, _)| r.contains(x, y))
            .map(|(_, l)| l.as_str())
    }

    /// Build the frame; if the atlas fills up, wipe it and build again.
    pub fn build(&mut self, text: &mut Text, shared: &Shared, view: &View) {
        // Hover is judged against the chips of the frame the user is looking at.
        self.spot = view
            .hover
            .and_then(|(x, y)| self.chip_at(x, y))
            .map(str::to_string);
        self.hues = assign_hues(
            shared
                .panes
                .values()
                .flat_map(|p| p.info.labels.iter().map(String::as_str)),
            &self.theme.label_hues,
        );
        for _ in 0..2 {
            self.quads.clear();
            self.hits.clear();
            self.chip_hits.clear();
            self.animating = false;
            self.scale = view.scale;
            self.now = Some(view.now);
            match self.try_build(text, shared, view) {
                Ok(()) => return,
                Err(AtlasFull) => text.clear_atlas(),
            }
        }
    }

    fn try_build(
        &mut self,
        text: &mut Text,
        shared: &Shared,
        view: &View,
    ) -> Result<(), AtlasFull> {
        let (w, h) = (view.size.0 as f32, view.size.1 as f32);
        let s = view.scale;
        let ui_px = (13.0 * s).round();
        let row1_h = (ui_px * 1.9).round();
        let bar_h = (ui_px * 2.6).round();

        let shown = visible(shared, view.filter);
        let ids: Vec<&String> = match view.zoom {
            Some(z) if shared.panes.contains_key(z) => {
                shared.order.iter().filter(|id| id.as_str() == z).collect()
            }
            _ => shown.clone(),
        };
        self.top_bar(text, shared, view, &shown, bar_h, ui_px)?;
        let area = Rect::new(0.0, bar_h, w, (h - bar_h).max(1.0));

        if ids.is_empty() {
            // Each line is centered and kept inside the window: a long line
            // starts at the margin and is cut with an ellipsis.
            let px = (16.0 * s).round();
            let px2 = (12.0 * s).round();
            let cy = area.y + area.h / 2.0;
            let dim = self.theme.text_dim;
            if shared.connected {
                let msg = match view.filter {
                    Some(f) => format!("no agents labeled {f}"),
                    None => "no vessel agents running".to_string(),
                };
                self.centered(text, &msg, cy, px, dim, w, false)?;
            } else {
                // The socket path gets its own line and loses its start, not
                // its file name, when it is too wide.
                let path = shared.socket.display().to_string();
                self.centered(text, "waiting for vessel server", cy, px, dim, w, false)?;
                self.centered(text, &path, cy + px * 1.6, px2, dim, w, true)?;
                if let Some(err) = &shared.error {
                    let pending = self.theme.pending;
                    self.centered(text, err, cy + px * 3.2, px2, pending, w, false)?;
                }
            }
            return Ok(());
        }

        // A second header row holds label chips when any shown agent has labels.
        let any_labels = ids
            .iter()
            .any(|id| !shared.panes[*id].info.labels.is_empty());
        let chip_px = (self.theme.label_size * s).round();
        let title_h = if any_labels {
            row1_h + chip_row_h(chip_px)
        } else {
            row1_h
        };
        let sizes: Vec<(u16, u16)> = ids
            .iter()
            .map(|id| shared.panes[*id].parser.screen().size())
            .collect();
        let tiles = layout::grid(
            area.pad((6.0 * s).round()),
            &sizes,
            (12.0 * s).round(),
            title_h,
            // Just clear of the card's 1px border and header separator.
            1.0,
            text.em,
        );
        for (id, tile) in ids.iter().zip(tiles) {
            let pane = &shared.panes[*id];
            let hovered = view.hover.is_some_and(|(x, y)| tile.frame.contains(x, y));
            self.pane(text, pane, &tile, ui_px, chip_px, row1_h, title_h, hovered)?;
            self.hits.push(Hit {
                id: (*id).clone(),
                frame: tile.frame,
            });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn pane(
        &mut self,
        text: &mut Text,
        pane: &Pane,
        tile: &Tile,
        ui_px: f32,
        chip_px: f32,
        title_h: f32,
        header_h: f32,
        hovered: bool,
    ) -> Result<(), AtlasFull> {
        let f = tile.frame;
        let attention = match pane.bus.as_ref() {
            Some(b) if b.state == "blocked" && pane.info.running() => breathing(),
            _ => 0.0,
        };
        let spot = self.spot.clone();
        let accent = spot
            .as_deref()
            .filter(|l| pane.info.labels.iter().any(|x| x == l))
            .map(|l| {
                let (l_, c) = if self.theme.dark {
                    (0.72, 0.13)
                } else {
                    (0.6, 0.14)
                };
                oklch(l_, c, self.hue(l))
            });
        let dimmed = spot.is_some() && accent.is_none();
        self.card(f, header_h, hovered, attention, accent);

        // Title bar: status dot, id, agent state badge, title or command, and
        // right-aligned facts that drop out as the card narrows.
        let info = &pane.info;
        let bus = pane.bus.as_ref().filter(|_| info.running());
        let state = bus.map_or("", |b| b.state.as_str());
        let fidelity_note = match pane.fidelity {
            Fidelity::Exact => None,
            Fidelity::Approx => Some("approx".to_string()),
            Fidelity::Pending => Some("syncing".to_string()),
        };
        let dot = if !info.running() {
            self.theme.exited
        } else {
            match state {
                "working" => self.theme.working,
                "blocked" => self.theme.blocked,
                "idle" => self.theme.idle,
                _ => match pane.fidelity {
                    Fidelity::Exact => self.theme.exact,
                    Fidelity::Approx => self.theme.approx,
                    Fidelity::Pending => self.theme.pending,
                },
            }
        };
        let baseline =
            f.y + ((title_h - ui_px * text.em.line) / 2.0 + ui_px * text.em.ascent).round();
        let d = (ui_px * 0.6).round();
        let left = f.x + (ui_px * 1.0).round();
        let mut x = left;
        let dy = f.y + ((title_h - d) / 2.0).round();
        let output_pulse = if info.running() {
            pane.last_output.map_or(0.0, |t| {
                let now = self.now.unwrap_or_else(Instant::now);
                let p = 1.0 - now.saturating_duration_since(t).as_secs_f32() / PULSE.as_secs_f32();
                p.clamp(0.0, 1.0)
            })
        } else {
            0.0
        };
        // A blocked agent breathes until someone answers it.
        let breath = if state == "blocked" { breathing() } else { 0.0 };
        let pulse = output_pulse.max(breath);
        if pulse > 0.0 {
            self.animating = true;
            let glow = [dot[0], dot[1], dot[2], 0.9 * pulse];
            self.quads
                .push(Quad::shadow(x, dy, d, d, d / 2.0, d * 1.4, glow));
        }
        // Quiet agents fade their dot toward the header; output (or a
        // pending permission prompt) brings it back to full color.
        let quiet = match state {
            _ if !info.running() => 0.0,
            "blocked" => 0.0,
            // agentbus says it is mid-turn even while the screen is still.
            "working" => 0.15 * (1.0 - pulse),
            _ => 0.6 * (1.0 - pulse),
        };
        self.quads.push(Quad::rounded(
            x,
            dy,
            d,
            d,
            d / 2.0,
            mix(
                mix(dot, self.theme.header, quiet),
                hex(0xffffff),
                0.25 * output_pulse,
            ),
        ));
        x += d + (ui_px * 0.7).round();
        let right_limit = f.x + f.w - ui_px * 1.0;
        let cw = text.em.advance * ui_px;
        let width = |s: &str| s.chars().count() as f32 * cw;

        // Badge text, most important part first so it can shed the rest.
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mut badge: Vec<String> = Vec::new();
        if let Some(b) = bus.filter(|b| !b.state.is_empty()) {
            badge.push(b.state.clone());
            let why = if b.state == "blocked" {
                &b.detail
            } else if b.state == "working" {
                &b.last_tool
            } else {
                &String::new()
            };
            if !why.is_empty() {
                badge.push(why.clone());
            }
            if b.state_since > 0 {
                badge.push(agentbus::ago(b.state_since, now_unix));
            }
            let subs = b.running_subagents();
            if subs > 0 {
                badge.push(format!("{subs} sub"));
            }
        }
        let badge_pad = (ui_px * 0.55).round();
        let badge_w = |parts: &[String]| {
            if parts.is_empty() {
                0.0
            } else {
                width(&parts.join(" · ")) + 2.0 * badge_pad + ui_px * 0.7
            }
        };

        // Right-hand facts in display order, each with a drop priority
        // (higher drops first).
        let (rows, cols) = pane.parser.screen().size();
        let mut facts: Vec<(u8, String)> = Vec::new();
        if let Some(b) = bus {
            if !b.model.is_empty() {
                let m = if b.effort.is_empty() {
                    b.model.clone()
                } else {
                    format!("{} {}", b.model, b.effort)
                };
                facts.push((3, m));
            }
            if b.tokens.context > 0 {
                facts.push((2, format!("{} ctx", agentbus::count(b.tokens.context))));
            }
            if b.tools > 0 {
                facts.push((5, format!("{} tools", b.tools)));
            }
        }
        facts.push((4, format!("{cols}×{rows}")));
        if !info.running() {
            facts.push((
                0,
                format!(
                    "exited {}",
                    info.exit_code.map_or("?".into(), |c| c.to_string())
                ),
            ));
        } else if let Some(note) = &fidelity_note {
            facts.push((1, note.clone()));
        }

        // Budget: id, badge, and a little title must fit before the facts.
        let id_w = width(&info.id);
        let min_title = cw * 6.0;
        let fixed = x + id_w + badge_w(&badge) + min_title;
        let facts_text = |facts: &[(u8, String)]| {
            facts
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        };
        while !facts.is_empty() && right_limit - width(&facts_text(&facts)) < fixed {
            let worst = facts
                .iter()
                .enumerate()
                .max_by_key(|(_, (p, _))| *p)
                .map(|(i, _)| i);
            if let Some(i) = worst {
                facts.remove(i);
            }
        }
        while badge.len() > 1 && x + id_w + badge_w(&badge) > right_limit {
            badge.pop();
        }
        let meta = facts_text(&facts);
        let meta_x = right_limit - width(&meta);

        x = self.label(
            text,
            &info.id,
            x,
            baseline,
            ui_px,
            STYLE_BOLD,
            self.theme.text,
            meta_x - ui_px,
        )?;

        if !badge.is_empty() && x + badge_w(&badge) <= meta_x {
            let bx = x + (ui_px * 0.7).round();
            let bh = (ui_px * 1.45).round();
            let by = f.y + ((title_h - bh) / 2.0).round();
            let bw = badge_w(&badge) - ui_px * 0.7;
            self.quads.push(Quad::rounded(
                bx,
                by,
                bw,
                bh,
                (bh * 0.3).round(),
                mix(self.theme.header, dot, 0.18),
            ));
            let mut tx = bx + badge_pad;
            for (i, part) in badge.iter().enumerate() {
                if i > 0 {
                    tx = self.label(
                        text,
                        " · ",
                        tx,
                        baseline,
                        ui_px,
                        0,
                        mix(dot, self.theme.header, 0.5),
                        meta_x,
                    )?;
                }
                let style = if i == 0 { STYLE_BOLD } else { 0 };
                let color = if i == 0 {
                    dot
                } else {
                    mix(dot, self.theme.text, 0.55)
                };
                tx = self.label(text, part, tx, baseline, ui_px, style, color, meta_x)?;
            }
            x = bx + bw;
        }

        let title = bus
            .map(|b| b.title.trim())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| info.command.join(" "));
        if !title.is_empty() && title != info.id {
            x += cw;
            let color = if bus.is_some_and(|b| !b.title.trim().is_empty()) {
                self.theme.text_mid
            } else {
                self.theme.text_dim
            };
            self.label(text, &title, x, baseline, ui_px, 0, color, meta_x - ui_px)?;
        }
        if !meta.is_empty() {
            self.label(
                text,
                &meta,
                meta_x,
                baseline,
                ui_px,
                0,
                self.theme.text_dim,
                right_limit + 1.0,
            )?;
        }

        self.chips(text, &info.labels, f, left, f.y + title_h, chip_px)?;
        // The terminal runs edge to edge, so keep it inside the card's
        // rounded corners.
        let first = self.quads.len();
        self.terminal(text, pane, tile)?;
        let r = card_radius(self.scale) - 1.0;
        for q in &mut self.quads[first..] {
            q.clip = [f.x + 1.0, f.y + 1.0, f.w - 2.0, f.h - 2.0];
            q.clip_r = r;
        }
        if dimmed {
            let [r, g, b, _] = self.theme.background;
            self.quads.push(Quad::rounded(
                f.x,
                f.y,
                f.w,
                f.h,
                card_radius(self.scale),
                [r, g, b, 0.62],
            ));
        }
        Ok(())
    }

    /// Rounded card: soft shadow, hairline border, header strip, and a body in
    /// the terminal's background color so the letterbox around the grid
    /// disappears into it.
    fn card(
        &mut self,
        f: Rect,
        header_h: f32,
        hovered: bool,
        attention: f32,
        accent: Option<Rgba>,
    ) {
        let s = self.scale;
        let r = card_radius(s);
        let lift = if hovered || accent.is_some() {
            1.0
        } else {
            0.0
        };
        if let Some([cr, cg, cb, _]) = accent {
            self.quads.push(Quad::shadow(
                f.x,
                f.y,
                f.w,
                f.h,
                r,
                12.0 * s,
                [cr, cg, cb, 0.28],
            ));
        }
        if attention > 0.0 {
            self.animating = true;
            let glow = [
                self.theme.blocked[0],
                self.theme.blocked[1],
                self.theme.blocked[2],
                0.18 + 0.32 * attention,
            ];
            self.quads
                .push(Quad::shadow(f.x, f.y, f.w, f.h, r, 14.0 * s, glow));
        }
        self.quads.push(Quad::shadow(
            f.x,
            f.y + (3.0 + 2.0 * lift) * s,
            f.w,
            f.h,
            r,
            (16.0 + 6.0 * lift) * s,
            self.theme.shadow,
        ));
        self.quads.push(Quad::rounded(
            f.x,
            f.y,
            f.w,
            f.h,
            r,
            if let Some(a) = accent {
                a
            } else if attention > 0.0 {
                mix(
                    self.theme.border,
                    self.theme.blocked,
                    0.55 + 0.35 * attention,
                )
            } else if hovered {
                self.theme.border_hover
            } else {
                self.theme.border
            },
        ));
        let (x, y, w, bottom) = (f.x + 1.0, f.y + 1.0, f.w - 2.0, f.y + f.h - 1.0);
        let ri = r - 1.0;
        let body = f.y + header_h;
        self.quads.push(Quad::rounded(
            x,
            y,
            w,
            (body - y + ri).min(bottom - y),
            ri,
            self.theme.header,
        ));
        if bottom - body > 2.0 * ri {
            self.quads.push(Quad::rect(
                x,
                body,
                w,
                bottom - ri - body,
                self.theme.terminal,
            ));
            self.quads.push(Quad::rounded(
                x,
                bottom - 2.0 * ri,
                w,
                2.0 * ri,
                ri,
                self.theme.terminal,
            ));
        } else if bottom > body {
            self.quads
                .push(Quad::rect(x, body, w, bottom - body, self.theme.terminal));
        }
        self.quads
            .push(Quad::rect(x, body, w, 1.0, self.theme.separator));
    }

    /// The row of label chips under a pane's title, in canonical order. Chips
    /// that don't fit collapse into a "+N" marker.
    fn chips(
        &mut self,
        text: &mut Text,
        labels: &[String],
        f: Rect,
        left: f32,
        top: f32,
        px: f32,
    ) -> Result<(), AtlasFull> {
        let labels = ordered(labels);
        let cw = text.em.advance * px;
        let chip_h = (px * 1.6).round();
        let gap = (px * 0.8).round();
        // A little air above the chips and a bit more below them.
        let y = top + ((chip_row_h(px) - chip_h) * 0.35).round();
        let right = f.x + f.w - (px * 0.8).round();
        let more_w = |n: usize| (format!("+{n}").len() as f32 * cw + px).round();
        let mut x = left;
        for (i, label) in labels.iter().enumerate() {
            let rest = labels.len() - i - 1;
            let reserve = if rest > 0 { gap + more_w(rest) } else { 0.0 };
            let w = chip_width(text, label, px);
            let room = right - reserve - x;
            // The first chip may shorten its value rather than vanish.
            let drawn = if w <= room || i == 0 {
                self.chip(text, label, x, y, px, room)?
            } else {
                0.0
            };
            if drawn == 0.0 {
                self.more(text, labels.len() - i, x, y, px, chip_h)?;
                break;
            }
            x += drawn + gap;
            if w > room {
                if rest > 0 {
                    self.more(text, rest, x, y, px, chip_h)?;
                }
                break;
            }
        }
        Ok(())
    }

    /// One `key:value` chip: the key in small capitals on a filled segment,
    /// the value in bold on a darker one, all tinted by the label's hue.
    /// Returns the width drawn (0 if not even a stub fits in `max_w`).
    #[allow(clippy::too_many_arguments)]
    fn chip(
        &mut self,
        text: &mut Text,
        label: &str,
        x: f32,
        y: f32,
        px: f32,
        max_w: f32,
    ) -> Result<f32, AtlasFull> {
        let m = ChipMetrics::new(text, label, px);
        let w = m.width().min(max_w.floor());
        // Too narrow for the key and a few characters of the value (or for
        // the whole chip, if it is shorter than that): skip it.
        let stub = (m.key_w + m.vpad * 2.0 + m.cw * 3.0).min(m.width());
        if w < stub {
            return Ok(0.0);
        }
        let lit = self.spot.as_deref() == Some(label);
        let hue = self.hue(label);
        // (lightness, chroma) per part, lit or not. Light themes flip the
        // ladder: pale fills, dark text.
        let pick = |dark: (f32, f32), light: (f32, f32)| {
            let (l, c) = if self.theme.dark { dark } else { light };
            oklch(l, c, hue)
        };
        let (border, key_fill, val_fill, key_text, val_text) = if lit {
            (
                pick((0.76, 0.13), (0.55, 0.14)),
                pick((0.47, 0.085), (0.80, 0.08)),
                pick((0.31, 0.045), (0.91, 0.04)),
                pick((0.87, 0.05), (0.32, 0.08)),
                pick((0.98, 0.03), (0.18, 0.05)),
            )
        } else {
            (
                pick((0.45, 0.075), (0.78, 0.07)),
                pick((0.375, 0.085), (0.86, 0.06)),
                pick((0.25, 0.045), (0.95, 0.025)),
                pick((0.87, 0.05), (0.38, 0.08)),
                pick((0.94, 0.03), (0.26, 0.05)),
            )
        };
        let h = m.h;
        let r = (h * 0.36).round();
        self.quads.push(Quad::rounded(x, y, w, h, r, border));
        let (ix, iy, iw, ih, ri) = (x + 1.0, y + 1.0, w - 2.0, h - 2.0, r - 1.0);
        if let Some(key) = m.key {
            self.quads.push(Quad::rounded(ix, iy, iw, ih, ri, key_fill));
            let split = x + m.key_w;
            let end = ix + iw - ri;
            self.quads
                .push(Quad::rect(split, iy, end - split, ih, val_fill));
            self.quads
                .push(Quad::rounded(end - ri, iy, 2.0 * ri, ih, ri, val_fill));
            // Capitals have no descenders: center their cap height instead.
            let kb = y + ((h + 0.7 * m.kpx) / 2.0).round();
            self.label(
                text,
                &key.to_uppercase(),
                x + m.kpad,
                kb,
                m.kpx,
                STYLE_BOLD,
                key_text,
                split,
            )?;
        } else {
            self.quads.push(Quad::rounded(ix, iy, iw, ih, ri, val_fill));
        }
        let vb = y + ((h - px * text.em.line) / 2.0 + px * text.em.ascent).round();
        self.label(
            text,
            m.value,
            x + m.key_w + m.vpad,
            vb,
            px,
            STYLE_BOLD,
            val_text,
            x + w - m.vpad + 1.0,
        )?;
        self.chip_hits
            .push((Rect::new(x, y, w, h), label.to_string()));
        Ok(w)
    }

    /// "+N" for chips that didn't fit.
    fn more(
        &mut self,
        text: &mut Text,
        n: usize,
        x: f32,
        y: f32,
        px: f32,
        h: f32,
    ) -> Result<(), AtlasFull> {
        let s = format!("+{n}");
        let cw = text.em.advance * px;
        let w = (s.len() as f32 * cw + px).round();
        self.quads.push(Quad::rounded(
            x,
            y,
            w,
            h,
            (h * 0.36).round(),
            mix(self.theme.header, self.theme.text_dim, 0.14),
        ));
        let vb = y + ((h - px * text.em.line) / 2.0 + px * text.em.ascent).round();
        self.label(
            text,
            &s,
            x + px / 2.0,
            vb,
            px,
            0,
            self.theme.text_dim,
            x + w,
        )?;
        Ok(())
    }

    /// A slim strip above the grid: agent counts by state on the left; the
    /// active filter and how to leave the current view on the right.
    fn top_bar(
        &mut self,
        text: &mut Text,
        shared: &Shared,
        view: &View,
        shown: &[&String],
        bar_h: f32,
        ui_px: f32,
    ) -> Result<(), AtlasFull> {
        let s = self.scale;
        let w = view.size.0 as f32;
        let cw = text.em.advance * ui_px;
        let width = |t: &str| t.chars().count() as f32 * cw;
        let baseline = ((bar_h - ui_px * text.em.line) / 2.0 + ui_px * text.em.ascent).round();
        let left = (6.0 * s + ui_px).round();
        let right = w - left;

        let mut x = self.label(
            text,
            "vessel",
            left,
            baseline,
            ui_px,
            STYLE_BOLD,
            self.theme.text,
            w,
        )?;
        let total = shared.order.len();
        let count = if view.filter.is_some() {
            format!("{} of {total}", shown.len())
        } else {
            total.to_string()
        };
        let noun = if total == 1 { "agent" } else { "agents" };
        x += cw;
        x = self.label(
            text,
            &count,
            x,
            baseline,
            ui_px,
            STYLE_BOLD,
            self.theme.text_mid,
            w,
        )?;
        x = self.label(
            text,
            &format!(" {noun}"),
            x,
            baseline,
            ui_px,
            0,
            self.theme.text_dim,
            w,
        )?;

        let mut counts = [
            ("working", self.theme.working, 0),
            ("blocked", self.theme.blocked, 0),
            ("idle", self.theme.idle, 0),
            ("exited", self.theme.exited, 0),
        ];
        for id in shown {
            let p = &shared.panes[*id];
            let slot = if !p.info.running() {
                Some(3)
            } else {
                match p.bus.as_ref().map(|b| b.state.as_str()) {
                    Some("working") => Some(0),
                    Some("blocked") => Some(1),
                    Some("idle") => Some(2),
                    _ => None,
                }
            };
            if let Some(i) = slot {
                counts[i].2 += 1;
            }
        }
        let d = (ui_px * 0.55).round();
        let dy = ((bar_h - d) / 2.0).round();
        x += (ui_px * 1.4).round();
        for (name, col, n) in counts {
            if n == 0 {
                continue;
            }
            if name == "blocked" {
                self.animating = true;
                let b = breathing();
                self.quads.push(Quad::shadow(
                    x,
                    dy,
                    d,
                    d,
                    d / 2.0,
                    d * 1.4,
                    [col[0], col[1], col[2], 0.9 * b],
                ));
            }
            self.quads.push(Quad::rounded(x, dy, d, d, d / 2.0, col));
            x += d + (ui_px * 0.5).round();
            x = self.label(
                text,
                &n.to_string(),
                x,
                baseline,
                ui_px,
                STYLE_BOLD,
                self.theme.text_mid,
                w,
            )?;
            x = self.label(
                text,
                &format!(" {name}"),
                x,
                baseline,
                ui_px,
                0,
                self.theme.text_dim,
                w,
            )?;
            x += (ui_px * 1.2).round();
        }

        // Right side, laid out from the right edge inward.
        let floor = x + ui_px;
        let mut rx = right;
        let hint = if view.zoom.is_some() {
            Some("grid")
        } else if view.filter.is_some() {
            Some("show all")
        } else {
            None
        };
        if let Some(h) = hint {
            let kpx = (ui_px * 0.85).round();
            let kcw = text.em.advance * kpx;
            let kh = (ui_px * 1.4).round();
            let kw = (3.0 * kcw + kpx).round();
            let need = width(h) + cw * 0.6 + kw;
            if rx - need >= floor {
                rx -= width(h);
                self.label(text, h, rx, baseline, ui_px, 0, self.theme.text_dim, w)?;
                rx -= (cw * 0.6).round() + kw;
                let ky = ((bar_h - kh) / 2.0).round();
                let r = (kh * 0.3).round();
                self.quads
                    .push(Quad::rounded(rx, ky, kw, kh, r, self.theme.border_hover));
                self.quads.push(Quad::rounded(
                    rx + 1.0,
                    ky + 1.0,
                    kw - 2.0,
                    kh - 2.0,
                    r - 1.0,
                    self.theme.header,
                ));
                let kb = ky + ((kh - kpx * text.em.line) / 2.0 + kpx * text.em.ascent).round();
                self.label(
                    text,
                    "esc",
                    rx + kpx / 2.0,
                    kb,
                    kpx,
                    0,
                    self.theme.text_mid,
                    rx + kw,
                )?;
                rx -= (ui_px * 1.4).round();
            }
        }
        if let Some(first) = self.theme.problems.first() {
            let more = self.theme.problems.len() - 1;
            let msg = if more > 0 {
                format!("{}: {first} (+{more} more)", self.theme.source)
            } else {
                format!("{}: {first}", self.theme.source)
            };
            let x0 = (rx - width(&msg)).max(floor);
            if rx - x0 >= cw * 8.0 {
                self.label(
                    text,
                    &msg,
                    x0,
                    baseline,
                    ui_px,
                    0,
                    self.theme.approx,
                    rx + 1.0,
                )?;
                rx = x0 - (ui_px * 1.4).round();
            }
        }
        if let Some(f) = view.filter {
            let px = (self.theme.label_size * s).round();
            let cwidth = chip_width(text, f, px);
            let tag = "only";
            if rx - cwidth - cw * 0.6 - width(tag) >= floor {
                rx -= cwidth;
                let ch = (px * 1.6).round();
                self.chip(text, f, rx, ((bar_h - ch) / 2.0).round(), px, cwidth)?;
                rx -= (cw * 0.6).round() + width(tag);
                self.label(text, tag, rx, baseline, ui_px, 0, self.theme.text_dim, w)?;
            }
        } else if view.zoom.is_none()
            && self.theme.problems.is_empty()
            && shown
                .iter()
                .any(|id| !shared.panes[*id].info.labels.is_empty())
        {
            let tip = "click a label to filter";
            if rx - width(tip) >= floor {
                self.label(
                    text,
                    tip,
                    rx - width(tip),
                    baseline,
                    ui_px,
                    0,
                    self.theme.pending,
                    w,
                )?;
            }
        }
        Ok(())
    }

    /// Draw one row of UI text centered in a window `w` wide. Text wider
    /// than the window less its margins is cut: at the end, or at the start
    /// when `keep_end` is set.
    #[allow(clippy::too_many_arguments)]
    fn centered(
        &mut self,
        text: &mut Text,
        s: &str,
        baseline: f32,
        px: f32,
        fg: Rgba,
        w: f32,
        keep_end: bool,
    ) -> Result<(), AtlasFull> {
        let cw = text.em.advance * px;
        let margin = px;
        let fit = ((w - 2.0 * margin) / cw).floor().max(0.0) as usize;
        let n = s.chars().count();
        let shown: String = if n <= fit || !keep_end {
            s.to_string()
        } else if fit == 0 {
            String::new()
        } else {
            std::iter::once('…')
                .chain(s.chars().skip(n - (fit - 1)))
                .collect()
        };
        let tw = shown.chars().count().min(fit) as f32 * cw;
        let x = ((w - tw) / 2.0).max(margin);
        self.label(text, &shown, x, baseline, px, 0, fg, w - margin + 1.0)?;
        Ok(())
    }

    /// Draw one row of UI text in cells; returns the x after the last glyph.
    /// Text that would pass `max_x` is cut and ends in an ellipsis.
    #[allow(clippy::too_many_arguments)]
    fn label(
        &mut self,
        text: &mut Text,
        s: &str,
        x: f32,
        baseline: f32,
        px: f32,
        style: u8,
        fg: Rgba,
        max_x: f32,
    ) -> Result<f32, AtlasFull> {
        let cw = text.em.advance * px;
        let fit = ((max_x - x) / cw).floor().max(0.0) as usize;
        let n = s.chars().count();
        let (take, ellipsis) = if n <= fit {
            (n, false)
        } else {
            (fit.saturating_sub(1), fit > 0)
        };
        let mut cx = x;
        let mut buf = [0u8; 4];
        for ch in s.chars().take(take) {
            if !ch.is_whitespace() {
                self.glyphs(text, ch.encode_utf8(&mut buf), style, cx, baseline, px, fg)?;
            }
            cx += cw;
        }
        if ellipsis {
            self.glyphs(text, "…", style, cx, baseline, px, fg)?;
            cx += cw;
        }
        Ok(cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn glyphs(
        &mut self,
        text: &mut Text,
        s: &str,
        style: u8,
        x: f32,
        baseline: f32,
        px: f32,
        fg: Rgba,
    ) -> Result<(), AtlasFull> {
        let scale = px / ref_size();
        let inv = 1.0 / ATLAS_SIZE as f32;
        for g in text.shape(s, style).iter() {
            let phys = g.physical((x, baseline), scale);
            let Some(r) = text.glyph(phys.cache_key)? else {
                continue;
            };
            let gx = (phys.x + r.left) as f32;
            let gy = (phys.y - r.top) as f32;
            self.quads.push(Quad {
                pos: [gx, gy],
                size: [r.w as f32, r.h as f32],
                uv0: [r.ax as f32 * inv, r.ay as f32 * inv],
                uv1: [(r.ax + r.w) as f32 * inv, (r.ay + r.h) as f32 * inv],
                color: fg,
                mode: if r.color { MODE_COLOR } else { MODE_MASK },
                radius: 0.0,
                extra: 0.0,
                clip_r: 0.0,
                clip: [0.0; 4],
            });
        }
        Ok(())
    }

    fn terminal(&mut self, text: &mut Text, pane: &Pane, tile: &Tile) -> Result<(), AtlasFull> {
        let screen = pane.parser.screen();
        let (rows, cols) = screen.size();
        let t = tile.term;
        let px = tile.font_px;
        let cw = text.em.advance * px;
        let ch = text.em.line * px;
        let ascent = text.em.ascent * px;
        let xs: Vec<f32> = (0..=cols)
            .map(|c| (t.x + f32::from(c) * cw).round())
            .collect();
        let ys: Vec<f32> = (0..=rows)
            .map(|r| (t.y + f32::from(r) * ch).round())
            .collect();
        let exited = !pane.info.running();

        let show_cursor = !screen.hide_cursor() && pane.fidelity == Fidelity::Exact && !exited;
        let (cur_r, cur_c) = screen.cursor_position();

        // Backgrounds first, merged into runs per row.
        for r in 0..rows {
            let mut run: Option<(u16, Rgba)> = None;
            for c in 0..=cols {
                let bg = (c < cols)
                    .then(|| screen.cell(r, c))
                    .flatten()
                    .map(|cell| cell_colors(cell, &self.theme).1)
                    .filter(|bg| *bg != self.theme.terminal);
                if run.is_some_and(|(_, rc)| Some(rc) != bg) {
                    let (start, rc) = run.take().unwrap();
                    let (x0, x1) = (xs[start as usize], xs[c as usize]);
                    let (y0, y1) = (ys[r as usize], ys[r as usize + 1]);
                    self.quads.push(Quad::rect(x0, y0, x1 - x0, y1 - y0, rc));
                }
                if run.is_none() {
                    run = bg.map(|b| (c, b));
                }
            }
        }

        if show_cursor && cur_r < rows && cur_c < cols {
            let wide = screen.cell(cur_r, cur_c).is_some_and(vt100::Cell::is_wide);
            let end = (cur_c + if wide { 2 } else { 1 }).min(cols);
            let (x0, x1) = (xs[cur_c as usize], xs[end as usize]);
            let (y0, y1) = (ys[cur_r as usize], ys[cur_r as usize + 1]);
            let radius = (px * 0.12).round().min((x1 - x0) / 2.0);
            self.quads.push(Quad::rounded(
                x0,
                y0,
                x1 - x0,
                y1 - y0,
                radius,
                self.theme.cursor,
            ));
        }

        let thickness = (px / 14.0).max(1.0).round();
        for r in 0..rows {
            let baseline = (ys[r as usize] + ascent).round();
            for c in 0..cols {
                let Some(cell) = screen.cell(r, c) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let (mut fg, mut bg) = cell_colors(cell, &self.theme);
                if show_cursor && r == cur_r && c == cur_c {
                    (fg, bg) = (self.theme.terminal, self.theme.cursor);
                }
                if exited {
                    fg = mix(fg, self.theme.terminal, 0.35);
                }
                let x = xs[c as usize];
                if cell.underline() {
                    let end = (c + if cell.is_wide() { 2 } else { 1 }).min(cols);
                    let y = (baseline + thickness).min(ys[r as usize + 1] - thickness);
                    self.quads
                        .push(Quad::rect(x, y, xs[end as usize] - x, thickness, fg));
                }
                let s = cell.contents();
                if s.is_empty() || s == " " {
                    continue;
                }
                let mut chars = s.chars();
                if let (Some(ch), None) = (chars.next(), chars.next())
                    && ('\u{2500}'..='\u{259f}').contains(&ch)
                {
                    let end = (c + 1).min(cols);
                    let cell_rect = boxdraw::Cell {
                        x0: x,
                        x1: xs[end as usize],
                        y0: ys[r as usize],
                        y1: ys[r as usize + 1],
                    };
                    if boxdraw::draw(ch, cell_rect, px, fg, bg, &mut self.quads) {
                        continue;
                    }
                }
                let mut style = 0;
                if cell.bold() {
                    style |= STYLE_BOLD;
                }
                if cell.italic() {
                    style |= STYLE_ITALIC;
                }
                self.glyphs(text, s, style, x, baseline, px, fg)?;
            }
        }
        Ok(())
    }
}

/// 0..1 breathing curve on wall-clock time, for things that want attention.
fn breathing() -> f32 {
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let phase = (t % 1.8) / 1.8;
    (0.5 - 0.5 * (phase * std::f64::consts::TAU).cos()) as f32
}

/// Height of the chip row under a pane's title, chips plus their margins.
fn chip_row_h(px: f32) -> f32 {
    (px * 2.7).round()
}

fn card_radius(scale: f32) -> f32 {
    (10.0 * scale).round()
}

/// Labels in reading order: who (project, role), where (workspace), what
/// (review), then anything else as given.
fn ordered(labels: &[String]) -> Vec<&String> {
    const RANK: [&str; 4] = ["project", "role", "workspace", "review"];
    let mut v: Vec<&String> = labels.iter().collect();
    v.sort_by_key(|l| {
        let key = l.split_once(':').map_or("", |(k, _)| k);
        RANK.iter().position(|r| *r == key).unwrap_or(RANK.len())
    });
    v
}

struct ChipMetrics<'a> {
    key: Option<&'a str>,
    value: &'a str,
    h: f32,
    kpx: f32,
    kpad: f32,
    key_w: f32,
    vpad: f32,
    cw: f32,
    value_w: f32,
}

impl<'a> ChipMetrics<'a> {
    fn new(text: &Text, label: &'a str, px: f32) -> Self {
        let (key, value) = match label.split_once(':') {
            Some((k, v)) if !k.is_empty() && !v.is_empty() => (Some(k), v),
            _ => (None, label),
        };
        let kpx = (px * 0.8).round();
        let kpad = (px * 0.5).round();
        let key_w = key.map_or(0.0, |k| {
            (k.chars().count() as f32 * text.em.advance * kpx + 2.0 * kpad).round()
        });
        let cw = text.em.advance * px;
        let vpad = (px * 0.55).round();
        Self {
            key,
            value,
            h: (px * 1.6).round(),
            kpx,
            kpad,
            key_w,
            vpad,
            cw,
            value_w: (value.chars().count() as f32 * cw + 2.0 * vpad).round(),
        }
    }

    fn width(&self) -> f32 {
        self.key_w + self.value_w
    }
}

fn chip_width(text: &Text, label: &str, px: f32) -> f32 {
    ChipMetrics::new(text, label, px).width()
}

const HUE_STEPS: usize = 12;

fn hue_of(slot: usize) -> f32 {
    slot as f32 * (360.0 / HUE_STEPS as f32) + 10.0
}

/// Hues for every label in play. Pinned labels (from the config file) keep
/// their hue and take the slot nearest it. Each other label wants the slot
/// its hash picks; when two want the same slot, the later one
/// (alphabetically) moves 150° at a time to the next free slot. Equal labels
/// always match, and different ones only share a color once there are more
/// labels than slots.
fn assign_hues<'a>(
    labels: impl Iterator<Item = &'a str>,
    pinned: &HashMap<String, f32>,
) -> HashMap<String, f32> {
    let set: BTreeSet<&str> = labels.collect();
    let mut taken = [false; HUE_STEPS];
    let mut out = HashMap::with_capacity(set.len());
    let step = 360.0 / HUE_STEPS as f32;
    for l in &set {
        if let Some(h) = pinned.get(*l) {
            let nearest = ((h - 10.0) / step).round().rem_euclid(HUE_STEPS as f32) as usize;
            taken[nearest] = true;
            out.insert((*l).to_string(), *h);
        }
    }
    for l in set.into_iter().filter(|l| !pinned.contains_key(*l)) {
        let pref = label_slot(l);
        let slot = (0..HUE_STEPS)
            .map(|k| (pref + 5 * k) % HUE_STEPS)
            .find(|s| !taken[*s])
            .unwrap_or(pref);
        taken[slot] = true;
        out.insert(l.to_string(), hue_of(slot));
    }
    out
}

/// A label's preferred hue slot: a well-mixed hash of the whole label.
fn label_slot(label: &str) -> usize {
    let mut h: u32 = 0x811c_9dc5;
    for b in label.bytes() {
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    // murmur3 finalizer: FNV alone clusters similar strings.
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h as usize % HUE_STEPS
}

/// (foreground, background) after bold-brightening, dim and inverse.
fn cell_colors(cell: &vt100::Cell, t: &Theme) -> (Rgba, Rgba) {
    let mut fg_c = cell.fgcolor();
    if cell.bold()
        && let vt100::Color::Idx(i @ 0..8) = fg_c
    {
        fg_c = vt100::Color::Idx(i + 8);
    }
    let mut fg = color(fg_c, t.foreground, &t.ansi);
    let mut bg = color(cell.bgcolor(), t.terminal, &t.ansi);
    if cell.inverse() {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.dim() {
        fg = mix(fg, bg, 0.45);
    }
    (fg, bg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_labels_share_a_hue() {
        let labels = [
            "project:teapot",
            "review:cr-y2a9wf",
            "workspace:bn-1n7m",
            "role:x",
        ];
        let none = HashMap::new();
        let hues = assign_hues(labels.iter().copied().chain(["project:teapot"]), &none);
        assert_eq!(hues.len(), 4);
        let mut distinct: Vec<u32> = hues.values().map(|h| *h as u32).collect();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), 4, "{hues:?}");
        // More labels than slots still gives every label a hue.
        let many: Vec<String> = (0..30).map(|i| format!("k:{i}")).collect();
        assert_eq!(
            assign_hues(many.iter().map(String::as_str), &none).len(),
            30
        );
        // A pinned label keeps its hue, and nobody else lands next to it.
        let pins = HashMap::from([("project:teapot".to_string(), hues["review:cr-y2a9wf"])]);
        let pinned = assign_hues(labels.iter().copied(), &pins);
        assert_eq!(pinned["project:teapot"], hues["review:cr-y2a9wf"]);
        let others: Vec<f32> = labels[1..].iter().map(|l| pinned[*l]).collect();
        assert!(!others.contains(&pinned["project:teapot"]), "{pinned:?}");
    }

    #[test]
    fn labels_read_who_where_what() {
        let labels: Vec<String> = [
            "review:cr-1",
            "zone:x",
            "workspace:w",
            "project:p",
            "role:r",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let got: Vec<&str> = ordered(&labels).iter().map(|s| s.as_str()).collect();
        assert_eq!(
            got,
            [
                "project:p",
                "role:r",
                "workspace:w",
                "review:cr-1",
                "zone:x"
            ]
        );
    }

    #[test]
    fn palette_cube_and_grays() {
        assert_eq!(indexed(16, &Theme::default().ansi), hex(0x000000));
        assert_eq!(indexed(231, &Theme::default().ansi), hex(0xffffff));
        assert_eq!(indexed(196, &Theme::default().ansi), hex(0xff0000));
        assert_eq!(indexed(232, &Theme::default().ansi), hex(0x080808));
        assert_eq!(indexed(255, &Theme::default().ansi), hex(0xeeeeee));
    }
}
