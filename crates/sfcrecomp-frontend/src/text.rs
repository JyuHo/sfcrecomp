//! Texte vectoriel de l'interface : polices embarquées (OFL), rendu par
//! `fontdue` et mise en cache des glyphes à leur taille exacte en pixels.
//!
//! Avec OpenGL, les glyphes vivent dans un atlas à un canal. Avec le repli
//! `SDL_Renderer`, ils sont dessinés par segments horizontaux regroupés en
//! quelques niveaux d'opacité.

use std::collections::HashMap;
use std::sync::OnceLock;

use fontdue::{Font, FontSettings};

use super::FRect;
use super::gl::GlBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Face {
    Regular,
    SemiBold,
    Title,
}

/// Style de texte, en unités logiques (avant mise à l'échelle de la fenêtre).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TextStyle {
    pub(super) size: f32,
    pub(super) face: Face,
}

impl TextStyle {
    pub(super) const fn new(size: f32, face: Face) -> Self {
        Self { size, face }
    }

    /// Hauteur des capitales : l'ordonnée passée au dessin est leur sommet.
    pub(super) fn cap(self) -> f32 {
        self.size * cap_ratio(self.face)
    }
}

fn cap_ratio(face: Face) -> f32 {
    match face {
        Face::Regular | Face::SemiBold => 1490.0 / 2048.0,
        Face::Title => 0.7,
    }
}

fn font(face: Face) -> &'static Font {
    static FONTS: OnceLock<[Font; 3]> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let load = |bytes: &[u8]| {
            Font::from_bytes(bytes, FontSettings::default()).expect("police embarquée valide")
        };
        [
            load(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
            load(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
            load(include_bytes!("../assets/fonts/Rubik-SemiBold.ttf")),
        ]
    });
    &fonts[face as usize]
}

/// Texte affichable : un caractère absent des polices devient `?`.
pub(super) fn display_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            c if c.is_whitespace() => ' ',
            c if font(Face::Regular).lookup_glyph_index(c) != 0 => c,
            _ => '?',
        })
        .collect()
}

pub(super) fn text_width(text: &str, style: TextStyle) -> f32 {
    let font = font(style.face);
    text.chars()
        .map(|c| font.metrics(c, style.size).advance_width)
        .sum()
}

/// Tronque le texte avec une ellipse pour qu'il tienne dans `max_width`.
pub(super) fn fit_text(text: &str, style: TextStyle, max_width: f32) -> String {
    let clean = display_text(text);
    if text_width(&clean, style) <= max_width {
        return clean;
    }
    let font = font(style.face);
    let mut left = max_width - text_width("…", style);
    let mut out = String::new();
    for c in clean.chars() {
        left -= font.metrics(c, style.size).advance_width;
        if left < 0.0 {
            break;
        }
        out.push(c);
    }
    out.truncate(out.trim_end().len());
    out.push('…');
    out
}

/// Répartit un texte sur `max_lines` lignes au plus, par mots entiers ; la
/// dernière ligne est tronquée si tout ne tient pas.
pub(super) fn wrap_text(text: &str, style: TextStyle, width: f32, max_lines: usize) -> Vec<String> {
    let clean = display_text(text);
    let mut lines: Vec<String> = Vec::new();
    for word in clean.split_whitespace() {
        if let Some(last) = lines.last_mut() {
            let joined = format!("{last} {word}");
            if text_width(&joined, style) <= width {
                *last = joined;
                continue;
            }
        }
        lines.push(word.to_string());
    }
    if lines.len() > max_lines {
        let rest = lines.split_off(max_lines - 1).join(" ");
        lines.push(rest);
    }
    lines.iter().map(|l| fit_text(l, style, width)).collect()
}

const ATLAS: usize = 1024;

#[derive(Debug, Clone)]
struct Glyph {
    /// Position dans l'atlas.
    u: usize,
    v: usize,
    w: usize,
    h: usize,
    /// Décalage depuis la plume, vers la droite et vers le bas.
    dx: f32,
    dy: f32,
    advance: f32,
    /// Couverture, gardée pour le repli sans OpenGL.
    coverage: Vec<u8>,
}

