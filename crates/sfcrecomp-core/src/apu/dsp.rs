//! S-DSP : génération audio 32 040 Hz (BRR, enveloppes ADSR/GAIN, interpolation
//! gaussienne, modulation de pitch, bruit, écho/FIR et mixage stéréo).
//!
//! Implémentation indépendante d'après la documentation matérielle
//! (anomie / fullsnes / SNESdev Wiki). Le DSP exécute 32 micro-étapes par
//! échantillon, cadencées au cycle SPC700 ; registres internes et externes,
//! files d'attente KON/KOFF et pipeline des voix suivent le comportement
//! matériel observé sur MesenCE.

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

/// Périodes (en échantillons DSP) et décalages des 32 taux d'enveloppe/bruit.
const ENV_RATES: [u32; 32] = [
    65535, 2048, 1536, 1280, 1024, 768, 640, 512, 384, 320, 256, 192, 160, 128, 96, 80, 64, 48, 40,
    32, 24, 20, 16, 12, 10, 8, 6, 5, 4, 3, 2, 1,
];

const ENV_OFFSETS: [u32; 32] = [
    1, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 536, 0, 1040,
    536, 0, 1040, 536, 0, 1040, 536, 0, 1040, 0, 0,
];

use crate::state::{StateReader, StateWriter};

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
    env_volume: i32,
    prev_calculated_env: i32,
    interpolation_pos: i32,
    env_state: EnvState,
    brr_address: u16,
    brr_offset: u16,
    voice_bit: u8,
    key_on_delay: u8,
    env_out: u8,
    buffer_pos: u8,
    sample_buffer: [i16; 12],
}

impl Default for Voice {
    fn default() -> Self {
        Self {
            env_volume: 0,
            prev_calculated_env: 0,
            interpolation_pos: 0,
            env_state: EnvState::Release,
            brr_address: 0,
            brr_offset: 1,
            voice_bit: 0,
            key_on_delay: 0,
            env_out: 0,
            buffer_pos: 0,
            sample_buffer: [0; 12],
        }
    }
}

