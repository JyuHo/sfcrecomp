//! Touches du clavier et boutons de manette : affectations par défaut, lecture
//! et écriture dans `settings.conf`.

use std::ffi::c_int;

/// Boutons dans l'ordre des bits du port manette.
pub(super) const BUTTONS: [&str; 12] = [
    "B", "Y", "Select", "Start", "Haut", "Bas", "Gauche", "Droite", "A", "X", "L", "R",
];

/// Ordre d'affichage des boutons, en indices de [`BUTTONS`].
pub(super) const BUTTON_ORDER: [usize; 12] = [4, 5, 6, 7, 8, 0, 9, 1, 10, 11, 2, 3];

/// Aucune touche ou aucun bouton.
pub(super) const NONE: u16 = u16::MAX;

/// Les axes de la manette suivent ses boutons dans une même numérotation.
pub(super) const AXIS: u16 = 64;

/// Course d'une gâchette au-delà de laquelle elle compte comme appuyée.
const TRIGGER: i16 = 16_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shortcut {
    Menu,
    SaveState,
    LoadState,
    Rewind,
    Pause,
    NextFrame,
    Fullscreen,
    Fps,
    Filter,
    Debug,
    Record,
    Replay,
}

/// Raccourci, clé de configuration, libellé et touche par défaut.
pub(super) const SHORTCUTS: [(Shortcut, &str, &str, u16); 12] = [
    (Shortcut::Menu, "menu", "Menu du jeu", 58),
    (Shortcut::SaveState, "sauver", "Sauvegarder l’état", 62),
    (Shortcut::LoadState, "charger", "Charger l’état", 66),
    (Shortcut::Rewind, "rembobiner", "Rembobiner", 61),
    (Shortcut::Pause, "pause", "Pause", 65),
    (Shortcut::NextFrame, "image", "Image suivante", 64),
    (Shortcut::Fullscreen, "plein_ecran", "Plein écran", 68),
    (Shortcut::Fps, "ips", "Afficher les images par seconde", 59),
    (Shortcut::Filter, "filtre", "Changer de filtre", 60),
    (Shortcut::Debug, "debug", "Mémoire vidéo et sprites", 63),
    (Shortcut::Record, "enregistrer", "Enregistrer un replay", 67),
    (Shortcut::Replay, "relire", "Relire le replay", 69),
];

/// Touche ou raccourci à modifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Key(usize),
    Pad(usize),
    Shortcut(usize),
}

pub(super) type PadMap = [[u16; 2]; 12];

/// Positions physiques (scancodes) et boutons de manette SDL. Deux choix par
/// bouton : les lettres Z et A changent de place entre AZERTY et QWERTY, et L/R
/// répondent aux boutons comme aux gâchettes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Bindings {
    pub(super) keys: [[u16; 2]; 12],
    pub(super) pads: PadMap,
    pub(super) shortcuts: [u16; SHORTCUTS.len()],
}

pub(super) const DEFAULT_PADS: PadMap = [
    [0, NONE],
    [2, NONE],
    [4, NONE],
    [6, NONE],
    [11, NONE],
    [12, NONE],
    [13, NONE],
    [14, NONE],
    [1, NONE],
    [3, NONE],
    [9, AXIS + 4],
    [10, AXIS + 5],
];

impl Default for Bindings {
    fn default() -> Self {
        Self {
            keys: [
                [26, 29],
                [20, 4],
                [42, NONE],
                [40, NONE],
                [82, NONE],
                [81, NONE],
                [80, NONE],
                [79, NONE],
                [27, NONE],
                [22, NONE],
                [6, NONE],
                [44, NONE],
            ],
            pads: DEFAULT_PADS,
            shortcuts: std::array::from_fn(|i| SHORTCUTS[i].3),
        }
    }
}

fn parse_pair(v: &str) -> Option<[u16; 2]> {
    let mut codes = v.split(',').map(|c| c.trim().parse::<u16>());
    let first = codes.next()?.ok()?;
    let second = codes.next().and_then(Result::ok).unwrap_or(NONE);
    Some([first, second])
}

fn pair_text(pair: [u16; 2]) -> String {
    match pair[1] {
        NONE => pair[0].to_string(),
        second => format!("{},{second}", pair[0]),
    }
}

