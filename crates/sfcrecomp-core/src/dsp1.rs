//! DSP-1 sans firmware : émulation de haut niveau (HLE) du DSP-1B.
//!
//! Les 32 commandes sont réécrites d'après la documentation publique et le
//! comportement observé de la puce, sans reprendre son programme ni ses tables :
//! celles-ci sont calculées à la compilation à partir de leur définition
//! mathématique. Chaque étape garde la précision de la puce (mots de 16 bits,
//! produits tronqués), car les jeux dépendent de ses arrondis.
//!
//! Avec un firmware fourni par l'utilisateur, [`crate::necdsp`] prend le relais.
//! Voir `docs/DSP1.md`.

use crate::state::{StateReader, StateWriter};

const MAX_INPUTS: usize = 7;
const MAX_OUTPUTS: usize = 4;
/// Mot présenté au repos ; un octet `$80` lu ou écrit ne lance aucune commande.
const IDLE_WORD: u16 = 0x0080;
/// Mots renvoyés par la lecture de la table interne (`$1F`).
const DUMP_WORDS: u16 = 1024;

// Statut : requête de l'hôte, second octet d'un mot, transfert sur 8 bits.
const STATUS_READY: u8 = 0x80;
const STATUS_HIGH_BYTE: u8 = 0x10;
const STATUS_BYTE_MODE: u8 = 0x04;

/// Forme canonique d'un opcode, ou `None` s'il est sans effet. Les bits 4-5
/// sélectionnent des alias, sauf pour les matrices A, B et C.
fn canonical(opcode: u8) -> Option<u8> {
    Some(match opcode {
        0x00 | 0x20 | 0x08 | 0x18 | 0x28 | 0x38 => opcode,
        0x10 | 0x30 => 0x10,
        0x04 | 0x24 => 0x04,
        0x0C | 0x2C => 0x0C,
        0x1C | 0x3C => 0x1C,
        0x14 | 0x34 => 0x14,
        0x02 | 0x12 | 0x22 | 0x32 => 0x02,
        0x0A | 0x1A | 0x2A | 0x3A => 0x0A,
        0x06 | 0x16 | 0x26 | 0x36 => 0x06,
        0x0E | 0x1E | 0x2E | 0x3E => 0x0E,
        0x01 | 0x05 | 0x31 | 0x35 => 0x01,
        0x11 | 0x15 => 0x11,
        0x21 | 0x25 => 0x21,
        0x0D | 0x09 | 0x3D | 0x39 => 0x0D,
        0x1D | 0x19 => 0x1D,
        0x2D | 0x29 => 0x2D,
        0x03 | 0x33 => 0x03,
        0x13 | 0x23 | 0x1B | 0x2B => opcode,
        0x0B | 0x3B => 0x0B,
        0x0F | 0x07 => 0x0F,
        0x2F | 0x27 => 0x2F,
        0x1F | 0x17 | 0x37 | 0x3F => 0x1F,
        _ => return None,
    })
}

/// Nombre de mots lus puis renvoyés par une commande canonique.
fn lengths(command: u8) -> (usize, u16) {
    match command {
        0x00 | 0x20 => (2, 1),
        0x10 | 0x04 => (2, 2),
        0x08 => (3, 2),
        0x18 | 0x38 => (4, 1),
        0x28 => (3, 1),
        0x0C => (3, 2),
        0x1C | 0x14 => (6, 3),
        0x02 => (7, 4),
        0x0A => (1, 4),
        0x06 => (3, 3),
        0x0E => (2, 2),
        0x01 | 0x11 | 0x21 => (4, 0),
        0x0D | 0x1D | 0x2D | 0x03 | 0x13 | 0x23 => (3, 3),
        0x0B | 0x1B | 0x2B => (3, 1),
        0x0F | 0x2F => (1, 1),
        _ => (1, DUMP_WORDS),
    }
}

/// Étape du dialogue avec la console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dsp1Phase {
    /// Attend un opcode (transfert de 8 bits).
    Idle,
    /// Reçoit les mots d'entrée.
    Input,
    /// Présente les mots de sortie.
    Output,
}

/// État complet de la puce émulée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dsp1 {
    phase: Dsp1Phase,
    command: u8,
    /// Registre de données partagé par les lectures et les écritures.
    data: u16,
    high_byte: bool,
    inputs: [i16; MAX_INPUTS],
    outputs: [i16; MAX_OUTPUTS],
    /// Mots déjà échangés dans la phase courante.
    position: u16,
    /// Matrices d'orientation A, B et C.
    matrices: [Matrix; 3],
    view: View,
}

