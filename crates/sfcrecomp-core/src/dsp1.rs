//! HLE déterministe du coprocesseur DSP-1 (M6-A1).
//!
//! Aucun firmware ni aucune table de données propriétaire n'est embarqué : les
//! commandes couvertes sont calculées en arithmétique entière pure, avec des
//! formats et arrondis explicites (voir `docs/DSP1.md`). L'interface hôte
//! reproduit le protocole à deux registres du DSP-1 :
//! - écritures/lectures de données (DR) octet par octet, mots 16 bits LSB
//!   d'abord ;
//! - statut (SR) avec le bit 7 (`RQM`) à 1 lorsque le DSP est prêt.
//!
//! Toute commande non couverte, tout octet de protocole inattendu ou toute
//! tentative de lecture/écriture hors séquence échoue **fail-closed** : le DSP
//! entre en erreur, ne produit aucune sortie inventée et attend une
//! resynchronisation (`0x80`, commande de sync/init) ou un reset.

use std::fmt;

use crate::state::{StateReader, StateWriter};

/// Bit de statut `RQM` : 1 = prêt pour un échange hôte.
pub const DSP1_STATUS_READY: u8 = 0x80;
/// Taille de la DRAM interne du uPD77C25 (mots 16 bits), non mappée côté CPU.
pub const DSP1_INTERNAL_RAM_WORDS: usize = 256;
/// Taille de la Data ROM du uPD77C25 (mots 16 bits), non embarquée ici.
pub const DSP1_DATA_ROM_WORDS: usize = 1024;

const MAX_INPUT_BYTES: usize = 12; // 6 paramètres 16 bits
const MAX_OUTPUT_BYTES: usize = 8; // jusqu'à 3 mots 16 bits utiles

/// Description d'une commande DSP-1 couverte par ce HLE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub opcode: u8,
    pub name: &'static str,
    pub inputs: usize,
    pub outputs: usize,
    pub description: &'static str,
}

/// Commandes mathématiques couvertes (liste canonique pour la doc et les tests).
pub const SUPPORTED_COMMANDS: [CommandSpec; 10] = [
    CommandSpec {
        opcode: 0x00,
        name: "MULTIPLY",
        inputs: 2,
        outputs: 1,
        description: "T*T -> T (produit 1.15 tronqué vers -inf)",
    },
    CommandSpec {
        opcode: 0x20,
        name: "MULTIPLY+1",
        inputs: 2,
        outputs: 1,
        description: "T*T -> T, produit + 1 LSB",
    },
    CommandSpec {
        opcode: 0x10,
        name: "INVERSE",
        inputs: 2,
        outputs: 2,
        description: "M,C -> M,C (inverse flottant normalisé)",
    },
    CommandSpec {
        opcode: 0x04,
        name: "TRIANGLE",
        inputs: 2,
        outputs: 2,
        description: "A,R -> R*sin(A), R*cos(A)",
    },
    CommandSpec {
        opcode: 0x08,
        name: "RADIUS",
        inputs: 3,
        outputs: 2,
        description: "X,Y,Z -> (X^2+Y^2+Z^2)<<1 en 32 bits (L,H)",
    },
    CommandSpec {
        opcode: 0x18,
        name: "RANGE",
        inputs: 4,
        outputs: 1,
        description: "(X^2+Y^2+Z^2-R^2)>>15",
    },
    CommandSpec {
        opcode: 0x38,
        name: "RANGE+1",
        inputs: 4,
        outputs: 1,
        description: "((X^2+Y^2+Z^2-R^2)>>15)+1",
    },
    CommandSpec {
        opcode: 0x28,
        name: "DISTANCE",
        inputs: 3,
        outputs: 1,
        description: "sqrt(X^2+Y^2+Z^2) entière (plancher, saturée i16)",
    },
    CommandSpec {
        opcode: 0x0C,
        name: "ROTATE",
        inputs: 3,
        outputs: 2,
        description: "A,X,Y -> rotation 2D (X2,Y2)",
    },
    CommandSpec {
        opcode: 0x1C,
        name: "POLAR",
        inputs: 6,
        outputs: 3,
        description: "Az,Ay,Ax,X,Y,Z -> rotation 3D (X2,Y2,Z2)",
    },
];

/// Retourne la spécification d'une commande couverte, ou `None`.
pub fn command_spec(opcode: u8) -> Option<CommandSpec> {
    SUPPORTED_COMMANDS
        .iter()
        .find(|spec| spec.opcode == opcode)
        .copied()
}

/// Erreur d'évaluation HLE hors protocole hôte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dsp1Error {
    UnsupportedCommand(u8),
    WrongInputCount {
        command: u8,
        expected: usize,
        got: usize,
    },
}

