//! S-DSP : génération audio 32 kHz (BRR, enveloppes ADSR/GAIN, interpolation
//! gaussienne, modulation de pitch, bruit, écho/FIR et mixage stéréo).
//!
//! Implémentation indépendante d'après la documentation matérielle
//! (fullsnes / SNESdev Wiki). Le DSP avance d'un échantillon tous les 32
//! cycles SPC700 ; les écritures de registres (via $F2/$F3) sont prises en
//! compte au prochain échantillon.

const GAUSS: [u16; 512] = [
    0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000, 0x000,
    0x000, 0x000, 0x000, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001, 0x001,
    0x001, 0x002, 0x002, 0x002, 0x002, 0x002, 0x002, 0x002, 0x003, 0x003, 0x003, 0x003, 0x003,
    0x004, 0x004, 0x004, 0x004, 0x004, 0x005, 0x005, 0x005, 0x005, 0x006, 0x006, 0x006, 0x006,
    0x007, 0x007, 0x007, 0x008, 0x008, 0x008, 0x009, 0x009, 0x009, 0x00A, 0x00A, 0x00A, 0x00B,
    0x00B, 0x00B, 0x00C, 0x00C, 0x00D, 0x00D, 0x00E, 0x00E, 0x00F, 0x00F, 0x00F, 0x010, 0x010,
    0x011, 0x011, 0x012, 0x013, 0x013, 0x014, 0x014, 0x015, 0x015, 0x016, 0x017, 0x017, 0x018,
    0x018, 0x019, 0x01A, 0x01B, 0x01B, 0x01C, 0x01D, 0x01D, 0x01E, 0x01F, 0x020, 0x020, 0x021,
    0x022, 0x023, 0x024, 0x024, 0x025, 0x026, 0x027, 0x028, 0x029, 0x02A, 0x02B, 0x02C, 0x02D,
    0x02E, 0x02F, 0x030, 0x031, 0x032, 0x033, 0x034, 0x035, 0x036, 0x037, 0x038, 0x03A, 0x03B,
    0x03C, 0x03D, 0x03E, 0x040, 0x041, 0x042, 0x043, 0x045, 0x046, 0x047, 0x049, 0x04A, 0x04C,
    0x04D, 0x04E, 0x050, 0x051, 0x053, 0x054, 0x056, 0x057, 0x059, 0x05A, 0x05C, 0x05E, 0x05F,
    0x061, 0x063, 0x064, 0x066, 0x068, 0x06A, 0x06B, 0x06D, 0x06F, 0x071, 0x073, 0x075, 0x076,
    0x078, 0x07A, 0x07C, 0x07E, 0x080, 0x082, 0x084, 0x086, 0x089, 0x08B, 0x08D, 0x08F, 0x091,
    0x093, 0x096, 0x098, 0x09A, 0x09C, 0x09F, 0x0A1, 0x0A3, 0x0A6, 0x0A8, 0x0AB, 0x0AD, 0x0AF,
    0x0B2, 0x0B4, 0x0B7, 0x0BA, 0x0BC, 0x0BF, 0x0C1, 0x0C4, 0x0C7, 0x0C9, 0x0CC, 0x0CF, 0x0D2,
    0x0D4, 0x0D7, 0x0DA, 0x0DD, 0x0E0, 0x0E3, 0x0E6, 0x0E9, 0x0EC, 0x0EF, 0x0F2, 0x0F5, 0x0F8,
    0x0FB, 0x0FE, 0x101, 0x104, 0x107, 0x10B, 0x10E, 0x111, 0x114, 0x118, 0x11B, 0x11E, 0x122,
    0x125, 0x129, 0x12C, 0x130, 0x133, 0x137, 0x13A, 0x13E, 0x141, 0x145, 0x148, 0x14C, 0x150,
    0x153, 0x157, 0x15B, 0x15F, 0x162, 0x166, 0x16A, 0x16E, 0x172, 0x176, 0x17A, 0x17D, 0x181,
    0x185, 0x189, 0x18D, 0x191, 0x195, 0x19A, 0x19E, 0x1A2, 0x1A6, 0x1AA, 0x1AE, 0x1B2, 0x1B7,
    0x1BB, 0x1BF, 0x1C3, 0x1C8, 0x1CC, 0x1D0, 0x1D5, 0x1D9, 0x1DD, 0x1E2, 0x1E6, 0x1EB, 0x1EF,
    0x1F3, 0x1F8, 0x1FC, 0x201, 0x205, 0x20A, 0x20F, 0x213, 0x218, 0x21C, 0x221, 0x226, 0x22A,
    0x22F, 0x233, 0x238, 0x23D, 0x241, 0x246, 0x24B, 0x250, 0x254, 0x259, 0x25E, 0x263, 0x267,
    0x26C, 0x271, 0x276, 0x27B, 0x280, 0x284, 0x289, 0x28E, 0x293, 0x298, 0x29D, 0x2A2, 0x2A6,
    0x2AB, 0x2B0, 0x2B5, 0x2BA, 0x2BF, 0x2C4, 0x2C9, 0x2CE, 0x2D3, 0x2D8, 0x2DC, 0x2E1, 0x2E6,
    0x2EB, 0x2F0, 0x2F5, 0x2FA, 0x2FF, 0x304, 0x309, 0x30E, 0x313, 0x318, 0x31D, 0x322, 0x326,
    0x32B, 0x330, 0x335, 0x33A, 0x33F, 0x344, 0x349, 0x34E, 0x353, 0x357, 0x35C, 0x361, 0x366,
    0x36B, 0x370, 0x374, 0x379, 0x37E, 0x383, 0x388, 0x38C, 0x391, 0x396, 0x39B, 0x39F, 0x3A4,
    0x3A9, 0x3AD, 0x3B2, 0x3B7, 0x3BB, 0x3C0, 0x3C5, 0x3C9, 0x3CE, 0x3D2, 0x3D7, 0x3DC, 0x3E0,
    0x3E5, 0x3E9, 0x3ED, 0x3F2, 0x3F6, 0x3FB, 0x3FF, 0x403, 0x408, 0x40C, 0x410, 0x415, 0x419,
    0x41D, 0x421, 0x425, 0x42A, 0x42E, 0x432, 0x436, 0x43A, 0x43E, 0x442, 0x446, 0x44A, 0x44E,
    0x452, 0x455, 0x459, 0x45D, 0x461, 0x465, 0x468, 0x46C, 0x470, 0x473, 0x477, 0x47A, 0x47E,
    0x481, 0x485, 0x488, 0x48C, 0x48F, 0x492, 0x496, 0x499, 0x49C, 0x49F, 0x4A2, 0x4A6, 0x4A9,
    0x4AC, 0x4AF, 0x4B2, 0x4B5, 0x4B7, 0x4BA, 0x4BD, 0x4C0, 0x4C3, 0x4C5, 0x4C8, 0x4CB, 0x4CD,
    0x4D0, 0x4D2, 0x4D5, 0x4D7, 0x4D9, 0x4DC, 0x4DE, 0x4E0, 0x4E3, 0x4E5, 0x4E7, 0x4E9, 0x4EB,
    0x4ED, 0x4EF, 0x4F1, 0x4F3, 0x4F5, 0x4F6, 0x4F8, 0x4FA, 0x4FB, 0x4FD, 0x4FF, 0x500, 0x502,
    0x503, 0x504, 0x506, 0x507, 0x508, 0x50A, 0x50B, 0x50C, 0x50D, 0x50E, 0x50F, 0x510, 0x511,
    0x511, 0x512, 0x513, 0x514, 0x514, 0x515, 0x516, 0x516, 0x517, 0x517, 0x517, 0x518, 0x518,
    0x518, 0x518, 0x518, 0x519, 0x519,
];

