//! Empreintes de ROM (CRC32, SHA-1, SHA-256) et base d'identification locale
//! au format DAT No-Intro/Redump (XML simple, sans dépendance externe).
//!
//! Aucune base n'est embarquée : l'utilisateur fournit son fichier DAT local.
//! Les ROMs et les hashs de ROMs commerciales ne doivent pas être commités.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

/// Table CRC32 IEEE 802.3 (polynôme réfléchi 0xEDB88320).
const fn crc32_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

const CRC32_TABLE: [u32; 256] = crc32_table();

/// CRC32 IEEE (initial 0xFFFFFFFF, xor final 0xFFFFFFFF).
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = CRC32_TABLE[((crc ^ u32::from(b)) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// SHA-1 (FIPS 180-4).
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let tmp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

const SHA256_K: [u32; 64] = [
    0x428a_2f98,
    0x7137_4491,
    0xb5c0_fbcf,
    0xe9b5_dba5,
    0x3956_c25b,
    0x59f1_11f1,
    0x923f_82a4,
    0xab1c_5ed5,
    0xd807_aa98,
    0x1283_5b01,
    0x2431_85be,
    0x550c_7dc3,
    0x72be_5d74,
    0x80de_b1fe,
    0x9bdc_06a7,
    0xc19b_f174,
    0xe49b_69c1,
    0xefbe_4786,
    0x0fc1_9dc6,
    0x240c_a1cc,
    0x2de9_2c6f,
    0x4a74_84aa,
    0x5cb0_a9dc,
    0x76f9_88da,
    0x983e_5152,
    0xa831_c66d,
    0xb003_27c8,
    0xbf59_7fc7,
    0xc6e0_0bf3,
    0xd5a7_9147,
    0x06ca_6351,
    0x1429_2967,
    0x27b7_0a85,
    0x2e1b_2138,
    0x4d2c_6dfc,
    0x5338_0d13,
    0x650a_7354,
    0x766a_0abb,
    0x81c2_c92e,
    0x9272_2c85,
    0xa2bf_e8a1,
    0xa81a_664b,
    0xc24b_8b70,
    0xc76c_51a3,
    0xd192_e819,
    0xd699_0624,
    0xf40e_3585,
    0x106a_a070,
    0x19a4_c116,
    0x1e37_6c08,
    0x2748_774c,
    0x34b0_bcb5,
    0x391c_0cb3,
    0x4ed8_aa4a,
    0x5b9c_ca4f,
    0x682e_6ff3,
    0x748f_82ee,
    0x78a5_636f,
    0x84c8_7814,
    0x8cc7_0208,
    0x90be_fffa,
    0xa450_6ceb,
    0xbef9_a3f7,
    0xc671_78f2,
];

/// SHA-256 (FIPS 180-4).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ ((!v[4]) & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v[7] = v[6];
            v[6] = v[5];
            v[5] = v[4];
            v[4] = v[3].wrapping_add(t1);
            v[3] = v[2];
            v[2] = v[1];
            v[1] = v[0];
            v[0] = t1.wrapping_add(t2);
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for (i, v) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
    }
    out
}

fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Détecte et retire un header copier de 512 octets (`.smc`) si présent.
pub fn strip_copier_header(data: &[u8]) -> (&[u8], bool) {
    if data.len() > 512 && data.len() % 0x8000 == 512 {
        (&data[512..], true)
    } else {
        (data, false)
    }
}

/// Identité d'une ROM (sans header copier de préférence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RomIdentity {
    pub size: u64,
    pub crc32: u32,
    pub sha1: [u8; 20],
    pub sha256: [u8; 32],
}

impl RomIdentity {
    pub fn from_bytes(data: &[u8]) -> Self {
        Self {
            size: data.len() as u64,
            crc32: crc32(data),
            sha1: sha1(data),
            sha256: sha256(data),
        }
    }

    /// Identité d'un fichier ROM, header copier retiré s'il y en a un.
    pub fn from_rom_file_bytes(data: &[u8]) -> (Self, bool) {
        let (rom, had_header) = strip_copier_header(data);
        (Self::from_bytes(rom), had_header)
    }

    pub fn crc32_hex(&self) -> String {
        format!("{:08x}", self.crc32)
    }

    pub fn sha1_hex(&self) -> String {
        hex_bytes(&self.sha1)
    }

    pub fn sha256_hex(&self) -> String {
        hex_bytes(&self.sha256)
    }
}

/// Entrée d'une base DAT (jeu + fichier ROM décrit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RomDbEntry {
    pub game: String,
    pub rom_name: String,
    pub size: Option<u64>,
    pub crc32: Option<u32>,
    pub sha1: Option<[u8; 20]>,
    pub sha256: Option<[u8; 32]>,
    pub region: Option<String>,
}

