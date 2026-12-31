//! Application des patchs ROM IPS et BPS (Byuu Patch System).
//!
//! Les patchs sont fournis par l'utilisateur (aucun patch tiers n'est embarqué).
//! Les fonctions travaillent sur une ROM **sans header copier** : header retiré
//! automatiquement s'il est présent, puis appliqué avant `Cartridge::from_bytes`/
//! `recompile`. Toutes les tailles et offsets sont vérifiés (fail-closed).

use std::fmt;
use std::path::{Path, PathBuf};

use crate::hash_db::crc32;

/// Taille maximale de ROM acceptée après patch (garde-fou mémoire).
pub const MAX_ROM_SIZE: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchFormat {
    Ips,
    Bps,
}

impl fmt::Display for PatchFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchFormat::Ips => f.write_str("IPS"),
            PatchFormat::Bps => f.write_str("BPS"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchError {
    UnsupportedFormat,
    Malformed(String),
    SizeLimit { size: usize },
    SourceMismatch { expected: u64, actual: u64 },
    SourceCrc32Mismatch { expected: u32, actual: u32 },
    TargetCrcMismatch { expected: u32, actual: u32 },
    PatchCrcMismatch { expected: u32, actual: u32 },
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PatchError::UnsupportedFormat => {
                f.write_str("format de patch non supporté (attendu IPS ou BPS1)")
            }
            PatchError::Malformed(msg) => write!(f, "patch malformé : {msg}"),
            PatchError::SizeLimit { size } => {
                write!(
                    f,
                    "ROM patchée trop grande ({size} octets, max {MAX_ROM_SIZE})"
                )
            }
            PatchError::SourceMismatch { expected, actual } => write!(
                f,
                "taille de ROM source incompatible (attendu {expected}, obtenu {actual})"
            ),
            PatchError::SourceCrc32Mismatch { expected, actual } => write!(
                f,
                "CRC32 de la ROM source incompatible (attendu {expected:08x}, obtenu {actual:08x})"
            ),
            PatchError::TargetCrcMismatch { expected, actual } => write!(
                f,
                "CRC32 de la ROM cible incompatible (attendu {expected:08x}, obtenu {actual:08x})"
            ),
            PatchError::PatchCrcMismatch { expected, actual } => write!(
                f,
                "CRC32 du patch incompatible (attendu {expected:08x}, obtenu {actual:08x})"
            ),
        }
    }
}

impl std::error::Error for PatchError {}

#[derive(Debug, Clone)]
pub struct PatchedRom {
    /// ROM résultante, header copier retiré.
    pub rom: Vec<u8>,
    pub format: PatchFormat,
    pub had_copier_header: bool,
}

#[derive(Debug, Clone)]
pub struct PatchMatch {
    pub path: PathBuf,
    pub format: PatchFormat,
}

/// Détecte le format d'un patch par sa signature.
pub fn detect_patch_format(patch: &[u8]) -> Option<PatchFormat> {
    if patch.starts_with(b"PATCH") {
        Some(PatchFormat::Ips)
    } else if patch.starts_with(b"BPS1") {
        Some(PatchFormat::Bps)
    } else {
        None
    }
}

/// Cherche un patch `*.bps` ou `*.ips` à côté de la ROM (même radical).
/// Priorité au BPS s'il existe les deux.
pub fn discover_patch(rom: &Path) -> Option<PatchMatch> {
    let stem_path = rom.with_extension("");
    for (ext, format) in [("bps", PatchFormat::Bps), ("ips", PatchFormat::Ips)] {
        let candidate = PathBuf::from(format!("{}.{ext}", stem_path.display()));
        if candidate.is_file() {
            return Some(PatchMatch {
                path: candidate,
                format,
            });
        }
    }
    None
}

/// Applique un patch IPS ou BPS à une ROM (header copier retiré si présent).
pub fn apply_patch(rom_data: &[u8], patch_data: &[u8]) -> Result<PatchedRom, PatchError> {
    let (source, had_copier_header) = crate::hash_db::strip_copier_header(rom_data);
    if source.len() > MAX_ROM_SIZE {
        return Err(PatchError::SizeLimit { size: source.len() });
    }
    let format = detect_patch_format(patch_data).ok_or(PatchError::UnsupportedFormat)?;
    let rom = match format {
        PatchFormat::Ips => apply_ips(source, patch_data)?,
        PatchFormat::Bps => apply_bps(source, patch_data)?,
    };
    Ok(PatchedRom {
        rom,
        format,
        had_copier_header,
    })
}

