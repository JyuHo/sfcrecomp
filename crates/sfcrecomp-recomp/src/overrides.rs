//! Framework d'overrides/hooks par profil (M5-C2).
//!
//! Un profil JSON déclaratif est lié à une ROM précise (FNV-1a 64 du
//! manifeste, taille et SHA-256 optionnels) et aux versions du format, du
//! codegen C et de l'ABI. Ses règles ancrent du code C sur le texte généré
//! (`insert_before`, `insert_after`, `replace`) ; chaque règle est journalisée
//! par des marqueurs `SFC_OVERRIDE_*` pour rendre la réapplication idempotente.
//!
//! Garanties :
//! - **fail-loud** : ancre absente ou ambiguë, hash/version incompatibles,
//!   fichier hors du projet ou profil étranger déjà appliqué → erreur explicite,
//!   aucune écriture partielle ;
//! - **kill-switch runtime** : chaque règle référence une fonctionnalité
//!   (`feature`) dont le bit est testé par `sfc_override_feature()` ; les
//!   variables `SFCRECOMP_WS_<FEATURE>=0` (ou `SFCRECOMP_WS=0`) coupent le hook
//!   sans recompiler ;
//! - **marge 0 bit-identique** : l'expression injectée voit
//!   `sfc_ws_extra()` (marge horizontale courante, 0 en 4:3 strict) et le
//!   `replace` conserve le code natif d'origine dans sa branche `else`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sfcrecomp_core::cartridge::Cartridge;
use sfcrecomp_core::hash_db::{self, sha256};

use crate::codegen::{ABI_VERSION, CODEGEN_VERSION, Manifest, OverrideSummary, fnv1a64};

pub const OVERRIDES_FORMAT_VERSION: u32 = 1;
pub const MAX_PROFILE_FEATURES: usize = 32;
pub const MAX_WIDE_MARGIN: u32 = 128;
pub const WRAM_SIZE: usize = 0x20000;

/// Variable globale coupant tous les hooks (`0`, `false`, `off`, `no`).
pub const ENV_OVERRIDES_GLOBAL: &str = "SFCRECOMP_WS";
/// Alias de [`ENV_OVERRIDES_GLOBAL`].
pub const ENV_OVERRIDES_ALIAS: &str = "SFCRECOMP_OVERRIDES";
/// Marge horizontale transmise au C généré (`sfc_set_wide_margin`).
pub const ENV_WIDE_MARGIN: &str = "SFCRECOMP_WS_MARGIN";

const PROFILE_PLACEHOLDER: &str = "/* SFC_OVERRIDES_PROFILE_HELPERS */";
const MARKER_BEGIN_PREFIX: &str = "SFC_OVERRIDE_BEGIN:";
const MARKER_END_PREFIX: &str = "SFC_OVERRIDE_END:";
const MARKER_HEADER_PREFIX: &str = "SFC_OVERRIDE_HEADER:";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RomSelector {
    /// FNV-1a 64 (16 chiffres hexadécimaux) de la ROM interne (sans en-tête
    /// copier, après application éventuelle d'un patch IPS/BPS).
    pub fnv1a64: String,
    /// Taille de la ROM interne en octets (contrôle optionnel).
    #[serde(default)]
    pub len: Option<u64>,
    /// SHA-256 hexadécimal de la ROM interne (contrôle optionnel, fort).
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// Insère `code` avant l'ancre.
    InsertBefore,
    /// Insère `code` après l'ancre.
    InsertAfter,
    /// Remplace l'ancre par `replacement` si la fonctionnalité est active,
    /// sinon conserve l'ancre d'origine (branche `else`).
    Replace,
}

/// Opérateur de comparaison d'une condition de porte de scène.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GateOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl GateOp {
    pub fn eval<T: Ord>(self, actual: T, expected: T) -> bool {
        match self {
            GateOp::Eq => actual == expected,
            GateOp::Ne => actual != expected,
            GateOp::Lt => actual < expected,
            GateOp::Le => actual <= expected,
            GateOp::Gt => actual > expected,
            GateOp::Ge => actual >= expected,
        }
    }
}

/// Condition d'état pour une porte de scène (évaluée par le runtime Rust à
/// chaque frame, sans effet de bord sur le bus).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GateCondition {
    /// Octet WRAM à `addr` (`7E0010`, `$7E:0010` ou offset hex 4 chiffres).
    Wram8 { addr: String, op: GateOp, value: u8 },
    /// Mot 16 bits little-endian en WRAM.
    Wram16 {
        addr: String,
        op: GateOp,
        value: u16,
    },
    /// Mode BG courant du PPU (`bgmode & 7`, 0..7). La clé JSON canonique
    /// est `bg_mode` ; l'alias historique `bgmode` reste accepté.
    #[serde(alias = "bgmode")]
    BgMode { op: GateOp, value: u8 },
}

