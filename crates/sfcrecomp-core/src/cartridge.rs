//! Chargement et description d'une cartouche SNES.
//!
//! Jalon M1 : détection du header copier de 512 octets, mapping LoROM/HiROM,
//! métadonnées du header interne (titre, type, tailles, pays, checksum),
//! région NTSC/PAL et taille de SRAM. ExHiROM et la base de cartouches
//! (identification SHA-256/CRC32) viendront en M5–M6.

use std::cmp::Ordering;
use std::fmt;
use std::fs;
use std::path::Path;
use std::sync::Arc;

use crate::necdsp::NecFirmware;

use crate::Region;

/// Taille du header copier ajouté par certains dumps (`.smc`).
pub const COPIER_HEADER_SIZE: usize = 512;
const MIN_ROM_SIZE: usize = 0x8000;

/// Mapping mémoire de la cartouche.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapping {
    LoRom,
    HiRom,
    ExLoRom,
    /// LoROM de plus de 2 Mio à port Satellaview (*Derby Stallion 96*,
    /// *Sound Novel Tsukuru*) : le troisième Mio est en `$80-$9F`.
    LoRomSatellaview,
    ExHiRom,
    /// Super MMC du SA-1, décrit ici avec ses banques de mise sous tension.
    Sa1,
}

impl fmt::Display for Mapping {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Mapping::LoRom => write!(f, "LoROM"),
            Mapping::HiRom => write!(f, "HiROM"),
            Mapping::ExLoRom => write!(f, "ExLoROM"),
            Mapping::LoRomSatellaview => write!(f, "LoROM Satellaview"),
            Mapping::ExHiRom => write!(f, "ExHiROM"),
            Mapping::Sa1 => write!(f, "SA-1"),
        }
    }
}

/// Erreurs de chargement d'une cartouche.
#[derive(Debug)]
pub enum CartridgeError {
    Io(std::io::Error),
    TooSmall(usize),
    UnsupportedSize(usize),
}

impl fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CartridgeError::Io(e) => write!(f, "lecture de la ROM : {e}"),
            CartridgeError::TooSmall(n) => {
                write!(f, "ROM trop petite ({n} octets, minimum {MIN_ROM_SIZE})")
            }
            CartridgeError::UnsupportedSize(n) => {
                write!(f, "taille de ROM non supportée en M1 : {n} octets")
            }
        }
    }
}

impl std::error::Error for CartridgeError {}

impl From<std::io::Error> for CartridgeError {
    fn from(e: std::io::Error) -> Self {
        CartridgeError::Io(e)
    }
}

/// Coprocesseur cartouche détecté.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Coprocessor {
    #[default]
    None,
    /// DSP-1/1A/1B : firmware utilisateur si présent, sinon HLE.
    Dsp1,
    /// DSP-2 (*Dungeon Master*), firmware requis.
    Dsp2,
    /// DSP-3 (*SD Gundam GX*), firmware requis.
    Dsp3,
    /// DSP-4 (*Top Gear 3000*), firmware requis.
    Dsp4,
    /// SA-1 (*Super Mario RPG*, *Kirby Super Star*), voir [`crate::sa1`].
    Sa1,
}

impl Coprocessor {
    /// Détection par en-tête : le header SNES indique la famille DSP via
    /// `rom_type` (`$03..=$05`) sans distinguer DSP-1/2/3/4. On l'accepte
    /// uniquement pour les mappings LoROM/HiROM classiques (`map_mode`
    /// `$20`/`$21`, bit FastROM ignoré). Voir [`Self::refine_by_title`].
    pub fn from_header(rom_type: u8, map_mode: u8) -> Self {
        let map = map_mode & !0x10;
        if matches!(rom_type, 0x03..=0x05) && matches!(map, 0x20 | 0x21) {
            Self::Dsp1
        } else if rom_type >> 4 == 3 && map == 0x23 {
            Self::Sa1
        } else {
            Self::None
        }
    }

    /// Vrai pour les puces NEC, émulées avec un firmware de l'utilisateur.
    pub fn is_nec_dsp(self) -> bool {
        matches!(self, Self::Dsp1 | Self::Dsp2 | Self::Dsp3 | Self::Dsp4)
    }

    /// Distingue DSP-2/3/4 par le titre interne : une seule cartouche (et ses
    /// variantes régionales) utilise chacune de ces puces.
    fn refine_by_title(self, title: &str) -> Self {
        match (self, title.trim()) {
            (Self::Dsp1, "DUNGEON MASTER") => Self::Dsp2,
            (Self::Dsp1, "SD GUNDAM GX") => Self::Dsp3,
            (Self::Dsp1, "TOP GEAR 3000" | "PLANETS CHAMP TG3000") => Self::Dsp4,
            (other, _) => other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "aucun",
            Self::Dsp1 => "DSP-1",
            Self::Dsp2 => "DSP-2",
            Self::Dsp3 => "DSP-3",
            Self::Dsp4 => "DSP-4",
            Self::Sa1 => "SA-1",
        }
    }
}

impl fmt::Display for Coprocessor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Variante de carte DSP-1 exposée par le mapping mémoire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dsp1Board {
    /// LoROM ≤ 1 Mio : banques $20-$3F (miroir $A0-$BF), DR $8000-$BFFF,
    /// SR $C000-$FFFF.
    LoRomSmall,
    /// LoROM 2 Mio : banques $60-$6F (miroir $E0-$EF), DR $0000-$3FFF,
    /// SR $4000-$7FFF.
    LoRomLarge,
    /// HiROM : banques $00-$1F (miroir $80-$9F), DR $6000-$6FFF,
    /// SR $7000-$7FFF.
    HiRom,
}

/// Fenêtre de ports DSP-1 dans une banque (bornes inclusives). Le miroir
/// `$80+` est systématiquement accepté par [`Self::contains`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dsp1PortRange {
    pub bank_start: u8,
    pub bank_end: u8,
    pub addr_start: u16,
    pub addr_end: u16,
}