impl Default for Dsp1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp1 {
    pub fn new() -> Self {
        Self {
            phase: Dsp1Phase::Idle,
            command: 0,
            data: IDLE_WORD,
            high_byte: false,
            inputs: [0; MAX_INPUTS],
            outputs: [0; MAX_OUTPUTS],
            position: 0,
            matrices: [[[0; 3]; 3]; 3],
            view: View::default(),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn phase(&self) -> Dsp1Phase {
        self.phase
    }

    /// Statut lu par la console. Les calculs étant instantanés, la puce est
    /// toujours prête.
    pub fn read_status(&self) -> u8 {
        STATUS_READY
            | match self.phase {
                Dsp1Phase::Idle => STATUS_BYTE_MODE,
                _ if self.high_byte => STATUS_HIGH_BYTE,
                _ => 0,
            }
    }

    pub fn read_data(&mut self) -> u8 {
        if self.phase == Dsp1Phase::Idle {
            return self.data as u8;
        }
        let value = self.data.to_le_bytes()[self.high_byte as usize];
        self.advance();
        value
    }

    pub fn write_data(&mut self, value: u8) {
        if self.phase == Dsp1Phase::Idle {
            self.data = (self.data & 0xFF00) | value as u16;
            if let Some(command) = canonical(value) {
                self.command = command;
                self.phase = Dsp1Phase::Input;
                self.position = 0;
            }
            return;
        }
        let mut bytes = self.data.to_le_bytes();
        bytes[self.high_byte as usize] = value;
        self.data = u16::from_le_bytes(bytes);
        self.advance();
    }

    /// Passe à l'octet suivant. La puce ne distingue pas lecture et écriture :
    /// les deux font avancer le transfert dans chaque phase.
    fn advance(&mut self) {
        self.high_byte = !self.high_byte;
        if self.high_byte {
            return;
        }
        let (input_len, output_len) = lengths(self.command);
        let index = self.position;
        self.position += 1;
        if self.phase == Dsp1Phase::Input {
            self.inputs[index as usize] = self.data as i16;
            if self.position as usize == input_len {
                self.execute();
                self.position = 0;
                self.phase = Dsp1Phase::Output;
            }
        } else if self.command == 0x0A
            && self.position == output_len
            && self.data == self.outputs[3] as u16
        {
            // Raster : les lignes s'enchaînent jusqu'à ce que l'hôte remplace le
            // dernier mot d'une ligne par une autre valeur.
            self.inputs[0] = self.inputs[0].wrapping_add(1);
            self.execute();
            self.position = 0;
        }
        if self.phase == Dsp1Phase::Output {
            if self.position == output_len {
                self.phase = Dsp1Phase::Idle;
                self.data = IDLE_WORD;
            } else {
                // La table interne n'est pas fournie : elle se lit comme nulle.
                self.data = match self.command {
                    0x1F => 0,
                    _ => self.outputs[self.position as usize] as u16,
                };
            }
        }
    }

    /// Exécute la commande courante sur les entrées reçues.
    fn execute(&mut self) {
        let [a, b, c, d, e, f, _] = self.inputs;
        let bank = (self.command >> 4) as usize & 3;
        let out: &[i16] = match self.command {
            0x00 => &[mul(a, b)],
            // Variante arrondie : le bit de poids faible est toujours à 1.
            0x20 => &[mul(a, b) | 1],
            0x10 => {
                let r = inverse(a, b);
                &[r.mantissa, r.exponent]
            }
            0x04 => &[mul(sin(a), b), mul(cos(a), b)],
            0x08 => {
                let r = square_sum([a, b, c]).wrapping_mul(2);
                &[r as i16, (r >> 16) as i16]
            }
            0x18 | 0x38 => {
                let r = square_sum([a, b, c]).wrapping_sub(d as i32 * d as i32);
                &[((r >> 15) as i16).wrapping_add((self.command == 0x38) as i16)]
            }
            0x28 => &[distance([a, b, c])],
            0x0C => &rotate(a, b, c),
            0x1C => {
                let [x, y] = rotate(a, d, e);
                let [z, x] = rotate(b, f, x);
                let [y, z] = rotate(c, y, z);
                &[x, y, z]
            }
            0x14 => &gyrate([a, b, c], [d, e, f]),
            0x02 => &self.view.set(self.inputs),
            0x0A => &self.view.raster(a),
            0x06 => &self.view.project([a, b, c]),
            0x0E => &self.view.target(a, b),
            0x01 | 0x11 | 0x21 => {
                self.matrices[bank] = attitude(a, [b, c, d]);
                &[]
            }
            // Repère global vers objet, puis objet vers global.
            0x0D | 0x1D | 0x2D => {
                let m = &self.matrices[bank];
                &[0, 1, 2].map(|i| dot(m[i], [a, b, c]))
            }
            0x03 | 0x13 | 0x23 => {
                let m = &self.matrices[bank];
                &[0, 1, 2].map(|i| dot([m[0][i], m[1][i], m[2][i]], [a, b, c]))
            }
            0x0B | 0x1B | 0x2B => &[scalar(self.matrices[bank][0], [a, b, c])],
            0x0F => &[0],
            // Révision de la puce : DSP-1B.
            0x2F => &[0x0101],
            _ => &[],
        };
        self.outputs[..out.len()].copy_from_slice(out);
    }

    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.u8(match self.phase {
            Dsp1Phase::Idle => 0,
            Dsp1Phase::Input => 1,
            Dsp1Phase::Output => 2,
        });
        w.u8(self.command);
        w.u16(self.data);
        w.u8(self.high_byte as u8);
        w.u16(self.position);
        let words = self.inputs.iter().chain(&self.outputs);
        for &word in words.chain(self.matrices.iter().flatten().flatten()) {
            w.u16(word as u16);
        }
        for word in self.view.words() {
            w.u16(word as u16);
        }
    }

    pub(crate) fn read_state(r: &mut StateReader) -> Result<Self, String> {
        let mut dsp = Self::new();
        dsp.phase = match r.u8()? {
            0 => Dsp1Phase::Idle,
            1 => Dsp1Phase::Input,
            2 => Dsp1Phase::Output,
            other => return Err(format!("état DSP-1 invalide : phase {other}")),
        };
        dsp.command = r.u8()?;
        dsp.data = r.u16()?;
        dsp.high_byte = r.bool()?;
        dsp.position = r.u16()?;
        let (input_len, output_len) = lengths(dsp.command);
        let in_bounds = match dsp.phase {
            Dsp1Phase::Idle => !dsp.high_byte,
            Dsp1Phase::Input => (dsp.position as usize) < input_len,
            Dsp1Phase::Output => dsp.position < output_len,
        };
        if canonical(dsp.command) != Some(dsp.command) || !in_bounds {
            return Err("état DSP-1 invalide : transaction incohérente".to_string());
        }
        let words = dsp.inputs.iter_mut().chain(&mut dsp.outputs);
        for word in words.chain(dsp.matrices.iter_mut().flatten().flatten()) {
            *word = r.i16()?;
        }
        let mut words = [0; VIEW_WORDS];
        for word in &mut words {
            *word = r.i16()?;
        }
        dsp.view = View::from_words(words);
        Ok(dsp)
    }
}

// ------------------------------------------------------------------ tables

/// Sinus sur 256 pas par tour, au format 1.15 tronqué et saturé.
const SINE: [i16; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        // Série de Taylor sur [-π, π[, évaluée à la compilation.
        let x = (if i < 128 { i as f64 } else { i as f64 - 256.0 }) * core::f64::consts::PI / 128.0;
        let (mut term, mut sum, mut n) = (x, x, 1.0);
        while n < 40.0 {
            term *= -x * x / ((n + 1.0) * (n + 2.0));
            sum += term;
            n += 2.0;
        }
        // La marge absorbe l'erreur de la série sur les valeurs exactes (0, ±1).
        table[i] = ((sum * 32768.0) + if sum < 0.0 { -1e-6 } else { 1e-6 }) as i16;
        i += 1;
    }
    table
};