/// Porte de scène : la fonctionnalité `feature` n'est active que si toutes
/// les conditions `all` sont vraies (fail-closed sinon).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneGate {
    pub feature: String,
    pub all: Vec<GateCondition>,
}

/// Convertit une adresse WRAM (`7E0010`, `$7E0010`, `0x7E0010` ou offset
/// hexadécimal 4 chiffres) en offset 0..0x20000 dans les 128 Ko de WRAM.
pub fn parse_wram_addr(addr: &str) -> Result<usize, String> {
    let trimmed = addr.trim();
    let hex = trimmed
        .strip_prefix('$')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed)
        .replace(':', "");
    if hex.is_empty() || hex.len() > 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!(
            "adresse WRAM invalide `{addr}` (hex `7E0000..7FFFFF` ou offset 4 chiffres attendu)"
        ));
    }
    let value =
        u32::from_str_radix(&hex, 16).map_err(|_| format!("adresse WRAM invalide `{addr}`"))?;
    let full = if hex.len() <= 4 {
        0x7E_0000 | value
    } else {
        value
    };
    if !(0x7E_0000..=0x7F_FFFF).contains(&full) {
        return Err(format!("adresse WRAM `{addr}` hors de $7E:0000-$7F:FFFF"));
    }
    Ok((full - 0x7E_0000) as usize)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OverrideRule {
    /// Identifiant unique du profil (`[A-Za-z0-9_.-]`, sans `:`).
    pub id: String,
    /// Fonctionnalité déclarée dans [`OverrideProfile::features`].
    pub feature: String,
    pub kind: RuleKind,
    /// Fichier C généré (nom simple à la racine du projet, ex. `bank_80_0.c`).
    pub file: String,
    /// Texte exact devant apparaître une seule fois dans le fichier.
    pub anchor: String,
    /// Code injecté pour `insert_before`/`insert_after`.
    #[serde(default)]
    pub code: Option<String>,
    /// Remplacement pour `replace` (le code natif reste dans le `else`).
    #[serde(default)]
    pub replacement: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OverrideProfile {
    pub format_version: u32,
    pub codegen_version: u32,
    pub abi_version: u32,
    /// Identifiant du profil (`[A-Za-z0-9_.-]`, sans `:`).
    pub id: String,
    pub rom: RomSelector,
    #[serde(default)]
    pub description: String,
    /// Fonctionnalités coupables indépendamment (max 32, noms uniques).
    #[serde(default)]
    pub features: Vec<String>,
    /// Helpers C additionnels insérés dans `sfc_overrides.h` avant les banks.
    #[serde(default)]
    pub helpers: String,
    /// Portes de scène optionnelles : une fonctionnalité n'est active que si
    /// ses conditions sont vérifiées à la frame courante (fail-closed).
    #[serde(default)]
    pub gates: Vec<SceneGate>,
    #[serde(default)]
    pub rules: Vec<OverrideRule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverrideReport {
    pub profile_id: String,
    pub rules_applied: usize,
    pub rules_skipped: usize,
    pub already_applied: bool,
    pub files_modified: Vec<String>,
    pub summary: OverrideSummary,
}

/// Normalise un nom de fonctionnalité en suffixe de variable d'environnement.
pub fn feature_env_suffix(feature: &str) -> String {
    feature
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// Variable d'environnement de kill-switch d'une fonctionnalité.
pub fn feature_env_var(feature: &str) -> String {
    format!("SFCRECOMP_WS_{}", feature_env_suffix(feature))
}

/// Chemins candidats du profil d'overrides associé à une ROM :
/// `<rom>.overrides.json` (extension remplacée) puis `<rom fichier>.overrides.json`.
pub fn override_profile_candidates(rom: &Path) -> [PathBuf; 2] {
    let mut appended = rom.as_os_str().to_owned();
    appended.push(".overrides.json");
    [
        rom.with_extension("overrides.json"),
        PathBuf::from(appended),
    ]
}

/// Découvre le profil d'overrides JSON d'une ROM s'il existe à côté d'elle.
pub fn discover_override_profile(rom: &Path) -> Option<PathBuf> {
    override_profile_candidates(rom)
        .into_iter()
        .find(|p| p.is_file())
}

fn is_valid_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn validate_file_name(file: &str) -> Result<(), String> {
    if file.is_empty() || file.contains(['/', '\\', ':']) {
        return Err(format!(
            "fichier cible invalide `{file}` : nom simple attendu à la racine du projet"
        ));
    }
    let path = Path::new(file);
    let mut comps = path.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(format!(
                "fichier cible invalide `{file}` : nom simple attendu à la racine du projet"
            ));
        }
    }
    if !file.ends_with(".c") {
        return Err(format!(
            "fichier cible invalide `{file}` : seuls les fichiers .c générés sont modifiables"
        ));
    }
    Ok(())
}

fn validate_snippet(label: &str, text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(format!("{label} vide"));
    }
    for marker in [MARKER_BEGIN_PREFIX, MARKER_END_PREFIX, MARKER_HEADER_PREFIX] {
        if text.contains(marker) {
            return Err(format!(
                "{label} contient le marqueur réservé `{marker}` (interdit)"
            ));
        }
    }
    Ok(())
}