impl Bindings {
    /// Lit une ligne `touche.B=26,29`, `manette.L=9,68` ou `raccourci.menu=58`.
    pub(super) fn parse_line(&mut self, key: &str, value: &str) {
        let Some((kind, name)) = key.split_once('.') else {
            return;
        };
        if kind == "raccourci" {
            let index = SHORTCUTS.iter().position(|(_, id, _, _)| *id == name);
            if let (Some(i), Ok(code)) = (index, value.parse()) {
                self.shortcuts[i] = code;
            }
            return;
        }
        let index = BUTTONS.iter().position(|b| b.eq_ignore_ascii_case(name));
        let (Some(i), Some(pair)) = (index, parse_pair(value)) else {
            return;
        };
        match kind {
            "touche" => self.keys[i] = pair,
            "manette" => self.pads[i] = pair,
            _ => {}
        }
    }

    /// Seules les affectations modifiées sont écrites.
    pub(super) fn to_text(&self) -> String {
        let default = Self::default();
        let mut out = String::new();
        for (i, name) in BUTTONS.iter().enumerate() {
            if self.keys[i] != default.keys[i] {
                out.push_str(&format!("touche.{name}={}\n", pair_text(self.keys[i])));
            }
            if self.pads[i] != default.pads[i] {
                out.push_str(&format!("manette.{name}={}\n", pair_text(self.pads[i])));
            }
        }
        for (i, (_, id, _, code)) in SHORTCUTS.iter().enumerate() {
            if self.shortcuts[i] != *code {
                out.push_str(&format!("raccourci.{id}={}\n", self.shortcuts[i]));
            }
        }
        out
    }

    pub(super) fn shortcut(&self, shortcut: Shortcut) -> c_int {
        let index = SHORTCUTS.iter().position(|(s, ..)| *s == shortcut);
        index.map_or(-1, |i| scancode(self.shortcuts[i]))
    }

    /// Affecte `code` et le retire de toute autre fonction qui l'utilisait.
    /// Renvoie le nom de cette fonction.
    pub(super) fn assign(&mut self, target: Target, code: u16) -> Option<&'static str> {
        let mut taken = None;
        if code != NONE {
            let pairs = match target {
                Target::Pad(_) => &mut self.pads,
                Target::Key(_) | Target::Shortcut(_) => &mut self.keys,
            };
            for (i, pair) in pairs.iter_mut().enumerate() {
                if pair.contains(&code) {
                    let other = if pair[0] == code { pair[1] } else { pair[0] };
                    *pair = [other, NONE];
                    if target != Target::Key(i) && target != Target::Pad(i) {
                        taken = Some(BUTTONS[i]);
                    }
                }
            }
            if !matches!(target, Target::Pad(_)) {
                for (i, used) in self.shortcuts.iter_mut().enumerate() {
                    if *used == code {
                        *used = NONE;
                        if target != Target::Shortcut(i) {
                            taken = Some(SHORTCUTS[i].2);
                        }
                    }
                }
            }
        }
        match target {
            Target::Key(i) => self.keys[i] = [code, NONE],
            Target::Pad(i) => self.pads[i] = [code, NONE],
            Target::Shortcut(i) => self.shortcuts[i] = code,
        }
        taken
    }

    /// Boutons appuyés, au format du port manette.
    pub(super) fn key_mask(&self, down: impl Fn(c_int) -> bool) -> u16 {
        mask(&self.keys, |code| down(scancode(code)))
    }
}

fn scancode(code: u16) -> c_int {
    if code == NONE { -1 } else { c_int::from(code) }
}

fn mask(pairs: &[[u16; 2]; 12], down: impl Fn(u16) -> bool) -> u16 {
    pairs.iter().enumerate().fold(0, |mask, (bit, pair)| {
        let on = pair.iter().any(|&code| code != NONE && down(code));
        mask | u16::from(on) << bit
    })
}

/// Boutons de manette appuyés ; `button` et `axis` interrogent SDL.
pub(super) fn pad_mask(
    map: &PadMap,
    button: impl Fn(c_int) -> bool,
    axis: impl Fn(c_int) -> i16,
) -> u16 {
    mask(map, |code| pad_down(code, &button, &axis))
}

fn pad_down(code: u16, button: impl Fn(c_int) -> bool, axis: impl Fn(c_int) -> i16) -> bool {
    match code.checked_sub(AXIS) {
        Some(a) => axis(c_int::from(a)) > TRIGGER,
        None => button(c_int::from(code)),
    }
}

/// Tous les boutons et gâchettes appuyés, pour une nouvelle affectation.
pub(super) fn pressed_pad_codes(
    button: impl Fn(c_int) -> bool,
    axis: impl Fn(c_int) -> i16,
) -> Vec<u16> {
    // 26 boutons SDL ; les axes 4 et 5 sont les gâchettes.
    (0..26)
        .chain([AXIS + 4, AXIS + 5])
        .filter(|&code| pad_down(code, &button, &axis))
        .collect()
}