/// Racine carrée de `i / 64`, au format 1.15 saturé. L'arrondi, mesuré sur la
/// puce, penche vers le bas à mesure que `i` augmente.
const SQUARE_ROOT: [i16; 65] = {
    let mut table = [0; 65];
    let mut i = 1;
    while i < 65 {
        let x = i as f64 / 64.0;
        let (mut root, mut n) = (1.0, 0);
        while n < 30 {
            root = (root + x / root) / 2.0;
            n += 1;
        }
        table[i] = (root * 32768.0 - 0.478 - 0.0075 * i as f64) as i16;
        i += 1;
    }
    table
};

const fn round_q15(x: f64) -> i16 {
    let scaled = x * 32768.0;
    // La conversion sature : 1,0 devient $7FFF.
    (if scaled < 0.0 {
        scaled - 0.5
    } else {
        scaled + 0.5
    }) as i16
}

// -------------------------------------------------- arithmétique de la puce

/// Produit 1.15 tronqué vers le bas.
fn mul(a: i16, b: i16) -> i16 {
    ((a as i32 * b as i32) >> 15) as i16
}

/// Angle fin en radians 1.15 : `π * n / 32768` pour les 8 bits bas. La puce
/// approche π par 355/113, ce qui compte pour `n` = 113 et 226.
fn fine_angle(angle: i16) -> i16 {
    ((angle as i32 & 0xFF) * 355 / 113) as i16
}

/// Sinus d'un angle (65536 = un tour) : table et développement au premier ordre.
fn sin(angle: i16) -> i16 {
    if angle < 0 {
        return match angle {
            i16::MIN => 0,
            _ => -sin(-angle),
        };
    }
    let index = (angle >> 8) as usize;
    SINE[index].saturating_add(mul(fine_angle(angle), SINE[index + 64]))
}

fn cos(angle: i16) -> i16 {
    if angle == i16::MIN {
        return i16::MIN;
    }
    let angle = angle.abs();
    let index = (angle >> 8) as usize;
    let value = SINE[index + 64] as i32 - mul(fine_angle(angle), SINE[index]) as i32;
    // Débordement : la puce sature à -32767, et non à -32768.
    if value < -32768 { -32767 } else { value as i16 }
}

/// Nombre flottant de la puce : `mantissa / 32768 * 2^exponent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Float {
    mantissa: i16,
    exponent: i16,
}

impl Float {
    fn new(mantissa: i16, exponent: i16) -> Self {
        Self { mantissa, exponent }
    }

    /// Décale la mantisse jusqu'à occuper les 15 bits de poids fort.
    fn normalized(self) -> Self {
        let shift = redundant_sign_bits(self.mantissa);
        Self::new(
            ((self.mantissa as i32) << shift) as i16,
            self.exponent.wrapping_sub(shift),
        )
    }

