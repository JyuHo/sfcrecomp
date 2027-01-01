//! Codes de triche Game Genie et Pro Action Replay (SNES).
//!
//! - **Pro Action Replay** (`par:AAAAAAVV` ou `AAAAAAVV`) : écrit l'octet
//!   `VV` à l'adresse 24 bits `AAAAAA` au début de chaque trame ;
//! - **Game Genie** (`gg:XXXX-XXXX` ou `XXXX-XXXX`) : remplace la valeur lue
//!   par le CPU à l'adresse 24 bits décodée (lecture uniquement, aucun octet
//!   de la ROM n'est modifié).
//!
//! Les deux formats sont documentés dans `docs/CHEATS.md`. Aucune liste de
//! codes commerciaux n'est embarquée dans le dépôt : l'utilisateur fournit
//! ses propres codes via `--cheat`/`--cheat-file` ou `<rom>.cheats`.

use std::fmt;
use std::path::{Path, PathBuf};

/// Alphabet du chiffrement Game Genie SNES : l'indice dans cette chaîne est
/// le nibble hexadécimal (0..15) décodé.
const GG_ALPHABET: &[u8; 16] = b"DF4709156BC8A23E";

/// Limite raisonnable de codes par session (fichier ou ligne de commande).
pub const MAX_CHEATS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheatKind {
    GameGenie,
    ProActionReplay,
}

impl CheatKind {
    pub fn label(self) -> &'static str {
        match self {
            CheatKind::GameGenie => "Game Genie",
            CheatKind::ProActionReplay => "Pro Action Replay",
        }
    }
}

/// Code de triche décodé.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cheat {
    pub kind: CheatKind,
    /// Adresse CPU 24 bits (`00..=FF` : `16` bits bas).
    pub address: u32,
    /// Octet lu (Game Genie) ou écrit (Pro Action Replay).
    pub value: u8,
    /// Forme canonique lisible (`XXXX-XXXX` pour Game Genie, `AAAAAAVV`
    /// pour Pro Action Replay).
    pub code: String,
}

impl Cheat {
    /// Décode un code unique. Préfixes acceptés : `gg:`/`gamegenie:` et
    /// `par:`/`pro:`/`actionreplay:` (insensibles à la casse). Sans préfixe,
    /// la présence d'un tiret/espace/underscore choisit Game Genie, sinon
    /// Pro Action Replay.
    pub fn parse(spec: &str) -> Result<Self, String> {
        let s = spec.trim();
        if s.is_empty() {
            return Err("code de triche vide".to_string());
        }
        let (forced, body) = match s.split_once(':') {
            Some((prefix, rest)) => {
                let p = prefix.trim().to_ascii_lowercase();
                let kind = match p.as_str() {
                    "gg" | "gamegenie" | "game-genie" | "game genie" => CheatKind::GameGenie,
                    "par" | "pro" | "actionreplay" | "action-replay" | "proactionreplay" => {
                        CheatKind::ProActionReplay
                    }
                    _ => {
                        return Err(format!(
                            "préfixe de triche inconnu « {} » (attendu gg: ou par:)",
                            prefix.trim()
                        ));
                    }
                };
                (Some(kind), rest)
            }
            None => (None, s),
        };
        let body = body.trim();
        let mut compact = String::new();
        let mut has_sep = false;
        for ch in body.chars() {
            if ch.is_ascii_hexdigit() {
                compact.push(ch.to_ascii_uppercase());
            } else if matches!(ch, '-' | ' ' | '_' | '\t') {
                has_sep = true;
            } else {
                return Err(format!(
                    "caractère invalide « {ch} » dans le code de triche « {s} »"
                ));
            }
        }
        if compact.len() != 8 {
            return Err(format!(
                "code de triche « {s} » : 8 chiffres hexadécimaux attendus (reçu {})",
                compact.len()
            ));
        }
        let kind = forced.unwrap_or(if has_sep {
            CheatKind::GameGenie
        } else {
            CheatKind::ProActionReplay
        });
        match kind {
            CheatKind::ProActionReplay => {
                let address = u32::from_str_radix(&compact[..6], 16)
                    .map_err(|_| format!("adresse PAR invalide dans « {s} »"))?
                    & 0x00FF_FFFF;
                let value = u8::from_str_radix(&compact[6..], 16)
                    .map_err(|_| format!("valeur PAR invalide dans « {s} »"))?;
                Ok(Self {
                    kind,
                    address,
                    value,
                    code: compact,
                })
            }
            CheatKind::GameGenie => {
                let mut v: u32 = 0;
                for b in compact.bytes() {
                    let idx = GG_ALPHABET
                        .iter()
                        .position(|&c| c == b)
                        .ok_or_else(|| format!("symbole Game Genie invalide « {}", b as char))?;
                    v = (v << 4) | idx as u32;
                }
                let value = ((v >> 24) & 0xFF) as u8;
                let a = v & 0x00FF_FFFF;
                let address = (((a & 0x003C00) << 10)
                    | ((a & 0x00003C) << 14)
                    | ((a & 0xF00000) >> 8)
                    | ((a & 0x000003) << 10)
                    | ((a & 0x00C000) >> 6)
                    | ((a & 0x0F0000) >> 12)
                    | ((a & 0x0003C0) >> 6))
                    & 0x00FF_FFFF;
                Ok(Self {
                    kind,
                    address,
                    value,
                    code: format!("{}-{}", &compact[..4], &compact[4..]),
                })
            }
        }
    }
}

