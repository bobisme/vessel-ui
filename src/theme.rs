//! Colors, font and label settings, read from `~/.config/vessel/ui.toml`.
//!
//! Every setting is optional. A bad value is reported (in the log and in the
//! top bar) and falls back to its default; it never stops the viewer.

use crate::color::{Rgba, hex, hue, parse_hex};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Theme {
    /// Picks chip tones that read on a dark or a light background.
    pub dark: bool,
    pub background: Rgba,
    pub terminal: Rgba,
    pub foreground: Rgba,
    pub header: Rgba,
    pub border: Rgba,
    pub border_hover: Rgba,
    pub separator: Rgba,
    pub shadow: Rgba,
    pub text: Rgba,
    pub text_mid: Rgba,
    pub text_dim: Rgba,
    pub exact: Rgba,
    pub approx: Rgba,
    pub pending: Rgba,
    pub exited: Rgba,
    pub cursor: Rgba,
    pub working: Rgba,
    pub idle: Rgba,
    pub blocked: Rgba,
    pub ansi: [Rgba; 16],
    /// Label chip text size, in logical pixels.
    pub label_size: f32,
    /// Labels pinned to a hue (OKLCH degrees).
    pub label_hues: HashMap<String, f32>,
    /// What was wrong with the config file, for the top bar.
    pub problems: Vec<String>,
    /// The config file's name, to say where the problems are.
    pub source: String,
}

const DARK_ANSI: [u32; 16] = [
    0x1d2027, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xabb2bf, 0x5c6370,
    0xff7b86, 0xb5e890, 0xffd68a, 0x82c4ff, 0xde9bf0, 0x7fd4df, 0xf0f2f5,
];

const LIGHT_ANSI: [u32; 16] = [
    0x383a42, 0xd84a3e, 0x3f8f3e, 0xa86f00, 0x3a6fe0, 0x9e2fa0, 0x0f7fa6, 0x9da1aa, 0x6a6f7b,
    0xc4123c, 0x2f7d2e, 0x8a5a00, 0x2a56c4, 0x82207f, 0x006c88, 0x4f5562,
];

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            dark: true,
            background: hex(0x090a0d),
            terminal: hex(0x111318),
            foreground: hex(0xd5d9e0),
            header: hex(0x181b22),
            border: hex(0x242832),
            border_hover: hex(0x46526a),
            separator: hex(0x0d0f13),
            shadow: [0.0, 0.0, 0.0, 0.6],
            text: hex(0xe6e9ef),
            text_mid: hex(0xaab2c0),
            text_dim: hex(0x7d8594),
            exact: hex(0x8fd18b),
            approx: hex(0xe8c072),
            pending: hex(0x5c6370),
            exited: hex(0xe06c75),
            cursor: hex(0xc8ccd4),
            working: hex(0x8fd18b),
            idle: hex(0x8a93a6),
            blocked: hex(0xf2a65a),
            ansi: DARK_ANSI.map(hex),
            label_size: 11.0,
            label_hues: HashMap::new(),
            problems: Vec::new(),
            source: "ui.toml".into(),
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            background: hex(0xe4e7ec),
            terminal: hex(0xfbfbfc),
            foreground: hex(0x2a2f38),
            header: hex(0xf1f3f6),
            border: hex(0xcfd4dc),
            border_hover: hex(0x97a1b2),
            separator: hex(0xe2e5ea),
            shadow: [0.1, 0.12, 0.18, 0.16],
            text: hex(0x1b1f26),
            text_mid: hex(0x4a5262),
            text_dim: hex(0x7a8292),
            exact: hex(0x3f9a45),
            approx: hex(0xb27b1d),
            pending: hex(0xa3a9b3),
            exited: hex(0xc9414d),
            cursor: hex(0x3a4150),
            working: hex(0x3f9a45),
            idle: hex(0x8a93a6),
            blocked: hex(0xd9822b),
            ansi: LIGHT_ANSI.map(hex),
            ..Self::dark()
        }
    }

    fn slot(&mut self, name: &str) -> Option<&mut Rgba> {
        Some(match name {
            "background" => &mut self.background,
            "terminal" => &mut self.terminal,
            "foreground" => &mut self.foreground,
            "header" => &mut self.header,
            "border" => &mut self.border,
            "border_hover" => &mut self.border_hover,
            "separator" => &mut self.separator,
            "shadow" => &mut self.shadow,
            "text" => &mut self.text,
            "text_mid" => &mut self.text_mid,
            "text_dim" => &mut self.text_dim,
            "exact" => &mut self.exact,
            "approx" => &mut self.approx,
            "pending" => &mut self.pending,
            "exited" => &mut self.exited,
            "cursor" => &mut self.cursor,
            "working" => &mut self.working,
            "idle" => &mut self.idle,
            "blocked" => &mut self.blocked,
            _ => return None,
        })
    }
}