    /// Mantisse 1.15 et décalage d'un produit de 30 bits.
    fn from_product(product: i32) -> Self {
        let high = (product >> 15) as i16;
        let low = (product & 0x7FFF) as i16;
        let shift = redundant_sign_bits(high);
        if shift < 15 {
            // Défaut de la puce : pour un décalage de 4, les bits bas sont perdus.
            let low = if shift == 4 {
                0
            } else {
                low as i32 >> (15 - shift)
            };
            let value = ((high as i32) << shift) + low;
            return Self::new(value as i16, shift);
        }
        // Partie haute vide : les bits utiles sont dans la partie basse.
        let extra = if high < 0 {
            redundant_sign_bits(low | i16::MIN)
        } else {
            redundant_sign_bits(low)
        };
        let value = if extra > 0 {
            (low as i32) << extra
        } else {
            ((high as i32) << 15) + low as i32
        };
        Self::new(value as i16, 15 + extra)
    }

    /// Conversion en entier, saturée à ±32767.
    fn to_int(self) -> i16 {
        match self.exponent {
            0 => self.mantissa,
            1.. => self.mantissa.signum() * i16::MAX,
            _ => mul(self.mantissa, power_of_two(15 + self.exponent)),
        }
    }
}

/// Bits répétant le signe sous le bit 15 (0 à 15).
fn redundant_sign_bits(value: i16) -> i16 {
    let magnitude = if value < 0 { !value } else { value };
    magnitude.leading_zeros() as i16 - 1
}

/// `2^n` pour `n` de 0 à 14, sinon 0.
fn power_of_two(n: i16) -> i16 {
    if (0..15).contains(&n) { 1 << n } else { 0 }
}

/// Première approximation de l'inverse sur le segment `i` (0 à 127).
fn inverse_seed(i: i32) -> i16 {
    let c = 0x4000 + 128 * i;
    (((1 << 29) + c / 2) / c).min(0x7FFF) as i16
}

/// Inverse d'un flottant : graine sur 7 bits puis deux itérations de Newton.
fn inverse(mantissa: i16, exponent: i16) -> Float {
    if mantissa == 0 {
        return Float::new(0x7FFF, 0x002F);
    }
    let magnitude = Float::new(mantissa.max(-32767).abs(), exponent).normalized();
    let c = magnitude.mantissa;
    let exponent = 1i16.wrapping_sub(magnitude.exponent);
    if c == 0x4000 {
        return if mantissa > 0 {
            Float::new(0x7FFF, exponent)
        } else {
            Float::new(-0x4000, exponent.wrapping_add(1))
        };
    }
    let seed = inverse_seed((c as i32 - 0x4000) >> 7);
    let refine = |x: i16| {
        let correction = mul(x, mul(c, x).wrapping_neg());
        x.wrapping_add(correction).wrapping_mul(2)
    };
    let value = refine(refine(seed));
    Float::new(
        if mantissa < 0 {
            value.wrapping_neg()
        } else {
            value
        },
        exponent,
    )
}

// ---------------------------------------------------------------- vecteurs

type Vector = [i16; 3];
type Matrix = [Vector; 3];

fn square_sum(v: Vector) -> i32 {
    v.iter()
        .fold(0i32, |sum, &x| sum.wrapping_add(x as i32 * x as i32))
}

/// Norme d'un vecteur : racine carrée interpolée dans une table de 64 pas.
fn distance(v: Vector) -> i16 {
    let sum = square_sum(v);
    if sum == 0 {
        return 0;
    }
    let Float { mantissa, exponent } = Float::from_product(sum);
    let mantissa = if exponent & 1 != 0 {
        mul(mantissa, 0x4000)
    } else {
        mantissa
    };
    // Une somme trop grande donne un indice négatif : la puce lit alors la
    // table des inverses, placée juste avant celle des racines.
    let node = |index: i16| match index {
        16.. => SQUARE_ROOT[index as usize] as i32,
        _ => inverse_seed(index as i32 + 112) as i32,
    };
    let index = mul(mantissa, 0x40);
    let (low, high) = (node(index), node(index + 1));
    let root = low + (((high - low) * (mantissa as i32 & 0x1FF)) >> 9);
    (root >> (exponent >> 1)) as i16
}

/// Rotation plane ; les produits sont tronqués avant d'être additionnés.
fn rotate(angle: i16, x: i16, y: i16) -> [i16; 2] {
    let (s, c) = (sin(angle), cos(angle));
    [
        mul(y, s).wrapping_add(mul(x, c)),
        mul(y, c).wrapping_sub(mul(x, s)),
    ]
}

/// Produit scalaire, chaque terme étant tronqué.
fn dot(a: Vector, b: Vector) -> i16 {
    (0..3).fold(0i16, |sum, i| sum.wrapping_add(mul(a[i], b[i])))
}

/// Produit scalaire tronqué une seule fois.
fn scalar(a: Vector, b: Vector) -> i16 {
    let sum = (0..3).fold(0i32, |sum, i| sum.wrapping_add(a[i] as i32 * b[i] as i32));
    (sum >> 15) as i16
}