impl fmt::Display for Cheat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} -> ${:02X} @ ${:06X}",
            self.kind.label(),
            self.code,
            self.value,
            self.address
        )
    }
}

/// Ensemble ordonné de codes actifs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheatSet {
    cheats: Vec<Cheat>,
}

impl CheatSet {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cheats(&self) -> &[Cheat] {
        &self.cheats
    }

    pub fn len(&self) -> usize {
        self.cheats.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cheats.is_empty()
    }

    /// Ajoute un code décodé (sans doublon exact).
    pub fn add(&mut self, cheat: Cheat) -> Result<(), String> {
        if self
            .cheats
            .iter()
            .any(|c| c.kind == cheat.kind && c.address == cheat.address && c.value == cheat.value)
        {
            return Ok(());
        }
        if self.cheats.len() >= MAX_CHEATS {
            return Err(format!(
                "trop de codes de triche (plafond {MAX_CHEATS} par session)"
            ));
        }
        self.cheats.push(cheat);
        Ok(())
    }

    /// Décode et ajoute un ou plusieurs codes séparés par `,` ou `+`.
    pub fn add_spec(&mut self, spec: &str) -> Result<usize, String> {
        let mut added = 0usize;
        for part in spec.split([',', '+']) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let cheat = Cheat::parse(part)?;
            self.add(cheat)?;
            added += 1;
        }
        if added == 0 {
            return Err("code de triche vide".to_string());
        }
        Ok(added)
    }

    /// Fusionne un autre ensemble (mêmes règles de doublon/plafond).
    pub fn extend(&mut self, other: CheatSet) -> Result<(), String> {
        for c in other.cheats {
            self.add(c)?;
        }
        Ok(())
    }

    /// Lit un fichier texte : un code (ou une liste séparée par `,`/`+`) par
    /// ligne, `#` et `%` ouvrent un commentaire jusqu'à la fin de la ligne.
    pub fn from_text(text: &str) -> Result<Self, String> {
        let mut set = Self::new();
        for (idx, raw) in text.lines().enumerate() {
            let line = raw.split(['#', '%']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            set.add_spec(line)
                .map_err(|e| format!("ligne {} : {e}", idx + 1))?;
        }
        Ok(set)
    }

    /// Valeur Game Genie pour une lecture CPU à `addr` (dernier code
    /// correspondant prioritaire, comme l'ordre de saisie).
    pub fn game_genie_value(&self, addr: u32) -> Option<u8> {
        let a = addr & 0x00FF_FFFF;
        let mut out = None;
        for c in &self.cheats {
            if c.kind == CheatKind::GameGenie && c.address == a {
                out = Some(c.value);
            }
        }
        out
    }

    pub fn has_par(&self) -> bool {
        self.cheats
            .iter()
            .any(|c| c.kind == CheatKind::ProActionReplay)
    }

    /// Écritures PAR à appliquer au début de chaque trame (ordre de saisie).
    pub fn par_writes(&self) -> Vec<(u32, u8)> {
        self.cheats
            .iter()
            .filter(|c| c.kind == CheatKind::ProActionReplay)
            .map(|c| (c.address, c.value))
            .collect()
    }
}

/// Fichier de triches associé à une ROM (`<rom>.cheats` à côté de la ROM).
pub fn discover_cheat_file(rom: &Path) -> Option<PathBuf> {
    let path = rom.with_extension("cheats");
    path.is_file().then_some(path)
}