impl fmt::Display for Dsp1Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedCommand(op) => {
                write!(f, "commande DSP-1 non supportée : ${op:02X}")
            }
            Self::WrongInputCount {
                command,
                expected,
                got,
            } => write!(
                f,
                "commande DSP-1 ${command:02X} : {expected} mot(s) d'entrée attendu(s), {got} reçu(s)"
            ),
        }
    }
}

impl std::error::Error for Dsp1Error {}

/// Faute de protocole hôte (fail-closed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dsp1Fault {
    #[default]
    None,
    /// Commande non couverte (ou octet de commande invalide).
    UnsupportedCommand(u8),
    /// Octet écrit/lecture dans un état inattendu.
    Protocol(u8),
}

/// État de la machine à états hôte du DSP-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dsp1Phase {
    /// Attend une commande (ou l'octet de sync `$80`).
    WaitingCommand,
    /// Collecte les octets d'entrée (mots 16 bits LSB d'abord).
    Collecting,
    /// Résultats prêts à être lus sur DR.
    OutputReady,
    /// Erreur fail-closed, en attente de `$80` ou reset.
    Error,
}

impl Dsp1Phase {
    fn to_u8(self) -> u8 {
        match self {
            Self::WaitingCommand => 0,
            Self::Collecting => 1,
            Self::OutputReady => 2,
            Self::Error => 3,
        }
    }

    fn from_u8(v: u8) -> Result<Self, String> {
        match v {
            0 => Ok(Self::WaitingCommand),
            1 => Ok(Self::Collecting),
            2 => Ok(Self::OutputReady),
            3 => Ok(Self::Error),
            other => Err(format!("état DSP-1 invalide : phase inconnue ({other})")),
        }
    }
}

/// État complet du DSP-1 HLE (protocole hôte + faute courante).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dsp1 {
    phase: Dsp1Phase,
    command: u8,
    input_len: u8,
    input_expected: u8,
    input_buf: [u8; MAX_INPUT_BYTES],
    output_len: u8,
    output_pos: u8,
    output_buf: [u8; MAX_OUTPUT_BYTES],
    fault: Dsp1Fault,
}

impl Default for Dsp1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp1 {
    pub fn new() -> Self {
        let mut dsp = Self {
            phase: Dsp1Phase::WaitingCommand,
            command: 0,
            input_len: 0,
            input_expected: 0,
            input_buf: [0; MAX_INPUT_BYTES],
            output_len: 0,
            output_pos: 0,
            output_buf: [0; MAX_OUTPUT_BYTES],
            fault: Dsp1Fault::None,
        };
        dsp.reset();
        dsp
    }

    /// Reset matériel / resynchronisation complète.
    pub fn reset(&mut self) {
        self.phase = Dsp1Phase::WaitingCommand;
        self.command = 0;
        self.input_len = 0;
        self.input_expected = 0;
        self.input_buf = [0; MAX_INPUT_BYTES];
        self.output_len = 0;
        self.output_pos = 0;
        self.output_buf = [0; MAX_OUTPUT_BYTES];
        self.fault = Dsp1Fault::None;
    }

    /// Lecture du registre de statut (SR) : `$80` (RQM prêt, bits bas à 0).
    ///
    /// Le HLE est instantané : aucun état occupé n'est simulé, le bit 7 reste
    /// donc toujours à 1, y compris après une faute (la faute est consultable
    /// via [`Self::fault`] et les lectures DR renvoient `$80`).
    pub fn read_status(&self) -> u8 {
        DSP1_STATUS_READY
    }

    pub fn phase(&self) -> Dsp1Phase {
        self.phase
    }

    pub fn command(&self) -> u8 {
        self.command
    }

    pub fn fault(&self) -> Dsp1Fault {
        self.fault
    }

    /// Écriture d'un octet sur le registre de données (DR).
    pub fn write_data(&mut self, value: u8) {
        if value == 0x80 {
            // Octet de sync/init : remet la transaction en attente de commande.
            self.reset();
            return;
        }
        match self.phase {
            Dsp1Phase::WaitingCommand => {
                let Some(spec) = command_spec(value) else {
                    self.fault = Dsp1Fault::UnsupportedCommand(value);
                    self.phase = Dsp1Phase::Error;
                    self.command = value;
                    self.input_len = 0;
                    self.input_expected = 0;
                    self.output_len = 0;
                    self.output_pos = 0;
                    self.input_buf = [0; MAX_INPUT_BYTES];
                    self.output_buf = [0; MAX_OUTPUT_BYTES];
                    return;
                };
                self.command = value;
                self.fault = Dsp1Fault::None;
                self.input_len = 0;
                self.input_expected = (spec.inputs * 2) as u8;
                self.input_buf = [0; MAX_INPUT_BYTES];
                self.output_len = 0;
                self.output_pos = 0;
                self.output_buf = [0; MAX_OUTPUT_BYTES];
                if spec.inputs == 0 {
                    self.finish_command(spec);
                } else {
                    self.phase = Dsp1Phase::Collecting;
                }
            }
            Dsp1Phase::Collecting => {
                if (self.input_len as usize) < MAX_INPUT_BYTES {
                    self.input_buf[self.input_len as usize] = value;
                    self.input_len += 1;
                }
                if self.input_len == self.input_expected {
                    if let Some(spec) = command_spec(self.command) {
                        self.finish_command(spec);
                    } else {
                        self.fail_protocol(value);
                    }
                }
            }
            Dsp1Phase::OutputReady => {
                // Écriture avant consommation complète des sorties : faute.
                self.fail_protocol(value);
            }
            Dsp1Phase::Error => {
                // Fail-closed : on ignore jusqu'à $80 ou reset sans effacer la faute.
            }
        }
    }