impl OverrideProfile {
    /// Analyse un profil JSON en vérifiant sa cohérence interne (hors ROM).
    pub fn from_json(text: &str) -> Result<Self, String> {
        let profile: Self = serde_json::from_str(text)
            .map_err(|e| format!("profil d'overrides JSON invalide : {e}"))?;
        profile.validate_structure()?;
        Ok(profile)
    }

    /// Charge et valide un profil depuis un fichier.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("lecture du profil d'overrides {} : {e}", path.display()))?;
        Self::from_json(&text).map_err(|e| format!("{} : {e}", path.display()))
    }

    fn validate_structure(&self) -> Result<(), String> {
        if self.format_version != OVERRIDES_FORMAT_VERSION {
            return Err(format!(
                "format de profil d'overrides non supporté : {} (attendu {})",
                self.format_version, OVERRIDES_FORMAT_VERSION
            ));
        }
        if self.codegen_version != CODEGEN_VERSION {
            return Err(format!(
                "codegen incompatible avec le profil d'overrides : {} (attendu {})",
                self.codegen_version, CODEGEN_VERSION
            ));
        }
        if self.abi_version != ABI_VERSION {
            return Err(format!(
                "ABI incompatible avec le profil d'overrides : {} (attendu {})",
                self.abi_version, ABI_VERSION
            ));
        }
        if !is_valid_token(&self.id) {
            return Err(format!(
                "identifiant de profil invalide `{}` ([A-Za-z0-9_.-] uniquement)",
                self.id
            ));
        }
        if self.features.len() > MAX_PROFILE_FEATURES {
            return Err(format!(
                "trop de fonctionnalités d'overrides : {} (maximum {MAX_PROFILE_FEATURES})",
                self.features.len()
            ));
        }
        let mut seen_features = BTreeSet::new();
        let mut seen_env = BTreeSet::new();
        for feature in &self.features {
            if !is_valid_token(feature) {
                return Err(format!(
                    "nom de fonctionnalité invalide `{feature}` ([A-Za-z0-9_.-] uniquement)"
                ));
            }
            if !seen_features.insert(feature.as_str()) {
                return Err(format!("fonctionnalité dupliquée `{feature}`"));
            }
            let env = feature_env_suffix(feature);
            if !seen_env.insert(env.clone()) {
                return Err(format!(
                    "collision de variable d'environnement `SFCRECOMP_WS_{env}` pour la fonctionnalité `{feature}`"
                ));
            }
        }
        if !self.helpers.trim().is_empty() {
            validate_snippet("helpers", &self.helpers)?;
        }
        let mut seen_gated_features = BTreeSet::new();
        for gate in &self.gates {
            if !self.features.iter().any(|f| f == &gate.feature) {
                return Err(format!(
                    "porte de scène : fonctionnalité `{}` non déclarée dans features",
                    gate.feature
                ));
            }
            if !seen_gated_features.insert(gate.feature.as_str()) {
                return Err(format!(
                    "porte de scène dupliquée pour la fonctionnalité `{}`",
                    gate.feature
                ));
            }
            if gate.all.is_empty() {
                return Err(format!("porte de scène `{}` sans condition", gate.feature));
            }
            for cond in &gate.all {
                match cond {
                    GateCondition::Wram8 { addr, .. } => {
                        let off = parse_wram_addr(addr)?;
                        if off >= WRAM_SIZE {
                            return Err(format!(
                                "porte de scène : adresse WRAM hors bornes `{addr}`"
                            ));
                        }
                    }
                    GateCondition::Wram16 { addr, .. } => {
                        let off = parse_wram_addr(addr)?;
                        if off + 1 >= WRAM_SIZE {
                            return Err(format!(
                                "porte de scène : mot 16 bits hors bornes `{addr}`"
                            ));
                        }
                    }
                    GateCondition::BgMode { value, .. } => {
                        if *value > 7 {
                            return Err(format!(
                                "porte de scène : mode BG invalide {value} (0..=7 attendu)"
                            ));
                        }
                    }
                }
            }
        }
        if self.rules.is_empty() {
            return Err("profil d'overrides sans règles".to_string());
        }
        let mut seen_rules = BTreeSet::new();
        for rule in &self.rules {
            if !is_valid_token(&rule.id) {
                return Err(format!(
                    "identifiant de règle invalide `{}` ([A-Za-z0-9_.-] uniquement)",
                    rule.id
                ));
            }
            if !seen_rules.insert(rule.id.as_str()) {
                return Err(format!("règle dupliquée `{}`", rule.id));
            }
            if !self.features.iter().any(|f| f == &rule.feature) {
                return Err(format!(
                    "règle `{}` : fonctionnalité `{}` non déclarée dans features",
                    rule.id, rule.feature
                ));
            }
            validate_file_name(&rule.file).map_err(|e| format!("règle `{}` : {e}", rule.id))?;
            if rule.anchor.is_empty() {
                return Err(format!("règle `{}` : ancre vide", rule.id));
            }
            match rule.kind {
                RuleKind::InsertBefore | RuleKind::InsertAfter => {
                    if rule.replacement.is_some() {
                        return Err(format!(
                            "règle `{}` : `replacement` interdit pour ce type de règle",
                            rule.id
                        ));
                    }
                    let code = rule
                        .code
                        .as_deref()
                        .ok_or_else(|| format!("règle `{}` : champ `code` manquant", rule.id))?;
                    validate_snippet("code", code)
                        .map_err(|e| format!("règle `{}` : {e}", rule.id))?;
                }
                RuleKind::Replace => {
                    if rule.code.is_some() {
                        return Err(format!(
                            "règle `{}` : `code` interdit pour une règle replace",
                            rule.id
                        ));
                    }
                    let replacement = rule.replacement.as_deref().ok_or_else(|| {
                        format!("règle `{}` : champ `replacement` manquant", rule.id)
                    })?;
                    validate_snippet("replacement", replacement)
                        .map_err(|e| format!("règle `{}` : {e}", rule.id))?;
                }
            }
        }
        if self.rom.fnv1a64.len() != 16 || !self.rom.fnv1a64.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(format!(
                "hash FNV-1a 64 invalide `{}` (16 chiffres hexadécimaux attendus)",
                self.rom.fnv1a64
            ));
        }
        if let Some(sha) = &self.rom.sha256 {
            if sha.len() != 64 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(format!(
                    "SHA-256 invalide `{sha}` (64 chiffres hexadécimaux attendus)"
                ));
            }
        }
        Ok(())
    }

    fn validate_for_rom(&self, cart: &Cartridge) -> Result<(), String> {
        let expected_fnv = format!("{:016x}", fnv1a64(&cart.rom));
        if self.rom.fnv1a64.to_ascii_lowercase() != expected_fnv {
            return Err(format!(
                "profil d'overrides `{}` destiné à une autre ROM (fnv1a64 {} attendu, ROM {} / {})",
                self.id,
                self.rom.fnv1a64,
                expected_fnv,
                cart.rom.len()
            ));
        }
        if let Some(len) = self.rom.len {
            if len != cart.rom.len() as u64 {
                return Err(format!(
                    "profil d'overrides `{}` : taille ROM {} != {}",
                    self.id,
                    len,
                    cart.rom.len()
                ));
            }
        }
        if let Some(sha) = &self.rom.sha256 {
            let expected = to_hex(&sha256(&cart.rom));
            if sha.to_ascii_lowercase() != expected {
                return Err(format!(
                    "profil d'overrides `{}` : SHA-256 ROM incompatible (attendu {}, ROM {})",
                    self.id,
                    sha.to_ascii_lowercase(),
                    expected
                ));
            }
        }
        Ok(())
    }

    fn feature_index(&self, feature: &str) -> u32 {
        self.features.iter().position(|f| f == feature).unwrap_or(0) as u32
    }

    fn summary(&self) -> OverrideSummary {
        let canonical = serde_json::to_vec(self).unwrap_or_default();
        OverrideSummary {
            profile_id: self.id.clone(),
            profile_sha256: to_hex(&sha256(&canonical)),
            format_version: self.format_version,
            codegen_version: self.codegen_version,
            abi_version: self.abi_version,
            features: self.features.clone(),
            gates: self.gates.clone(),
            rules: self.rules.iter().map(|r| r.id.clone()).collect(),
        }
    }
}