/// Base locale d'identification (No-Intro/Redump XML DAT ou liste TSV simple).
#[derive(Debug, Clone, Default)]
pub struct RomDatabase {
    entries: Vec<RomDbEntry>,
    by_sha256: HashMap<[u8; 32], usize>,
    by_sha1: HashMap<[u8; 20], usize>,
    by_crc: HashMap<(u32, Option<u64>), usize>,
}

impl RomDatabase {
    pub fn new(entries: Vec<RomDbEntry>) -> Self {
        let mut db = Self {
            entries,
            by_sha256: HashMap::new(),
            by_sha1: HashMap::new(),
            by_crc: HashMap::new(),
        };
        for (idx, e) in db.entries.iter().enumerate() {
            if let Some(h) = e.sha256 {
                db.by_sha256.entry(h).or_insert(idx);
            }
            if let Some(h) = e.sha1 {
                db.by_sha1.entry(h).or_insert(idx);
            }
            if let Some(c) = e.crc32 {
                db.by_crc.entry((c, e.size)).or_insert(idx);
                db.by_crc.entry((c, None)).or_insert(idx);
            }
        }
        db
    }

    pub fn entries(&self) -> &[RomDbEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn lookup(&self, id: &RomIdentity) -> Option<&RomDbEntry> {
        if let Some(&idx) = self.by_sha256.get(&id.sha256) {
            return self.entries.get(idx);
        }
        if let Some(&idx) = self.by_sha1.get(&id.sha1) {
            return self.entries.get(idx);
        }
        if let Some(&idx) = self.by_crc.get(&(id.crc32, Some(id.size))) {
            return self.entries.get(idx);
        }
        if let Some(&idx) = self.by_crc.get(&(id.crc32, None)) {
            return self.entries.get(idx);
        }
        None
    }

    /// Charge un DAT XML No-Intro/Redump local (ou un TSV `jeu\tfichier\tsize\tcrc\tsha1\tsha256`).
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("lecture DAT {} : {e}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let trimmed = text.trim_start();
        if trimmed.starts_with("clrmamepro") || trimmed.starts_with('<') {
            Ok(Self::parse_xml_dat(text))
        } else {
            Ok(Self::parse_tsv(text))
        }
    }

    fn parse_tsv(text: &str) -> Self {
        let mut entries = Vec::new();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 3 {
                continue;
            }
            let size = cols.get(2).and_then(|s| s.trim().parse::<u64>().ok());
            let crc32 = cols.get(3).and_then(|s| parse_hex_u32(s));
            let sha1 = cols.get(4).and_then(|s| parse_hex_array::<20>(s));
            let sha256 = cols.get(5).and_then(|s| parse_hex_array::<32>(s));
            entries.push(RomDbEntry {
                game: cols[0].trim().to_string(),
                rom_name: cols[1].trim().to_string(),
                size,
                crc32,
                sha1,
                sha256,
                region: None,
            });
        }
        Self::new(entries)
    }

    fn parse_xml_dat(text: &str) -> Self {
        let mut entries = Vec::new();
        let mut current_game: Option<String> = None;
        let mut i = 0usize;
        while let Some(rel) = text[i..].find('<') {
            let start = i + rel;
            let Some(end_rel) = text[start..].find('>') else {
                break;
            };
            let end = start + end_rel;
            let tag = &text[start + 1..end];
            let tag_trim = tag.trim();
            i = end + 1;
            if let Some(rest) = tag_trim.strip_prefix('/') {
                let rest = rest.trim_start();
                if rest.starts_with("game") || rest.starts_with("machine") {
                    current_game = None;
                }
                continue;
            }
            let (name, attrs_str) = match tag_trim.split_once(char::is_whitespace) {
                Some((n, rest)) => (n, rest),
                None => (tag_trim, ""),
            };
            let attrs = parse_attrs(attrs_str);
            if name == "game" || name == "machine" {
                if let Some(v) = attrs.get("name") {
                    current_game = Some(clean_xml(v));
                }
            } else if name == "rom" {
                let attr = |k: &str| attrs.get(k).map(|s| clean_xml(s));
                let size = attr("size").and_then(|s| s.parse::<u64>().ok());
                let crc32 = attr("crc").and_then(|s| parse_hex_u32(&s));
                let sha1 = attr("sha1").and_then(|s| parse_hex_array::<20>(&s));
                let sha256 = attr("sha256").and_then(|s| parse_hex_array::<32>(&s));
                let rom_name = attr("name").unwrap_or_default();
                if crc32.is_some() || sha1.is_some() || sha256.is_some() {
                    entries.push(RomDbEntry {
                        game: current_game.clone().unwrap_or_else(|| rom_name.clone()),
                        rom_name,
                        size,
                        crc32,
                        sha1,
                        sha256,
                        region: None,
                    });
                }
            }
        }
        Self::new(entries)
    }
}