    fn fail_protocol(&mut self, value: u8) {
        self.fault = Dsp1Fault::Protocol(value);
        self.phase = Dsp1Phase::Error;
        self.input_len = 0;
        self.input_expected = 0;
        self.output_len = 0;
        self.output_pos = 0;
        self.input_buf = [0; MAX_INPUT_BYTES];
        self.output_buf = [0; MAX_OUTPUT_BYTES];
    }

    fn finish_command(&mut self, spec: CommandSpec) {
        let mut inputs = [0i16; 6];
        for (i, slot) in inputs.iter_mut().enumerate().take(spec.inputs) {
            let lo = self.input_buf[i * 2];
            let hi = self.input_buf[i * 2 + 1];
            *slot = i16::from_le_bytes([lo, hi]);
        }
        match evaluate(self.command, &inputs[..spec.inputs]) {
            Ok((words, count)) if count == spec.outputs => {
                self.output_buf = [0; MAX_OUTPUT_BYTES];
                for (i, word) in words.iter().take(count).enumerate() {
                    let bytes = (*word as u16).to_le_bytes();
                    self.output_buf[i * 2] = bytes[0];
                    self.output_buf[i * 2 + 1] = bytes[1];
                }
                self.output_len = (count * 2) as u8;
                self.output_pos = 0;
                if self.output_len == 0 {
                    self.phase = Dsp1Phase::WaitingCommand;
                } else {
                    self.phase = Dsp1Phase::OutputReady;
                }
            }
            _ => {
                self.fault = Dsp1Fault::Protocol(self.command);
                self.phase = Dsp1Phase::Error;
                self.output_len = 0;
                self.output_pos = 0;
            }
        }
    }

    /// Lecture d'un octet sur DR : sorties LSB d'abord, puis `$80` sentinelle.
    pub fn read_data(&mut self) -> u8 {
        match self.phase {
            Dsp1Phase::OutputReady => {
                if (self.output_pos as usize) >= (self.output_len as usize) {
                    self.phase = Dsp1Phase::WaitingCommand;
                    return 0x80;
                }
                let value = self.output_buf[self.output_pos as usize];
                self.output_pos += 1;
                if self.output_pos == self.output_len {
                    // Sorties consommées : la prochaine lecture renverra $80
                    // et une nouvelle commande peut être écrite.
                    self.phase = Dsp1Phase::WaitingCommand;
                }
                value
            }
            _ => 0x80,
        }
    }

    /// Sérialise l'état protocole du DSP-1 (save state version 2).
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.u8(self.phase.to_u8());
        w.u8(self.command);
        w.u8(self.input_len);
        w.u8(self.input_expected);
        w.bytes(&self.input_buf);
        w.u8(self.output_len);
        w.u8(self.output_pos);
        w.bytes(&self.output_buf);
        match self.fault {
            Dsp1Fault::None => {
                w.u8(0);
                w.u8(0);
            }
            Dsp1Fault::UnsupportedCommand(v) => {
                w.u8(1);
                w.u8(v);
            }
            Dsp1Fault::Protocol(v) => {
                w.u8(2);
                w.u8(v);
            }
        }
    }

    /// Relit et valide l'état protocole du DSP-1.
    pub(crate) fn read_state(r: &mut StateReader) -> Result<Self, String> {
        let phase = Dsp1Phase::from_u8(r.u8()?)?;
        let command = r.u8()?;
        let input_len = r.u8()?;
        let input_expected = r.u8()?;
        if input_len as usize > MAX_INPUT_BYTES
            || input_expected as usize > MAX_INPUT_BYTES
            || input_len > input_expected
        {
            return Err(format!(
                "état DSP-1 invalide : entrée {input_len}/{input_expected} octets"
            ));
        }
        let mut input_buf = [0u8; MAX_INPUT_BYTES];
        r.fill_u8(&mut input_buf)?;
        let output_len = r.u8()?;
        let output_pos = r.u8()?;
        if output_len as usize > MAX_OUTPUT_BYTES || output_pos > output_len {
            return Err(format!(
                "état DSP-1 invalide : sortie {output_pos}/{output_len} octets"
            ));
        }
        let mut output_buf = [0u8; MAX_OUTPUT_BYTES];
        r.fill_u8(&mut output_buf)?;
        let fault_kind = r.u8()?;
        let fault_arg = r.u8()?;
        let fault = match fault_kind {
            0 => Dsp1Fault::None,
            1 => Dsp1Fault::UnsupportedCommand(fault_arg),
            2 => Dsp1Fault::Protocol(fault_arg),
            other => {
                return Err(format!(
                    "état DSP-1 invalide : type de faute inconnu ({other})"
                ));
            }
        };
        if phase == Dsp1Phase::Error && fault == Dsp1Fault::None {
            return Err("état DSP-1 invalide : phase erreur sans faute".to_string());
        }
        if phase != Dsp1Phase::Error && fault != Dsp1Fault::None {
            return Err("état DSP-1 invalide : faute hors phase erreur".to_string());
        }
        if phase == Dsp1Phase::OutputReady && output_len == 0 {
            return Err("état DSP-1 invalide : sorties vides en phase OutputReady".to_string());
        }
        Ok(Self {
            phase,
            command,
            input_len,
            input_expected,
            input_buf,
            output_len,
            output_pos,
            output_buf,
            fault,
        })
    }
}