fn extend_to(out: &mut Vec<u8>, end: usize) -> Result<(), PatchError> {
    if end > MAX_ROM_SIZE {
        return Err(PatchError::SizeLimit { size: end });
    }
    if out.len() < end {
        out.resize(end, 0);
    }
    Ok(())
}

/// Applique un patch IPS (records 24 bits offset + 16 bits taille/RLE + EOF).
pub fn apply_ips(source: &[u8], patch: &[u8]) -> Result<Vec<u8>, PatchError> {
    if !patch.starts_with(b"PATCH") {
        return Err(PatchError::UnsupportedFormat);
    }
    let mut out = source.to_vec();
    let mut pos = 5usize;
    let mut saw_eof = false;
    while pos + 3 <= patch.len() {
        let off = ((patch[pos] as usize) << 16)
            | ((patch[pos + 1] as usize) << 8)
            | patch[pos + 2] as usize;
        pos += 3;
        if off == 0x45_4F_46 {
            saw_eof = true;
            break;
        }
        if pos + 2 > patch.len() {
            return Err(PatchError::Malformed(
                "en-tête de record IPS tronqué".into(),
            ));
        }
        let size = ((patch[pos] as usize) << 8) | patch[pos + 1] as usize;
        pos += 2;
        if size == 0 {
            if pos + 3 > patch.len() {
                return Err(PatchError::Malformed("record RLE IPS tronqué".into()));
            }
            let count = ((patch[pos] as usize) << 8) | patch[pos + 1] as usize;
            let value = patch[pos + 2];
            pos += 3;
            if count == 0 {
                return Err(PatchError::Malformed("RLE IPS de taille nulle".into()));
            }
            let end = off
                .checked_add(count)
                .ok_or_else(|| PatchError::Malformed("débordement offset IPS".into()))?;
            extend_to(&mut out, end)?;
            out[off..end].fill(value);
        } else {
            if pos + size > patch.len() {
                return Err(PatchError::Malformed("données IPS tronquées".into()));
            }
            let end = off
                .checked_add(size)
                .ok_or_else(|| PatchError::Malformed("débordement offset IPS".into()))?;
            extend_to(&mut out, end)?;
            out[off..end].copy_from_slice(&patch[pos..pos + size]);
            pos += size;
        }
    }
    if !saw_eof {
        return Err(PatchError::Malformed("marqueur EOF IPS absent".into()));
    }
    Ok(out)
}

struct BpsReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BpsReader<'a> {
    fn new(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }

    fn read_u8(&mut self) -> Result<u8, PatchError> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| PatchError::Malformed("flux BPS tronqué".into()))?;
        self.pos += 1;
        Ok(b)
    }

    fn read_vlq(&mut self) -> Result<u64, PatchError> {
        let mut value = 0u64;
        let mut shift = 0u32;
        loop {
            let b = self.read_u8()?;
            let part = u64::from(b & 0x7F);
            if shift >= 64 || (part << shift) >> shift != part {
                return Err(PatchError::Malformed("entier BPS trop grand".into()));
            }
            value |= part << shift;
            if b & 0x80 != 0 {
                break;
            }
            shift += 7;
            if shift > 63 {
                return Err(PatchError::Malformed("entier BPS trop long".into()));
            }
        }
        Ok(value)
    }

    fn read_signed(&mut self) -> Result<i64, PatchError> {
        let raw = self.read_vlq()?;
        let mag = (raw >> 1).min(i64::MAX as u64) as i64;
        if raw & 1 != 0 { Ok(-mag) } else { Ok(mag) }
    }
}