/// Charge un fichier de codes de triche (`#` commentaires, une liste par
/// ligne, préfixes `gg:`/`par:` acceptés).
pub fn load_cheat_file(path: &Path) -> Result<CheatSet, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("lecture fichier de triches {} : {e}", path.display()))?;
    CheatSet::from_text(&text).map_err(|e| format!("{} : {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pro_action_replay_parses_and_formats() {
        let c = Cheat::parse("par:7E000042").unwrap();
        assert_eq!(c.kind, CheatKind::ProActionReplay);
        assert_eq!(c.address, 0x7E0000);
        assert_eq!(c.value, 0x42);
        assert_eq!(c.code, "7E000042");
        assert_eq!(c.to_string(), "Pro Action Replay 7E000042 -> $42 @ $7E0000");

        // Sans préfixe et sans séparateur : PAR par défaut.
        let c2 = Cheat::parse("7e0dbe63").unwrap();
        assert_eq!(c2.kind, CheatKind::ProActionReplay);
        assert_eq!(c2.address, 0x7E0DBE);
        assert_eq!(c2.value, 0x63);
        // Préfixe explicite avec espaces/tirets tolérés.
        let c3 = Cheat::parse("PAR: 7e-0d-be-63").unwrap();
        assert_eq!(c3, c2);
    }

    #[test]
    fn game_genie_decodes_reference_vectors() {
        // Vecteurs de référence publics du format Game Genie SNES.
        let c = Cheat::parse("135C-7B85").unwrap();
        assert_eq!(c.kind, CheatKind::GameGenie);
        assert_eq!(c.address, 0xED7CA6);
        assert_eq!(c.value, 0x6E);
        assert_eq!(c.code, "135C-7B85");

        let c = Cheat::parse("gg:DF47-E76D").unwrap();
        assert_eq!(c.kind, CheatKind::GameGenie);
        assert_eq!(c.address, 0x00C0_233E);
        assert_eq!(c.value, 0x01);

        // Sans préfixe mais avec tiret : Game Genie.
        let c = Cheat::parse("00ce-6d69").unwrap();
        assert_eq!(c.kind, CheatKind::GameGenie);
        assert_eq!(c.address, 0x0001A6F2);
        assert_eq!(c.value, 0x44);
        assert_eq!(c.code, "00CE-6D69");
    }

    #[test]
    fn rejects_invalid_cheat_specs() {
        assert!(Cheat::parse("").is_err());
        assert!(Cheat::parse("par:1234567").is_err()); // 7 chiffres
        assert!(Cheat::parse("par:123456789").is_err()); // 9 chiffres
        assert!(Cheat::parse("par:7E00ZZ42").is_err());
        assert!(Cheat::parse("xyz:7E000042").is_err());
        assert!(Cheat::parse("par:7E00 0042 G").is_err());
    }

    #[test]
    fn set_parsing_dedupes_and_limits() {
        let mut set = CheatSet::new();
        assert_eq!(set.add_spec("par:7E000042, gg:135C-7B85").unwrap(), 2);
        assert_eq!(set.len(), 2);
        // Doublon exact ignoré.
        assert_eq!(set.add_spec("par:7E000042").unwrap(), 1);
        assert_eq!(set.len(), 2);
        // Game Genie : dernier code pour la même adresse prioritaire.
        set.add(Cheat::parse("gg:135C-7B85").unwrap()).unwrap();
        assert_eq!(set.game_genie_value(0xED7CA6), Some(0x6E));
        assert_eq!(set.game_genie_value(0xED7CA7), None);
        assert_eq!(set.par_writes(), vec![(0x7E0000, 0x42)]);
        assert!(set.has_par());

        let text = CheatSet::from_text(
            "# commentaire\n\
             par:7E001002 % fin de ligne\n\
             \n\
             gg:135C-7B85, par:7E002003\n",
        )
        .unwrap();
        assert_eq!(text.len(), 3);
        assert!(CheatSet::from_text("ligne 2\nbad-code\n").is_err());
        // Plafond.
        let mut full = CheatSet::new();
        for i in 0..MAX_CHEATS {
            let code = format!("par:{:06X}01", 0x7E0000 + i);
            full.add_spec(&code).unwrap();
        }
        assert_eq!(full.len(), MAX_CHEATS);
        assert!(full.add_spec("par:7F000001").is_err());
        let _ = text;

        let dir = std::env::temp_dir().join(format!("sfcrecomp_cheats_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        std::fs::write(&rom, b"rom").unwrap();
        assert_eq!(discover_cheat_file(&rom), None);
        let cheats_path = dir.join("game.cheats");
        std::fs::write(&cheats_path, "# test\npar:7E000042\n").unwrap();
        assert_eq!(discover_cheat_file(&rom), Some(cheats_path.clone()));
        let from_file = load_cheat_file(&cheats_path).unwrap();
        assert_eq!(from_file.len(), 1);
        assert_eq!(from_file.par_writes(), vec![(0x7E0000, 0x42)]);
        assert!(load_cheat_file(&dir.join("absent.cheats")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