/// Matrice d'orientation d'échelle `scale` pour les angles Z, Y, X.
fn attitude(scale: i16, [az, ay, ax]: Vector) -> Matrix {
    let s = scale >> 1;
    let (sz, cz) = (sin(az), cos(az));
    let (sy, cy) = (sin(ay), cos(ay));
    let (sx, cx) = (sin(ax), cos(ax));
    let (s_cz, s_sz) = (mul(s, cz), mul(s, sz));
    let (s_cx, s_sx) = (mul(s, cx), mul(s, sx));
    [
        [mul(s_cz, cy), mul(s_sz, cy).wrapping_neg(), mul(s, sy)],
        [
            mul(s_sz, cx).wrapping_add(mul(mul(s_cz, sx), sy)),
            mul(s_cz, cx).wrapping_sub(mul(mul(s_sz, sx), sy)),
            mul(s_sx, cy).wrapping_neg(),
        ],
        [
            mul(s_sz, sx).wrapping_sub(mul(mul(s_cz, cx), sy)),
            mul(s_cz, sx).wrapping_add(mul(mul(s_sz, cx), sy)),
            mul(s_cx, cy),
        ],
    ]
}

/// Nouvelle attitude après les rotations `u`, `f`, `l` dans le repère de l'objet.
fn gyrate([az, ax, ay]: Vector, [u, f, l]: Vector) -> Vector {
    let secant = inverse(cos(ax), 0);
    let (sy, cy) = (sin(ay), cos(ay));
    let product = |a: i16, b: i16| a as i32 * b as i32;
    let scaled = |value: Float, factor: i16| {
        Float::new(
            mul(value.mantissa, factor),
            secant.exponent.wrapping_sub(value.exponent),
        )
        .normalized()
    };

    let turn = Float::from_product(product(u, cy).wrapping_sub(product(f, sy)));
    let z = az.wrapping_add(scaled(turn, secant.mantissa).to_int());
    let x = ax.wrapping_add(mul(u, sy)).wrapping_add(mul(f, cy));

    let turn = Float::from_product(product(u, cy).wrapping_add(product(f, sy)));
    let slope = Float::new(sin(ax), secant.exponent.wrapping_sub(turn.exponent)).normalized();
    let tangent = mul(secant.mantissa, slope.mantissa);
    let roll = Float::new(mul(turn.mantissa, tangent).wrapping_neg(), slope.exponent).normalized();
    let y = ay.wrapping_add(roll.to_int()).wrapping_add(l);
    [z, x, y]
}

// -------------------------------------------------------------- perspective

/// Caméra des commandes de projection, définie par `$02`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct View {
    sin_azimuth: i16,
    cos_azimuth: i16,
    sin_zenith: i16,
    cos_zenith: i16,
    /// Direction de visée.
    normal: Vector,
    /// Position de l'œil.
    eye: Vector,
    /// Point au sol visé par le centre de l'écran.
    center: [i16; 2],
    /// Distance œil-écran, brute et normalisée.
    screen: i16,
    screen_float: Float,
    /// Hauteur du centre de l'écran au-dessus du sol.
    height: Float,
    vertical_offset: i16,
    /// Inverse du cosinus du zénith limité, avant et après correction.
    secant_clamped: Float,
    secant: Float,
}

const VIEW_WORDS: usize = 22;

/// Zénith maximal selon l'exposant de la hauteur.
const MAX_ZENITH: [i16; 16] = [
    0x38B4, 0x38B7, 0x38BA, 0x38BE, 0x38C0, 0x38C4, 0x38C7, 0x38CA, 0x38CE, 0x38D0, 0x38D4, 0x38D7,
    0x38DA, 0x38DD, 0x38E0, 0x38E4,
];

// Développements de tan(x) et 1/cos(x) en t = 4x/π, au format 1.15 :
// tan = t (π/4 + (π/4)³/3 t²), 1/cos = 1 + t² ((π/4)²/2 + 5 (π/4)⁴/24 t²).
const QUARTER_PI: f64 = core::f64::consts::FRAC_PI_4;
const TAN_1: i16 = round_q15(QUARTER_PI);
const TAN_3: i16 = round_q15(QUARTER_PI * QUARTER_PI * QUARTER_PI / 3.0);
const SEC_2: i16 = round_q15(QUARTER_PI * QUARTER_PI / 2.0);
const SEC_4: i16 = round_q15(QUARTER_PI * QUARTER_PI * QUARTER_PI * QUARTER_PI * 5.0 / 24.0);