impl Dsp1PortRange {
    pub fn contains(&self, bank: u8, addr: u16) -> bool {
        let low_bank = bank & 0x7F;
        (self.bank_start..=self.bank_end).contains(&low_bank)
            && (self.addr_start..=self.addr_end).contains(&addr)
    }
}

impl Dsp1Board {
    /// Fenêtre du registre de données (DR), lectures/écritures.
    pub const fn data_window(self) -> Dsp1PortRange {
        match self {
            Self::LoRomSmall => Dsp1PortRange {
                bank_start: 0x20,
                bank_end: 0x3F,
                addr_start: 0x8000,
                addr_end: 0xBFFF,
            },
            Self::LoRomLarge => Dsp1PortRange {
                bank_start: 0x60,
                bank_end: 0x6F,
                addr_start: 0x0000,
                addr_end: 0x3FFF,
            },
            Self::HiRom => Dsp1PortRange {
                bank_start: 0x00,
                bank_end: 0x1F,
                addr_start: 0x6000,
                addr_end: 0x6FFF,
            },
        }
    }

    /// Fenêtre du registre de statut (SR), lecture seule.
    pub const fn status_window(self) -> Dsp1PortRange {
        match self {
            Self::LoRomSmall => Dsp1PortRange {
                bank_start: 0x20,
                bank_end: 0x3F,
                addr_start: 0xC000,
                addr_end: 0xFFFF,
            },
            Self::LoRomLarge => Dsp1PortRange {
                bank_start: 0x60,
                bank_end: 0x6F,
                addr_start: 0x4000,
                addr_end: 0x7FFF,
            },
            Self::HiRom => Dsp1PortRange {
                bank_start: 0x00,
                bank_end: 0x1F,
                addr_start: 0x7000,
                addr_end: 0x7FFF,
            },
        }
    }
}

/// Mapping mémoire exposé pour une cartouche DSP-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dsp1Mapping {
    pub board: Dsp1Board,
    pub data: Dsp1PortRange,
    pub status: Dsp1PortRange,
}

impl Dsp1Mapping {
    pub fn port_at(&self, bank: u8, addr: u16) -> Option<Dsp1Port> {
        if self.data.contains(bank, addr) {
            Some(Dsp1Port::Data)
        } else if self.status.contains(bank, addr) {
            Some(Dsp1Port::Status)
        } else {
            None
        }
    }
}

/// Port DSP-1 adressé par le CPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dsp1Port {
    Data,
    Status,
}

/// Cartouche SNES chargée (ROM sans header copier + métadonnées).
#[derive(Debug, Clone)]
pub struct Cartridge {
    /// Données ROM, header copier retiré.
    pub rom: Vec<u8>,
    /// Vrai si un header copier de 512 octets a été retiré.
    pub had_copier_header: bool,
    pub mapping: Mapping,
    /// Offset du header interne dans `rom` (0x7FC0 ou 0xFFC0).
    pub header_offset: usize,
    pub title: String,
    pub map_mode: u8,
    pub rom_type: u8,
    pub rom_size_code: u8,
    pub sram_size_code: u8,
    pub country: u8,
    pub version: u8,
    pub checksum: u16,
    pub checksum_complement: u16,
    pub checksum_valid: bool,
    pub region: Region,
    /// Coprocesseur détecté par header (ou forcé par API explicite).
    pub coprocessor: Coprocessor,
    /// Firmware du coprocesseur fourni par l'utilisateur (voir
    /// [`crate::firmware`]), à attacher avant la création du `Bus`/`Snes`.
    pub firmware: Option<Arc<NecFirmware>>,
}