/// Cache de glyphes. Les tailles sont arrondies au quart de pixel.
#[derive(Default)]
pub(super) struct TextEngine {
    glyphs: HashMap<(Face, u32, char), Glyph>,
    shelf_x: usize,
    shelf_y: usize,
    shelf_h: usize,
}

impl TextEngine {
    /// Place un rectangle dans l'atlas, ou `None` s'il est plein.
    fn allocate(&mut self, w: usize, h: usize) -> Option<(usize, usize)> {
        if self.shelf_x + w + 1 > ATLAS {
            self.shelf_y += self.shelf_h + 1;
            self.shelf_x = 0;
            self.shelf_h = 0;
        }
        if w + 1 > ATLAS || self.shelf_y + h + 1 > ATLAS {
            return None;
        }
        let at = (self.shelf_x, self.shelf_y);
        self.shelf_x += w + 1;
        self.shelf_h = self.shelf_h.max(h);
        Some(at)
    }

    /// Glyphes positionnés en pixels ; `y` est le sommet des capitales.
    fn layout(
        &mut self,
        gl: Option<&GlBackend>,
        text: &str,
        x: f32,
        y: f32,
        style: TextStyle,
    ) -> Vec<(FRect, Glyph)> {
        let quarter = (style.size * 4.0).round().max(4.0) as u32;
        let px = quarter as f32 / 4.0;
        let baseline = (y + style.cap()).round();
        'retry: for _ in 0..2 {
            let mut out = Vec::with_capacity(text.len());
            let mut pen = x;
            for c in text.chars() {
                let key = (style.face, quarter, c);
                if !self.glyphs.contains_key(&key) {
                    let (m, coverage) = font(style.face).rasterize(c, px);
                    let Some((u, v)) = self.allocate(m.width, m.height) else {
                        // Atlas plein : on repart de zéro avec cette ligne.
                        *self = Self::default();
                        continue 'retry;
                    };
                    if let Some(gl) = gl {
                        gl.upload_glyph(u, v, m.width, m.height, &coverage);
                    }
                    self.glyphs.insert(
                        key,
                        Glyph {
                            u,
                            v,
                            w: m.width,
                            h: m.height,
                            dx: m.xmin as f32,
                            dy: -(m.height as f32 + m.ymin as f32),
                            advance: m.advance_width,
                            coverage: if gl.is_some() { Vec::new() } else { coverage },
                        },
                    );
                }
                let g = &self.glyphs[&key];
                if g.w > 0 {
                    let rect = FRect {
                        x: pen.round() + g.dx,
                        y: baseline + g.dy,
                        w: g.w as f32,
                        h: g.h as f32,
                    };
                    out.push((rect, g.clone()));
                }
                pen += g.advance;
            }
            return out;
        }
        Vec::new()
    }

    /// Sommets OpenGL (x, y, u, v) de deux triangles par glyphe.
    pub(super) fn vertices(
        &mut self,
        gl: &GlBackend,
        text: &str,
        x: f32,
        y: f32,
        style: TextStyle,
    ) -> Vec<f32> {
        let mut data = Vec::with_capacity(text.len() * 24);
        for (r, g) in self.layout(Some(gl), text, x, y, style) {
            let (x1, y1) = (r.x + r.w, r.y + r.h);
            let side = ATLAS as f32;
            let (u0, v0) = (g.u as f32 / side, g.v as f32 / side);
            let (u1, v1) = ((g.u + g.w) as f32 / side, (g.v + g.h) as f32 / side);
            data.extend_from_slice(&[
                r.x, r.y, u0, v0, x1, r.y, u1, v0, x1, y1, u1, v1, r.x, r.y, u0, v0, x1, y1, u1,
                v1, r.x, y1, u0, v1,
            ]);
        }
        data
    }

    /// Segments horizontaux par niveau d'opacité (repli sans OpenGL).
    pub(super) fn spans(
        &mut self,
        text: &str,
        x: f32,
        y: f32,
        style: TextStyle,
    ) -> [(u8, Vec<FRect>); 4] {
        let mut out = [64u8, 128, 191, 255].map(|a| (a, Vec::new()));
        for (r, g) in self.layout(None, text, x, y, style) {
            for (row, line) in g.coverage.chunks(g.w).enumerate() {
                let level = |c: u8| (c as usize + 32) / 64;
                let mut col = 0;
                while col < line.len() {
                    let (start, l) = (col, level(line[col]));
                    while col < line.len() && level(line[col]) == l {
                        col += 1;
                    }
                    if l > 0 {
                        out[l - 1].1.push(FRect {
                            x: r.x + start as f32,
                            y: r.y + row as f32,
                            w: (col - start) as f32,
                            h: 1.0,
                        });
                    }
                }
            }
        }
        out
    }
}