/// Everything the config file can set.
#[derive(Clone, Debug, Default)]
pub struct Config {
    pub font: Option<String>,
    pub hz: Option<u32>,
    pub theme: Theme,
}

/// `$XDG_CONFIG_HOME/vessel/ui.toml`, or `~/.config/vessel/ui.toml`.
pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("vessel").join("ui.toml"))
}

/// Read the file; a missing file means the defaults.
pub fn load(path: &Path) -> Config {
    let mut c = read(path);
    if let Some(name) = path.file_name() {
        c.theme.source = name.to_string_lossy().into_owned();
    }
    c
}

fn read(path: &Path) -> Config {
    match std::fs::read_to_string(path) {
        Ok(src) => {
            let c = parse(&src);
            for p in &c.theme.problems {
                log::warn!("{}: {p}", path.display());
            }
            c
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(e) => {
            let mut c = Config::default();
            c.theme.problems.push(format!("can't read it: {e}"));
            log::warn!("{}: {e}", path.display());
            c
        }
    }
}

pub fn parse(src: &str) -> Config {
    let mut c = Config::default();
    let mut problems = Vec::new();
    let table = match src.parse::<toml::Table>() {
        Ok(t) => t,
        Err(e) => {
            // The parser's message spans several lines; the first says enough.
            let msg = e.to_string();
            let first = msg.lines().next().unwrap_or("invalid TOML").trim();
            c.theme.problems.push(first.to_string());
            return c;
        }
    };

    // The base theme first, so single colors override it.
    if let Some(toml::Value::Table(colors)) = table.get("colors") {
        match colors.get("theme") {
            None => {}
            Some(toml::Value::String(name)) => match name.as_str() {
                "default" | "dark" => {}
                "light" => c.theme = Theme::light(),
                other => problems.push(format!("unknown theme \"{other}\" (try dark or light)")),
            },
            Some(_) => problems.push("colors.theme should be a name".into()),
        }
    }

    for (key, value) in &table {
        match (key.as_str(), value) {
            ("font", toml::Value::String(f)) => c.font = Some(f.clone()),
            ("hz", toml::Value::Integer(n)) if (1..=240).contains(n) => c.hz = Some(*n as u32),
            ("hz", _) => problems.push("hz should be a whole number from 1 to 240".into()),
            ("colors", toml::Value::Table(t)) => colors(&mut c.theme, t, &mut problems),
            ("labels", toml::Value::Table(t)) => labels(&mut c.theme, t, &mut problems),
            ("font" | "colors" | "labels", _) => {
                problems.push(format!("{key} has the wrong type"));
            }
            _ => problems.push(format!("unknown setting {key}")),
        }
    }
    c.theme.problems = problems;
    c
}

fn colors(theme: &mut Theme, t: &toml::Table, problems: &mut Vec<String>) {
    for (key, value) in t {
        match (key.as_str(), value) {
            ("theme", _) => {}
            ("ansi", toml::Value::Array(list)) => {
                if list.len() > 16 {
                    problems.push("colors.ansi has more than 16 colors".into());
                }
                for (i, v) in list.iter().take(16).enumerate() {
                    match v.as_str().and_then(parse_hex) {
                        Some(c) => theme.ansi[i] = c,
                        None => problems.push(format!("colors.ansi[{i}] is not a #rrggbb color")),
                    }
                }
            }
            ("ansi", _) => problems.push("colors.ansi should be a list of colors".into()),
            (name, v) => match (theme.slot(name), v.as_str().and_then(parse_hex)) {
                (Some(slot), Some(c)) => *slot = c,
                (Some(_), None) => problems.push(format!("colors.{name} is not a #rrggbb color")),
                (None, _) => problems.push(format!("unknown color colors.{name}")),
            },
        }
    }
}

fn labels(theme: &mut Theme, t: &toml::Table, problems: &mut Vec<String>) {
    for (key, value) in t {
        match (key.as_str(), value) {
            ("size", v) => match v
                .as_float()
                .or_else(|| v.as_integer().map(|n| n as f64))
                .filter(|n| (6.0..=40.0).contains(n))
            {
                Some(n) => theme.label_size = n as f32,
                None => problems.push("labels.size should be a number from 6 to 40".into()),
            },
            // A pinned label: a color (only its hue is used, so chips keep
            // their shape) or a hue in degrees.
            (label, toml::Value::String(s)) => match parse_hex(s) {
                Some(c) => {
                    theme.label_hues.insert(label.to_string(), hue(c));
                }
                None => problems.push(format!("labels.\"{label}\" is not a #rrggbb color")),
            },
            (label, v) => match v.as_float().or_else(|| v.as_integer().map(|n| n as f64)) {
                Some(deg) => {
                    theme
                        .label_hues
                        .insert(label.to_string(), (deg as f32).rem_euclid(360.0));
                }
                None => problems.push(format!(
                    "labels.\"{label}\" should be a color or a hue in degrees"
                )),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_is_the_default() {
        let c = parse("");
        assert!(c.font.is_none() && c.hz.is_none());
        assert!(c.theme.problems.is_empty());
        assert_eq!(c.theme.background, Theme::dark().background);
    }

    #[test]
    fn reads_everything() {
        let c = parse(
            r##"
            font = "JetBrains Mono"
            hz = 60
            [colors]
            theme = "light"
            terminal = "#ffffff"
            ansi = ["#000000", "#ff0000"]
            [labels]
            size = 12.5
            "project:teapot" = "#ff0000"
            "role:writer" = 200
            "##,
        );
        assert!(c.theme.problems.is_empty(), "{:?}", c.theme.problems);
        assert_eq!(c.font.as_deref(), Some("JetBrains Mono"));
        assert_eq!(c.hz, Some(60));
        assert!(!c.theme.dark);
        assert_eq!(c.theme.terminal, [1.0, 1.0, 1.0, 1.0]);
        // Overrides land on top of the light theme.
        assert_eq!(c.theme.background, Theme::light().background);
        assert_eq!(c.theme.ansi[1], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(c.theme.ansi[2], Theme::light().ansi[2]);
        assert_eq!(c.theme.label_size, 12.5);
        assert!((c.theme.label_hues["project:teapot"] - 29.2).abs() < 0.5);
        assert_eq!(c.theme.label_hues["role:writer"], 200.0);
    }

    #[test]
    fn mistakes_are_reported_not_fatal() {
        let c = parse(
            r##"
            hz = 0
            fnot = "x"
            [colors]
            theme = "solarized"
            terminal = "white"
            borderr = "#000000"
            [labels]
            size = 100
            "a:b" = true
            "##,
        );
        assert_eq!(c.theme.problems.len(), 7, "{:#?}", c.theme.problems);
        assert_eq!(c.theme.terminal, Theme::dark().terminal);
        assert_eq!(c.hz, None);

        let broken = parse("font = ");
        assert_eq!(broken.theme.problems.len(), 1);
        assert!(!broken.theme.problems[0].contains('\n'));
    }
}