/// Périodes (en échantillons DSP, 32 kHz) des 32 taux d'enveloppe/bruit.
const ENV_PERIOD: [u32; 32] = [
    0, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40, 32,
    24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
];

fn env_offset(rate: usize) -> u32 {
    match rate % 3 {
        0 => 536,
        1 => 0,
        _ => 1040,
    }
}

fn env_event(counter: u16, rate: usize) -> bool {
    let period = ENV_PERIOD[rate & 0x1F];
    if period == 0 {
        return false;
    }
    (counter as u32 + env_offset(rate)) % period == 0
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum EnvState {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

#[derive(Clone, Copy)]
struct Voice {
    active: bool,
    kon_delay: u8,
    /// Échantillons décodés du bloc BRR courant (16 échantillons 15 bits).
    block_samples: [i16; 16],
    /// 3 derniers échantillons du bloc précédent (pour l'interpolation).
    prev_samples: [i16; 3],
    /// 2 premiers échantillons du bloc suivant (lookahead d'interpolation).
    next_first: [i16; 2],
    /// Adresse du prochain bloc BRR (boucle ou adresse+9).
    next_addr: u16,
    /// Adresse de boucle de l'échantillon (table DIR).
    loop_addr: u16,
    /// Compteur de pitch 16 bits (partie entière dans les bits 15..12,
    /// fraction gaussienne dans les bits 11..4).
    pitch_counter: u16,
    filter_old: i16,
    filter_older: i16,
    env: u16,
    env_state: EnvState,
    /// Dernière sortie de voix (15 bits signés, après enveloppe, avant VOL).
    out_sample: i16,
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            active: false,
            kon_delay: 0,
            block_samples: [0; 16],
            prev_samples: [0; 3],
            next_first: [0; 2],
            next_addr: 0,
            loop_addr: 0,
            pitch_counter: 0,
            filter_old: 0,
            filter_older: 0,
            env: 0,
            env_state: EnvState::Attack,
            out_sample: 0,
        }
    }
}