impl View {
    /// `$02` : place la caméra ; renvoie le décalage et la ligne d'horizon de
    /// l'écran puis le point visé.
    fn set(&mut self, [fx, fy, fz, to_eye, to_screen, azimuth, zenith]: [i16; 7]) -> [i16; 4] {
        (self.sin_azimuth, self.cos_azimuth) = (sin(azimuth), cos(azimuth));
        (self.sin_zenith, self.cos_zenith) = (sin(zenith), cos(zenith));
        self.normal = [
            mul(self.sin_zenith, self.sin_azimuth.wrapping_neg()),
            mul(self.sin_zenith, self.cos_azimuth),
            mul(self.cos_zenith, 0x7FFF),
        ];
        let center = [0, 1, 2].map(|i| [fx, fy, fz][i].wrapping_add(mul(to_eye, self.normal[i])));
        self.eye = [0, 1, 2].map(|i| center[i].wrapping_sub(mul(to_screen, self.normal[i])));
        self.screen = to_screen;
        self.screen_float = Float::new(to_screen, 0).normalized();
        self.height = Float::new(center[2], 0).normalized();

        let limit = MAX_ZENITH[self.height.exponent.unsigned_abs() as usize & 15];
        let clamped = if zenith < 0 {
            zenith.max(1 - limit)
        } else {
            zenith.min(limit)
        };
        let sin_clamped = sin(clamped);
        let mut cos_clamped = cos(clamped);
        self.secant_clamped = inverse(cos_clamped, 0);

        // Point au sol dans l'axe de visée.
        let mut reach = Float::new(mul(self.height.mantissa, self.secant_clamped.mantissa), 0);
        reach.exponent = self.height.exponent;
        reach = reach.normalized();
        reach.exponent = reach.exponent.wrapping_add(self.secant_clamped.exponent);
        let reach = mul(reach.to_int(), sin_clamped);
        self.center = [
            center[0].wrapping_add(mul(reach, self.sin_azimuth)),
            center[1].wrapping_sub(mul(reach, self.cos_azimuth)),
        ];

        // Au-delà du zénith limite, l'écran est décalé verticalement.
        let mut offset = 0i16;
        if zenith != clamped || zenith == limit {
            let limit = if zenith < 0 { -limit } else { limit };
            let mut excess = zenith.max(-32767).wrapping_sub(limit);
            if excess >= 0 {
                excess = excess.wrapping_sub(1);
            }
            let t = !((excess as i32) << 2) as i16;
            let tangent = mul(mul(t, TAN_3), t).wrapping_add(TAN_1);
            offset = offset.wrapping_sub(mul(mul(tangent, t), to_screen));
            let t2 = mul(t, t);
            let secant = mul(t2, SEC_4).wrapping_add(SEC_2);
            cos_clamped = cos_clamped.wrapping_add(mul(mul(t2, secant), cos_clamped));
        }
        self.vertical_offset = mul(to_screen, cos_clamped);

        let cosecant = inverse(sin_clamped, 0);
        let v = Float::new(self.vertical_offset, cosecant.exponent).normalized();
        let horizon = mul(v.mantissa, cosecant.mantissa).wrapping_neg();
        let horizon = Float::new(horizon, v.exponent).normalized();
        self.secant = inverse(cos_clamped, 0);
        [offset, horizon.to_int(), self.center[0], self.center[1]]
    }

    /// Distance au sol de la ligne d'écran `line`, avant correction du zénith.
    fn line_depth(&self, line: i16, exponent: i16) -> Float {
        let slope = inverse(
            mul(line, self.sin_zenith).wrapping_add(self.vertical_offset),
            exponent,
        );
        Float::new(
            mul(slope.mantissa, self.height.mantissa),
            slope.exponent.wrapping_add(self.height.exponent),
        )
    }

    /// Échelles horizontale et verticale du sol sur une ligne d'écran.
    fn scales(depth: Float, secant: Float) -> [i16; 2] {
        let vertical = Float::new(
            mul(depth.mantissa, secant.mantissa),
            depth.exponent.wrapping_add(secant.exponent),
        );
        [depth.normalized().to_int(), vertical.normalized().to_int()]
    }

    /// `$0A` : matrice Mode 7 de la ligne `line`.
    fn raster(&self, line: i16) -> [i16; 4] {
        let [h, v] = Self::scales(self.line_depth(line, 7), self.secant);
        [
            mul(h, self.cos_azimuth),
            mul(v, self.sin_azimuth.wrapping_neg()),
            mul(h, self.sin_azimuth),
            mul(v, self.cos_azimuth),
        ]
    }

    /// `$0E` : point au sol affiché à la position d'écran (`h`, `v`).
    fn target(&self, h: i16, v: i16) -> [i16; 2] {
        let [across, along] = Self::scales(self.line_depth(v, 8), self.secant_clamped);
        let across = mul(across, h.wrapping_shl(8));
        let along = mul(along, v.wrapping_shl(8));
        [
            self.center[0]
                .wrapping_add(mul(across, self.cos_azimuth))
                .wrapping_add(mul(along, self.sin_azimuth.wrapping_neg())),
            self.center[1]
                .wrapping_sub(mul(across, self.sin_azimuth))
                .wrapping_add(mul(along, self.cos_azimuth)),
        ]
    }

