//! Recherche de variables caméra dans la WRAM (M5-C1).
//!
//! Le scanner observe la WRAM (128 Ko) et les défilements BG1 (`bg_hofs[0]`,
//! `bg_vofs[0]`) à chaque frame, puis classe les octets et mots 16 bits dont
//! les variations coïncident avec celles du scroll. Les scripts d'entrées
//! permettent de déplacer la caméra du jeu pendant le scan.

use std::collections::BTreeSet;

pub const WRAM_SIZE: usize = 0x20000;

/// Boutons au format interne `Bus::joypad1` : B,Y,Select,Start,Up,Down,Left,
/// Right,A,X,L,R (bits 0..11).
pub fn button_bit(name: &str) -> Result<u16, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "b" => Ok(1 << 0),
        "y" => Ok(1 << 1),
        "select" => Ok(1 << 2),
        "start" => Ok(1 << 3),
        "up" => Ok(1 << 4),
        "down" => Ok(1 << 5),
        "left" => Ok(1 << 6),
        "right" => Ok(1 << 7),
        "a" => Ok(1 << 8),
        "x" => Ok(1 << 9),
        "l" => Ok(1 << 10),
        "r" => Ok(1 << 11),
        "none" | "-" => Ok(0),
        other => Err(format!("bouton inconnu `{other}` dans le script d'entrées")),
    }
}