impl Cartridge {
    /// Nom de la puce de la cartouche si le cœur ne sait pas encore l'émuler.
    pub fn unsupported_chip(&self) -> Option<&'static str> {
        if self.coprocessor != Coprocessor::None || self.rom_type & 0x0F < 3 {
            return None;
        }
        // Le quartet haut du type de ROM donne la famille de la puce ; `$F`
        // regroupe les puces propres à un éditeur.
        match self.rom_type >> 4 {
            0x1 => Some("SuperFX"),
            0x2 => Some("OBC-1"),
            0x3 => Some("SA-1"),
            0x4 => Some("S-DD1"),
            0x5 => Some("S-RTC"),
            0xF => Some("spéciale"),
            _ => None,
        }
    }

    /// Charge une cartouche depuis un fichier.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, CartridgeError> {
        let data = fs::read(path)?;
        Self::from_bytes(data)
    }

    /// Charge une cartouche depuis des octets bruts (header copier inclus ou non).
    pub fn from_bytes(mut data: Vec<u8>) -> Result<Self, CartridgeError> {
        let had_copier_header = data.len() % 0x8000 == COPIER_HEADER_SIZE;
        if had_copier_header {
            data.drain(..COPIER_HEADER_SIZE);
        }
        if data.len() < MIN_ROM_SIZE {
            return Err(CartridgeError::TooSmall(data.len()));
        }

        let (mapping, header_offset) = detect_mapping(&data);
        let h = &data[header_offset..header_offset + 0x40];

        let title = decode_title(&h[0..21]);
        let map_mode = h[0x15];
        let rom_type = h[0x16];
        let rom_size_code = h[0x17];
        let sram_size_code = h[0x18];
        let country = h[0x19];
        let version = h[0x1B];
        let checksum_complement = u16::from_le_bytes([h[0x1C], h[0x1D]]);
        let checksum = u16::from_le_bytes([h[0x1E], h[0x1F]]);
        let checksum_valid = checksum ^ checksum_complement == 0xFFFF;
        let region = region_from_country(country);
        let mut mapping = mapping;
        let map_mode_slow = map_mode & !0x10;
        match mapping {
            Mapping::HiRom if map_mode_slow == 0x25 => mapping = Mapping::ExHiRom,
            // Certains headers LoROM annoncent $32 sans dépasser 4 Mio (*Popeye*).
            Mapping::LoRom if map_mode_slow == 0x22 && data.len() > 0x40_0000 => {
                mapping = Mapping::ExLoRom
            }
            Mapping::LoRom if data.len() > 0x20_0000 && has_satellaview_slot(&data) => {
                mapping = Mapping::LoRomSatellaview
            }
            _ => {}
        }
        let coprocessor = Coprocessor::from_header(rom_type, map_mode).refine_by_title(&title);
        if coprocessor == Coprocessor::Sa1 {
            mapping = Mapping::Sa1;
        }

        Ok(Self {
            rom: data,
            had_copier_header,
            mapping,
            header_offset,
            title,
            map_mode,
            rom_type,
            rom_size_code,
            sram_size_code,
            country,
            version,
            checksum,
            checksum_complement,
            checksum_valid,
            region,
            coprocessor,
            firmware: None,
        })
    }

    /// Force ou retire explicitement le coprocesseur (utile pour les ROMs
    /// synthétiques ou les révisions DSP-n non distinguables par header).
    /// À appeler avant de créer le `Bus`/`Snes`.
    pub fn set_coprocessor(&mut self, coprocessor: Coprocessor) {
        self.coprocessor = coprocessor;
    }

    /// Variante consommante de [`Self::set_coprocessor`].
    pub fn with_coprocessor(mut self, coprocessor: Coprocessor) -> Self {
        self.set_coprocessor(coprocessor);
        self
    }

    /// Vrai si la cartouche utilise un DSP-1.
    pub fn is_dsp1(&self) -> bool {
        self.coprocessor == Coprocessor::Dsp1
    }

    /// Mapping des ports DSP (DR/SR, commun aux DSP-1/2/3/4), ou `None`.
    ///
    /// La SRAM de bord (2/8/32 Ko selon le header) reste exposée par
    /// [`Self::sram_size`]/[`Self::sram_offset`] ; la DRAM interne du
    /// coprocesseur (256 mots) n'est pas mappée côté CPU.
    pub fn dsp1_mapping(&self) -> Option<Dsp1Mapping> {
        if !self.coprocessor.is_nec_dsp() {
            return None;
        }
        let board = match self.mapping {
            Mapping::HiRom | Mapping::ExHiRom => Dsp1Board::HiRom,
            _ => {
                if self.rom.len() > 0x10_0000 {
                    Dsp1Board::LoRomLarge
                } else {
                    Dsp1Board::LoRomSmall
                }
            }
        };
        Some(Dsp1Mapping {
            board,
            data: board.data_window(),
            status: board.status_window(),
        })
    }

    /// Port DSP-1 adressé par `(bank, addr)`, ou `None` si hors fenêtre.
    pub fn dsp1_port(&self, bank: u8, addr: u16) -> Option<Dsp1Port> {
        self.dsp1_mapping()?.port_at(bank, addr)
    }

    /// Taille de la SRAM en octets (0 si aucune).
    pub fn sram_size(&self) -> usize {
        if self.sram_size_code == 0 {
            0
        } else {
            // Code 1 = 2 Ko, 2 = 4 Ko, 3 = 8 Ko, …
            let shift = self.sram_size_code.min(10) as usize;
            (1usize << shift) * 1024
        }
    }

    /// Vrai si la cartouche est déclarée à batterie (SRAM persistante).
    pub fn has_battery(&self) -> bool {
        // ROM+RAM+pile, puis avec coprocesseur : avec RAM, sans RAM, et les
        // deux variantes des cartes SuperFX et S-RTC.
        matches!(self.rom_type & 0x0F, 0x02 | 0x05 | 0x06 | 0x09 | 0x0A)
    }

    /// Vecteur reset (mode émulation) lu dans le header interne.
    pub fn reset_vector(&self) -> u16 {
        let h = &self.rom[self.header_offset..];
        u16::from_le_bytes([h[0x3C], h[0x3D]])
    }

    /// Offset ROM correspondant à une adresse CPU dans la cartouche, ou `None`
    /// si l'adresse n'est pas mappée sur la ROM.
    pub fn rom_offset(&self, bank: u8, addr: u16) -> Option<usize> {
        let offset = self.unmirrored_rom_offset(bank, addr)?;
        Some(mirror_offset(offset, self.rom.len() as u32))
    }

    /// Comme [`Self::rom_offset`], sans replier les miroirs : l'offset peut
    /// dépasser la taille de la ROM.
    pub fn unmirrored_rom_offset(&self, bank: u8, addr: u16) -> Option<u32> {
        if bank == 0x7E || bank == 0x7F {
            return None;
        }
        match self.mapping {
            Mapping::LoRom => {
                // $00-$3F/$80-$BF : $8000-$FFFF ; $40-$7D/$C0-$FF : banque complète.
                let direct = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
                if direct && addr < 0x8000 {
                    return None;
                }
                Some((((bank & 0x7F) as u32) << 15) | (addr as u32 & 0x7FFF))
            }
            Mapping::HiRom => {
                let direct = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
                if direct && addr < 0x8000 {
                    return None;
                }
                Some((((bank & 0x3F) as u32) << 16) | addr as u32)
            }
            Mapping::LoRomSatellaview => {
                // $C0-$EF est le port d'extension, vide.
                let base = match bank {
                    0x00..=0x1F => 0,
                    0x20..=0x3F | 0xA0..=0xBF => 0x10_0000,
                    0x80..=0x9F => 0x20_0000,
                    _ => return None,
                };
                let offset = (((bank & 0x1F) as u32) << 15) | (addr as u32 & 0x7FFF);
                (addr >= 0x8000).then_some(base + offset)
            }
            Mapping::ExLoRom => {
                if addr < 0x8000 || !(bank <= 0x7D || bank >= 0x80) {
                    return None;
                }
                let base = (((bank & 0x7F) as u32) << 15) | (addr as u32 & 0x7FFF);
                Some(if bank < 0x80 { 0x40_0000 + base } else { base })
            }
            Mapping::ExHiRom => {
                let upper = bank <= 0x3F || (0x80..=0xBF).contains(&bank);
                if upper && addr < 0x8000 {
                    return None;
                }
                let base = (((bank & 0x3F) as u32) << 16) | addr as u32;
                // Banques $40-$7D et $00-$3F:$8000-$FFFF = seconde moitié
                // (à partir de 0x400000) ; $C0-$FF et $80-$BF = première.
                let second = (0x40..=0x7D).contains(&bank) || bank <= 0x3F;
                Some(if second { 0x40_0000 + base } else { base })
            }
            Mapping::Sa1 => {
                if bank >= 0xC0 {
                    return Some((((bank & 0x3F) as u32) << 16) | addr as u32);
                }
                if bank & 0x40 != 0 || addr < 0x8000 {
                    return None;
                }
                let block = ((bank >> 6 & 2) | (bank >> 5 & 1)) as u32;
                Some(block << 20 | ((bank & 0x1F) as u32) << 15 | (addr as u32 & 0x7FFF))
            }
        }
    }

    /// Offset SRAM correspondant à une adresse CPU, ou `None`.
    pub fn sram_offset(&self, bank: u8, addr: u16) -> Option<usize> {
        let size = self.sram_size();
        if size == 0 {
            return None;
        }
        let len = size as u32;
        match self.mapping {
            Mapping::LoRom | Mapping::ExLoRom | Mapping::LoRomSatellaview => {
                let full_bank = self.rom.len() < 2 * 1024 * 1024;
                let addr_ok = addr < 0x8000 || full_bank;
                if ((0x70..=0x7D).contains(&bank) || bank >= 0xF0) && addr_ok {
                    let off = (((bank & 0x0F) as u32) << 15) | (addr as u32 & 0x7FFF);
                    return Some(mirror_offset(off, len));
                }
                None
            }
            Mapping::HiRom => {
                if ((0x20..=0x3F).contains(&bank) || (0xA0..=0xBF).contains(&bank))
                    && (0x6000..0x8000).contains(&addr)
                {
                    let off = (((bank & 0x0F) as u32) << 13) | (addr as u32 & 0x1FFF);
                    return Some(mirror_offset(off, len));
                }
                None
            }
            Mapping::ExHiRom => {
                if ((0x20..=0x3F).contains(&bank) || (0x80..=0xBF).contains(&bank))
                    && (0x6000..0x8000).contains(&addr)
                {
                    let off = (((bank & 0x0F) as u32) << 13) | (addr as u32 & 0x1FFF);
                    return Some(mirror_offset(off, len));
                }
                None
            }
            Mapping::Sa1 => {
                let off = ((bank & 0x03) as u32) << 16 | addr as u32;
                (bank & 0xF0 == 0x40).then(|| mirror_offset(off, len))
            }
        }
    }
}