fn marker_begin(profile: &str, rule: &str) -> String {
    format!("/* {MARKER_BEGIN_PREFIX}{profile}:{rule} */")
}

fn marker_end(profile: &str, rule: &str) -> String {
    format!("/* {MARKER_END_PREFIX}{profile}:{rule} */")
}

fn marker_header(profile: &str) -> String {
    format!("/* {MARKER_HEADER_PREFIX}{profile} */")
}

fn count_occurrences(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

fn find_unique(haystack: &str, needle: &str) -> Result<usize, ()> {
    let mut found = None;
    for (idx, _) in haystack.match_indices(needle) {
        if found.is_some() {
            return Err(());
        }
        found = Some(idx);
    }
    found.ok_or(())
}

/// Extrait les identifiants de profils présents dans les marqueurs d'un fichier.
fn marker_profile_ids(text: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for prefix in [MARKER_BEGIN_PREFIX, MARKER_HEADER_PREFIX] {
        for (idx, _) in text.match_indices(prefix) {
            let rest = &text[idx + prefix.len()..];
            let id: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
                .collect();
            if !id.is_empty() {
                ids.insert(id);
            }
        }
    }
    ids
}

fn line_indent(text: &str, idx: usize, anchor: &str) -> String {
    let line_start = text[..idx].rfind('\n').map(|p| p + 1).unwrap_or(0);
    let prefix = &text[line_start..idx];
    if !prefix.is_empty() && prefix.chars().all(|c| c == ' ' || c == '\t') {
        return prefix.to_string();
    }
    anchor
        .split('\n')
        .next()
        .unwrap_or("")
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn indent_lines(text: &str, prefix: &str) -> String {
    let mut out = String::new();
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if line.trim().is_empty() {
            out.push_str(line);
        } else {
            out.push_str(prefix);
            out.push_str(line);
        }
    }
    out
}

fn build_guarded_block(indent: &str, profile: &str, rule: &OverrideRule, bit: u32) -> String {
    let code = rule.code.as_deref().unwrap_or("");
    format!(
        "{indent}{begin}\n{indent}if (sfc_override_feature({bit}u)) {{\n{body}\n{indent}}}\n{indent}{end}",
        begin = marker_begin(profile, &rule.id),
        end = marker_end(profile, &rule.id),
        body = indent_lines(code.trim(), &format!("{indent}    ")),
    )
}

fn build_replaced_block(
    indent: &str,
    profile: &str,
    rule: &OverrideRule,
    bit: u32,
    anchor: &str,
) -> String {
    let replacement = rule.replacement.as_deref().unwrap_or("");
    let anchor_lines = anchor.trim_end_matches('\n');
    format!(
        "{indent}{begin}\n{indent}if (sfc_override_feature({bit}u)) {{\n{body}\n{indent}}} else {{\n{native}\n{indent}}}\n{indent}{end}",
        begin = marker_begin(profile, &rule.id),
        end = marker_end(profile, &rule.id),
        body = indent_lines(replacement.trim(), &format!("{indent}    ")),
        native = anchor_lines,
    )
}

fn write_atomic(path: &Path, data: &str) -> Result<(), String> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("fichier");
    let tmp = path.with_file_name(format!(".{file_name}.sfc-override.tmp"));
    fs::write(&tmp, data).map_err(|e| format!("écriture {} : {e}", tmp.display()))?;
    #[cfg(target_os = "windows")]
    let _ = fs::remove_file(path);
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("remplacement atomique de {} : {e}", path.display())
    })
}