pub(super) const fn atlas_size() -> usize {
    ATLAS
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: TextStyle = TextStyle::new(18.0, Face::Regular);

    #[test]
    fn french_text_is_kept_and_unknown_glyphs_are_replaced() {
        let s = "Été, forêt, œuvre, « ça » → l’île ✓ ×2…";
        assert_eq!(display_text(s), s.replace('\u{a0}', " "));
        assert_eq!(display_text("星\tA"), "? A");
        for face in [Face::SemiBold, Face::Title] {
            for c in "ÀÂÇÉÈÊËÎÏÔŒÙÛÜŸàâçéèêëîïôœùûüÿ’«»…".chars()
            {
                assert_ne!(font(face).lookup_glyph_index(c), 0, "{face:?} {c}");
            }
        }
    }

    #[test]
    fn fitting_respects_the_width() {
        let text = "Bibliothèque de jeux Super Nintendo";
        assert_eq!(fit_text(text, BODY, 1000.0), text);
        for width in [20.0, 60.0, 133.0, 200.0] {
            let fit = fit_text(text, BODY, width);
            assert!(
                fit.ends_with('…') && text_width(&fit, BODY) <= width,
                "{fit}"
            );
        }
        assert!(text_width("iiii", BODY) < text_width("MMMM", BODY));
    }

    #[test]
    fn wrapping_keeps_whole_words() {
        let wrap = |w, n| wrap_text("Le château des brumes éternelles", BODY, w, n);
        assert_eq!(wrap(1000.0, 2), ["Le château des brumes éternelles"]);
        let two = wrap(160.0, 2);
        assert_eq!(two.len(), 2);
        assert!(two[1].ends_with('…') || two.join(" ").ends_with("éternelles"));
        for line in wrap(120.0, 3) {
            assert!(text_width(&line, BODY) <= 120.0, "{line}");
        }
        assert!(wrap_text("", BODY, 100.0, 2).is_empty());
    }

    #[test]
    fn glyphs_sit_on_the_baseline_and_the_atlas_recovers_when_full() {
        let mut engine = TextEngine::default();
        let h = engine.layout(None, "H", 10.0, 20.0, BODY);
        let (r, _) = &h[0];
        assert!((r.y - 20.0).abs() <= 1.0, "sommet {}", r.y);
        assert!((r.y + r.h - (20.0 + BODY.cap())).abs() <= 1.0);
        // Assez de tailles pour remplir l'atlas plusieurs fois.
        for size in 20..120 {
            let style = TextStyle::new(size as f32, Face::Title);
            let text = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
            assert_eq!(engine.layout(None, text, 0.0, 0.0, style).len(), 26);
            assert!(engine.glyphs.values().all(|g| g.v + g.h < ATLAS));
        }
    }

    #[test]
    fn fallback_spans_cover_the_glyphs() {
        let spans = TextEngine::default().spans("l", 0.0, 0.0, BODY);
        let area: f32 = spans[3].1.iter().map(|r| r.w * r.h).sum();
        assert!(area > 8.0, "aire pleine {area}");
    }
}