/// Replie un offset sur une ROM ou une RAM de `len` octets (non nul).
pub(crate) fn mirror_offset(offset: u32, len: u32) -> usize {
    if len.is_power_of_two() {
        (offset & (len - 1)) as usize
    } else {
        (offset % len) as usize
    }
}

fn decode_title(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes {
        if b == 0 {
            break;
        }
        let ch = if (0x20..=0x7E).contains(&b) {
            b as char
        } else {
            ' '
        };
        s.push(ch);
    }
    s.trim().to_string()
}

/// Conversion code pays (header +0x19) vers NTSC/PAL.
pub fn region_from_country(country: u8) -> Region {
    match country {
        2..=7 | 0x0B | 0x0E | 0x0F => Region::Pal,
        _ => Region::Ntsc,
    }
}

fn header_score(rom: &[u8], base: usize, expected: Mapping) -> i32 {
    if base + 0x40 > rom.len() {
        return i32::MIN / 2;
    }
    let h = &rom[base..base + 0x40];
    let mut score = 0;

    let complement = u16::from_le_bytes([h[0x1C], h[0x1D]]);
    let checksum = u16::from_le_bytes([h[0x1E], h[0x1F]]);
    if checksum ^ complement == 0xFFFF {
        score += 8;
        if checksum != 0 && checksum != 0xFFFF {
            score += 2;
        }
    }

    let map_mode = h[0x15] & !0x10; // ignore le bit FastROM
    let is_lo = map_mode == 0x20 || map_mode == 0x22;
    let is_hi = map_mode == 0x21 || map_mode == 0x25;
    if is_lo || is_hi {
        if (is_hi && expected == Mapping::HiRom) || (is_lo && expected == Mapping::LoRom) {
            score += 4;
        } else {
            score -= 2;
        }
    }

    let reset = u16::from_le_bytes([h[0x3C], h[0x3D]]);
    if reset >= 0x8000 {
        score += 2;
    }

    let printable = h[0..21]
        .iter()
        .take_while(|&&b| b != 0)
        .filter(|&&b| (0x20..=0x7E).contains(&b))
        .count();
    score += (printable as i32) / 4;

    if h[0x18] <= 0x0A {
        score += 1;
    }
    if h[0x19] <= 0x10 {
        score += 1;
    }
    score
}

/// Détecte le mapping LoROM/HiROM par score de header (heuristique M1).
/// Cartouche à port Satellaview : code de jeu `Z??J` dans le header étendu.
fn has_satellaview_slot(rom: &[u8]) -> bool {
    rom[0x7FB2] == b'Z' && rom[0x7FB5] == b'J' && rom[0x7FDA] == 0x33
}