/// Évalue une commande DSP-1 couverte en arithmétique entière pure.
///
/// Retourne les mots de sortie (dans l'ordre DSP-1) et leur nombre.
/// Aucune allocation, aucun état persistant, résultat déterministe.
pub fn evaluate(command: u8, inputs: &[i16]) -> Result<([i16; 3], usize), Dsp1Error> {
    let Some(spec) = command_spec(command) else {
        return Err(Dsp1Error::UnsupportedCommand(command));
    };
    if inputs.len() != spec.inputs {
        return Err(Dsp1Error::WrongInputCount {
            command,
            expected: spec.inputs,
            got: inputs.len(),
        });
    }
    let mut out = [0i16; 3];
    let count = match command {
        0x00 => {
            out[0] = multiply_fixed(inputs[0], inputs[1], false);
            1
        }
        0x20 => {
            out[0] = multiply_fixed(inputs[0], inputs[1], true);
            1
        }
        0x10 => {
            let (coeff, exp) = inverse_fixed(inputs[0], inputs[1]);
            out[0] = coeff;
            out[1] = exp;
            2
        }
        0x04 => {
            let (sin, cos) = sin_cos_16(inputs[0]);
            let radius = inputs[1];
            out[0] = ((sin as i32 * radius as i32) >> 15) as i16;
            out[1] = ((cos as i32 * radius as i32) >> 15) as i16;
            2
        }
        0x08 => {
            let x2 = (inputs[0] as i32).wrapping_mul(inputs[0] as i32);
            let y2 = (inputs[1] as i32).wrapping_mul(inputs[1] as i32);
            let z2 = (inputs[2] as i32).wrapping_mul(inputs[2] as i32);
            let radius = x2.wrapping_add(y2).wrapping_add(z2).wrapping_mul(2);
            out[0] = (radius & 0xFFFF) as u16 as i16;
            out[1] = ((radius >> 16) & 0xFFFF) as u16 as i16;
            2
        }
        0x18 | 0x38 => {
            let x2 = (inputs[0] as i32).wrapping_mul(inputs[0] as i32);
            let y2 = (inputs[1] as i32).wrapping_mul(inputs[1] as i32);
            let z2 = (inputs[2] as i32).wrapping_mul(inputs[2] as i32);
            let r2 = (inputs[3] as i32).wrapping_mul(inputs[3] as i32);
            let diff = x2.wrapping_add(y2).wrapping_add(z2).wrapping_sub(r2);
            let value = (diff >> 15) as i16;
            out[0] = if command == 0x38 {
                value.wrapping_add(1)
            } else {
                value
            };
            1
        }
        0x28 => {
            let x = inputs[0] as i64;
            let y = inputs[1] as i64;
            let z = inputs[2] as i64;
            let sum = (x * x + y * y + z * z) as u64;
            out[0] = isqrt_u64(sum).min(i16::MAX as u64) as i16;
            1
        }
        0x0C => {
            let (sin, cos) = sin_cos_16(inputs[0]);
            let x1 = inputs[1] as i32;
            let y1 = inputs[2] as i32;
            let x2 = ((y1 * sin as i32) >> 15).wrapping_add((x1 * cos as i32) >> 15);
            let y2 = ((y1 * cos as i32) >> 15).wrapping_sub((x1 * sin as i32) >> 15);
            out[0] = x2 as i16;
            out[1] = y2 as i16;
            2
        }
        0x1C => {
            let (sin_z, cos_z) = sin_cos_16(inputs[0]);
            let (sin_y, cos_y) = sin_cos_16(inputs[1]);
            let (sin_x, cos_x) = sin_cos_16(inputs[2]);
            let x1 = inputs[3] as i32;
            let y1 = inputs[4] as i32;
            let z1 = inputs[5] as i32;

            // Rotation autour de Z.
            let x = ((y1 * sin_z as i32) >> 15).wrapping_add((x1 * cos_z as i32) >> 15);
            let y = ((y1 * cos_z as i32) >> 15).wrapping_sub((x1 * sin_z as i32) >> 15);
            // Rotation autour de Y.
            let z = ((x * sin_y as i32) >> 15).wrapping_add((z1 * cos_y as i32) >> 15);
            let x2 = ((x * cos_y as i32) >> 15).wrapping_sub((z1 * sin_y as i32) >> 15);
            // Rotation autour de X.
            let y2 = ((z * sin_x as i32) >> 15).wrapping_add((y * cos_x as i32) >> 15);
            let z2 = ((z * cos_x as i32) >> 15).wrapping_sub((y * sin_x as i32) >> 15);
            out[0] = x2 as i16;
            out[1] = y2 as i16;
            out[2] = z2 as i16;
            3
        }
        _ => return Err(Dsp1Error::UnsupportedCommand(command)),
    };
    Ok((out, count))
}