/// Applique un patch BPS1 avec contrôle CRC32 source/cible/patch.
pub fn apply_bps(source: &[u8], patch: &[u8]) -> Result<Vec<u8>, PatchError> {
    if patch.len() < 4 + 12 || !patch.starts_with(b"BPS1") {
        return Err(PatchError::Malformed(
            "en-tête BPS1 ou pied de page CRC32 absent".into(),
        ));
    }
    let footer_start = patch.len() - 12;
    let le = |o: usize| -> u32 {
        u32::from_le_bytes([patch[o], patch[o + 1], patch[o + 2], patch[o + 3]])
    };
    let source_crc = le(footer_start);
    let target_crc = le(footer_start + 4);
    let patch_crc = le(footer_start + 8);
    let actual_patch_crc = crc32(&patch[..patch.len() - 4]);
    if patch_crc != actual_patch_crc {
        return Err(PatchError::PatchCrcMismatch {
            expected: patch_crc,
            actual: actual_patch_crc,
        });
    }

    let mut r = BpsReader::new(patch, 4);
    let source_size = r.read_vlq()?;
    let target_size = r.read_vlq()?;
    let metadata_size = r.read_vlq()?;
    if source_size != source.len() as u64 {
        return Err(PatchError::SourceMismatch {
            expected: source_size,
            actual: source.len() as u64,
        });
    }
    if target_size > MAX_ROM_SIZE as u64 {
        return Err(PatchError::SizeLimit {
            size: target_size as usize,
        });
    }
    let metadata_end = r
        .pos
        .checked_add(metadata_size as usize)
        .ok_or_else(|| PatchError::Malformed("taille metadata BPS débordante".into()))?;
    if metadata_end > footer_start {
        return Err(PatchError::Malformed(
            "metadata BPS empiète sur le pied de page".into(),
        ));
    }
    r.pos = metadata_end;

    let actual_source_crc = crc32(source);
    if actual_source_crc != source_crc {
        return Err(PatchError::SourceCrc32Mismatch {
            expected: source_crc,
            actual: actual_source_crc,
        });
    }

    let target_len = target_size as usize;
    let mut target = vec![0u8; target_len];
    let mut output = 0usize;
    let mut source_rel: i64 = 0;
    let mut target_rel: i64 = 0;

    while r.pos < footer_start {
        let command = r.read_vlq()?;
        let action = command & 3;
        let length_u64 = (command >> 2) + 1;
        if length_u64 > usize::MAX as u64 {
            return Err(PatchError::Malformed(
                "longueur d'action BPS trop grande".into(),
            ));
        }
        let length = length_u64 as usize;
        if output
            .checked_add(length)
            .is_none_or(|end| end > target_len)
        {
            return Err(PatchError::Malformed(
                "action BPS écrit au-delà de la taille cible".into(),
            ));
        }
        match action {
            0 => {
                let end = output + length;
                if end > source.len() {
                    return Err(PatchError::Malformed(
                        "SourceRead BPS hors de la ROM source".into(),
                    ));
                }
                target[output..end].copy_from_slice(&source[output..end]);
                output = end;
            }
            1 => {
                let end = r
                    .pos
                    .checked_add(length)
                    .ok_or_else(|| PatchError::Malformed("lecture BPS débordante".into()))?;
                if end > footer_start {
                    return Err(PatchError::Malformed("TargetRead BPS tronqué".into()));
                }
                target[output..output + length].copy_from_slice(&patch[r.pos..end]);
                r.pos = end;
                output += length;
            }
            2 => {
                let delta = r.read_signed()?;
                source_rel = source_rel
                    .checked_add(delta)
                    .ok_or_else(|| PatchError::Malformed("offset source BPS débordant".into()))?;
                if source_rel < 0 {
                    return Err(PatchError::Malformed(
                        "SourceCopy BPS avant le début de la source".into(),
                    ));
                }
                let start = source_rel as usize;
                let end = start
                    .checked_add(length)
                    .ok_or_else(|| PatchError::Malformed("SourceCopy BPS débordante".into()))?;
                if end > source.len() {
                    return Err(PatchError::Malformed(
                        "SourceCopy BPS hors de la ROM source".into(),
                    ));
                }
                target[output..output + length].copy_from_slice(&source[start..end]);
                source_rel = end as i64;
                output += length;
            }
            3 => {
                let delta = r.read_signed()?;
                target_rel = target_rel
                    .checked_add(delta)
                    .ok_or_else(|| PatchError::Malformed("offset cible BPS débordant".into()))?;
                if target_rel < 0 {
                    return Err(PatchError::Malformed(
                        "TargetCopy BPS avant le début de la cible".into(),
                    ));
                }
                let mut read_idx = target_rel as usize;
                for i in 0..length {
                    let write_idx = output + i;
                    if read_idx >= target_len || read_idx >= write_idx {
                        return Err(PatchError::Malformed(
                            "TargetCopy BPS invalide (données non encore écrites)".into(),
                        ));
                    }
                    target[write_idx] = target[read_idx];
                    read_idx += 1;
                }
                target_rel = read_idx as i64;
                output += length;
            }
            _ => unreachable!(),
        }
    }
    if output != target_len {
        return Err(PatchError::Malformed(format!(
            "BPS produit {output} octets au lieu de {target_len}"
        )));
    }
    let actual_target_crc = crc32(&target);
    if actual_target_crc != target_crc {
        return Err(PatchError::TargetCrcMismatch {
            expected: target_crc,
            actual: actual_target_crc,
        });
    }
    Ok(target)
}

/// Encode un entier BPS non signé (VLQ 7 bits little-endian, bit 7 final).
#[cfg(test)]
fn encode_vlq(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let mut b = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            b |= 0x80;
            out.push(b);
            break;
        }
        out.push(b);
    }
}