fn detect_mapping(rom: &[u8]) -> (Mapping, usize) {
    const LOROM: usize = 0x7FC0;
    const HIROM: usize = 0xFFC0;

    let lo = header_score(rom, LOROM, Mapping::LoRom);
    let hi = if rom.len() >= 0x10000 {
        header_score(rom, HIROM, Mapping::HiRom)
    } else {
        i32::MIN / 2
    };

    // Le code de démarrage départage avant le header : un vecteur de reset
    // sous $8000 ou menant à BRK/COP/WDM/STP/SBC long ne peut pas démarrer, et
    // presque tous les jeux commencent par SEI, CLC, SEC ou un saut. *Batman -
    // Revenge of the Joker* est ainsi une LoROM titrée à l'emplacement HiROM.
    let boot_rank = |header: usize| {
        let vector = rom.get(header + 0x3C..header + 0x3E);
        let Some(reset) = vector.map(|v| usize::from(u16::from_le_bytes([v[0], v[1]]))) else {
            return 0;
        };
        // $00:8000-FFFF : début du fichier en LoROM, offset identique en HiROM.
        let offset = reset.wrapping_sub(if header == LOROM { 0x8000 } else { 0 });
        match rom.get(offset) {
            _ if reset < 0x8000 => 0,
            None | Some(0x00 | 0x02 | 0x42 | 0xDB | 0xFF) => 0,
            Some(0x78 | 0x18 | 0x38 | 0x4C | 0x5C) => 2,
            Some(_) => 1,
        }
    };
    let hirom = match boot_rank(HIROM).cmp(&boot_rank(LOROM)) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => hi > lo,
    };

    if hirom {
        (Mapping::HiRom, HIROM)
    } else {
        (Mapping::LoRom, LOROM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Construit une ROM LoROM synthétique de 64 Ko avec header valide.
    fn make_lorom(extra: &[u8]) -> Vec<u8> {
        let mut rom = vec![0u8; 0x10000];
        let h = &mut rom[0x7FC0..0x8000];
        let title = b"TEST LOROM";
        h[..title.len()].copy_from_slice(title);
        h[0x15] = 0x20; // LoROM / SlowROM
        h[0x16] = 0x02; // ROM + RAM + battery
        h[0x17] = 0x05; // 32 Ko en unités de 1 Ko
        h[0x18] = 0x01; // 2 Ko SRAM
        h[0x19] = 0x01; // USA (NTSC)
        h[0x1B] = 0x00;
        let checksum: u16 = 0x1234;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        // Vecteurs : reset = $A000, NMI natif = $9000.
        h[0x2A..0x2C].copy_from_slice(&0x9000u16.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0xA000u16.to_le_bytes());
        rom.extend_from_slice(extra);
        rom
    }

    /// Construit une ROM HiROM synthétique de 64 Ko.
    fn make_hirom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x10000];
        let h = &mut rom[0xFFC0..0x10000];
        let title = b"TEST HIROM";
        h[..title.len()].copy_from_slice(title);
        h[0x15] = 0x31; // HiROM / FastROM
        h[0x16] = 0x00;
        h[0x17] = 0x05;
        h[0x18] = 0x00;
        h[0x19] = 0x02; // Europe (PAL)
        let checksum: u16 = 0xBEEF;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom
    }

    #[test]
    fn battery_follows_the_chipset_code() {
        // (type de cartouche, pile) : avec et sans coprocesseur.
        for (rom_type, battery) in [
            (0x00, false),
            (0x01, false),
            (0x02, true),
            (0x03, false),
            (0x04, false),
            (0x05, true), // DSP-1 : Super Mario Kart
            (0x06, true),
            (0x1A, true), // SuperFX
            (0x32, true),
            (0x34, false),
            (0x35, true), // SA-1
            (0x55, true), // S-RTC
            (0xF3, false),
        ] {
            let mut rom = make_lorom(&[]);
            rom[0x7FC0 + 0x16] = rom_type;
            let cart = Cartridge::from_bytes(rom).unwrap();
            assert_eq!(cart.has_battery(), battery, "type {rom_type:#04X}");
        }
    }

    #[test]
    fn loads_lorom_header() {
        let cart = Cartridge::from_bytes(make_lorom(&[])).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
        assert_eq!(cart.header_offset, 0x7FC0);
        assert!(!cart.had_copier_header);
        assert_eq!(cart.title, "TEST LOROM");
        assert_eq!(cart.map_mode, 0x20);
        assert_eq!(cart.rom_type, 0x02);
        assert_eq!(cart.sram_size(), 2048);
        assert!(cart.has_battery());
        assert!(cart.checksum_valid);
        assert_eq!(cart.checksum, 0x1234);
        assert_eq!(cart.region, Region::Ntsc);
        assert_eq!(cart.reset_vector(), 0xA000);
    }

    #[test]
    fn unbootable_reset_vector_overrides_header_score() {
        // Header complet à l'emplacement HiROM mais vecteur de reset $1801.
        let mut rom = make_hirom();
        rom[0xFFFC..0xFFFE].copy_from_slice(&0x1801u16.to_le_bytes());
        rom[0x0000] = 0xA9; // LDA #imm
        rom[0x7FFC..0x7FFE].copy_from_slice(&0x8000u16.to_le_bytes());
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
        assert_eq!(cart.reset_vector(), 0x8000);

        // Vecteurs plausibles des deux côtés : la première instruction tranche.
        let mut rom = make_hirom();
        rom[0xFFFC..0xFFFE].copy_from_slice(&0x8011u16.to_le_bytes());
        rom[0x8011] = 0xCC; // CPY abs
        rom[0x7FFC..0x7FFE].copy_from_slice(&0x8000u16.to_le_bytes());
        rom[0x0000] = 0x78; // SEI
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
    }

    #[test]
    fn strips_copier_header() {
        let mut data = vec![0xAAu8; 512];
        data.extend_from_slice(&make_lorom(&[]));
        let cart = Cartridge::from_bytes(data).unwrap();
        assert!(cart.had_copier_header);
        assert_eq!(cart.rom.len(), 0x10000);
        assert_eq!(cart.title, "TEST LOROM");
        assert_eq!(cart.mapping, Mapping::LoRom);
    }

    #[test]
    fn loads_hirom_header_and_pal_region() {
        let cart = Cartridge::from_bytes(make_hirom()).unwrap();
        assert_eq!(cart.mapping, Mapping::HiRom);
        assert_eq!(cart.header_offset, 0xFFC0);
        assert_eq!(cart.title, "TEST HIROM");
        assert_eq!(cart.sram_size(), 0);
        assert!(!cart.has_battery());
        assert!(cart.checksum_valid);
        assert_eq!(cart.region, Region::Pal);
        assert_eq!(cart.reset_vector(), 0x8000);
    }

    #[test]
    fn lorom_rom_mapping_and_mirrors() {
        let cart = Cartridge::from_bytes(make_lorom(&[])).unwrap();
        // Bank $00, $8000 -> offset 0 ; $FFFF -> 0x7FFF.
        assert_eq!(cart.rom_offset(0x00, 0x8000), Some(0));
        assert_eq!(cart.rom_offset(0x00, 0xFFFF), Some(0x7FFF));
        // Bank $01, $8000 -> offset 0x8000.
        assert_eq!(cart.rom_offset(0x01, 0x8000), Some(0x8000));
        // Miroir bank $80.
        assert_eq!(cart.rom_offset(0x80, 0x8000), Some(0));
        // Banque complète $40 : les deux moitiés miroitent le même chunk.
        assert_eq!(cart.rom_offset(0x40, 0x0000), cart.rom_offset(0x40, 0x8000));
        // Bas de banque $00/$40 non mappé pour LoROM hors zone directe.
        assert_eq!(cart.rom_offset(0x00, 0x1234), None);
        assert_eq!(cart.rom_offset(0x7E, 0x8000), None);
        // Miroir de taille : ROM 64 Ko -> offset répété tous les 64 Ko.
        assert_eq!(cart.rom_offset(0x02, 0x8000), Some(0));
    }

    #[test]
    fn exlorom_requires_more_than_4_mib() {
        let mut rom = make_lorom(&[0; 0x17_0000]);
        rom[0x7FD5] = 0x32;
        let cart = Cartridge::from_bytes(rom.clone()).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
        assert_eq!(cart.rom_offset(0x00, 0xFF80), Some(0x7F80));
        rom.resize(0x60_0000, 0);
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.mapping, Mapping::ExLoRom);
    }

    #[test]
    fn satellaview_slot_moves_the_third_mebibyte() {
        let mut rom = make_lorom(&[0; 0x2F_0000]);
        assert_eq!(
            Cartridge::from_bytes(rom.clone()).unwrap().mapping,
            Mapping::LoRom
        );
        rom[0x7FB2..0x7FB6].copy_from_slice(b"ZXXJ");
        rom[0x7FDA] = 0x33;
        let cart = Cartridge::from_bytes(rom.clone()).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRomSatellaview);
        for (bank, offset) in [
            (0x00, Some(0x0_0000)),
            (0x3F, Some(0x1F_8000)),
            (0x80, Some(0x20_0000)),
            (0x9F, Some(0x2F_8000)),
            (0xA0, Some(0x10_0000)),
            (0xC0, None),
        ] {
            assert_eq!(cart.rom_offset(bank, 0x8000), offset, "${bank:02X}");
        }
        assert_eq!(cart.sram_offset(0x70, 0x0000), Some(0));
        // Jusqu'à 2 Mio, le câblage reste celui d'une LoROM.
        rom.truncate(0x20_0000);
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
    }

    #[test]
    fn hirom_rom_mapping_and_mirrors() {
        let cart = Cartridge::from_bytes(make_hirom()).unwrap();
        assert_eq!(cart.rom_offset(0x00, 0x8000), Some(0x8000));
        assert_eq!(cart.rom_offset(0x00, 0xFFFF), Some(0xFFFF));
        assert_eq!(cart.rom_offset(0x01, 0x8000), Some(0x18000 & 0xFFFF));
        // Banque complète $40 : offset = (0x40 & 0x3F) << 16 = 0.
        assert_eq!(cart.rom_offset(0x40, 0x0000), Some(0));
        assert_eq!(cart.rom_offset(0x40, 0xFFFF), Some(0xFFFF));
        assert_eq!(cart.rom_offset(0x00, 0x7FFF), None);
    }

    #[test]
    fn sram_mapping() {
        let cart = Cartridge::from_bytes(make_lorom(&[])).unwrap();
        assert_eq!(cart.sram_offset(0x70, 0x0000), Some(0));
        assert_eq!(cart.sram_offset(0x70, 0x07FF), Some(0x7FF));
        assert_eq!(cart.sram_offset(0x70, 0x0800), Some(0x0)); // miroir 2 Ko
        assert_eq!(cart.sram_offset(0x00, 0x6000), None);
        // ROM 64 Ko (< 2 Mo) : la LoROM miroite aussi $70:$8000-$FFFF.
        assert_eq!(cart.sram_offset(0x70, 0x8000), Some(0));

        // HiROM : SRAM en $20-$3F/$A0-$BF:$6000-$7FFF (modèle Mesen).
        let mut hi_data = make_hirom();
        hi_data[0xFFC0 + 0x18] = 0x01; // 2 Ko de SRAM
        let hi = Cartridge::from_bytes(hi_data).unwrap();
        assert_eq!(hi.sram_offset(0x20, 0x6000), Some(0));
        assert_eq!(hi.sram_offset(0x30, 0x6000), Some(0));
        assert_eq!(hi.sram_offset(0xA0, 0x6000), Some(0));
    }

    #[test]
    fn exhirom_mapping_and_detection() {
        let mut rom = vec![0u8; 0x60_0000];
        let h = &mut rom[0xFFC0..0x10000];
        h[..7].copy_from_slice(b"TEST EX");
        h[0x15] = 0x35; // ExHiROM + FastROM
        h[0x16] = 0x02;
        h[0x17] = 0x0D; // 48 Mbit
        h[0x18] = 0x03; // 8 Ko SRAM
        h[0x19] = 0x01;
        let checksum: u16 = 0x4321;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        let cart = Cartridge::from_bytes(rom).unwrap();
        assert_eq!(cart.mapping, Mapping::ExHiRom);
        assert_eq!(cart.rom_offset(0xC0, 0x0000), Some(0));
        assert_eq!(cart.rom_offset(0x80, 0x8000), Some(0x8000));
        assert_eq!(cart.rom_offset(0x40, 0x0000), Some(0x40_0000));
        assert_eq!(cart.rom_offset(0x00, 0x8000), Some(0x40_8000));
        assert_eq!(cart.rom_offset(0x00, 0x7FFF), None);
        assert_eq!(cart.sram_offset(0x80, 0x6000), Some(0));
        assert_eq!(cart.sram_offset(0x20, 0x6000), Some(0));
    }

    #[test]
    fn rejects_tiny_rom() {
        assert!(matches!(
            Cartridge::from_bytes(vec![0; 1024]),
            Err(CartridgeError::TooSmall(1024))
        ));
    }

    #[test]
    fn chips_without_emulation_are_named() {
        let chip = |rom_type: u8| {
            let mut cart = Cartridge::from_bytes(dsp_lorom(0x80000, rom_type)).unwrap();
            cart.coprocessor = Coprocessor::from_header(rom_type, 0x20);
            cart.unsupported_chip()
        };
        assert_eq!(chip(0x02), None);
        assert_eq!(chip(0x05), None);
        assert_eq!(chip(0x15), Some("SuperFX"));
        assert_eq!(chip(0x43), Some("S-DD1"));
        assert_eq!(chip(0xF5), Some("spéciale"));
    }

    fn dsp_lorom(rom_size: usize, rom_type: u8) -> Vec<u8> {
        let mut rom = vec![0u8; rom_size];
        let h = &mut rom[0x7FC0..0x8000];
        h[..12].copy_from_slice(b"DSP1 SYNTH  ");
        h[0x15] = 0x20; // LoROM slow
        h[0x16] = rom_type;
        h[0x17] = 0x05;
        h[0x18] = 0x00;
        h[0x19] = 0x01;
        let checksum: u16 = 0x2222;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom
    }

    fn dsp_hirom(rom_type: u8) -> Vec<u8> {
        let mut rom = vec![0u8; 0x10000];
        let h = &mut rom[0xFFC0..0x10000];
        h[..12].copy_from_slice(b"DSP1 HIROM  ");
        h[0x15] = 0x21;
        h[0x16] = rom_type;
        h[0x17] = 0x05;
        h[0x18] = 0x00;
        h[0x19] = 0x01;
        let checksum: u16 = 0x3344;
        h[0x1C..0x1E].copy_from_slice(&(!checksum).to_le_bytes());
        h[0x1E..0x20].copy_from_slice(&checksum.to_le_bytes());
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        rom
    }

    #[test]
    fn dsp1_detection_header_matrix_and_explicit_override() {
        assert_eq!(Coprocessor::from_header(0x03, 0x20), Coprocessor::Dsp1);
        assert_eq!(Coprocessor::from_header(0x04, 0x21), Coprocessor::Dsp1);
        assert_eq!(Coprocessor::from_header(0x05, 0x31), Coprocessor::Dsp1); // FastROM
        assert_eq!(Coprocessor::from_header(0x35, 0x23), Coprocessor::Sa1);
        assert_eq!(Coprocessor::from_header(0x32, 0x23), Coprocessor::Sa1);
        assert_eq!(Coprocessor::from_header(0x35, 0x20), Coprocessor::None);
        assert_eq!(Coprocessor::from_header(0x02, 0x20), Coprocessor::None);
        assert_eq!(Coprocessor::from_header(0x06, 0x20), Coprocessor::None);
        assert_eq!(Coprocessor::from_header(0x03, 0x22), Coprocessor::None);
        assert_eq!(Coprocessor::from_header(0x03, 0x25), Coprocessor::None);

        let cart = Cartridge::from_bytes(dsp_lorom(0x10000, 0x03)).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
        assert_eq!(cart.coprocessor, Coprocessor::Dsp1);
        assert_eq!(cart.coprocessor.label(), "DSP-1");
        assert!(cart.is_dsp1());
        assert!(cart.dsp1_mapping().is_some());

        // ROM sans DSP : aucun mapping DSP, API explicite disponible.
        let mut plain = Cartridge::from_bytes(dsp_lorom(0x10000, 0x02)).unwrap();
        assert_eq!(plain.coprocessor, Coprocessor::None);
        assert!(!plain.is_dsp1());
        assert!(plain.dsp1_mapping().is_none());
        assert_eq!(plain.dsp1_port(0x20, 0x8000), None);
        plain.set_coprocessor(Coprocessor::Dsp1);
        assert_eq!(plain.dsp1_port(0x20, 0x8000), Some(Dsp1Port::Data));
        let cleared = plain.with_coprocessor(Coprocessor::None);
        assert_eq!(cleared.dsp1_port(0x20, 0x8000), None);
    }

    #[test]
    fn dsp_revisions_are_detected_by_title() {
        for (title, expected) in [
            ("DUNGEON MASTER", Coprocessor::Dsp2),
            ("SD GUNDAM GX", Coprocessor::Dsp3),
            ("TOP GEAR 3000", Coprocessor::Dsp4),
            ("PLANETS CHAMP TG3000", Coprocessor::Dsp4),
            ("AUTRE TITRE", Coprocessor::Dsp1),
        ] {
            let mut rom = dsp_lorom(0x10000, 0x03);
            rom[0x7FC0..0x7FD5].fill(b' ');
            rom[0x7FC0..0x7FC0 + title.len()].copy_from_slice(title.as_bytes());
            let cart = Cartridge::from_bytes(rom).unwrap();
            assert_eq!(cart.coprocessor, expected, "{title}");
            assert_eq!(cart.dsp1_port(0x20, 0x8000), Some(Dsp1Port::Data));
        }
        // Le titre seul ne suffit pas sans type de ROM DSP.
        assert_eq!(
            Coprocessor::None.refine_by_title("DUNGEON MASTER"),
            Coprocessor::None
        );
    }

    #[test]
    fn dsp1_lorom_small_mapping_and_mirrors() {
        let cart = Cartridge::from_bytes(dsp_lorom(0x10000, 0x03)).unwrap();
        let map = cart.dsp1_mapping().expect("mapping DSP-1");
        assert_eq!(map.board, Dsp1Board::LoRomSmall);
        assert_eq!(
            map.data,
            Dsp1PortRange {
                bank_start: 0x20,
                bank_end: 0x3F,
                addr_start: 0x8000,
                addr_end: 0xBFFF,
            }
        );
        assert_eq!(
            map.status,
            Dsp1PortRange {
                bank_start: 0x20,
                bank_end: 0x3F,
                addr_start: 0xC000,
                addr_end: 0xFFFF,
            }
        );
        for bank in [0x20u8, 0x2F, 0x3F, 0xA0, 0xAF, 0xBF] {
            assert_eq!(cart.dsp1_port(bank, 0x8000), Some(Dsp1Port::Data));
            assert_eq!(cart.dsp1_port(bank, 0xBFFF), Some(Dsp1Port::Data));
            assert_eq!(cart.dsp1_port(bank, 0xC000), Some(Dsp1Port::Status));
            assert_eq!(cart.dsp1_port(bank, 0xFFFF), Some(Dsp1Port::Status));
            assert_eq!(cart.dsp1_port(bank, 0x7FFF), None);
        }
        assert_eq!(cart.dsp1_port(0x1F, 0x8000), None);
        assert_eq!(cart.dsp1_port(0x40, 0x8000), None);
        // Le mapping ROM/SRAM existant reste inchangé.
        assert_eq!(cart.rom_offset(0x00, 0x8000), Some(0));
        assert_eq!(cart.rom_offset(0x01, 0x8000), Some(0x8000));
    }

    #[test]
    fn dsp1_lorom_large_mapping() {
        let cart = Cartridge::from_bytes(dsp_lorom(0x20_0000, 0x05)).unwrap();
        assert_eq!(cart.mapping, Mapping::LoRom);
        assert_eq!(cart.coprocessor, Coprocessor::Dsp1);
        let map = cart.dsp1_mapping().expect("mapping DSP-1");
        assert_eq!(map.board, Dsp1Board::LoRomLarge);
        assert_eq!(map.data.bank_start, 0x60);
        assert_eq!(map.data.bank_end, 0x6F);
        assert_eq!(map.data.addr_start, 0x0000);
        assert_eq!(map.data.addr_end, 0x3FFF);
        assert_eq!(map.status.bank_start, 0x60);
        assert_eq!(map.status.bank_end, 0x6F);
        assert_eq!(map.status.addr_start, 0x4000);
        assert_eq!(map.status.addr_end, 0x7FFF);
        for bank in [0x60u8, 0x6F, 0xE0, 0xEF] {
            assert_eq!(cart.dsp1_port(bank, 0x0000), Some(Dsp1Port::Data));
            assert_eq!(cart.dsp1_port(bank, 0x3FFF), Some(Dsp1Port::Data));
            assert_eq!(cart.dsp1_port(bank, 0x4000), Some(Dsp1Port::Status));
            assert_eq!(cart.dsp1_port(bank, 0x7FFF), Some(Dsp1Port::Status));
            assert_eq!(cart.dsp1_port(bank, 0x8000), None);
        }
        assert_eq!(cart.dsp1_port(0x5F, 0x0000), None);
        assert_eq!(cart.dsp1_port(0x70, 0x0000), None);
    }

    #[test]
    fn dsp1_hirom_mapping_and_mirrors() {
        let cart = Cartridge::from_bytes(dsp_hirom(0x04)).unwrap();
        assert_eq!(cart.mapping, Mapping::HiRom);
        assert_eq!(cart.coprocessor, Coprocessor::Dsp1);
        let map = cart.dsp1_mapping().expect("mapping DSP-1");
        assert_eq!(map.board, Dsp1Board::HiRom);
        assert_eq!(map.data.bank_start, 0x00);
        assert_eq!(map.data.bank_end, 0x1F);
        assert_eq!(map.data.addr_start, 0x6000);
        assert_eq!(map.data.addr_end, 0x6FFF);
        assert_eq!(map.status.addr_start, 0x7000);
        assert_eq!(map.status.addr_end, 0x7FFF);
        for bank in [0x00u8, 0x1F, 0x80, 0x9F] {
            assert_eq!(cart.dsp1_port(bank, 0x6000), Some(Dsp1Port::Data));
            assert_eq!(cart.dsp1_port(bank, 0x6FFF), Some(Dsp1Port::Data));
            assert_eq!(cart.dsp1_port(bank, 0x7000), Some(Dsp1Port::Status));
            assert_eq!(cart.dsp1_port(bank, 0x7FFF), Some(Dsp1Port::Status));
            assert_eq!(cart.dsp1_port(bank, 0x5FFF), None);
            assert_eq!(cart.dsp1_port(bank, 0x8000), None);
        }
        assert_eq!(cart.dsp1_port(0x20, 0x6000), None);
        // HiROM ROM mapping ailleurs reste inchangé.
        assert_eq!(cart.rom_offset(0x00, 0x8000), Some(0x8000));
    }

    #[test]
    fn dsp1_explicit_override_on_exrom_mappings() {
        let mut rom = vec![0u8; 0x60_0000];
        let h = &mut rom[0xFFC0..0x10000];
        h[0x15] = 0x35; // ExHiROM
        h[0x16] = 0x02;
        h[0x17] = 0x0D;
        h[0x19] = 0x01;
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        let cart = Cartridge::from_bytes(rom)
            .unwrap()
            .with_coprocessor(Coprocessor::Dsp1);
        assert_eq!(cart.mapping, Mapping::ExHiRom);
        let map = cart.dsp1_mapping().expect("override explicite DSP-1");
        assert_eq!(map.board, Dsp1Board::HiRom);
        // ExLoRom explicite utilise aussi le profil LoROM (petit/grand selon taille).
        let cart_lo = Cartridge::from_bytes(dsp_lorom(0x10000, 0x02))
            .unwrap()
            .with_coprocessor(Coprocessor::Dsp1);
        assert_eq!(cart_lo.dsp1_mapping().unwrap().board, Dsp1Board::LoRomSmall);
    }
}