/// Analyse un script d'entrées `"boutons:frames ..."` (ex. `"none:60 right:120
/// right+a:60"`) et produit un masque de boutons par frame.
///
/// Si le script est plus court que `total_frames`, les dernières entrées sont
/// maintenues ; s'il est vide, aucune touche n'est pressée. Un script plus
/// long que `total_frames` est refusé.
pub fn parse_input_script(script: &str, total_frames: u32) -> Result<Vec<u16>, String> {
    let mut segments: Vec<(u16, u32)> = Vec::new();
    for raw_line in script.lines() {
        // Commentaires `#` jusqu'à la fin de ligne (scripts d'auteur lisibles).
        let line = raw_line.split('#').next().unwrap_or("");
        for token in line.split_whitespace() {
            let (buttons_part, frames_part) = token.split_once(':').ok_or_else(|| {
                format!("segment d'entrées invalide `{token}` (format `boutons:frames`)")
            })?;
            let frames = frames_part
                .parse::<u32>()
                .map_err(|_| format!("nombre de frames invalide `{frames_part}` dans `{token}`"))?;
            if frames == 0 {
                return Err(format!("segment `{token}` avec 0 frame"));
            }
            let mut mask = 0u16;
            for part in buttons_part.split('+') {
                mask |= button_bit(part)?;
            }
            segments.push((mask, frames));
        }
    }
    let total_script: u32 = segments.iter().map(|(_, n)| *n).sum();
    if total_script > total_frames {
        return Err(format!(
            "script d'entrées de {total_script} frame(s) pour seulement {total_frames} frame(s) simulée(s)"
        ));
    }
    let mut out = Vec::with_capacity(total_frames as usize);
    for (mask, count) in &segments {
        for _ in 0..*count {
            out.push(*mask);
        }
    }
    let last = segments.last().map(|(m, _)| *m).unwrap_or(0);
    while out.len() < total_frames as usize {
        out.push(last);
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraCandidate {
    pub wram_addr: u32,
    pub size: u8,
    pub axis: char,
    pub matches: u32,
    pub extra: u32,
    pub scroll_changes: u32,
}

impl CameraCandidate {
    /// Score de classement : récompense les correspondances, pénalise les
    /// changements hors scroll.
    pub fn score(&self) -> i64 {
        self.matches as i64 * 4 - self.extra as i64 * 2
    }
}

#[derive(Debug, Clone, Default)]
struct AxisStats {
    changes: u32,
    matches: Vec<u32>,
    extra: Vec<u32>,
}

impl AxisStats {
    fn new() -> Self {
        Self {
            changes: 0,
            matches: vec![0; WRAM_SIZE],
            extra: vec![0; WRAM_SIZE],
        }
    }

    fn observe(&mut self, delta: i16, deltas: impl Iterator<Item = i16>) {
        if delta != 0 {
            self.changes += 1;
            for (idx, d) in deltas.enumerate() {
                if d != 0 && (d == delta || d == -delta) {
                    self.matches[idx] += 1;
                }
            }
        } else {
            for (idx, d) in deltas.enumerate() {
                if d != 0 {
                    self.extra[idx] += 1;
                }
            }
        }
    }
}

pub struct CameraScanner {
    prev_wram: Vec<u8>,
    prev_h: u16,
    prev_v: u16,
    initialized: bool,
    byte_h: AxisStats,
    byte_v: AxisStats,
    word_h: AxisStats,
    word_v: AxisStats,
    frames: u32,
}

impl Default for CameraScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraScanner {
    pub fn new() -> Self {
        Self {
            prev_wram: vec![0u8; WRAM_SIZE],
            prev_h: 0,
            prev_v: 0,
            initialized: false,
            byte_h: AxisStats::new(),
            byte_v: AxisStats::new(),
            word_h: AxisStats::new(),
            word_v: AxisStats::new(),
            frames: 0,
        }
    }

    pub fn frames(&self) -> u32 {
        self.frames
    }

    pub fn scroll_changes(&self) -> (u32, u32) {
        (self.byte_h.changes, self.byte_v.changes)
    }

    /// Observe une frame terminée : `wram` = 128 Ko, `hscroll`/`vscroll` =
    /// défilement BG1 courant.
    pub fn observe(&mut self, wram: &[u8], hscroll: u16, vscroll: u16) {
        if wram.len() < WRAM_SIZE {
            return;
        }
        if !self.initialized {
            self.prev_wram.copy_from_slice(&wram[..WRAM_SIZE]);
            self.prev_h = hscroll;
            self.prev_v = vscroll;
            self.initialized = true;
            self.frames += 1;
            return;
        }
        self.frames += 1;
        let dh = hscroll.wrapping_sub(self.prev_h) as i16;
        let dv = vscroll.wrapping_sub(self.prev_v) as i16;
        let prev = &self.prev_wram;
        let cur = &wram[..WRAM_SIZE];
        let byte_deltas = (0..WRAM_SIZE).map(|i| (cur[i].wrapping_sub(prev[i]) as i8) as i16);
        self.byte_h.observe(dh, byte_deltas.clone());
        self.byte_v.observe(dv, byte_deltas);
        let word_deltas = (0..WRAM_SIZE).map(|i| {
            let c = u16::from(cur[i]) | (u16::from(cur[(i + 1) % WRAM_SIZE]) << 8);
            let p = u16::from(prev[i]) | (u16::from(prev[(i + 1) % WRAM_SIZE]) << 8);
            c.wrapping_sub(p) as i16
        });
        self.word_h.observe(dh, word_deltas.clone());
        self.word_v.observe(dv, word_deltas);
        self.prev_wram.copy_from_slice(cur);
        self.prev_h = hscroll;
        self.prev_v = vscroll;
    }

    /// Retourne les meilleurs candidats (taille 8/16 bits, axes H/V).
    pub fn finish(&self, top: usize) -> Vec<CameraCandidate> {
        let mut candidates = Vec::new();
        let axes: [(&AxisStats, &AxisStats, char); 2] = [
            (&self.byte_h, &self.word_h, 'H'),
            (&self.byte_v, &self.word_v, 'V'),
        ];
        for (byte_stats, word_stats, axis) in axes {
            let total = byte_stats.changes;
            if total == 0 {
                continue;
            }
            for addr in 0..WRAM_SIZE - 1 {
                let bm = byte_stats.matches[addr];
                let be = byte_stats.extra[addr];
                if bm >= 2 && bm >= be {
                    candidates.push(CameraCandidate {
                        wram_addr: addr as u32,
                        size: 8,
                        axis,
                        matches: bm,
                        extra: be,
                        scroll_changes: total,
                    });
                }
                let wm = word_stats.matches[addr];
                let we = word_stats.extra[addr];
                if wm >= 2 && wm >= we {
                    candidates.push(CameraCandidate {
                        wram_addr: addr as u32,
                        size: 16,
                        axis,
                        matches: wm,
                        extra: we,
                        scroll_changes: total,
                    });
                }
            }
        }
        candidates.sort_by(|a, b| {
            b.score()
                .cmp(&a.score())
                .then_with(|| b.matches.cmp(&a.matches))
                .then_with(|| a.extra.cmp(&b.extra))
                .then_with(|| a.wram_addr.cmp(&b.wram_addr))
                .then_with(|| b.size.cmp(&a.size))
        });
        // Déduplique les adresses identiques pour un même couple taille/axe.
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for c in candidates {
            if seen.insert((c.wram_addr, c.size, c.axis)) {
                out.push(c);
                if out.len() >= top {
                    break;
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_input_script_and_errors() {
        let script = parse_input_script("none:2 right:2 right+a:2", 8).unwrap();
        assert_eq!(
            script,
            vec![
                0,
                0,
                1 << 7,
                1 << 7,
                (1 << 7) | (1 << 8),
                (1 << 7) | (1 << 8),
                (1 << 7) | (1 << 8),
                (1 << 7) | (1 << 8)
            ]
        );
        assert_eq!(parse_input_script("", 3).unwrap(), vec![0, 0, 0]);
        let commented =
            parse_input_script("# boot\nnone:1 # attente\nright:1\n# fin\n", 4).unwrap();
        assert_eq!(commented, vec![0, 1 << 7, 1 << 7, 1 << 7]);
        assert!(
            parse_input_script("# seulement un commentaire\n", 2)
                .unwrap()
                .iter()
                .all(|&m| m == 0)
        );
        assert!(parse_input_script("right:5", 3).is_err());
        assert!(parse_input_script("right:0", 3).is_err());
        assert!(parse_input_script("turbo:3", 3).is_err());
        assert_eq!(button_bit("L"), Ok(1u16 << 10));
        assert_eq!(button_bit("r"), Ok(1u16 << 11));
    }

    #[test]
    fn finds_word_correlated_with_hscroll() {
        let mut scanner = CameraScanner::new();
        let mut wram = vec![0u8; WRAM_SIZE];
        let mut counter: u16 = 0;
        for frame in 0..6u16 {
            // Variable caméra 16 bits à $0010 + bruit décorrélé à $0040.
            counter = counter.wrapping_add(1);
            wram[0x10] = counter as u8;
            wram[0x11] = (counter >> 8) as u8;
            wram[0x40] = frame as u8;
            let hscroll = counter & 0x03FF;
            let some_unrelated = frame.wrapping_mul(3);
            scanner.observe(&wram, hscroll, some_unrelated);
        }
        let cands = scanner.finish(10);
        assert!(!cands.is_empty());
        let top = &cands[0];
        assert_eq!(top.size, 16);
        assert_eq!(top.wram_addr, 0x0010);
        assert_eq!(top.axis, 'H');
        assert!(top.matches >= 2);
        assert!(top.extra <= top.matches);
    }

    #[test]
    fn no_scroll_changes_yields_no_candidate() {
        let mut scanner = CameraScanner::new();
        let wram = vec![0u8; WRAM_SIZE];
        scanner.observe(&wram, 0, 0);
        scanner.observe(&wram, 0, 0);
        assert!(scanner.finish(5).is_empty());
    }
}