/// Applique un profil au projet C déjà généré dans `out_dir` (idempotent).
///
/// Toutes les règles sont calculées en mémoire avant la moindre écriture :
/// en cas d'échec, le projet reste inchangé. Réappliquer le même profil sur
/// un projet déjà traité ne modifie rien et renvoie `already_applied = true`.
pub fn apply_overrides_to_project(
    out_dir: &Path,
    cart: &Cartridge,
    profile: &OverrideProfile,
) -> Result<OverrideReport, String> {
    profile.validate_structure()?;
    profile.validate_for_rom(cart)?;

    // Refuse un projet déjà modifié par un autre profil (fail-loud).
    let entries = fs::read_dir(out_dir)
        .map_err(|e| format!("lecture du projet {} : {e}", out_dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("c") {
            continue;
        }
        let text =
            fs::read_to_string(&path).map_err(|e| format!("lecture {} : {e}", path.display()))?;
        for id in marker_profile_ids(&text) {
            if id != profile.id {
                return Err(format!(
                    "le projet {} contient déjà les overrides du profil `{id}` ; régénérez le projet avant d'appliquer `{}`",
                    out_dir.display(),
                    profile.id
                ));
            }
        }
    }

    let mut files: BTreeMap<String, String> = BTreeMap::new();
    let mut modified: BTreeSet<String> = BTreeSet::new();
    let mut applied = 0usize;
    let mut skipped = 0usize;

    for rule in &profile.rules {
        if !files.contains_key(&rule.file) {
            let path = out_dir.join(&rule.file);
            let text = fs::read_to_string(&path).map_err(|e| {
                format!(
                    "règle `{}` : lecture du fichier cible {} impossible : {e}",
                    rule.id,
                    path.display()
                )
            })?;
            files.insert(rule.file.clone(), text);
        }
        let text = files.get(&rule.file).expect("fichier chargé").clone();
        let begin_marker = marker_begin(&profile.id, &rule.id);
        let end_marker = marker_end(&profile.id, &rule.id);
        let begin_count = count_occurrences(&text, &begin_marker);
        let end_count = count_occurrences(&text, &end_marker);
        match (begin_count, end_count) {
            (1, 1) => {
                if text.find(&begin_marker) > text.find(&end_marker) {
                    return Err(format!(
                        "règle `{}` : marqueurs d'override inversés dans {}",
                        rule.id, rule.file
                    ));
                }
                skipped += 1;
                continue;
            }
            (0, 0) => {}
            _ => {
                return Err(format!(
                    "règle `{}` : marqueurs d'override incohérents dans {} (début={begin_count}, fin={end_count}) ; régénérez le projet",
                    rule.id, rule.file
                ));
            }
        }
        let idx = find_unique(&text, &rule.anchor).map_err(|_| {
            let found = count_occurrences(&text, &rule.anchor);
            let preview: String = rule.anchor.chars().take(80).collect();
            format!(
                "règle `{}` : ancre introuvable ou ambiguë dans {} ({found} occurrence(s), 1 attendue) : `{}`",
                rule.id,
                rule.file,
                preview.replace('\n', "\\n")
            )
        })?;
        let indent = line_indent(&text, idx, &rule.anchor);
        let bit = profile.feature_index(&rule.feature);
        let new_text = match rule.kind {
            RuleKind::InsertBefore => {
                let block = build_guarded_block(&indent, &profile.id, rule, bit);
                format!("{}{block}\n{}", &text[..idx], &text[idx..])
            }
            RuleKind::InsertAfter => {
                let block = build_guarded_block(&indent, &profile.id, rule, bit);
                let end = idx + rule.anchor.len();
                if rule.anchor.ends_with('\n') {
                    format!("{}{block}\n{}", &text[..end], &text[end..])
                } else {
                    format!("{}\n{block}{}", &text[..end], &text[end..])
                }
            }
            RuleKind::Replace => {
                let block = build_replaced_block(&indent, &profile.id, rule, bit, &rule.anchor);
                let end = idx + rule.anchor.len();
                format!("{}{block}{}", &text[..idx], &text[end..])
            }
        };
        files.insert(rule.file.clone(), new_text);
        modified.insert(rule.file.clone());
        applied += 1;
    }

    // En-tête d'overrides : helpers propres au profil.
    let header_path = out_dir.join("sfc_overrides.h");
    let mut header = fs::read_to_string(&header_path)
        .map_err(|e| format!("lecture {} : {e}", header_path.display()))?;
    let mut header_changed = false;
    let own_header = marker_header(&profile.id);
    if count_occurrences(&header, &own_header) == 0 {
        for id in marker_profile_ids(&header) {
            if id != profile.id {
                return Err(format!(
                    "sfc_overrides.h contient déjà les overrides du profil `{id}` ; régénérez le projet avant d'appliquer `{}`",
                    profile.id
                ));
            }
        }
        let placeholder_count = count_occurrences(&header, PROFILE_PLACEHOLDER);
        if placeholder_count != 1 {
            return Err(format!(
                "sfc_overrides.h : marqueur de helpers introuvable ou ambigu ({placeholder_count})"
            ));
        }
        let replacement = if profile.helpers.trim().is_empty() {
            own_header.clone()
        } else {
            format!("{own_header}\n\n{}", profile.helpers.trim_end())
        };
        header = header.replacen(PROFILE_PLACEHOLDER, &replacement, 1);
        header_changed = true;
        modified.insert("sfc_overrides.h".to_string());
    }

    // Écritures atomiques uniquement après validation complète.
    for file in &modified {
        if file == "sfc_overrides.h" {
            if header_changed {
                write_atomic(&header_path, &header)?;
            }
        } else if let Some(text) = files.get(file) {
            write_atomic(&out_dir.join(file), text)?;
        }
    }

    let summary = profile.summary();
    let manifest_path = out_dir.join("manifest.json");
    if manifest_path.is_file() {
        let manifest_text = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("lecture {} : {e}", manifest_path.display()))?;
        let mut manifest: Manifest = serde_json::from_str(&manifest_text)
            .map_err(|e| format!("manifeste invalide {} : {e}", manifest_path.display()))?;
        if manifest.overrides.as_ref() != Some(&summary) {
            manifest.overrides = Some(summary.clone());
            let json = serde_json::to_string_pretty(&manifest)
                .map_err(|e| format!("sérialisation manifeste : {e}"))?;
            write_atomic(&manifest_path, &json)?;
        }
    }

    Ok(OverrideReport {
        profile_id: profile.id.clone(),
        rules_applied: applied,
        rules_skipped: skipped,
        already_applied: applied == 0,
        files_modified: modified.into_iter().collect(),
        summary,
    })
}

