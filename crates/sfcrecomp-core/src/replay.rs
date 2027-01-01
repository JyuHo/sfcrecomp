//! Replays déterministes d'entrées (manettes standard) avec état initial
//! optionnel.
//!
//! Format binaire `.replay` (little-endian) :
//!
//! | Offset | Taille | Contenu |
//! |---|---|---|
//! | 0 | 8 | magie `SFCRPLY1` |
//! | 8 | 4 | version (`1`) |
//! | 12 | 8 | FNV-1a 64 de la ROM (sans header copier, patchée) |
//! | 20 | 8 | taille de la ROM en octets |
//! | 28 | 4 | drapeaux (`bit 0` = état initial présent) |
//! | 32 | 4 | taille de l'état initial (0 si absent) |
//! | 36 | N | snapshot `Snes::save_state` optionnel |
//! | … | 4 | nombre de frames `N` |
//! | … | 4×N | couples `(joypad1, joypad2)` u16 LE par frame |
//!
//! Le replay ne contient ni ROM, ni configuration vidéo/BSO, ni codes de
//! triche : ces éléments de session doivent être identiques entre
//! l'enregistrement et la lecture. La lecture applique l'état initial (si
//! présent) puis remplace les entrées des deux manettes standard frame par
//! frame.

use std::fs;
use std::path::Path;

pub const REPLAY_MAGIC: &[u8; 8] = b"SFCRPLY1";
pub const REPLAY_VERSION: u32 = 1;
const FLAG_INITIAL_STATE: u32 = 1;
const MAX_STATE_LEN: usize = 64 * 1024 * 1024;
const HEADER_LEN: usize = 8 + 4 + 8 + 8 + 4 + 4;