pub struct Dsp {
    pub regs: [u8; 128],
    pub endx: u8,
    voices: [Voice; 8],
    env_counter: u16,
    noise_level: u16,
    fir_l: [i16; 8],
    fir_r: [i16; 8],
    echo_index: usize,
    echo_size: usize,
    /// Échantillons stéréo entrelacés (L, R) produits par le DSP.
    pub audio: Vec<i16>,
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp {
    pub fn new() -> Self {
        let mut dsp = Self {
            regs: [0; 128],
            endx: 0,
            voices: [Voice::default(); 8],
            env_counter: 0,
            noise_level: 0x4000,
            fir_l: [0; 8],
            fir_r: [0; 8],
            echo_index: 0,
            echo_size: 1,
            audio: Vec::new(),
        };
        dsp.reset();
        dsp
    }

    pub fn reset(&mut self) {
        self.regs.fill(0);
        self.regs[0x6C] = 0xE0; // FLG : reset/mute/echo off/bruit arrêté
        self.endx = 0;
        self.voices = [Voice::default(); 8];
        self.env_counter = 0;
        self.noise_level = 0x4000;
        self.fir_l = [0; 8];
        self.fir_r = [0; 8];
        self.echo_index = 0;
        self.echo_size = 1;
        self.audio.clear();
    }

    pub fn read(&self, addr: u8) -> u8 {
        let a = (addr & 0x7F) as usize;
        let v = a >> 4;
        match a & 0x0F {
            0x8 => ((self.voices[v].env >> 4) & 0x7F) as u8,
            0x9 => ((self.voices[v].out_sample >> 7) as i8) as u8,
            _ if a == 0x7C => self.endx,
            _ => self.regs[a],
        }
    }

    pub fn write(&mut self, addr: u8, val: u8, aram: &mut [u8; 0x10000]) {
        let a = (addr & 0x7F) as usize;
        match a {
            0x4C => {
                self.regs[a] = val;
                for v in 0..8 {
                    if val & (1 << v) != 0 {
                        self.key_on(v, aram);
                    }
                }
            }
            0x5C => {
                self.regs[a] = val;
                for (v, voice) in self.voices.iter_mut().enumerate() {
                    if val & (1 << v) != 0 {
                        voice.env_state = EnvState::Release;
                    }
                }
            }
            0x6C => {
                self.regs[a] = val;
                if val & 0x80 != 0 {
                    for v in &mut self.voices {
                        v.active = false;
                        v.env = 0;
                        v.out_sample = 0;
                        v.env_state = EnvState::Release;
                    }
                    self.endx = 0;
                }
            }
            0x7C => {
                // Toute écriture acquitte tous les drapeaux de fin.
                self.endx = 0;
            }
            _ if a & 0x0F == 0x8 || a & 0x0F == 0x9 => {
                // ENVX / OUTX : écrits ignorés (recalculés à chaque échantillon).
            }
            _ => {
                self.regs[a] = val;
            }
        }
    }

    fn read16(aram: &[u8; 0x10000], addr: u16) -> u16 {
        let a = addr as usize;
        aram[a] as u16 | ((aram[(a + 1) & 0xFFFF] as u16) << 8)
    }

    fn key_on(&mut self, v: usize, aram: &mut [u8; 0x10000]) {
        let dir =
            ((self.regs[0x5D] as u16) << 8).wrapping_add((self.regs[v * 0x10 + 4] as u16) * 4);
        let start = Self::read16(aram, dir);
        let loop_addr = Self::read16(aram, dir.wrapping_add(2));
        let voice = Voice {
            active: true,
            kon_delay: 5,
            loop_addr,
            env_state: EnvState::Attack,
            ..Voice::default()
        };
        self.voices[v] = voice;
        self.load_block(v, start, aram);
    }

    /// Décode les 16 échantillons d'un bloc BRR (filtres 0..3) à partir de
    /// l'historique `old`/`older`; retourne les échantillons et le nouvel
    /// historique du décodeur.
    fn decode_block(
        aram: &[u8; 0x10000],
        addr: u16,
        mut old: i16,
        mut older: i16,
    ) -> ([i16; 16], i16, i16) {
        let header = aram[addr as usize];
        let raw_shift = (header >> 4) as u32;
        let filter = (header >> 2) & 3;
        let mut out = [0i16; 16];
        for (i, slot) in out.iter_mut().enumerate() {
            let byte = aram[addr.wrapping_add(1 + (i / 2) as u16) as usize];
            let nib = if i % 2 == 0 { byte >> 4 } else { byte & 0x0F };
            let mut n = (((nib as i8) << 4) >> 4) as i32;
            let mut shift = raw_shift;
            if shift >= 13 {
                n >>= 3;
                shift = 12;
            }
            let sample = (n << shift) >> 1;
            let old_i = old as i32;
            let older_i = older as i32;
            let new_i = match filter {
                0 => sample,
                1 => sample + old_i + ((-old_i) >> 4),
                2 => sample + 2 * old_i + ((-3 * old_i) >> 5) - older_i + (older_i >> 4),
                _ => sample + 2 * old_i + ((-13 * old_i) >> 6) - older_i + ((3 * older_i) >> 4),
            };
            let mut new_i = new_i.clamp(-0x8000, 0x7FFF);
            // Passage 16 bits -> 15 bits signés (débordement matériel).
            new_i = ((new_i + 0x4000) & 0x7FFF) - 0x4000;
            let new = new_i as i16;
            older = old;
            old = new;
            *slot = new;
        }
        (out, old, older)
    }

    fn load_block(&mut self, v: usize, addr: u16, aram: &mut [u8; 0x10000]) {
        let vo = self.voices[v];
        let (samples, new_old, new_older) =
            Self::decode_block(aram, addr, vo.filter_old, vo.filter_older);
        let header = aram[addr as usize];
        let code = header & 3;
        // Lookahead : 2 premiers échantillons du bloc suivant, avec
        // l'historique du filtre en fin de bloc courant.
        let next_addr = if header & 1 != 0 {
            vo.loop_addr
        } else {
            addr.wrapping_add(9)
        };
        let (next_samples, _, _) = Self::decode_block(aram, next_addr, new_old, new_older);

        let voice = &mut self.voices[v];
        voice.prev_samples = [
            voice.block_samples[13],
            voice.block_samples[14],
            voice.block_samples[15],
        ];
        voice.block_samples = samples;
        voice.next_first = [next_samples[0], next_samples[1]];
        voice.filter_old = new_old;
        voice.filter_older = new_older;
        voice.next_addr = next_addr;

        if header & 1 != 0 {
            self.endx |= 1 << v;
            if code == 1 {
                voice.env_state = EnvState::Release;
                voice.env = 0;
            }
        }
    }

    fn update_envelope(vo: &mut Voice, regs: &[u8; 128], v: usize, counter: u16) {
        let base = v * 0x10;
        let adsr1 = regs[base + 5];
        let adsr2 = regs[base + 6];
        let gain = regs[base + 7];

        if vo.env_state == EnvState::Release {
            vo.env = vo.env.saturating_sub(8);
            return;
        }

        if adsr1 & 0x80 == 0 {
            // Mode GAIN.
            if gain & 0x80 == 0 {
                // Gain direct : volume fixe N*16.
                vo.env = ((gain & 0x7F) as u16) << 4;
            } else {
                let rate = (gain & 0x1F) as usize;
                if env_event(counter, rate) {
                    let mode = (gain >> 5) & 3;
                    let step_exp = |e: u16| -> u16 {
                        let d = (e.saturating_sub(1) >> 8) + 1;
                        e.saturating_sub(d)
                    };
                    match mode {
                        0 => vo.env = vo.env.saturating_sub(32),
                        1 => vo.env = step_exp(vo.env),
                        2 => vo.env = (vo.env + 32).min(0x7FF),
                        _ => {
                            let step = if vo.env < 0x600 { 32 } else { 8 };
                            vo.env = (vo.env + step).min(0x7FF);
                        }
                    }
                }
            }
            return;
        }

        match vo.env_state {
            EnvState::Attack => {
                let attack = (adsr1 & 0x0F) as usize;
                if env_event(counter, attack * 2 + 1) {
                    let step = if attack == 15 { 0x400 } else { 32 };
                    vo.env = (vo.env + step).min(0x7FF);
                    if vo.env >= 0x7E0 {
                        vo.env_state = EnvState::Decay;
                    }
                }
            }
            EnvState::Decay => {
                let decay = ((adsr1 >> 4) & 7) as usize;
                if env_event(counter, decay * 2 + 16) {
                    let d = (vo.env.saturating_sub(1) >> 8) + 1;
                    vo.env = vo.env.saturating_sub(d);
                }
                let sl = (adsr2 >> 5) as u16;
                if vo.env <= (sl + 1) * 0x100 {
                    vo.env_state = EnvState::Sustain;
                }
            }
            EnvState::Sustain => {
                let sr = (adsr2 & 0x1F) as usize;
                if env_event(counter, sr) {
                    let d = (vo.env.saturating_sub(1) >> 8) + 1;
                    vo.env = vo.env.saturating_sub(d);
                }
            }
            EnvState::Release => {}
        }
    }

    /// Génère un échantillon stéréo (32 kHz) et met à jour tout le DSP.
    pub fn sample(&mut self, aram: &mut [u8; 0x10000]) {
        let flg = self.regs[0x6C];
        self.env_counter = if self.env_counter == 0 {
            0x77FF
        } else {
            self.env_counter - 1
        };
        let counter = self.env_counter;

        // Générateur de bruit global (partagé par toutes les voix).
        let noise_rate = (flg & 0x1F) as usize;
        if noise_rate != 0 && env_event(counter, noise_rate) {
            let lvl = self.noise_level;
            let feedback = (lvl & 1) ^ ((lvl >> 1) & 1);
            self.noise_level = ((lvl >> 1) & 0x3FFF) | (feedback << 14);
        }
        let noise_sample = (((self.noise_level as i16) << 1) >> 1) as i32;

        let pmon = self.regs[0x2D];
        let non = self.regs[0x3D];
        let mut prev_out: i16 = 0;

        for v in 0..8 {
            let mut vo = self.voices[v];
            if !vo.active {
                prev_out = 0;
                continue;
            }
            if vo.kon_delay > 0 {
                vo.kon_delay -= 1;
                vo.out_sample = 0;
                self.voices[v] = vo;
                prev_out = 0;
                continue;
            }
            Self::update_envelope(&mut vo, &self.regs, v, counter);

            let base = v * 0x10;
            let pitch = self.regs[base + 2] as u16 | (((self.regs[base + 3] & 0x3F) as u16) << 8);
            let mut step = pitch as u32;
            if v > 0 && pmon & (1 << v) != 0 {
                let factor = (((prev_out as i32) >> 4) + 0x400) as u32;
                step = (step * factor) >> 10;
            }
            let sum = vo.pitch_counter as u32 + step;
            if sum >= 0x1_0000 {
                self.voices[v] = vo;
                self.load_block(v, vo.next_addr, aram);
                vo = self.voices[v];
            }
            vo.pitch_counter = (sum & 0xFFFF) as u16;
            let pc = vo.pitch_counter;
            let pos = ((pc >> 12) & 0xF) as i32;
            let i = ((pc >> 4) & 0xFF) as usize;

            let sample = if non & (1 << v) != 0 {
                noise_sample
            } else {
                let get = |off: i32| -> i32 {
                    match off {
                        -1 => vo.prev_samples[2] as i32,
                        -2 => vo.prev_samples[1] as i32,
                        -3 => vo.prev_samples[0] as i32,
                        0..=15 => vo.block_samples[off as usize] as i32,
                        16 => vo.next_first[0] as i32,
                        17 => vo.next_first[1] as i32,
                        _ => 0,
                    }
                };
                let oldest = get(pos - 1);
                let older = get(pos);
                let old = get(pos + 1);
                let new = get(pos + 2);
                let out = ((GAUSS[0xFF - i] as i32 * oldest) >> 10)
                    + ((GAUSS[0x1FF - i] as i32 * older) >> 10)
                    + ((GAUSS[0x100 + i] as i32 * old) >> 10)
                    + ((GAUSS[i] as i32 * new) >> 10);
                out >> 1
            };

            let scaled = ((sample * vo.env as i32) >> 11) as i16;
            vo.out_sample = scaled;
            self.voices[v] = vo;
            prev_out = scaled;
        }

        // Mixage des voix (somme 16 bits avec débordement à chaque addition).
        let mut normal_l: i16 = 0;
        let mut normal_r: i16 = 0;
        let mut echo_l: i16 = 0;
        let mut echo_r: i16 = 0;
        let eon = self.regs[0x4D];
        for v in 0..8 {
            let s = self.voices[v].out_sample as i32;
            let base = v * 0x10;
            let vl = self.regs[base] as i8 as i32;
            let vr = self.regs[base + 1] as i8 as i32;
            let l = ((s * vl) >> 6) as i16;
            let r = ((s * vr) >> 6) as i16;
            normal_l = normal_l.wrapping_add(l);
            normal_r = normal_r.wrapping_add(r);
            if eon & (1 << v) != 0 {
                echo_l = echo_l.wrapping_add(l);
                echo_r = echo_r.wrapping_add(r);
            }
        }
        let mv_l = (((normal_l as i32) * (self.regs[0x0C] as i8 as i32)) >> 7) as i16;
        let mv_r = (((normal_r as i32) * (self.regs[0x1C] as i8 as i32)) >> 7) as i16;

        // Écho : lecture de l'entrée courante, FIR 8 coefficients, feedback.
        let edl = self.regs[0x7D] & 0x0F;
        if self.echo_index == 0 {
            self.echo_size = if edl == 0 { 1 } else { edl as usize * 512 };
        }
        let echo_base =
            ((self.regs[0x6D] as u16) << 8).wrapping_add((self.echo_index as u16).wrapping_mul(4));
        let echo_in_l = (Self::read16(aram, echo_base) as i16) >> 1;
        let echo_in_r = (Self::read16(aram, echo_base.wrapping_add(2)) as i16) >> 1;
        for k in (1..8).rev() {
            self.fir_l[k] = self.fir_l[k - 1];
            self.fir_r[k] = self.fir_r[k - 1];
        }
        self.fir_l[0] = echo_in_l;
        self.fir_r[0] = echo_in_r;

        let fir_calc = |buf: &[i16; 8], regs: &[u8; 128]| -> i16 {
            let mut sum: i32 = 0;
            for k in 0..8 {
                let coeff = regs[0x0F + k * 0x10] as i8 as i32;
                let term = ((buf[7 - k] as i32) * coeff) >> 6;
                if k < 7 {
                    sum += term;
                } else {
                    sum = (sum + term).clamp(-0x8000, 0x7FFF);
                }
            }
            sum as i16
        };
        let fir_l = fir_calc(&self.fir_l, &self.regs);
        let fir_r = fir_calc(&self.fir_r, &self.regs);

        let evol_l = (((fir_l as i32) * (self.regs[0x2C] as i8 as i32)) >> 7) as i16;
        let evol_r = (((fir_r as i32) * (self.regs[0x3C] as i8 as i32)) >> 7) as i16;
        let efb = self.regs[0x0D] as i8 as i32;
        let fb_l = (((fir_l as i32) * efb) >> 7) as i16;
        let fb_r = (((fir_r as i32) * efb) >> 7) as i16;
        let write_echo_l = echo_l.wrapping_add(fb_l) & !1;
        let write_echo_r = echo_r.wrapping_add(fb_r) & !1;
        if flg & 0x20 == 0 {
            let a = echo_base as usize;
            let wl = write_echo_l as u16;
            let wr = write_echo_r as u16;
            aram[a] = wl as u8;
            aram[(a + 1) & 0xFFFF] = (wl >> 8) as u8;
            aram[(a + 2) & 0xFFFF] = wr as u8;
            aram[(a + 3) & 0xFFFF] = (wr >> 8) as u8;
        }
        self.echo_index += 1;
        if self.echo_index >= self.echo_size {
            self.echo_index = 0;
        }

        let out_l = mv_l.wrapping_add(evol_l);
        let out_r = mv_r.wrapping_add(evol_r);
        let (l, r) = if flg & 0x40 != 0 {
            (0i16, 0i16)
        } else {
            (out_l ^ !0, out_r ^ !0)
        };
        if self.audio.len() >= 65_536 {
            self.audio.drain(..32_768);
        }
        self.audio.push(l);
        self.audio.push(r);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gauss_table_symmetry_and_size() {
        assert_eq!(GAUSS.len(), 512);
        for i in 0..256usize {
            let sum = GAUSS[0xFF - i] as u32
                + GAUSS[0x1FF - i] as u32
                + GAUSS[0x100 + i] as u32
                + GAUSS[i] as u32;
            assert!((0x7FF..=0x801).contains(&sum), "i={i} sum={sum:#x}");
        }
    }

    #[test]
    fn key_on_attack_and_direct_gain_produce_audio() {
        let mut aram = Box::new([0u8; 0x10000]);
        // Table DIR à $0400, source 0 -> bloc BRR à $0500.
        aram[0x0400] = 0x00;
        aram[0x0401] = 0x05;
        aram[0x0402] = 0x00;
        aram[0x0403] = 0x05;
        // Bloc BRR : shift 12, filtre 0, end+loop (code 3), nibbles 0x7.
        aram[0x0500] = (12 << 4) | 0x03;
        for b in &mut aram[0x0501..0x0509] {
            *b = 0x77;
        }
        let mut dsp = Dsp::new();
        dsp.regs[0x6C] = 0x0F; // mute/reset off
        dsp.regs[0x5D] = 0x04; // DIR = $0400
        dsp.regs[0x0C] = 0x40; // MVOLL
        dsp.regs[0x1C] = 0x40; // MVOLR
        dsp.regs[0x00] = 0x40; // VOL L voice 0
        dsp.regs[0x01] = 0x40; // VOL R voice 0
        dsp.regs[0x02] = 0x00;
        dsp.regs[0x03] = 0x10; // pitch = 0x1000 (32 kHz natif)
        dsp.regs[0x04] = 0x00; // SRCN 0
        dsp.regs[0x05] = 0x00; // GAIN mode
        dsp.regs[0x07] = 0x7F; // gain direct max
        dsp.write(0x4C, 0x01, &mut aram); // KON voix 0
        for _ in 0..100 {
            dsp.sample(&mut aram);
        }
        assert!(dsp.voices[0].active);
        assert!(dsp.voices[0].env > 0x700);
        assert_eq!(dsp.read(0x08), (dsp.voices[0].env >> 4) as u8);
        assert!(dsp.audio.iter().any(|&s| s != 0), "audio silence");
        assert_eq!(dsp.audio.len(), 200);
        assert!(dsp.endx & 1 != 0, "ENDX doit être positionné sur end-block");
    }

    #[test]
    fn key_off_releases_to_zero_and_noise_runs() {
        let mut aram = Box::new([0u8; 0x10000]);
        let mut dsp = Dsp::new();
        dsp.regs[0x6C] = 0x1F; // mute off, bruit à 32 kHz
        dsp.regs[0x3D] = 0x01; // NON voix 0
        dsp.regs[0x07] = 0x7F; // gain direct
        dsp.write(0x4C, 0x01, &mut aram);
        for _ in 0..20 {
            dsp.sample(&mut aram);
        }
        assert!(dsp.voices[0].env > 0);
        dsp.write(0x5C, 0x01, &mut aram); // KOFF
        for _ in 0..400 {
            dsp.sample(&mut aram);
        }
        assert_eq!(dsp.voices[0].env, 0);
        assert_ne!(dsp.noise_level, 0x4000);
    }
}