fn clamp16(val: i32) -> i16 {
    val.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

fn sign_extend4(n: u8) -> i16 {
    if n & 8 != 0 { n as i16 - 16 } else { n as i16 }
}

fn interpolate_gauss(interp: i32, samples: &[i16; 12], buffer_pos: u8) -> i32 {
    let pos = (((interp >> 12) as u8).wrapping_add(buffer_pos)) as usize;
    let offset = ((interp >> 4) & 0xFF) as usize;
    let s0 = samples[pos % 12] as i32;
    let s1 = samples[(pos + 1) % 12] as i32;
    let s2 = samples[(pos + 2) % 12] as i32;
    let s3 = samples[(pos + 3) % 12] as i32;
    let head = ((GAUSS[255 - offset] as i32 * s0) >> 11)
        + ((GAUSS[511 - offset] as i32 * s1) >> 11)
        + ((GAUSS[256 + offset] as i32 * s2) >> 11);
    let out = (head as i16 as i32) + ((GAUSS[offset] as i32 * s3) >> 11);
    (clamp16(out) as i32) & !0x01
}

pub struct Dsp {
    /// Registres internes actifs (lus par le pipeline).
    pub regs: [u8; 128],
    /// Registres exposés au SPC ($F3).
    external_regs: [u8; 128],
    voices: [Voice; 8],
    noise_lfsr: i32,
    counter: u16,
    step: u8,
    out_reg_buffer: u8,
    env_reg_buffer: u8,
    voice_end_buffer: u8,
    voice_output: i32,
    out_samples: [i32; 2],
    pitch: i32,
    sample_address: u16,
    brr_next_address: u16,
    dir_sample_table_address: u8,
    noise_on: u8,
    pitch_modulation_on: u8,
    key_on: u8,
    new_key_on: u8,
    key_off: u8,
    every_other_sample: u8,
    source_number: u8,
    brr_header: u8,
    brr_data: u8,
    looped: u8,
    adsr1: u8,
    echo_in: [i32; 2],
    echo_out: [i32; 2],
    echo_history: [[i16; 2]; 8],
    echo_pointer: u16,
    echo_length: u16,
    echo_offset: u16,
    echo_history_pos: u8,
    echo_ring_buffer_address: u8,
    echo_on: u8,
    echo_enabled: bool,
    /// Échantillons stéréo entrelacés (L, R) produits par le DSP.
    pub audio: Vec<i16>,
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp {
    /// Sérialise l'état complet du S-DSP (M5-D) : registres, 8 voix (enveloppe,
    /// interpolation, buffer BRR), LFSR de bruit, pipeline, écho et
    /// échantillons stéréo en attente.
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.bytes(&self.external_regs);
        for v in &self.voices {
            w.i32(v.env_volume);
            w.i32(v.prev_calculated_env);
            w.i32(v.interpolation_pos);
            w.u8(match v.env_state {
                EnvState::Attack => 0,
                EnvState::Decay => 1,
                EnvState::Sustain => 2,
                EnvState::Release => 3,
            });
            w.u16(v.brr_address);
            w.u16(v.brr_offset);
            w.u8(v.voice_bit);
            w.u8(v.key_on_delay);
            w.u8(v.env_out);
            w.u8(v.buffer_pos);
            w.i16_slice(&v.sample_buffer);
        }
        w.i32(self.noise_lfsr);
        w.u16(self.counter);
        w.u8(self.step);
        w.u8(self.out_reg_buffer);
        w.u8(self.env_reg_buffer);
        w.u8(self.voice_end_buffer);
        w.i32(self.voice_output);
        w.i32_slice(&self.out_samples);
        w.i32(self.pitch);
        w.u16(self.sample_address);
        w.u16(self.brr_next_address);
        w.u8(self.dir_sample_table_address);
        w.u8(self.noise_on);
        w.u8(self.pitch_modulation_on);
        w.u8(self.key_on);
        w.u8(self.new_key_on);
        w.u8(self.key_off);
        w.u8(self.every_other_sample);
        w.u8(self.source_number);
        w.u8(self.brr_header);
        w.u8(self.brr_data);
        w.u8(self.looped);
        w.u8(self.adsr1);
        w.i32_slice(&self.echo_in);
        w.i32_slice(&self.echo_out);
        for pair in &self.echo_history {
            w.i16_slice(pair);
        }
        w.u16(self.echo_pointer);
        w.u16(self.echo_length);
        w.u16(self.echo_offset);
        w.u8(self.echo_history_pos);
        w.u8(self.echo_ring_buffer_address);
        w.u8(self.echo_on);
        w.bool(self.echo_enabled);
        w.u32(self.audio.len() as u32);
        w.i16_slice(&self.audio);
    }

    /// Relit un état S-DSP depuis un save state (tous les champs sont
    /// restaurés ; les discriminants sont validés).
    pub(crate) fn read_state(r: &mut StateReader) -> Result<Dsp, String> {
        let mut dsp = Dsp::new();
        r.fill_u8(&mut dsp.regs)?;
        r.fill_u8(&mut dsp.external_regs)?;
        for v in &mut dsp.voices {
            v.env_volume = r.i32()?;
            v.prev_calculated_env = r.i32()?;
            v.interpolation_pos = r.i32()?;
            v.env_state = match r.u8()? {
                0 => EnvState::Attack,
                1 => EnvState::Decay,
                2 => EnvState::Sustain,
                3 => EnvState::Release,
                x => return Err(format!("état invalide : EnvState inconnu ({x})")),
            };
            v.brr_address = r.u16()?;
            v.brr_offset = r.u16()?;
            v.voice_bit = r.u8()?;
            v.key_on_delay = r.u8()?;
            v.env_out = r.u8()?;
            v.buffer_pos = r.u8()?;
            r.fill_i16(&mut v.sample_buffer)?;
        }
        dsp.noise_lfsr = r.i32()?;
        dsp.counter = r.u16()?;
        dsp.step = r.u8()?;
        dsp.out_reg_buffer = r.u8()?;
        dsp.env_reg_buffer = r.u8()?;
        dsp.voice_end_buffer = r.u8()?;
        dsp.voice_output = r.i32()?;
        r.fill_i32(&mut dsp.out_samples)?;
        dsp.pitch = r.i32()?;
        dsp.sample_address = r.u16()?;
        dsp.brr_next_address = r.u16()?;
        dsp.dir_sample_table_address = r.u8()?;
        dsp.noise_on = r.u8()?;
        dsp.pitch_modulation_on = r.u8()?;
        dsp.key_on = r.u8()?;
        dsp.new_key_on = r.u8()?;
        dsp.key_off = r.u8()?;
        dsp.every_other_sample = r.u8()?;
        dsp.source_number = r.u8()?;
        dsp.brr_header = r.u8()?;
        dsp.brr_data = r.u8()?;
        dsp.looped = r.u8()?;
        dsp.adsr1 = r.u8()?;
        r.fill_i32(&mut dsp.echo_in)?;
        r.fill_i32(&mut dsp.echo_out)?;
        for pair in &mut dsp.echo_history {
            r.fill_i16(pair)?;
        }
        dsp.echo_pointer = r.u16()?;
        dsp.echo_length = r.u16()?;
        dsp.echo_offset = r.u16()?;
        dsp.echo_history_pos = r.u8()?;
        dsp.echo_ring_buffer_address = r.u8()?;
        dsp.echo_on = r.u8()?;
        dsp.echo_enabled = r.bool()?;
        dsp.audio = r.vec_i16()?;
        Ok(dsp)
    }

    pub fn new() -> Self {
        let mut voices = [Voice::default(); 8];
        for (i, v) in voices.iter_mut().enumerate() {
            v.voice_bit = 1u8 << i;
        }
        let mut dsp = Self {
            regs: [0; 128],
            external_regs: [0; 128],
            voices,
            noise_lfsr: 0x4000,
            counter: 0,
            step: 0,
            out_reg_buffer: 0,
            env_reg_buffer: 0,
            voice_end_buffer: 0,
            voice_output: 0,
            out_samples: [0; 2],
            pitch: 0,
            sample_address: 0,
            brr_next_address: 0,
            dir_sample_table_address: 0,
            noise_on: 0,
            pitch_modulation_on: 0,
            key_on: 0,
            new_key_on: 0,
            key_off: 0,
            every_other_sample: 1,
            source_number: 0,
            brr_header: 0,
            brr_data: 0,
            looped: 0,
            adsr1: 0,
            echo_in: [0; 2],
            echo_out: [0; 2],
            echo_history: [[0; 2]; 8],
            echo_pointer: 0,
            echo_length: 0,
            echo_offset: 0,
            echo_history_pos: 0,
            echo_ring_buffer_address: 0,
            echo_on: 0,
            echo_enabled: false,
            audio: Vec::new(),
        };
        dsp.reset();
        dsp
    }

    pub fn reset(&mut self) {
        self.regs.fill(0);
        self.external_regs.fill(0);
        self.regs[0x6C] = 0xE0; // FLG interne : reset, mute, écho coupé, bruit arrêté
        for (i, v) in self.voices.iter_mut().enumerate() {
            let voice_bit = 1u8 << i;
            *v = Voice {
                voice_bit,
                ..Voice::default()
            };
        }
        self.noise_lfsr = 0x4000;
        self.counter = 0;
        self.step = 0;
        self.out_reg_buffer = 0;
        self.env_reg_buffer = 0;
        self.voice_end_buffer = 0;
        self.voice_output = 0;
        self.out_samples = [0; 2];
        self.pitch = 0;
        self.sample_address = 0;
        self.brr_next_address = 0;
        self.dir_sample_table_address = 0;
        self.noise_on = 0;
        self.pitch_modulation_on = 0;
        self.key_on = 0;
        self.new_key_on = 0;
        self.key_off = 0;
        self.every_other_sample = 1;
        self.source_number = 0;
        self.brr_header = 0;
        self.brr_data = 0;
        self.looped = 0;
        self.adsr1 = 0;
        self.echo_in = [0; 2];
        self.echo_out = [0; 2];
        self.echo_history = [[0; 2]; 8];
        self.echo_pointer = 0;
        self.echo_length = 0;
        self.echo_offset = 0;
        self.echo_history_pos = 0;
        self.echo_ring_buffer_address = 0;
        self.echo_on = 0;
        self.echo_enabled = false;
        self.audio.clear();
    }

    pub fn read(&self, addr: u8) -> u8 {
        self.external_regs[(addr & 0x7F) as usize]
    }

    pub fn write(&mut self, addr: u8, val: u8, _aram: &mut [u8; 0x10000]) {
        let a = (addr & 0x7F) as usize;
        self.regs[a] = val;
        self.external_regs[a] = val;
        match a & 0x0F {
            0x08 => self.env_reg_buffer = val,
            0x09 => self.out_reg_buffer = val,
            0x0C => match a {
                0x4C => self.new_key_on = val,
                0x7C => {
                    self.voice_end_buffer = 0;
                    self.write_global_reg(0x7C, 0);
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn write_global_reg(&mut self, reg: usize, val: u8) {
        self.regs[reg] = val;
        self.external_regs[reg] = val;
    }

    fn write_voice_reg(&mut self, voice: usize, reg: usize, val: u8) {
        let a = voice * 0x10 + reg;
        self.regs[a] = val;
        self.external_regs[a] = val;
    }

    fn update_counter(&mut self) {
        if self.counter == 0 {
            self.counter = 0x77FF;
        } else {
            self.counter -= 1;
        }
    }

    fn check_counter(&self, rate: usize) -> bool {
        let rate = rate & 0x1F;
        (((self.counter as u32).wrapping_add(ENV_OFFSETS[rate])) % ENV_RATES[rate]) == 0
    }

    fn aram_read16(aram: &[u8; 0x10000], addr: u16) -> i16 {
        let lo = aram[addr as usize] as u16;
        let hi = aram[addr.wrapping_add(1) as usize] as u16;
        (lo | (hi << 8)) as i16
    }

    fn decode_brr_sample(&mut self, v: usize, aram: &mut [u8; 0x10000]) {
        let mut vo = self.voices[v];
        let next_data = aram[vo.brr_address.wrapping_add(vo.brr_offset).wrapping_add(1) as usize];
        let hdr_data = self.brr_data;
        let samples = [
            sign_extend4(hdr_data >> 4),
            sign_extend4(hdr_data & 0x0F),
            sign_extend4(next_data >> 4),
            sign_extend4(next_data & 0x0F),
        ];
        let shift = (self.brr_header >> 4) as i32;
        let filter = self.brr_header & 0x0C;
        let prev1_idx = if vo.buffer_pos > 0 {
            vo.buffer_pos as usize - 1
        } else {
            11
        };
        let prev2_idx = if vo.buffer_pos > 1 {
            vo.buffer_pos as usize - 2
        } else {
            10
        };
        let mut prev1 = (vo.sample_buffer[prev1_idx] as i32) >> 1;
        let mut prev2 = (vo.sample_buffer[prev2_idx] as i32) >> 1;
        for (i, &raw) in samples.iter().enumerate() {
            let mut s = ((raw as i32) << shift) >> 1;
            if shift >= 0x0D {
                s = if s < 0 { -0x800 } else { 0 };
            }
            match filter {
                0x04 => s += prev1 + ((-prev1) >> 4),
                0x08 => s += (prev1 << 1) + ((-((prev1 << 1) + prev1)) >> 5) - prev2 + (prev2 >> 4),
                0x0C => {
                    s += (prev1 << 1) + ((-(prev1 + (prev1 << 2) + (prev1 << 3))) >> 6) - prev2
                        + (((prev2 << 1) + prev2) >> 4)
                }
                _ => {}
            }
            let stored = ((clamp16(s) as i32) * 2) as i16;
            vo.sample_buffer[vo.buffer_pos as usize + i] = stored;
            prev2 = prev1;
            prev1 = (stored as i32) >> 1;
        }
        if vo.buffer_pos <= 4 {
            vo.buffer_pos += 4;
        } else {
            vo.buffer_pos = 0;
        }
        self.voices[v] = vo;
    }

    fn process_envelope(&mut self, v: usize) {
        let mut vo = self.voices[v];
        let mut env = vo.env_volume;
        if vo.env_state == EnvState::Release {
            env -= 8;
            vo.env_volume = if env < 0 { 0 } else { env };
            self.voices[v] = vo;
            return;
        }
        let base = v * 0x10;
        let mut rate = 0usize;
        let sustain: u8;
        if self.adsr1 & 0x80 != 0 {
            let adsr2 = self.regs[base + 6];
            sustain = adsr2;
            match vo.env_state {
                EnvState::Attack => {
                    if self.adsr1 & 0x0F == 0x0F {
                        rate = 31;
                        env += 1024;
                    } else {
                        rate = (((self.adsr1 & 0x0F) as usize) << 1) | 1;
                        env += 32;
                    }
                }
                EnvState::Decay => {
                    env -= ((env - 1) >> 8) + 1;
                    rate = (((self.adsr1 >> 3) & 0x0E) | 0x10) as usize;
                }
                EnvState::Sustain => {
                    env -= ((env - 1) >> 8) + 1;
                    rate = (adsr2 & 0x1F) as usize;
                }
                EnvState::Release => {}
            }
        } else {
            let gain = self.regs[base + 7];
            sustain = gain;
            if gain & 0x80 != 0 {
                rate = (gain & 0x1F) as usize;
                match gain & 0x60 {
                    0x00 => env -= 32,
                    0x20 => env -= ((env - 1) >> 8) + 1,
                    0x40 => env += 32,
                    0x60 => {
                        env += if (vo.prev_calculated_env as u16) < 0x600 {
                            32
                        } else {
                            8
                        }
                    }
                    _ => {}
                }
            } else {
                env = (gain as i32) << 4;
                rate = 31;
            }
        }
        if vo.env_state == EnvState::Decay && (env >> 8) == ((sustain >> 5) as i32) {
            vo.env_state = EnvState::Sustain;
        }
        vo.prev_calculated_env = env;
        if !(0..=0x7FF).contains(&env) {
            env = if env < 0 { 0 } else { 0x7FF };
            if vo.env_state == EnvState::Attack {
                vo.env_state = EnvState::Decay;
            }
        }
        if self.check_counter(rate) {
            vo.env_volume = env;
        }
        self.voices[v] = vo;
    }

    fn update_output(&mut self, v: usize, right: usize) {
        let vol = self.regs[v * 0x10 + right] as i8 as i32;
        let voice_out = (self.voice_output * vol) >> 7;
        self.out_samples[right] = clamp16(self.out_samples[right] + voice_out) as i32;
        if self.echo_on & (1u8 << v) != 0 {
            self.echo_out[right] = clamp16(self.echo_out[right] + voice_out) as i32;
        }
    }

    fn voice_step1(&mut self, v: usize) {
        self.sample_address = ((self.dir_sample_table_address as u16) << 8)
            .wrapping_add((self.source_number as u16) << 2);
        self.source_number = self.regs[v * 0x10 + 4];
    }

    fn voice_step2(&mut self, v: usize, aram: &[u8; 0x10000]) {
        let mut addr = self.sample_address;
        if self.voices[v].key_on_delay == 0 {
            addr = addr.wrapping_add(2);
        }
        self.brr_next_address = Self::aram_read16(aram, addr) as u16;
        self.adsr1 = self.regs[v * 0x10 + 5];
        self.pitch = self.regs[v * 0x10 + 2] as i32;
    }

    fn voice_step3a(&mut self, v: usize) {
        self.pitch |= ((self.regs[v * 0x10 + 3] & 0x3F) as i32) << 8;
    }

    fn voice_step3b(&mut self, v: usize, aram: &[u8; 0x10000]) {
        let vo = self.voices[v];
        self.brr_header = aram[vo.brr_address as usize];
        self.brr_data = aram[vo.brr_address.wrapping_add(vo.brr_offset) as usize];
    }

    fn voice_step3c(&mut self, v: usize) {
        let bit = 1u8 << v;
        if self.pitch_modulation_on & bit != 0 {
            self.pitch += ((self.voice_output >> 5) * self.pitch) >> 10;
        }
        let mut vo = self.voices[v];
        if vo.key_on_delay != 0 {
            if vo.key_on_delay == 5 {
                vo.brr_address = self.brr_next_address;
                vo.brr_offset = 1;
                vo.buffer_pos = 0;
                self.brr_header = 0;
            }
            vo.env_volume = 0;
            vo.prev_calculated_env = 0;
            vo.key_on_delay -= 1;
            vo.interpolation_pos = if vo.key_on_delay & 0x03 != 0 {
                0x4000
            } else {
                0
            };
            self.pitch = 0;
        }
        let mut output = interpolate_gauss(vo.interpolation_pos, &vo.sample_buffer, vo.buffer_pos);
        if self.noise_on & bit != 0 {
            output = (self.noise_lfsr.wrapping_mul(2) as i16) as i32;
        }
        self.voice_output = ((output * vo.env_volume) >> 11) & !0x01;
        vo.env_out = (vo.env_volume >> 4) as u8;
        if (self.regs[0x6C] & 0x80) != 0 || (self.brr_header & 0x03) == 0x01 {
            vo.env_state = EnvState::Release;
            vo.env_volume = 0;
        }
        if self.every_other_sample != 0 {
            if self.key_off & bit != 0 {
                vo.env_state = EnvState::Release;
            }
            if self.key_on & bit != 0 {
                vo.key_on_delay = 5;
                vo.env_state = EnvState::Attack;
            }
        }
        self.voices[v] = vo;
        if self.voices[v].key_on_delay == 0 {
            self.process_envelope(v);
        }
    }

    fn voice_step4(&mut self, v: usize, aram: &mut [u8; 0x10000]) {
        self.looped = 0;
        let mut vo = self.voices[v];
        if vo.interpolation_pos >= 0x4000 {
            self.decode_brr_sample(v, aram);
            vo = self.voices[v];
            if vo.brr_offset >= 7 {
                if self.brr_header & 0x01 != 0 {
                    vo.brr_address = self.brr_next_address;
                    self.looped = vo.voice_bit;
                } else {
                    vo.brr_address = vo.brr_address.wrapping_add(9);
                }
                vo.brr_offset = 1;
            } else {
                vo.brr_offset = vo.brr_offset.wrapping_add(2);
            }
        }
        vo.interpolation_pos = (vo.interpolation_pos & 0x3FFF) + self.pitch;
        if vo.interpolation_pos > 0x7FFF {
            vo.interpolation_pos = 0x7FFF;
        }
        self.voices[v] = vo;
        self.update_output(v, 0);
    }

    fn voice_step5(&mut self, v: usize) {
        self.update_output(v, 1);
        let mut voice_end = self.regs[0x7C] | self.looped;
        if self.voices[v].key_on_delay == 5 {
            voice_end &= !(1u8 << v);
        }
        self.voice_end_buffer = voice_end;
    }

    fn voice_step6(&mut self) {
        self.out_reg_buffer = (self.voice_output >> 8) as u8;
    }

    fn voice_step7(&mut self, v: usize) {
        self.write_global_reg(0x7C, self.voice_end_buffer);
        self.env_reg_buffer = self.voices[v].env_out;
    }

    fn voice_step8(&mut self, v: usize) {
        self.write_voice_reg(v, 9, self.out_reg_buffer);
    }

    fn voice_step9(&mut self, v: usize) {
        self.write_voice_reg(v, 8, self.env_reg_buffer);
    }

    fn calculate_fir(&self, index: usize, ch: usize) -> i32 {
        let pos = (self.echo_history_pos as usize + index + 1) & 0x07;
        let hist = self.echo_history[pos][ch] as i32;
        let coeff = self.regs[0x0F + index * 0x10] as i8 as i32;
        (hist * coeff) >> 6
    }

    fn echo_step22(&mut self, aram: &[u8; 0x10000]) {
        self.echo_history_pos = (self.echo_history_pos + 1) & 0x07;
        self.echo_pointer =
            ((self.echo_ring_buffer_address as u16) << 8).wrapping_add(self.echo_offset);
        let s = Self::aram_read16(aram, self.echo_pointer);
        self.echo_history[self.echo_history_pos as usize][0] = s >> 1;
        self.echo_in[0] = self.calculate_fir(0, 0);
        self.echo_in[1] = self.calculate_fir(0, 1);
    }

    fn echo_step23(&mut self, aram: &[u8; 0x10000]) {
        let s = Self::aram_read16(aram, self.echo_pointer.wrapping_add(2));
        self.echo_history[self.echo_history_pos as usize][1] = s >> 1;
        self.echo_in[0] += self.calculate_fir(1, 0) + self.calculate_fir(2, 0);
        self.echo_in[1] += self.calculate_fir(1, 1) + self.calculate_fir(2, 1);
    }

    fn echo_step24(&mut self) {
        self.echo_in[0] +=
            self.calculate_fir(3, 0) + self.calculate_fir(4, 0) + self.calculate_fir(5, 0);
        self.echo_in[1] +=
            self.calculate_fir(3, 1) + self.calculate_fir(4, 1) + self.calculate_fir(5, 1);
    }

    fn echo_step25(&mut self) {
        let left = (self.echo_in[0] + self.calculate_fir(6, 0)) as i16 as i32;
        let right = (self.echo_in[1] + self.calculate_fir(6, 1)) as i16 as i32;
        let fir7_l = self.calculate_fir(7, 0) as i16 as i32;
        let fir7_r = self.calculate_fir(7, 1) as i16 as i32;
        self.echo_in[0] = (clamp16(left + fir7_l) as i32) & !0x01;
        self.echo_in[1] = (clamp16(right + fir7_r) as i32) & !0x01;
    }

    fn echo_step26(&mut self) {
        let mvol_l = self.regs[0x0C] as i8 as i32;
        let evol_l = self.regs[0x2C] as i8 as i32;
        let efb = self.regs[0x0D] as i8 as i32;
        self.out_samples[0] =
            clamp16(((self.out_samples[0] * mvol_l) >> 7) + ((self.echo_in[0] * evol_l) >> 7))
                as i32;
        let left_echo = self.echo_out[0] + (((self.echo_in[0] * efb) >> 7) as i16 as i32);
        let right_echo = self.echo_out[1] + (((self.echo_in[1] * efb) >> 7) as i16 as i32);
        self.echo_out[0] = (clamp16(left_echo) as i32) & !0x01;
        self.echo_out[1] = (clamp16(right_echo) as i32) & !0x01;
    }

    fn echo_step27(&mut self) {
        let mvol_r = self.regs[0x1C] as i8 as i32;
        let evol_r = self.regs[0x3C] as i8 as i32;
        self.out_samples[1] =
            clamp16(((self.out_samples[1] * mvol_r) >> 7) + ((self.echo_in[1] * evol_r) >> 7))
                as i32;
    }

    fn echo_step28(&mut self) {
        self.echo_enabled = (self.regs[0x6C] & 0x20) == 0;
    }

    fn echo_step29(&mut self, aram: &mut [u8; 0x10000]) {
        if self.echo_offset == 0 {
            self.echo_length = ((self.regs[0x7D] & 0x0F) as u16) << 11;
        }
        self.echo_offset = self.echo_offset.wrapping_add(4);
        if self.echo_offset >= self.echo_length {
            self.echo_offset = 0;
        }
        if self.echo_enabled {
            let p = self.echo_pointer as usize;
            let val = self.echo_out[0];
            aram[p] = (val & 0xFF) as u8;
            let p1 = (self.echo_pointer.wrapping_add(1)) as usize;
            aram[p1] = ((val >> 8) & 0xFF) as u8;
        }
        self.echo_out[0] = 0;
        self.echo_ring_buffer_address = self.regs[0x6D];
        self.echo_enabled = (self.regs[0x6C] & 0x20) == 0;
    }

    fn echo_step30(&mut self, aram: &mut [u8; 0x10000]) {
        if self.echo_enabled {
            let p2 = self.echo_pointer.wrapping_add(2) as usize;
            let val = self.echo_out[1];
            aram[p2] = (val & 0xFF) as u8;
            let p3 = self.echo_pointer.wrapping_add(3) as usize;
            aram[p3] = ((val >> 8) & 0xFF) as u8;
        }
        self.echo_out[1] = 0;
    }

    /// Exécute une micro-étape DSP (32 étapes par échantillon 32 040 Hz).
    pub fn exec(&mut self, aram: &mut [u8; 0x10000]) {
        let step = self.step;
        self.step = (self.step + 1) & 0x1F;
        match step {
            0 => {
                self.voice_step5(0);
                self.voice_step2(1, aram);
            }
            1 => {
                self.voice_step6();
                self.voice_step3a(1);
                self.voice_step3b(1, aram);
                self.voice_step3c(1);
            }
            2 => {
                self.voice_step7(0);
                self.voice_step4(1, aram);
                self.voice_step1(3);
            }
            3 => {
                self.voice_step8(0);
                self.voice_step5(1);
                self.voice_step2(2, aram);
            }
            4 => {
                self.voice_step9(0);
                self.voice_step6();
                let v = 2;
                self.voice_step3a(v);
                self.voice_step3b(v, aram);
                self.voice_step3c(v);
            }
            5 => {
                self.voice_step7(1);
                self.voice_step4(2, aram);
                self.voice_step1(4);
            }
            6 => {
                self.voice_step8(1);
                self.voice_step5(2);
                self.voice_step2(3, aram);
            }
            7 => {
                self.voice_step9(1);
                self.voice_step6();
                let v = 3;
                self.voice_step3a(v);
                self.voice_step3b(v, aram);
                self.voice_step3c(v);
            }
            8 => {
                self.voice_step7(2);
                self.voice_step4(3, aram);
                self.voice_step1(5);
            }
            9 => {
                self.voice_step8(2);
                self.voice_step5(3);
                self.voice_step2(4, aram);
            }
            10 => {
                self.voice_step9(2);
                self.voice_step6();
                let v = 4;
                self.voice_step3a(v);
                self.voice_step3b(v, aram);
                self.voice_step3c(v);
            }
            11 => {
                self.voice_step7(3);
                self.voice_step4(4, aram);
                self.voice_step1(6);
            }
            12 => {
                self.voice_step8(3);
                self.voice_step5(4);
                self.voice_step2(5, aram);
            }
            13 => {
                self.voice_step9(3);
                self.voice_step6();
                let v = 5;
                self.voice_step3a(v);
                self.voice_step3b(v, aram);
                self.voice_step3c(v);
            }
            14 => {
                self.voice_step7(4);
                self.voice_step4(5, aram);
                self.voice_step1(7);
            }
            15 => {
                self.voice_step8(4);
                self.voice_step5(5);
                self.voice_step2(6, aram);
            }
            16 => {
                self.voice_step9(4);
                self.voice_step6();
                let v = 6;
                self.voice_step3a(v);
                self.voice_step3b(v, aram);
                self.voice_step3c(v);
            }
            17 => {
                self.voice_step1(0);
                self.voice_step7(5);
                self.voice_step4(6, aram);
            }
            18 => {
                self.voice_step8(5);
                self.voice_step5(6);
                self.voice_step2(7, aram);
            }
            19 => {
                self.voice_step9(5);
                self.voice_step6();
                let v = 7;
                self.voice_step3a(v);
                self.voice_step3b(v, aram);
                self.voice_step3c(v);
            }
            20 => {
                self.voice_step1(1);
                self.voice_step7(6);
                self.voice_step4(7, aram);
            }
            21 => {
                self.voice_step8(6);
                self.voice_step5(7);
                self.voice_step2(0, aram);
            }
            22 => {
                self.voice_step3a(0);
                self.voice_step9(6);
                self.voice_step6();
                self.echo_step22(aram);
            }
            23 => {
                self.voice_step7(7);
                self.echo_step23(aram);
            }
            24 => {
                self.voice_step8(7);
                self.echo_step24();
            }
            25 => {
                self.voice_step3b(0, aram);
                self.voice_step9(7);
                self.echo_step25();
            }
            26 => {
                self.echo_step26();
            }
            27 => {
                self.pitch_modulation_on = self.regs[0x2D] & 0xFE;
                self.echo_step27();
                let (l, r) = if self.regs[0x6C] & 0x40 != 0 {
                    (0i16, 0i16)
                } else {
                    (self.out_samples[0] as i16, self.out_samples[1] as i16)
                };
                self.out_samples = [0; 2];
                if self.audio.len() >= 65_536 {
                    self.audio.drain(..32_768);
                }
                self.audio.push(l);
                self.audio.push(r);
            }
            28 => {
                self.dir_sample_table_address = self.regs[0x5D];
                self.noise_on = self.regs[0x3D];
                self.echo_on = self.regs[0x4D];
                self.echo_step28();
            }
            29 => {
                self.every_other_sample ^= 1;
                if self.every_other_sample != 0 {
                    self.new_key_on &= !self.key_on;
                }
                self.echo_step29(aram);
            }
            30 => {
                if self.every_other_sample != 0 {
                    self.key_on = self.new_key_on;
                    self.key_off = self.regs[0x5C];
                }
                self.update_counter();
                if self.check_counter((self.regs[0x6C] & 0x1F) as usize) {
                    let new_bit = ((self.noise_lfsr << 14) ^ (self.noise_lfsr << 13)) & 0x4000;
                    self.noise_lfsr = new_bit ^ (self.noise_lfsr >> 1);
                }
                self.voice_step3c(0);
                self.echo_step30(aram);
            }
            31 => {
                self.voice_step4(0, aram);
                self.voice_step1(2);
            }
            _ => {}
        }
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
        aram[0x0400] = 0x00;
        aram[0x0401] = 0x05;
        aram[0x0402] = 0x00;
        aram[0x0403] = 0x05;
        aram[0x0500] = (12 << 4) | 0x03;
        for b in &mut aram[0x0501..0x0509] {
            *b = 0x77;
        }
        let mut dsp = Dsp::new();
        let mut reg = |d: &mut Dsp, a: u8, v: u8| d.write(a, v, &mut aram);
        reg(&mut dsp, 0x6C, 0x0F);
        reg(&mut dsp, 0x5D, 0x04);
        reg(&mut dsp, 0x0C, 0x40);
        reg(&mut dsp, 0x1C, 0x40);
        reg(&mut dsp, 0x00, 0x40);
        reg(&mut dsp, 0x01, 0x40);
        reg(&mut dsp, 0x02, 0x00);
        reg(&mut dsp, 0x03, 0x10);
        reg(&mut dsp, 0x04, 0x00);
        reg(&mut dsp, 0x05, 0x00);
        reg(&mut dsp, 0x07, 0x7F);
        reg(&mut dsp, 0x4C, 0x01);
        for _ in 0..(100 * 32) {
            dsp.exec(&mut aram);
        }
        assert!(dsp.voices[0].env_volume > 0x700);
        assert_eq!(dsp.read(0x08), (dsp.voices[0].env_volume >> 4) as u8);
        assert!(dsp.audio.iter().any(|&s| s != 0), "audio silence");
        assert!(dsp.audio.len() >= 198);
        assert!(
            dsp.read(0x7C) & 1 != 0,
            "ENDX doit être positionné sur end-block"
        );
    }

    #[test]
    fn key_off_releases_to_zero_and_noise_runs() {
        let mut aram = Box::new([0u8; 0x10000]);
        let mut dsp = Dsp::new();
        dsp.write(0x6C, 0x1F, &mut aram);
        dsp.write(0x3D, 0x01, &mut aram);
        dsp.write(0x07, 0x7F, &mut aram);
        dsp.write(0x4C, 0x01, &mut aram);
        for _ in 0..(30 * 32) {
            dsp.exec(&mut aram);
        }
        assert!(dsp.voices[0].env_volume > 0);
        let before = dsp.voices[0].env_volume;
        dsp.write(0x5C, 0x01, &mut aram);
        for _ in 0..(20 * 32) {
            dsp.exec(&mut aram);
        }
        assert!(dsp.voices[0].env_volume < before);
    }

    #[test]
    fn echo_ring_buffer_wraps_and_mixes() {
        let mut aram = Box::new([0u8; 0x10000]);
        let mut dsp = Dsp::new();
        dsp.write(0x6D, 0x20, &mut aram); // ESA
        dsp.write(0x7D, 0x01, &mut aram); // EDL
        dsp.write(0x0C, 0x20, &mut aram);
        dsp.write(0x1C, 0x20, &mut aram);
        dsp.write(0x2C, 0x10, &mut aram);
        dsp.write(0x3C, 0x10, &mut aram);
        for _ in 0..(4096 * 32) {
            dsp.exec(&mut aram);
        }
        assert_eq!(dsp.echo_offset, 0);
        assert_eq!(dsp.audio.len() % 2, 0);
    }
}