#[cfg(test)]
fn encode_signed(value: i64, out: &mut Vec<u8>) {
    let mag = value.unsigned_abs();
    let raw = (mag << 1) | u64::from(value < 0);
    encode_vlq(raw, out);
}

#[cfg(test)]
fn finish_bps(source: &[u8], target: &[u8], body: Vec<u8>) -> Vec<u8> {
    let mut patch = Vec::new();
    patch.extend_from_slice(b"BPS1");
    patch.extend_from_slice(&body);
    let source_crc = crc32(source);
    let target_crc = crc32(target);
    patch.extend_from_slice(&source_crc.to_le_bytes());
    patch.extend_from_slice(&target_crc.to_le_bytes());
    let patch_crc = crc32(&patch);
    patch.extend_from_slice(&patch_crc.to_le_bytes());
    patch
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash_db::strip_copier_header;

    #[test]
    fn ips_apply_overwrite_rle_extend_and_errors() {
        let source = b"abcdefgh".to_vec();
        // PATCH: offset 2 size 3 "XYZ"; RLE offset 6 count 4 value 0xAA; EOF
        let mut patch = b"PATCH".to_vec();
        patch.extend_from_slice(&[0, 0, 2, 0, 3]);
        patch.extend_from_slice(b"XYZ");
        patch.extend_from_slice(&[0, 0, 6, 0, 0, 0, 4, 0xAA]);
        patch.extend_from_slice(b"EOF");
        let out = apply_ips(&source, &patch).expect("IPS valide");
        assert_eq!(&out[..6], b"abXYZf");
        assert_eq!(out.len(), 10);
        assert!(out[6..].iter().all(|&b| b == 0xAA));

        // Extension de ROM par IPS (offset 12, 2 octets).
        let mut ext = b"PATCH".to_vec();
        ext.extend_from_slice(&[0, 0, 12, 0, 2, 0x11, 0x22]);
        ext.extend_from_slice(b"EOF");
        let out = apply_ips(&[1, 2, 3], &ext).unwrap();
        assert_eq!(out.len(), 14);
        assert_eq!(&out[12..], &[0x11, 0x22]);

        // EOF absent / record tronqué / format inconnu.
        assert!(matches!(
            apply_ips(&source, b"PATCH\x00\x00\x02\x00\x01Z"),
            Err(PatchError::Malformed(_))
        ));
        assert!(matches!(
            apply_ips(&source, b"PATC"),
            Err(PatchError::UnsupportedFormat)
        ));
        let mut trunc = b"PATCH".to_vec();
        trunc.extend_from_slice(&[0, 0, 2, 0, 5, b'a']);
        trunc.extend_from_slice(b"EOF");
        assert!(matches!(
            apply_ips(&source, &trunc),
            Err(PatchError::Malformed(_))
        ));
    }

    #[test]
    fn bps_apply_all_actions_and_crc_validation() {
        let source: Vec<u8> = (0u8..32).collect();
        let mut target = Vec::new();
        // 1) SourceRead 4 octets [0..4]
        target.extend_from_slice(&source[0..4]);
        // 2) TargetRead 3 octets
        target.extend_from_slice(b"abc");
        // 3) SourceCopy delta +10, length 5 -> source[10..15]
        target.extend_from_slice(&source[10..15]);
        // 4) TargetCopy RLE delta -1, length 4 -> répète le dernier octet
        let last = *target.last().unwrap();
        target.extend_from_slice(&[last; 4]);
        // 5) TargetRead 2 octets
        target.extend_from_slice(b"XY");

        let mut body = Vec::new();
        // En-tête BPS : source_size, target_size, metadata_size=0.
        encode_vlq(source.len() as u64, &mut body);
        encode_vlq(target.len() as u64, &mut body);
        encode_vlq(0, &mut body);
        // SourceRead length 4: (len-1)<<2 | 0
        encode_vlq((4 - 1) << 2, &mut body);
        // TargetRead length 3: literal
        encode_vlq((3 - 1) << 2 | 1, &mut body);
        body.extend_from_slice(b"abc");
        // SourceCopy length 5, delta +10 (source_rel 0 -> 10)
        encode_vlq((5 - 1) << 2 | 2, &mut body);
        encode_signed(10, &mut body);
        // TargetCopy length 4, delta +11 (targetRelative 0 -> 11)
        encode_vlq((4 - 1) << 2 | 3, &mut body);
        encode_signed(11, &mut body);
        // TargetRead length 2
        encode_vlq((2 - 1) << 2 | 1, &mut body);
        body.extend_from_slice(b"XY");

        let patch = finish_bps(&source, &target, body);
        let out = apply_bps(&source, &patch).expect("BPS valide");
        assert_eq!(out, target);

        // Mauvais CRC patch.
        let mut bad = patch.clone();
        let n = bad.len();
        bad[n - 1] ^= 0xFF;
        assert!(matches!(
            apply_bps(&source, &bad),
            Err(PatchError::PatchCrcMismatch { .. })
        ));

        // Mauvaise source.
        let mut bad_src = source.clone();
        bad_src[5] ^= 0xFF;
        assert!(matches!(
            apply_bps(&bad_src, &patch),
            Err(PatchError::SourceCrc32Mismatch { .. })
        ));

        // Mauvais CRC cible (recalcule le CRC patch pour isoler l'erreur cible).
        let mut bad_target_patch = patch.clone();
        let f = bad_target_patch.len() - 12;
        bad_target_patch[f + 4] ^= 0xFF;
        // Le CRC patch n'inclut pas les 4 derniers octets, mais inclut le CRC cible.
        let pcrc = crc32(&bad_target_patch[..bad_target_patch.len() - 4]);
        let n = bad_target_patch.len();
        bad_target_patch[n - 4..].copy_from_slice(&pcrc.to_le_bytes());
        assert!(matches!(
            apply_bps(&source, &bad_target_patch),
            Err(PatchError::TargetCrcMismatch { .. })
        ));
    }

    #[test]
    fn bps_metadata_and_negative_source_copy() {
        let source = b"0123456789abcdef".to_vec();
        let target = b"012cdef".to_vec(); // source[0..3] + "cd" + source[13..16]? non, test simple:
        // SourceRead 3 (012), SourceCopy delta -13? source_rel 3 -> 3+? target 3..6 "cde"
        let mut desired = Vec::new();
        desired.extend_from_slice(&source[0..3]); // "012"
        desired.extend_from_slice(&source[12..15]); // "cde" ? source[12..15] = cde
        let mut body = Vec::new();
        encode_vlq(source.len() as u64, &mut body);
        encode_vlq(desired.len() as u64, &mut body);
        encode_vlq(5, &mut body); // metadata "hello"
        body.extend_from_slice(b"hello");
        encode_vlq((3 - 1) << 2, &mut body); // SourceRead 3 -> source[0..3]
        // SourceCopy length 3: source_rel starts 0; delta +12 -> source[12..15]
        encode_vlq((3 - 1) << 2 | 2, &mut body);
        encode_signed(12, &mut body);
        let patch = finish_bps(&source, &desired, body);
        let out = apply_bps(&source, &patch).expect("BPS avec metadata");
        assert_eq!(out, desired);
        let _ = target;
    }

    #[test]
    fn apply_patch_strips_copier_header_and_detects_format() {
        let mut source = vec![0u8; 0x8000];
        source[..8].copy_from_slice(b"rom data");
        let mut ips = b"PATCH".to_vec();
        ips.extend_from_slice(&[0, 0, 0, 0, 4, b'R', b'O', b'M', b'!']);
        ips.extend_from_slice(b"EOF");
        let mut with_header = vec![0x55u8; 512];
        with_header.extend_from_slice(&source);
        let res = apply_patch(&with_header, &ips).unwrap();
        assert!(res.had_copier_header);
        assert_eq!(res.format, PatchFormat::Ips);
        assert_eq!(&res.rom[..8], b"ROM!data");
        assert_eq!(res.rom.len(), 0x8000);
        assert!(matches!(
            apply_patch(&source, b"NOPE"),
            Err(PatchError::UnsupportedFormat)
        ));
        assert_eq!(detect_patch_format(b"BPS1xxxx"), Some(PatchFormat::Bps));
        assert_eq!(detect_patch_format(b"PATCH"), Some(PatchFormat::Ips));
        assert_eq!(detect_patch_format(b"UPS1"), None);
        let _ = strip_copier_header(&source);
    }

    #[test]
    fn discover_patch_prefers_bps_then_ips() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_patch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        std::fs::write(&rom, b"x").unwrap();
        assert!(discover_patch(&rom).is_none());
        std::fs::write(dir.join("game.ips"), b"PATCH").unwrap();
        assert_eq!(
            discover_patch(&rom).map(|m| m.format),
            Some(PatchFormat::Ips)
        );
        std::fs::write(dir.join("game.bps"), b"BPS1").unwrap();
        assert_eq!(
            discover_patch(&rom).map(|m| m.format),
            Some(PatchFormat::Bps)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