    /// `$06` : position à l'écran et échelle d'un objet.
    fn project(&self, position: Vector) -> Vector {
        // Vecteur œil-objet, ramené à un exposant commun.
        let relative = [0, 1, 2].map(|i| {
            let p = Float::from_product((position[i] as i32).wrapping_sub(self.eye[i] as i32));
            Float::new(p.mantissa >> 1, p.exponent - 1)
        });
        let common = relative.iter().map(|p| p.exponent).min().unwrap_or(0);
        let p = relative.map(|p| mul(p.mantissa, power_of_two_q15(p.exponent - common)));

        // Distance à l'écran le long de l'axe de visée.
        let along = (0..3).fold(0i16, |sum, i| sum.wrapping_sub(mul(p[i], self.normal[i])));
        let shift = 16 - common;
        let along = if shift >= 0 {
            (along as i32).wrapping_shl(shift as u32)
        } else {
            (along as i32) >> -shift
        };
        let along = if along == -1 { 0 } else { along } >> 1;
        let depth = Float::from_product((self.screen as u16 as i32).wrapping_add(along));
        let depth_exponent = 15 - depth.exponent;
        let ratio = inverse(depth.mantissa, 0);
        let ratio = Float::new(
            mul(ratio.mantissa, self.screen_float.mantissa),
            ratio.exponent,
        );
        // L'exposant de l'inverse vaut 1, sauf à profondeur nulle où tout sature.
        let exponent = self.screen_float.exponent - depth_exponent + ratio.exponent - 1;

        let to_screen = |value: i16| {
            let scaled = Float::new(mul(value, ratio.mantissa), exponent + shift);
            scaled.normalized().to_int()
        };
        let h = mul(p[0], mul(self.cos_azimuth, 0x7FFF))
            .wrapping_add(mul(p[1], mul(self.sin_azimuth, 0x7FFF)));
        let v = mul(p[0], mul(self.cos_zenith, self.sin_azimuth.wrapping_neg()))
            .wrapping_add(mul(p[1], mul(self.cos_zenith, self.cos_azimuth)))
            .wrapping_add(mul(p[2], mul(self.sin_zenith.wrapping_neg(), 0x7FFF)));
        let scale = Float::new(ratio.mantissa, exponent - 6).normalized();
        [to_screen(h), to_screen(v), scale.to_int()]
    }

    fn words(&self) -> [i16; VIEW_WORDS] {
        let [nx, ny, nz] = self.normal;
        let [ex, ey, ez] = self.eye;
        [
            self.sin_azimuth,
            self.cos_azimuth,
            self.sin_zenith,
            self.cos_zenith,
            nx,
            ny,
            nz,
            ex,
            ey,
            ez,
            self.center[0],
            self.center[1],
            self.screen,
            self.screen_float.mantissa,
            self.screen_float.exponent,
            self.height.mantissa,
            self.height.exponent,
            self.vertical_offset,
            self.secant_clamped.mantissa,
            self.secant_clamped.exponent,
            self.secant.mantissa,
            self.secant.exponent,
        ]
    }

    fn from_words(w: [i16; VIEW_WORDS]) -> Self {
        Self {
            sin_azimuth: w[0],
            cos_azimuth: w[1],
            sin_zenith: w[2],
            cos_zenith: w[3],
            normal: [w[4], w[5], w[6]],
            eye: [w[7], w[8], w[9]],
            center: [w[10], w[11]],
            screen: w[12],
            screen_float: Float::new(w[13], w[14]),
            height: Float::new(w[15], w[16]),
            vertical_offset: w[17],
            secant_clamped: Float::new(w[18], w[19]),
            secant: Float::new(w[20], w[21]),
        }
    }
}