/// Multiplication fixe 1.15 : `(a*b) >> 15`, arithmétique (troncature vers
/// -infini). `plus_one` correspond à la commande `$20` (ajout d'un LSB i16).
pub fn multiply_fixed(a: i16, b: i16, plus_one: bool) -> i16 {
    let product = (a as i32).wrapping_mul(b as i32);
    let value = (product >> 15) as i16;
    if plus_one {
        value.wrapping_add(1)
    } else {
        value
    }
}

/// Inverse flottant : `(coeff * 2^exp)^-1` renvoyé sous forme normalisée
/// `M * 2^E` avec `|M|` dans `0x4000..=0x7FFF` (cas spécial `0x7FFF`).
///
/// La table de graine du firmware n'est pas utilisée : l'inverse est calculé
/// par division entière arrondie au plus proche (`2^29 / |coeff|`), ce qui est
/// déterministe et indépendant du firmware. `(0, exp)` renvoie la convention
/// documentée `(0x7FFF, 0x002F)`.
pub fn inverse_fixed(coefficient: i16, exponent: i16) -> (i16, i16) {
    if coefficient == 0 {
        return (0x7FFF, 0x002F);
    }
    let negative = coefficient < 0;
    let mut c = if coefficient == i16::MIN {
        32767i32 // -32768 est borné à -32767, comme la documentation publique
    } else {
        (coefficient as i32).abs()
    };
    let mut exp = exponent as i32;
    while c < 0x4000 {
        c <<= 1;
        exp -= 1;
    }
    if c == 0x4000 {
        if !negative {
            return (0x7FFF, (1 - exp) as i16);
        }
        return (-0x4000, (1 - (exp - 1)) as i16);
    }
    let numerator = (1u64 << 29) + (c as u64 >> 1);
    let magnitude = (numerator / c as u64) as i32;
    let coeff = if negative { -magnitude } else { magnitude };
    (coeff as i16, (1 - exp) as i16)
}