/// Contrôle d'agrégation pour les usages de test : hash SHA-256 de la ROM.
pub fn rom_sha256_hex(cart: &Cartridge) -> String {
    to_hex(&hash_db::sha256(&cart.rom))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::generate_c;
    use crate::compile::recompile_cart;

    fn test_cart() -> Cartridge {
        // ROM LoROM synthétique minimale (aucun contenu commercial).
        let mut rom = vec![0u8; 0x8000];
        rom[..6].copy_from_slice(&[0xA9, 0x0F, 0x8D, 0x00, 0x21, 0xEA]);
        let h = &mut rom[0x7FC0..0x8000];
        h[..8].copy_from_slice(b"OVR TEST");
        h[0x15] = 0x20;
        h[0x17] = 0x05;
        h[0x19] = 0x01;
        h[0x3C..0x3E].copy_from_slice(&0x8000u16.to_le_bytes());
        Cartridge::from_bytes(rom).expect("cartouche synthétique valide")
    }

    fn test_profile(cart: &Cartridge) -> OverrideProfile {
        let fnv = format!("{:016x}", fnv1a64(&cart.rom));
        OverrideProfile {
            format_version: OVERRIDES_FORMAT_VERSION,
            codegen_version: CODEGEN_VERSION,
            abi_version: ABI_VERSION,
            id: "test-prof".to_string(),
            rom: RomSelector {
                fnv1a64: fnv,
                len: Some(cart.rom.len() as u64),
                sha256: None,
            },
            description: "profil de test".to_string(),
            features: vec!["demo".to_string(), "spawn-test".to_string()],
            helpers: String::new(),
            gates: Vec::new(),
            rules: vec![OverrideRule {
                id: "add-note".to_string(),
                feature: "demo".to_string(),
                kind: RuleKind::Replace,
                file: "bank_00_0.c".to_string(),
                anchor: "    sfc_exec_readop(cpu, rt, SFC_OP_LDA, SFC_MODE_IMM);".to_string(),
                code: None,
                replacement: Some("cpu->a = (uint16_t)(cpu->a + sfc_ws_extra());".to_string()),
            }],
        }
    }

    fn temp_project(tag: &str) -> (PathBuf, Cartridge) {
        let dir =
            std::env::temp_dir().join(format!("sfcrecomp_overrides_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cart = test_cart();
        generate_c(&cart, &dir, "libsfc_game.so").expect("génération C");
        (dir, cart)
    }

    #[test]
    fn json_roundtrip_and_validation() {
        let cart = test_cart();
        let profile = test_profile(&cart);
        let json = serde_json::to_string_pretty(&profile).unwrap();
        let parsed = OverrideProfile::from_json(&json).expect("profil valide");
        assert_eq!(parsed, profile);
        let mut bad = profile.clone();
        bad.codegen_version += 1;
        assert!(bad.validate_structure().is_err());
        let mut bad = profile.clone();
        bad.rules[0].feature = "inconnue".to_string();
        assert!(bad.validate_structure().is_err());
        let mut bad = profile.clone();
        bad.rules[0].file = "../evil.c".to_string();
        assert!(bad.validate_structure().is_err());
        let mut bad = profile.clone();
        bad.features.push("spawn_test".to_string());
        // `spawn-test` et `spawn_test` produisent la même variable d'env.
        assert!(bad.validate_structure().is_err());
        let mut other = cart.clone();
        other.rom[0] ^= 0xFF;
        assert!(profile.validate_for_rom(&other).is_err());
        assert_eq!(feature_env_var("spawn-test"), "SFCRECOMP_WS_SPAWN_TEST");
    }

    #[test]
    fn gates_validate_and_serialize_in_summary() {
        let cart = test_cart();
        let mut profile = test_profile(&cart);
        profile.gates = vec![SceneGate {
            feature: "demo".to_string(),
            all: vec![
                GateCondition::Wram8 {
                    addr: "7E0010".to_string(),
                    op: GateOp::Eq,
                    value: 1,
                },
                GateCondition::BgMode {
                    op: GateOp::Eq,
                    value: 7,
                },
            ],
        }];
        let json = serde_json::to_string(&profile).unwrap();
        let parsed = OverrideProfile::from_json(&json).expect("profil avec porte valide");
        assert_eq!(parsed, profile);
        let summary = profile.summary();
        assert_eq!(summary.gates.len(), 1);
        assert_eq!(summary.gates[0].feature, "demo");

        let mut bad = profile.clone();
        bad.gates[0].all.clear();
        assert!(bad.validate_structure().is_err());
        let mut bad = profile.clone();
        bad.gates[0].feature = "inconnue".to_string();
        assert!(bad.validate_structure().is_err());
        let mut bad = profile.clone();
        bad.gates.push(bad.gates[0].clone());
        assert!(bad.validate_structure().is_err());
        let mut bad = profile.clone();
        bad.gates[0].all = vec![GateCondition::Wram16 {
            addr: "7F:FFFF".to_string(),
            op: GateOp::Eq,
            value: 0,
        }];
        assert!(bad.validate_structure().is_err());
        let mut bad = profile;
        bad.gates[0].all = vec![GateCondition::BgMode {
            op: GateOp::Eq,
            value: 9,
        }];
        assert!(bad.validate_structure().is_err());

        // Clé canonique `bg_mode`, alias historique `bgmode` accepté en entrée.
        let canonical: GateCondition =
            serde_json::from_str(r#"{"kind":"bg_mode","op":"eq","value":1}"#).unwrap();
        let alias: GateCondition =
            serde_json::from_str(r#"{"kind":"bgmode","op":"eq","value":1}"#).unwrap();
        assert_eq!(alias, canonical);
        assert!(
            serde_json::to_string(&alias)
                .unwrap()
                .contains("\"kind\":\"bg_mode\"")
        );
    }

    #[test]
    fn apply_is_idempotent_and_marks_manifest() {
        let (dir, cart) = temp_project("idem");
        let profile = test_profile(&cart);
        let first = apply_overrides_to_project(&dir, &cart, &profile).expect("application");
        assert_eq!(first.rules_applied, 1);
        assert_eq!(first.rules_skipped, 0);
        assert!(!first.already_applied);
        let bank = fs::read_to_string(dir.join("bank_00_0.c")).unwrap();
        assert!(bank.contains("/* SFC_OVERRIDE_BEGIN:test-prof:add-note */"));
        assert!(bank.contains("if (sfc_override_feature(0u)) {"));
        assert!(bank.contains("} else {"));
        assert!(bank.contains("/* SFC_OVERRIDE_END:test-prof:add-note */"));
        let header = fs::read_to_string(dir.join("sfc_overrides.h")).unwrap();
        assert!(header.contains("/* SFC_OVERRIDE_HEADER:test-prof */"));
        let manifest: Manifest =
            serde_json::from_str(&fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest.overrides.as_ref().unwrap().profile_id, "test-prof");

        let second = apply_overrides_to_project(&dir, &cart, &profile).expect("réapplication");
        assert_eq!(second.rules_applied, 0);
        assert_eq!(second.rules_skipped, 1);
        assert!(second.already_applied);
        assert_eq!(fs::read_to_string(dir.join("bank_00_0.c")).unwrap(), bank);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fail_loud_on_missing_and_ambiguous_anchor_without_partial_write() {
        let (dir, cart) = temp_project("anchor");
        let before = fs::read_to_string(dir.join("bank_00_0.c")).unwrap();
        let mut profile = test_profile(&cart);
        profile.rules[0].anchor = "ancre-absente".to_string();
        let err = apply_overrides_to_project(&dir, &cart, &profile).unwrap_err();
        assert!(err.contains("introuvable ou ambiguë"), "{err}");
        assert_eq!(fs::read_to_string(dir.join("bank_00_0.c")).unwrap(), before);

        profile.rules[0].anchor = "    if (*rt->nmi_pending".to_string();
        let err = apply_overrides_to_project(&dir, &cart, &profile).unwrap_err();
        assert!(err.contains("occurrence(s)"), "{err}");
        assert_eq!(fs::read_to_string(dir.join("bank_00_0.c")).unwrap(), before);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_foreign_profile_and_bad_versions() {
        let (dir, cart) = temp_project("foreign");
        let profile = test_profile(&cart);
        apply_overrides_to_project(&dir, &cart, &profile).expect("application");
        let mut other = profile.clone();
        other.id = "autre-prof".to_string();
        let err = apply_overrides_to_project(&dir, &cart, &other).unwrap_err();
        assert!(err.contains("contient déjà"), "{err}");
        let mut bad = profile.clone();
        bad.format_version = 99;
        assert!(bad.validate_structure().is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn guarded_replace_contains_native_branch() {
        let (dir, cart) = temp_project("replace");
        let profile = test_profile(&cart);
        apply_overrides_to_project(&dir, &cart, &profile).unwrap();
        let bank = fs::read_to_string(dir.join("bank_00_0.c")).unwrap();
        let begin = bank
            .find("/* SFC_OVERRIDE_BEGIN:test-prof:add-note */")
            .unwrap();
        let end = bank
            .find("/* SFC_OVERRIDE_END:test-prof:add-note */")
            .unwrap();
        let region = &bank[begin..end];
        assert!(region.contains("sfc_exec_readop(cpu, rt, SFC_OP_LDA, SFC_MODE_IMM);"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recompile_with_override_builds_library() {
        let dir =
            std::env::temp_dir().join(format!("sfcrecomp_overrides_build_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cart = test_cart();
        let profile = test_profile(&cart);
        let report = crate::compile::recompile_cart_with_profile(&cart, &dir, Some(&profile))
            .expect("recompile avec profil");
        assert!(report.library_path.is_file());
        let ov = report.manifest.overrides.expect("résumé overrides");
        assert_eq!(ov.profile_id, "test-prof");
        assert_eq!(ov.rules, vec!["add-note".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vanilla_recompile_has_no_overrides() {
        let dir = std::env::temp_dir().join(format!(
            "sfcrecomp_overrides_vanilla_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let cart = test_cart();
        let report = recompile_cart(&cart, &dir).expect("recompile vanilla");
        assert!(report.manifest.overrides.is_none());
        assert!(dir.join("sfc_overrides.h").is_file());
        let _ = fs::remove_dir_all(&dir);
    }
}