/// FNV-1a 64 (même empreinte que les manifestes/états de sfcrecomp).
pub fn rom_fnv1a64(rom: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in rom {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub rom_fnv1a64: u64,
    pub rom_len: u64,
    pub initial_state: Option<Vec<u8>>,
    /// Entrées par frame : `(joypad1, joypad2)` au format interne SNES
    /// (bits B,Y,Select,Start,Up,Down,Left,Right,A,X,L,R).
    pub inputs: Vec<(u16, u16)>,
}

impl Replay {
    pub fn new(rom: &[u8], initial_state: Option<Vec<u8>>) -> Self {
        Self {
            rom_fnv1a64: rom_fnv1a64(rom),
            rom_len: rom.len() as u64,
            initial_state,
            inputs: Vec::new(),
        }
    }

    pub fn frame_count(&self) -> usize {
        self.inputs.len()
    }

    pub fn push_input(&mut self, joypad1: u16, joypad2: u16) {
        self.inputs.push((joypad1, joypad2));
    }

    /// Vérifie que le replay correspond à la ROM fournie (contenu sans
    /// header copier/patch appliqué, comme `Cartridge::rom`).
    pub fn validate_for(&self, rom: &[u8]) -> Result<(), String> {
        let hash = rom_fnv1a64(rom);
        if self.rom_fnv1a64 != hash || self.rom_len != rom.len() as u64 {
            return Err(format!(
                "replay incompatible avec la ROM (attendu {:016x}/{}, obtenu {:016x}/{})",
                self.rom_fnv1a64,
                self.rom_len,
                hash,
                rom.len()
            ));
        }
        Ok(())
    }

    /// Sérialise le replay au format binaire documenté en tête de module.
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let frames = u32::try_from(self.inputs.len())
            .map_err(|_| "replay trop long (plus de u32::MAX frames)".to_string())?;
        let state = self.initial_state.as_deref().unwrap_or(&[]);
        let state_len = u32::try_from(state.len())
            .map_err(|_| "état initial de replay trop volumineux".to_string())?;
        if state.len() > MAX_STATE_LEN {
            return Err(format!(
                "état initial de replay trop volumineux ({} octets, max {MAX_STATE_LEN})",
                state.len()
            ));
        }
        let flags = if self.initial_state.is_some() {
            FLAG_INITIAL_STATE
        } else {
            0
        };
        let mut out = Vec::with_capacity(HEADER_LEN + state.len() + 4 + self.inputs.len() * 4);
        out.extend_from_slice(REPLAY_MAGIC);
        out.extend_from_slice(&REPLAY_VERSION.to_le_bytes());
        out.extend_from_slice(&self.rom_fnv1a64.to_le_bytes());
        out.extend_from_slice(&self.rom_len.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&state_len.to_le_bytes());
        out.extend_from_slice(state);
        out.extend_from_slice(&frames.to_le_bytes());
        for &(j1, j2) in &self.inputs {
            out.extend_from_slice(&j1.to_le_bytes());
            out.extend_from_slice(&j2.to_le_bytes());
        }
        Ok(out)
    }

    /// Analyse stricte d'un replay binaire (longueurs bornées, aucun octet
    /// excédentaire).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < HEADER_LEN {
            return Err(format!(
                "replay tronqué : en-tête incomplet ({} octets < {HEADER_LEN})",
                bytes.len()
            ));
        }
        if &bytes[..8] != REPLAY_MAGIC {
            return Err("replay invalide : magie SFCRPLY1 attendue".to_string());
        }
        let u32_at = |off: usize| -> u32 {
            u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
        };
        let u64_at = |off: usize| -> u64 {
            let mut b = [0u8; 8];
            b.copy_from_slice(&bytes[off..off + 8]);
            u64::from_le_bytes(b)
        };
        let version = u32_at(8);
        if version != REPLAY_VERSION {
            return Err(format!(
                "replay : version {version} non supportée (attendu {REPLAY_VERSION})"
            ));
        }
        let rom_fnv1a64 = u64_at(12);
        let rom_len = u64_at(20);
        let flags = u32_at(28);
        if flags & !FLAG_INITIAL_STATE != 0 {
            return Err(format!("replay : drapeaux inconnus 0x{flags:08x}"));
        }
        let state_len = u32_at(32) as usize;
        if state_len > MAX_STATE_LEN {
            return Err(format!(
                "replay : état initial trop volumineux ({state_len} octets, max {MAX_STATE_LEN})"
            ));
        }
        let after_state = HEADER_LEN
            .checked_add(state_len)
            .ok_or_else(|| "replay : taille d'état initial débordante".to_string())?;
        if bytes.len() < after_state + 4 {
            return Err("replay tronqué : état initial ou nombre de frames incomplet".to_string());
        }
        let has_initial = flags & FLAG_INITIAL_STATE != 0;
        if has_initial != (state_len > 0) {
            return Err(
                "replay incohérent : drapeau d'état initial et taille divergent".to_string(),
            );
        }
        let initial_state = if has_initial {
            Some(bytes[HEADER_LEN..after_state].to_vec())
        } else {
            None
        };
        let frames = u32::from_le_bytes([
            bytes[after_state],
            bytes[after_state + 1],
            bytes[after_state + 2],
            bytes[after_state + 3],
        ]) as usize;
        let payload_off = after_state + 4;
        let expected = frames
            .checked_mul(4)
            .and_then(|n| payload_off.checked_add(n))
            .ok_or_else(|| "replay : nombre de frames débordant".to_string())?;
        if bytes.len() != expected {
            return Err(format!(
                "replay : {} octet(s) de données d'entrées inattendu(s) (attendu {expected}, reçu {})",
                bytes.len().saturating_sub(payload_off),
                bytes.len()
            ));
        }
        let mut inputs = Vec::with_capacity(frames);
        for chunk in bytes[payload_off..].chunks_exact(4) {
            inputs.push((
                u16::from_le_bytes([chunk[0], chunk[1]]),
                u16::from_le_bytes([chunk[2], chunk[3]]),
            ));
        }
        Ok(Self {
            rom_fnv1a64,
            rom_len,
            initial_state,
            inputs,
        })
    }

    pub fn write_to(&self, path: &Path) -> Result<(), String> {
        let bytes = self.to_bytes()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("création {} : {e}", parent.display()))?;
        }
        let tmp = path.with_extension("replay.tmp");
        fs::write(&tmp, &bytes).map_err(|e| format!("écriture {} : {e}", tmp.display()))?;
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("renommage {} : {e}", path.display())
        })?;
        Ok(())
    }

    pub fn read_from(path: &Path) -> Result<Self, String> {
        let bytes =
            fs::read(path).map_err(|e| format!("lecture replay {} : {e}", path.display()))?;
        Self::from_bytes(&bytes).map_err(|e| format!("{} : {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(rom: &[u8]) -> Replay {
        let mut r = Replay::new(rom, Some(vec![1, 2, 3, 4, 5]));
        r.push_input(0x0001, 0);
        r.push_input(0x0102, 0x0004);
        r.push_input(0, 0x0200);
        r
    }

    #[test]
    fn replay_roundtrip_with_and_without_state() {
        let rom = vec![0xA5u8; 0x8000];
        let r = sample(&rom);
        assert!(r.validate_for(&rom).is_ok());
        let bytes = r.to_bytes().expect("sérialisation");
        let parsed = Replay::from_bytes(&bytes).expect("parsing");
        assert_eq!(parsed, r);
        assert_eq!(parsed.frame_count(), 3);
        assert_eq!(parsed.inputs[1], (0x0102, 0x0004));

        let mut without = Replay::new(&rom, None);
        without.push_input(0x0010, 0x0001);
        let parsed = Replay::from_bytes(&without.to_bytes().unwrap()).unwrap();
        assert!(parsed.initial_state.is_none());
        assert_eq!(parsed.inputs, vec![(0x0010, 0x0001)]);

        let empty = Replay::new(&rom, None);
        let parsed = Replay::from_bytes(&empty.to_bytes().unwrap()).unwrap();
        assert!(parsed.inputs.is_empty());
    }

    #[test]
    fn replay_rejects_incompatible_roms_and_corruptions() {
        let rom = vec![0x11u8; 0x8000];
        let r = sample(&rom);
        let other = vec![0x22u8; 0x8000];
        assert!(r.validate_for(&other).is_err());
        assert!(r.validate_for(&rom[1..]).is_err());

        let bytes = r.to_bytes().unwrap();
        assert!(Replay::from_bytes(&bytes[..HEADER_LEN - 1]).is_err());
        let mut bad_magic = bytes.clone();
        bad_magic[0] ^= 0xFF;
        assert!(Replay::from_bytes(&bad_magic).is_err());
        let mut bad_version = bytes.clone();
        bad_version[8..12].copy_from_slice(&2u32.to_le_bytes());
        assert!(Replay::from_bytes(&bad_version).is_err());
        let mut bad_flags = bytes.clone();
        bad_flags[28..32].copy_from_slice(&4u32.to_le_bytes());
        assert!(Replay::from_bytes(&bad_flags).is_err());
        // Octet excédentaire.
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(Replay::from_bytes(&trailing).is_err());
        // Troncature au milieu des entrées.
        assert!(Replay::from_bytes(&bytes[..bytes.len() - 1]).is_err());
        // Drapeau état sans longueur cohérente.
        let mut incoherent = bytes.clone();
        incoherent[28..32].copy_from_slice(&0u32.to_le_bytes());
        assert!(Replay::from_bytes(&incoherent).is_err());
        // État initial démesuré (longueur annoncée) refusé avant allocation.
        let mut huge_state = bytes[..HEADER_LEN].to_vec();
        huge_state[32..36].copy_from_slice(&(MAX_STATE_LEN as u32 + 1).to_le_bytes());
        assert!(Replay::from_bytes(&huge_state).is_err());
    }

    #[test]
    fn replay_file_roundtrip_atomic() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_replay_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let rom = vec![0x5Au8; 0x8000];
        let r = sample(&rom);
        let path = dir.join("sub/test.replay");
        r.write_to(&path).unwrap();
        let loaded = Replay::read_from(&path).unwrap();
        assert_eq!(loaded, r);
        assert!(!dir.join("sub/test.replay.tmp").exists());
        assert!(Replay::read_from(&dir.join("absent.replay")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