fn parse_hex_u32(s: &str) -> Option<u32> {
    let t = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    u32::from_str_radix(t, 16).ok()
}

fn parse_hex_array<const N: usize>(s: &str) -> Option<[u8; N]> {
    let t = s.trim();
    if t.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn clean_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

/// Extrait les attributs `clé="valeur"` ou `clé='valeur'` d'une balise.
fn parse_attrs(s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == '/') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let key_start = i;
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '=' {
            i += 1;
        }
        let key: String = chars[key_start..i].iter().collect();
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || (chars[i] != '"' && chars[i] != '\'') {
            continue;
        }
        let quote = chars[i];
        i += 1;
        let val_start = i;
        while i < chars.len() && chars[i] != quote {
            i += 1;
        }
        let val: String = chars[val_start..i].iter().collect();
        i += 1;
        if !key.is_empty() {
            out.insert(key, val);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_known_vectors() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            hex_bytes(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex_bytes(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex_bytes(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex_bytes(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex_bytes(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            hex_bytes(&sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
        // Message multi-blocs (> 64 octets) : 1000 octets de motif.
        let long: Vec<u8> = (0..1000u32).map(|i| (i * 31) as u8).collect();
        assert_eq!(
            hex_bytes(&sha1(&long)),
            "6d8e2f33dbd4328b794d66be4d1abbec1c6f0fbb"
        );
        assert_eq!(
            hex_bytes(&sha256(&long)),
            "945acdf575d6a2430bf4d6163e1d03b4b0b896fcef107c8b24bf7ff07a621fa3"
        );
    }

    #[test]
    fn identity_ignores_copier_header() {
        let mut raw = vec![0x11u8; 0x8000];
        let id = RomIdentity::from_bytes(&raw);
        let mut with_header = vec![0xA5u8; 512];
        with_header.extend_from_slice(&raw);
        let (id2, had) = RomIdentity::from_rom_file_bytes(&with_header);
        assert!(had);
        assert_eq!(id, id2);
        raw[0] = 0x22;
        assert_ne!(id, RomIdentity::from_bytes(&raw));
    }

    #[test]
    fn parses_no_intro_dat_and_lookup() {
        let dat = r#"<?xml version="1.0"?>
<datafile>
  <header><name>Test DAT</name></header>
  <game name="Game &amp; Test (USA)">
    <description>Game &amp; Test (USA)</description>
    <rom name="Game &amp; Test (USA).sfc" size="32768" crc="cbf43926" md5="00000000000000000000000000000000" sha1="a9993e364706816aba3e25717850c26c9cd0d89d"/>
  </game>
  <game name="Autre (Japan)">
    <rom name="Autre (Japan).sfc" size="65536" crc="12345678" sha1="da39a3ee5e6b4b0d3255bfef95601890afd80709" sha256="e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"/>
  </game>
</datafile>"#;
        let db = RomDatabase::parse(dat).expect("DAT valide");
        assert_eq!(db.len(), 2);
        let id = RomIdentity {
            size: 0x8000,
            crc32: 0xCBF4_3926,
            sha1: [0u8; 20],
            sha256: [0u8; 32],
        };
        let e = db.lookup(&id).expect("lookup CRC/size");
        assert_eq!(e.game, "Game & Test (USA)");
        assert_eq!(e.rom_name, "Game & Test (USA).sfc");
        let id2 = RomIdentity {
            size: 1,
            crc32: 0,
            sha1: sha1(b"abc"),
            sha256: [0u8; 32],
        };
        assert_eq!(
            db.lookup(&id2).map(|e| e.game.as_str()),
            Some("Game & Test (USA)")
        );
        let id3 = RomIdentity {
            size: 1,
            crc32: 0,
            sha1: [0u8; 20],
            sha256: sha256(b""),
        };
        assert_eq!(
            db.lookup(&id3).map(|e| e.game.as_str()),
            Some("Autre (Japan)")
        );
    }

    #[test]
    fn parses_tsv_fallback() {
        let tsv = "# jeu\tfichier\ttaille\tcrc\tsha1\tsha256\nGame (U)\tgame.sfc\t32768\tcbf43926\ta9993e364706816aba3e25717850c26c9cd0d89d\t\n";
        let db = RomDatabase::parse(tsv).expect("TSV valide");
        assert_eq!(db.len(), 1);
        let e = db.lookup(&RomIdentity {
            size: 0x8000,
            crc32: 0xCBF4_3926,
            sha1: sha1(b"abc"),
            sha256: [0u8; 32],
        });
        assert_eq!(e.map(|x| x.game.as_str()), Some("Game (U)"));
    }
}