pub(super) fn pad_label(code: u16) -> String {
    let name = match code {
        0 => "Bouton bas",
        1 => "Bouton droit",
        2 => "Bouton gauche",
        3 => "Bouton haut",
        4 => "Select",
        5 => "Guide",
        6 => "Start",
        7 => "Stick gauche",
        8 => "Stick droit",
        9 => "L1",
        10 => "R1",
        11 => "Croix haut",
        12 => "Croix bas",
        13 => "Croix gauche",
        14 => "Croix droite",
        68 => "L2",
        69 => "R2",
        _ => return format!("Bouton {code}"),
    };
    name.to_string()
}

/// Nom français des touches sans caractère ; `None` pour les autres, dont le
/// nom dépend de la disposition du clavier.
pub(super) fn key_label(code: u16) -> Option<String> {
    let name = match code {
        40 => "Entrée",
        41 => "Échap",
        42 => "Retour arrière",
        43 => "Tab",
        44 => "Espace",
        57 => "Verr. maj",
        58..=69 => return Some(format!("F{}", code - 57)),
        73 => "Inser",
        74 => "Début",
        75 => "Page haut",
        76 => "Suppr",
        77 => "Fin",
        78 => "Page bas",
        79 => "→",
        80 => "←",
        81 => "↓",
        82 => "↑",
        88 => "Entrée (pavé)",
        224 => "Ctrl gauche",
        225 => "Maj gauche",
        226 => "Alt gauche",
        228 => "Ctrl droite",
        229 => "Maj droite",
        230 => "Alt droite",
        _ => return None,
    };
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(b: &Bindings) -> Bindings {
        let mut out = Bindings::default();
        for line in b.to_text().lines() {
            let (key, value) = line.split_once('=').unwrap();
            out.parse_line(key, value);
        }
        out
    }

    #[test]
    fn defaults_are_not_written_and_changes_survive() {
        let mut b = Bindings::default();
        assert_eq!(b.to_text(), "");
        b.assign(Target::Key(8), 7);
        b.assign(Target::Pad(10), AXIS + 4);
        b.assign(Target::Shortcut(1), 70);
        b.assign(Target::Shortcut(2), NONE);
        assert_eq!(roundtrip(&b), b);
        let mut bad = Bindings::default();
        bad.parse_line("touche.B", "abc");
        bad.parse_line("touche.Inconnu", "4");
        bad.parse_line("raccourci.menu", "");
        bad.parse_line("theme", "sombre");
        assert_eq!(bad, Bindings::default());
    }

    #[test]
    fn a_key_has_a_single_use() {
        let mut b = Bindings::default();
        // W (26) servait à B, qui garde sa seconde position.
        assert_eq!(b.assign(Target::Key(8), 26), Some("B"));
        assert_eq!(b.keys[0], [29, NONE]);
        assert_eq!(b.keys[8], [26, NONE]);
        // F5 passe de la sauvegarde d'état au bouton X.
        assert_eq!(b.assign(Target::Key(9), 62), Some("Sauvegarder l’état"));
        assert_eq!(b.shortcut(Shortcut::SaveState), -1);
        // Réaffecter la même touche au même bouton n'enlève rien.
        assert_eq!(b.assign(Target::Key(9), 62), None);
        assert_eq!(b.keys[9], [62, NONE]);
        // La manette est indépendante du clavier.
        assert_eq!(b.assign(Target::Pad(0), 1), Some("A"));
        assert_eq!(b.pads[8], [NONE, NONE]);
    }

    #[test]
    fn masks_follow_the_snes_button_order() {
        let b = Bindings::default();
        assert_eq!(b.key_mask(|sc| sc == 26), 1);
        assert_eq!(b.key_mask(|sc| sc == 29), 1);
        assert_eq!(b.key_mask(|sc| sc == 82 || sc == 27), 1 << 4 | 1 << 8);
        assert_eq!(b.key_mask(|_| false), 0);
        assert_eq!(b.key_mask(|_| true), 0x0FFF);
        let none = |_| false;
        assert_eq!(pad_mask(&DEFAULT_PADS, |btn| btn == 1, |_| 0), 1 << 8);
        let trigger = |a| if a == 5 { 20_000 } else { 0 };
        assert_eq!(pad_mask(&DEFAULT_PADS, none, trigger), 1 << 11);
        assert_eq!(pressed_pad_codes(none, trigger), [AXIS + 5]);
    }

    #[test]
    fn display_order_lists_each_button_once() {
        let mut seen = BUTTON_ORDER;
        seen.sort_unstable();
        assert_eq!(seen, std::array::from_fn(|i| i));
    }
}