/// Facteur 1.15 d'un décalage à droite de `n` bits (`$7FFF` pour 0). Même défaut
/// que dans [`Float::from_product`] : la puce lit 1 à la place de 2^4.
fn power_of_two_q15(n: i16) -> i16 {
    match n {
        0 => i16::MAX,
        11 => 1,
        _ => power_of_two(15 - n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(dsp: &mut Dsp1, command: u8, inputs: &[i16]) {
        assert_eq!(dsp.read_status(), 0x84);
        dsp.write_data(command);
        for word in inputs {
            assert_eq!(dsp.read_status(), 0x80);
            let [low, high] = word.to_le_bytes();
            dsp.write_data(low);
            assert_eq!(dsp.read_status(), 0x90);
            dsp.write_data(high);
        }
    }

    fn receive(dsp: &mut Dsp1) -> i16 {
        i16::from_le_bytes([dsp.read_data(), dsp.read_data()])
    }

    /// Réponses relevées sur un DSP-1B : commande, entrées, sorties.
    #[rustfmt::skip]
    const CHIP_RESPONSES: &[(u8, &[i16], &[i16])] = &[
        (0x00, &[12345, -6789], &[-2558]),
        (0x20, &[12345, -6789], &[-2557]),
        (0x10, &[-13585, -8152], &[-19760, 8154]),
        (0x10, &[0, 5], &[32767, 47]),
        (0x10, &[-16384, 1], &[-16384, 1]),
        (0x04, &[17777, 19328], &[19156, -2574]),
        (0x04, &[-32768, 32767], &[0, -32767]),
        (0x08, &[3, 4, 12], &[338, 0]),
        (0x18, &[3000, 4000, 12000, 13001], &[-1]),
        (0x38, &[3000, 4000, 12000, 13001], &[0]),
        (0x28, &[7390, -3, -53], &[7388]),
        (0x28, &[-767, -29946, -22444], &[21453]),
        (0x0C, &[-10150, -26544, 25445], &[29560, -7622]),
        (0x1C, &[9637, -19416, -23030, -7300, 6944, 6786], &[6176, -3515, 9857]),
        (0x14, &[13122, 23320, 8854, -14676, -15149, 27872], &[10415, 2291, 9854]),
        (0x0F, &[0], &[0]),
        (0x2F, &[0], &[257]),
        (0x01, &[20000, 3000, 5000, 9000], &[]),
        (0x0D, &[10000, 20000, 30000], &[5283, -1384, 10025]),
        (0x03, &[10000, 20000, 30000], &[5110, 9879, 2574]),
        (0x0B, &[10000, 20000, 30000], &[5283]),
        (0x02, &[100, 200, 0, 2000, 256, 4096, 4096], &[0, -617, 99, 202]),
        (0x0A, &[100], &[1593, -715, 660, 1724]),
        (0x0E, &[50, 100], &[130, 746]),
        (0x06, &[300, -900, 40], &[-26, -111, 27]),
        (0x02, &[9899, -1403, -13789, -19427, 2957, 28093, 27691], &[-941, -559, 21971, 23703]),
        (0x0E, &[50, 100], &[20328, 20697]),
        (0x06, &[2343, -30755, 4013], &[993, 5817, -44]),
        (0x02, &[1, -271, -18, 29, 9, 36, -6], &[0, 15420, 0, -271]),
        (0x06, &[-5971, -195, -1], &[-5375, 85, 230]),
        (0x02, &[-73, 116, -7, 7, 4, -1579, -31507], &[0, 0, -86, 37]),
        (0x06, &[185, -7, -4], &[32767, 32767, 32767]),
    ];

    #[test]
    fn every_command_matches_the_chip() {
        let mut dsp = Dsp1::new();
        for (command, inputs, expected) in CHIP_RESPONSES {
            send(&mut dsp, *command, inputs);
            let outputs: Vec<i16> = expected.iter().map(|_| receive(&mut dsp)).collect();
            assert_eq!(outputs, *expected, "${command:02X} {inputs:?}");
            if *command == 0x0A {
                // Ligne suivante, arrêtée sur son dernier mot.
                (0..3).for_each(|_| _ = receive(&mut dsp));
                dsp.write_data(0);
                dsp.write_data(0);
            }
            assert_eq!(dsp.phase(), Dsp1Phase::Idle);
        }
    }

    #[test]
    fn raster_streams_lines_until_the_last_word_changes() {
        let mut dsp = Dsp1::new();
        send(&mut dsp, 0x02, &[100, 200, 0, 2000, 256, 0x1000, 0x1000]);
        (0..4).for_each(|_| _ = receive(&mut dsp));
        send(&mut dsp, 0x0A, &[100]);
        let lines: Vec<i16> = (0..12).map(|_| receive(&mut dsp)).collect();
        assert_eq!(lines[..4], [1593, -715, 660, 1724]);
        assert_eq!(lines[8..], [1588, -713, 657, 1719]);
        // Réécrire la même valeur n'arrête rien ; une autre valeur, si.
        for (delta, phase) in [(0, Dsp1Phase::Output), (1, Dsp1Phase::Idle)] {
            (0..3).for_each(|_| _ = receive(&mut dsp));
            let last = dsp.data.wrapping_add(delta);
            last.to_le_bytes()
                .into_iter()
                .for_each(|b| dsp.write_data(b));
            assert_eq!(dsp.phase(), phase);
        }
    }

    #[test]
    fn host_accesses_advance_the_transfer_like_the_chip() {
        let mut dsp = Dsp1::new();
        // $80 et les opcodes inconnus sont ignorés, mais restent lisibles.
        assert_eq!(dsp.read_data(), 0x80);
        dsp.write_data(0x55);
        assert_eq!((dsp.read_data(), dsp.read_status()), (0x55, 0x84));
        // Lire pendant l'envoi fournit le contenu du registre comme opérande.
        dsp.write_data(0x00);
        dsp.write_data(0x00);
        dsp.write_data(0x40);
        assert_eq!(receive(&mut dsp), 0x4000);
        assert_eq!(receive(&mut dsp), 0x2000);
        assert_eq!(dsp.read_data(), 0x80);
        // La table interne se lit comme nulle, sur sa longueur réelle.
        send(&mut dsp, 0x1F, &[0]);
        (0..1024).for_each(|_| assert_eq!(receive(&mut dsp), 0));
        assert_eq!(dsp.phase(), Dsp1Phase::Idle);
    }

    #[test]
    fn state_roundtrips_mid_raster_and_rejects_inconsistent_transfers() {
        let mut dsp = Dsp1::new();
        send(&mut dsp, 0x11, &[20000, 3000, 5000, 9000]);
        send(&mut dsp, 0x02, &[100, 200, 0, 2000, 256, 0x1000, 0x1000]);
        (0..4).for_each(|_| _ = receive(&mut dsp));
        send(&mut dsp, 0x0A, &[100]);
        (0..5).for_each(|_| _ = dsp.read_data());
        let mut w = StateWriter::new();
        dsp.write_state(&mut w);
        let bytes = w.into_bytes();
        let mut copy = Dsp1::read_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(copy, dsp);
        assert_eq!(copy.read_data(), dsp.read_data());
        // Phase, opcode non canonique, position hors bornes.
        for (offset, value) in [(0, 3), (1, 0x1A), (5, 4)] {
            let mut bad = bytes.clone();
            bad[offset] = value;
            assert!(Dsp1::read_state(&mut StateReader::new(&bad)).is_err());
        }
    }
}