fn clamp_i16(value: i32) -> i16 {
    value.clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

// Constantes CORDIC dérivées des mathématiques (atan(2^-i) en unités de
// tour complet 2^16 ; K = produit 1/sqrt(1+2^-2i)). Aucune table firmware.
const CORDIC_ATAN_16: [i32; 16] = [
    8192, 4836, 2555, 1297, 651, 326, 163, 81, 41, 20, 10, 5, 3, 1, 1, 0,
];
const CORDIC_K_SCALED: i32 = 19898; // round(0.607252935 * 32768)

/// Sinus et cosinus 1.15 d'un angle 16 bits (un tour complet = 65536).
///
/// Approximation CORDIC entière (16 itérations) : erreur typique ≤ 2 LSB par
/// rapport à la valeur réelle ; les quatre points cardinaux sont exacts
/// (`0`, `±0x4000`, `0x8000`). Aucune table trigonométrique copyrightée.
pub fn sin_cos_16(angle: i16) -> (i16, i16) {
    match angle {
        0 => return (0, i16::MAX),
        0x4000 => return (i16::MAX, 0),
        -0x4000 => return (-i16::MAX, 0),
        i16::MIN => return (0, i16::MIN),
        _ => {}
    }
    let raw = angle as u16;
    let quadrant = (raw >> 14) & 3;
    let rem = (raw & 0x3FFF) as i32;
    let mut x = CORDIC_K_SCALED;
    let mut y = 0i32;
    let mut z = rem;
    for (i, &atan) in CORDIC_ATAN_16.iter().enumerate() {
        if z >= 0 {
            let nx = x - (y >> i);
            let ny = y + (x >> i);
            z -= atan;
            x = nx;
            y = ny;
        } else {
            let nx = x + (y >> i);
            let ny = y - (x >> i);
            z += atan;
            x = nx;
            y = ny;
        }
    }
    let (sin, cos) = match quadrant {
        0 => (y, x),
        1 => (x, -y),
        2 => (-y, -x),
        _ => (-x, y),
    };
    (clamp_i16(sin), clamp_i16(cos))
}

/// Racine carrée entière (plancher) d'un `u64`, algorithme binaire borné.
fn isqrt_u64(value: u64) -> u64 {
    if value == 0 {
        return 0;
    }
    let mut n = value;
    let mut res = 0u64;
    let mut bit = 1u64 << 62;
    while bit > n {
        bit >>= 2;
    }
    while bit != 0 {
        if n >= res + bit {
            n -= res + bit;
            res = (res >> 1) + bit;
        } else {
            res >>= 1;
        }
        bit >>= 2;
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specs_cover_documented_commands_and_reject_others() {
        assert_eq!(SUPPORTED_COMMANDS.len(), 10);
        for spec in SUPPORTED_COMMANDS {
            assert_eq!(command_spec(spec.opcode), Some(spec));
            assert!((1..=6).contains(&spec.inputs));
            assert!((1..=3).contains(&spec.outputs));
            let inputs = vec![0i16; spec.inputs];
            let (_, count) = evaluate(spec.opcode, &inputs).expect("commande couverte");
            assert_eq!(count, spec.outputs);
        }
        // 0x06 (projection) n'est pas couvert par ce HLE.
        assert!(command_spec(0x06).is_none());
        assert_eq!(
            evaluate(0x06, &[0, 0, 0]),
            Err(Dsp1Error::UnsupportedCommand(0x06))
        );
        assert!(command_spec(0x81).is_none());
        assert_eq!(
            evaluate(0x00, &[0]),
            Err(Dsp1Error::WrongInputCount {
                command: 0x00,
                expected: 2,
                got: 1
            })
        );
    }

    #[test]
    fn multiply_fixed_truncates_and_plus_one() {
        assert_eq!(evaluate(0x00, &[0x4000, 0x4000]).unwrap().0[0], 0x2000); // 0.5 * 0.5 = 0.25
        assert_eq!(evaluate(0x00, &[0x7FFF, 0x7FFF]).unwrap().0[0], 0x7FFE);
        assert_eq!(evaluate(0x00, &[-0x4000, 0x4000]).unwrap().0[0], -0x2000);
        assert_eq!(evaluate(0x20, &[0x4000, 0x4000]).unwrap().0[0], 0x2001);
        assert_eq!(evaluate(0x20, &[0x7FFF, 0x7FFF]).unwrap().0[0], 0x7FFF);
        // Troncature vers -infini pour un produit négatif non exact.
        assert_eq!(multiply_fixed(1, -1, false), -1); // (1*-1)>>15 = -1
    }

    #[test]
    fn inverse_fixed_cases_and_normalization() {
        assert_eq!(inverse_fixed(0, 0), (0x7FFF, 0x002F));
        assert_eq!(inverse_fixed(0, -123), (0x7FFF, 0x002F));
        // 0.5 * 2^1 = 1 -> inverse 1 = 0.99997 * 2^0
        assert_eq!(inverse_fixed(0x4000, 1), (0x7FFF, 0));
        // 0.25 * 2^1 = 0.5 -> inverse 2 = 0.99997 * 2^1
        assert_eq!(inverse_fixed(0x2000, 1), (0x7FFF, 1));
        // -0.5 * 2^1 = -1 -> inverse -1 = -0.5 * 2^1
        assert_eq!(inverse_fixed(-0x4000, 1), (-0x4000, 1));
        // Cas général : 0.75 -> 1/0.75 = 1.3333 = 0.6666 * 2^1
        let (c, e) = inverse_fixed(0x6000, 0);
        assert_eq!(e, 1);
        assert!((0x5555..=0x5556).contains(&(c as u16)));
        // -32768 borné à -32767 avant normalisation.
        let (c, e) = inverse_fixed(i16::MIN, 0);
        assert!(c < 0);
        assert_eq!(e, 1);
        assert_eq!(c, -16385);
    }

    #[test]
    fn triangle_sin_cos_and_cardinal_points() {
        assert_eq!(sin_cos_16(0), (0, 0x7FFF));
        assert_eq!(sin_cos_16(0x4000), (0x7FFF, 0));
        assert_eq!(sin_cos_16(-0x4000), (-0x7FFF, 0));
        assert_eq!(sin_cos_16(i16::MIN), (0, i16::MIN));

        let (out, n) = evaluate(0x04, &[0, 0x7FFF]).unwrap();
        assert_eq!(n, 2);
        assert_eq!(out[0], 0); // R*sin(0)
        assert_eq!(out[1], 0x7FFE); // R*cos(0)

        let (out, _) = evaluate(0x04, &[0x4000, 0x7FFF]).unwrap();
        assert_eq!(out[0], 0x7FFE); // R*sin(90°)
        assert_eq!(out[1], 0);

        // Approximation CORDIC proche de sin/cos 45° (valeur réelle 23170).
        let (sin, cos) = sin_cos_16(0x2000);
        let sin_i = sin as i32;
        let cos_i = cos as i32;
        assert!((sin_i - 23170).abs() <= 3, "sin45={sin_i}");
        assert!((cos_i - 23170).abs() <= 3, "cos45={cos_i}");

        // Symétrie approchée (arrondis CORDIC) : sin(-a) ≈ -sin(a),
        // cos(-a) ≈ cos(a).
        let (s2, c2) = sin_cos_16(-0x2000);
        assert!((s2 as i32 + sin as i32).abs() <= 4, "s2={s2} sin={sin}");
        assert!((c2 as i32 - cos as i32).abs() <= 4, "c2={c2} cos={cos}");
    }

    #[test]
    fn radius_range_distance_and_vector_ops() {
        // Radius : (3,4,12) -> 169 <<1 = 338 = 0x0152, high=0.
        let (out, n) = evaluate(0x08, &[3, 4, 12]).unwrap();
        assert_eq!(n, 2);
        assert_eq!(out[0], 0x0152);
        assert_eq!(out[1], 0);
        // Grand rayon 0x4000 -> 0x10000000 <<1 = 0x20000000.
        let (out, _) = evaluate(0x08, &[0x4000, 0, 0]).unwrap();
        assert_eq!(out[0], 0);
        assert_eq!(out[1], 0x2000);

        // Range : X=0x4000,R=0 -> 0x10000000 >>15 = 0x2000 ; +1 pour 0x38.
        assert_eq!(evaluate(0x18, &[0x4000, 0, 0, 0]).unwrap().0[0], 0x2000);
        assert_eq!(evaluate(0x38, &[0x4000, 0, 0, 0]).unwrap().0[0], 0x2001);
        assert_eq!(evaluate(0x18, &[3, 4, 12, 13]).unwrap().0[0], 0);

        // Distance : racine entière exacte, plancher, saturation i16.
        assert_eq!(evaluate(0x28, &[0, 0, 0]).unwrap().0[0], 0);
        assert_eq!(evaluate(0x28, &[3, 4, 0]).unwrap().0[0], 5);
        assert_eq!(evaluate(0x28, &[3, 4, 12]).unwrap().0[0], 13);
        assert_eq!(
            evaluate(0x28, &[i16::MAX, i16::MAX, i16::MAX]).unwrap().0[0],
            i16::MAX
        );

        // Rotate 2D : angle 0 conserve l'essentiel à 1 LSB près (cos(0)=0x7fff).
        let (out, n) = evaluate(0x0C, &[0, 100, 0]).unwrap();
        assert_eq!(n, 2);
        assert_eq!(out[0], 99);
        assert_eq!(out[1], 0);
        // Rotation 90° de (100,0) -> (0,-99) (produit décalé avant somme).
        let (out, _) = evaluate(0x0C, &[0x4000, 100, 0]).unwrap();
        assert_eq!(out[0], 0);
        assert_eq!(out[1], -99);

        // Polar avec angles nuls : chaque rotation multiplie par cos(0)=0x7FFF
        // (soit une perte d'environ 1 LSB par axe et par rotation).
        let (out, n) = evaluate(0x1C, &[0, 0, 0, 100, 200, 300]).unwrap();
        assert_eq!(n, 3);
        assert_eq!(out, [98, 198, 298]);
    }

    fn host_transaction(dsp: &mut Dsp1, command: u8, words: &[i16]) -> Vec<u8> {
        assert_eq!(dsp.read_status(), 0x80);
        dsp.write_data(command);
        for word in words {
            let bytes = word.to_le_bytes();
            dsp.write_data(bytes[0]);
            dsp.write_data(bytes[1]);
        }
        let spec = command_spec(command).expect("commande testée");
        let mut out = Vec::new();
        for _ in 0..spec.outputs * 2 {
            assert_eq!(dsp.read_status(), 0x80);
            out.push(dsp.read_data());
        }
        assert_eq!(dsp.read_data(), 0x80, "sentinelle de fin");
        out
    }

    #[test]
    fn host_data_status_protocol_and_sync() {
        let mut dsp = Dsp1::new();
        assert_eq!(dsp.read_status(), 0x80);
        assert_eq!(dsp.read_data(), 0x80);
        assert_eq!(dsp.phase(), Dsp1Phase::WaitingCommand);

        // 0x4000 * 0x4000 = 0x2000 -> octets LSB d'abord 00 20.
        let out = host_transaction(&mut dsp, 0x00, &[0x4000, 0x4000]);
        assert_eq!(out, vec![0x00, 0x20]);
        assert_eq!(dsp.phase(), Dsp1Phase::WaitingCommand);
        assert_eq!(dsp.fault(), Dsp1Fault::None);

        // Transaction multi-sorties : triangle 0,0x7fff -> 0,0x7ffe.
        let out = host_transaction(&mut dsp, 0x04, &[0, 0x7FFF]);
        assert_eq!(out, vec![0x00, 0x00, 0xFE, 0x7F]);

        // Sync $80 en cours de collecte abandonne proprement.
        dsp.write_data(0x00);
        dsp.write_data(0x12);
        assert_eq!(dsp.phase(), Dsp1Phase::Collecting);
        dsp.write_data(0x80);
        assert_eq!(dsp.phase(), Dsp1Phase::WaitingCommand);
        let out = host_transaction(&mut dsp, 0x00, &[0x2000, 0x4000]);
        assert_eq!(out, vec![0x00, 0x10]); // 0.25*0.5=0.125=0x1000

        // Commande non supportée : fail-closed, sortie $80, sync requis.
        dsp.write_data(0x06);
        assert_eq!(dsp.phase(), Dsp1Phase::Error);
        assert_eq!(dsp.fault(), Dsp1Fault::UnsupportedCommand(0x06));
        assert_eq!(dsp.read_data(), 0x80);
        assert_eq!(dsp.read_status(), 0x80);
        let fault_before = dsp.fault();
        dsp.write_data(0x00); // ignoré tant que pas resynchronisé
        assert_eq!(dsp.phase(), Dsp1Phase::Error);
        assert_eq!(dsp.fault(), fault_before);
        dsp.write_data(0x80);
        assert_eq!(dsp.phase(), Dsp1Phase::WaitingCommand);
        let out = host_transaction(&mut dsp, 0x00, &[0x4000, 0x4000]);
        assert_eq!(out, vec![0x00, 0x20]);

        // Écriture pendant OutputReady : faute protocole fail-closed.
        dsp.write_data(0x00);
        for byte in [0x00, 0x40, 0x00, 0x40] {
            dsp.write_data(byte);
        }
        assert_eq!(dsp.phase(), Dsp1Phase::OutputReady);
        dsp.write_data(0x00);
        assert_eq!(dsp.phase(), Dsp1Phase::Error);
        assert_eq!(dsp.fault(), Dsp1Fault::Protocol(0x00));
        assert_eq!(dsp.read_data(), 0x80);
        dsp.write_data(0x80);
        assert_eq!(dsp.fault(), Dsp1Fault::None);
    }

    #[test]
    fn state_roundtrip_and_determinism() {
        // Même séquence sur deux instances -> même état et mêmes octets.
        let mut a = Dsp1::new();
        let mut b = Dsp1::new();
        for dsp in [&mut a, &mut b] {
            dsp.write_data(0x10);
            dsp.write_data(0x00);
            dsp.write_data(0x60);
            dsp.write_data(0x00);
        }
        assert_eq!(a, b);

        // Snapshot au milieu de la collecte, puis reprise.
        let mut w = StateWriter::new();
        a.write_state(&mut w);
        let bytes = w.into_bytes();
        let mut r = StateReader::new(&bytes);
        let mut restored = Dsp1::read_state(&mut r).expect("état DSP valide");
        assert_eq!(restored, a);
        assert_eq!(r.remaining(), 0);

        for dsp in [&mut a, &mut restored] {
            dsp.write_data(0x00); // deuxième mot (exposant) = 0
            assert_eq!(dsp.phase(), Dsp1Phase::OutputReady);
        }
        assert_eq!(a.read_data(), restored.read_data());
        assert_eq!(a.read_data(), restored.read_data());
        assert_eq!(a.read_data(), restored.read_data());
        assert_eq!(a, restored);

        // Validation d'état : phase inconnue rejetée.
        let mut bad = bytes.clone();
        bad[0] = 9;
        let mut r = StateReader::new(&bad);
        assert!(Dsp1::read_state(&mut r).is_err());

        // État sans faute cohérent ; suppression de faute sur phase Error rejetée.
        let mut err = Dsp1::new();
        err.write_data(0x06);
        let mut w = StateWriter::new();
        err.write_state(&mut w);
        let mut eb = w.into_bytes();
        let fault_kind_pos = 1 + 1 + 1 + 1 + MAX_INPUT_BYTES + 1 + 1 + MAX_OUTPUT_BYTES;
        eb[fault_kind_pos] = 0;
        eb[fault_kind_pos + 1] = 0;
        let mut r = StateReader::new(&eb);
        assert!(Dsp1::read_state(&mut r).is_err());
    }
}
