//! Interface graphique « option A » : UI immédiate SDL3 en Rust.
//!
//! Bibliothèque virtualisée (scan récursif, recherche, filtres
//! région/favoris, tri), fiche détails avec lancement de jeu, récompilation C11
//! en arrière-plan, page Réglages (réglages globaux existants) et retour à la
//! bibliothèque sur Échap. Chargeur SDL3 dynamique, polices libres embarquées
//! (module `text`), rendu vectoriel par rectangles ; les jaquettes sont des
//! illustrations procédurales (aucune image copyrightée dans le dépôt).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use sfcrecomp_core::Snes;
use sfcrecomp_core::cartridge::{Cartridge, Coprocessor};
use sfcrecomp_core::hash_db::{RomDatabase, RomIdentity, crc32};
use sfcrecomp_core::rom_patch::{apply_patch, discover_patch};
use sfcrecomp_core::widescreen::{
    BgWs, WidescreenConfig, WsIgnoreWindow, WsMarker, WsMarkerKind, WsMode, WsObj, discover_bso,
    parse_bso,
};

mod home;
mod settings_page;

use settings_page::{Nav, SettingsView};

use self::home::{ADD_FOLDER, FILTERS, Filter, Sort};
use super::gl::Shape;
use super::text::{Face, TextStyle, display_text, fit_text, text_width};
use super::{DebugPage, DebugVramFormat, FRect, Frontend, InputDevice, SDL_EVENT_QUIT};

// Scancodes SDL3 utilisés par la bibliothèque.
const SC_E: c_int = 8;
const SC_F: c_int = 9;
const SC_J: c_int = 13;
const SC_P: c_int = 19;
const SC_S: c_int = 22;
const SC_T: c_int = 23;
const SC_R: c_int = 21;
const SC_RETURN: c_int = 40;
const SC_ESCAPE: c_int = 41;
const SC_BACKSPACE: c_int = 42;
const SC_TAB: c_int = 43;
const SC_HOME: c_int = 74;
const SC_PAGEUP: c_int = 75;
const SC_END: c_int = 77;
const SC_PAGEDOWN: c_int = 78;
const SC_RIGHT: c_int = 79;
const SC_LEFT: c_int = 80;
const SC_DOWN: c_int = 81;
const SC_UP: c_int = 82;

const SDL_EVENT_TEXT_INPUT: u32 = 0x303;
const SDL_EVENT_MOUSE_BUTTON_DOWN: u32 = 0x401;
const SDL_EVENT_MOUSE_WHEEL: u32 = 0x403;

#[repr(C)]
struct UiTextInputEvent {
    ty: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    _pad: u32,
    text: *const c_char,
}

#[repr(C)]
struct UiMouseButtonEvent {
    ty: u32,
    reserved: u32,
    timestamp: u64,
    window_id: u32,
    which: u32,
    button: u8,
    down: u8,
    clicks: u8,
    padding: u8,
    x: f32,
    y: f32,
}

// Palette de l'interface (sombre, proche de la maquette validée).
const C_ACCENT: (u8, u8, u8) = (245, 197, 66);

const STYLE_BODY: TextStyle = TextStyle::new(18.0, Face::Regular);
const STYLE_HEADING: TextStyle = TextStyle::new(24.0, Face::Title);
const STYLE_SMALL: TextStyle = TextStyle::new(15.5, Face::Regular);

/// Hauteur logique de la fenêtre : l'interface suit la taille réelle.
const UI_HEIGHT: f32 = 800.0;

fn ui_scale(window_h: i32) -> f32 {
    (window_h as f32 / UI_HEIGHT).max(0.35)
}

fn epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

type PipelineCard = (&'static str, String, &'static str, (u8, u8, u8));

fn fold_ascii(c: char) -> char {
    match c {
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'A',
        'Ç' | 'ç' => 'C',
        'È' | 'É' | 'Ê' | 'Ë' | 'è' | 'é' | 'ê' | 'ë' => 'E',
        'Ì' | 'Í' | 'Î' | 'Ï' | 'ì' | 'í' | 'î' | 'ï' => 'I',
        'Ñ' | 'ñ' => 'N',
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'O',
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'ù' | 'ú' | 'û' | 'ü' => 'U',
        'Ý' | 'ý' | 'ÿ' => 'Y',
        'Œ' | 'œ' => 'O',
        'Æ' | 'æ' => 'A',
        c if c.is_ascii_graphic() || c == ' ' => c.to_ascii_uppercase(),
        _ => '?',
    }
}

fn search_key(s: &str) -> String {
    s.chars()
        .map(|c| fold_ascii(c).to_ascii_lowercase())
        .collect()
}

/// Région déduite des tags GoodTools entre parenthèses.
fn region_from_name(name: &str) -> &'static str {
    const US: &[&str] = &["U", "US", "USA"];
    const EU: &[&str] = &[
        "E", "F", "G", "S", "I", "D", "NL", "SW", "NO", "DA", "FI", "P", "RUS", "EU", "UK", "A",
        "B",
    ];
    const JP: &[&str] = &["J", "JP", "JPN", "JAPAN"];
    let mut tokens = Vec::new();
    let mut rest = name;
    while let Some(start) = rest.find('(') {
        let after = &rest[start + 1..];
        let Some(end) = after.find(')') else { break };
        let tag = after[..end].to_ascii_uppercase();
        for part in tag.split(|c: char| c.is_whitespace() || matches!(c, ',' | '/' | '+' | '-')) {
            if !part.is_empty() {
                tokens.push(part.to_string());
            }
        }
        rest = &after[end + 1..];
    }
    if tokens.iter().any(|t| US.contains(&t.as_str())) {
        return "USA";
    }
    if tokens.iter().any(|t| EU.contains(&t.as_str())) {
        return "EUROPE";
    }
    if tokens.iter().any(|t| JP.contains(&t.as_str())) {
        return "JAPON";
    }
    "AUTRES"
}

#[derive(Debug, Clone)]
struct LibraryEntry {
    path: PathBuf,
    name_display: String,
    search_key: String,
    region: &'static str,
    size: u64,
    seed: u64,
}

#[derive(Debug, Clone, Default)]
struct LibraryPrefs {
    dirs: Vec<PathBuf>,
    favorites: BTreeSet<String>,
    /// Projets C11 choisis manuellement : clé = chemin ROM, valeur = dossier
    /// du projet ou `""` pour forcer l'interpréteur.
    projects: BTreeMap<String, String>,
    /// Dernière partie de chaque jeu (secondes depuis 1970).
    recent: BTreeMap<String, u64>,
}

impl LibraryPrefs {
    fn from_text(text: &str) -> Self {
        let mut prefs = Self::default();
        for raw in text.lines() {
            // Les lignes `proj=` peuvent finir par une tabulation suivie d'une
            // valeur vide (interpréteur forcé) : ne pas rogner la fin.
            if let Some(v) = raw.strip_prefix("proj=") {
                if let Some((rom, dir)) = v.split_once('\t') {
                    if !rom.is_empty() {
                        prefs.projects.insert(rom.to_string(), dir.to_string());
                    }
                }
                continue;
            }
            if let Some(v) = raw.strip_prefix("recent=") {
                if let Some((at, rom)) = v.split_once('\t') {
                    if let Ok(at) = at.parse() {
                        prefs.recent.insert(rom.to_string(), at);
                    }
                }
                continue;
            }
            let line = raw.trim();
            if let Some(v) = line.strip_prefix("dir=") {
                if !v.is_empty() && !prefs.dirs.iter().any(|d| d == Path::new(v)) {
                    prefs.dirs.push(PathBuf::from(v));
                }
            } else if let Some(v) = line.strip_prefix("fav=") {
                if !v.is_empty() {
                    prefs.favorites.insert(v.to_string());
                }
            }
        }
        prefs
    }

    fn to_text(&self) -> String {
        let mut out = String::new();
        for d in &self.dirs {
            out.push_str("dir=");
            out.push_str(&d.to_string_lossy());
            out.push('\n');
        }
        for f in &self.favorites {
            out.push_str("fav=");
            out.push_str(f);
            out.push('\n');
        }
        for (rom, dir) in &self.projects {
            out.push_str("proj=");
            out.push_str(rom);
            out.push('\t');
            out.push_str(dir);
            out.push('\n');
        }
        for (rom, at) in &self.recent {
            out.push_str(&format!("recent={at}\t{rom}\n"));
        }
        out
    }

    fn path() -> Option<PathBuf> {
        crate::config_path().map(|p| p.with_file_name("library.conf"))
    }

    fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        match fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::default(),
        }
    }

    fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, self.to_text());
    }
}

fn walk_roms(dir: &Path, depth: usize, out: &mut BTreeSet<PathBuf>) {
    if depth > 8 {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    for entry in read.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name == "tmp" || name == "_tmp" {
                continue;
            }
            walk_roms(&path, depth + 1, out);
        } else if ft.is_file() || (ft.is_symlink() && path.is_file()) {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "sfc" || ext == "smc" {
                out.insert(path);
            }
        }
    }
}

fn path_seed(path: &Path) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in path.to_string_lossy().as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn scan_library(dirs: &[PathBuf]) -> Vec<LibraryEntry> {
    let mut paths = BTreeSet::new();
    for dir in dirs {
        walk_roms(dir, 0, &mut paths);
    }
    let mut entries: Vec<LibraryEntry> = paths
        .into_iter()
        .filter_map(|path| {
            let metadata = fs::metadata(&path).ok()?;
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("?")
                .to_string();
            let region = region_from_name(&stem);
            Some(LibraryEntry {
                name_display: display_text(&stem),
                search_key: search_key(&stem),
                seed: path_seed(&path),
                path,
                region,
                size: metadata.len(),
            })
        })
        .collect();
    entries.sort_by(|a, b| {
        a.search_key
            .cmp(&b.search_key)
            .then_with(|| a.path.cmp(&b.path))
    });
    entries
}

fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} Mo", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} Ko", bytes / 1024)
    } else {
        format!("{bytes} o")
    }
}

fn format_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// État d'un jeu affiché dans la grille, calculé hors du dessin.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct EntryFlags {
    /// Un projet C existe et sera utilisé.
    compiled: bool,
    /// Un projet C existe, même si l'interpréteur est choisi.
    available: bool,
    /// Un réglage d'écran large est présent.
    wide: bool,
}

fn entry_flags(rom: &Path, prefs: &LibraryPrefs) -> EntryFlags {
    let compiled = effective_project_dir(rom, prefs).is_some();
    EntryFlags {
        compiled,
        available: compiled
            || compiled_project_dir(rom).is_some_and(|d| d.join("manifest.json").is_file()),
        wide: discover_bso(rom).is_some(),
    }
}

#[derive(Debug, Default)]
struct DetailInfo {
    title: String,
    mapping: String,
    checksum: String,
    crc32: String,
    dat: String,
    bso: bool,
    bso_summary: String,
    patch: String,
    /// Puce de la cartouche, prise en charge ou non.
    chip: Option<String>,
    /// Raison pour laquelle le jeu ne peut pas être lancé.
    problem: Option<String>,
    seed: u64,
}

fn bso_width_label(width: u16) -> String {
    match width {
        48 => "16:9".to_string(),
        64 => "2:1".to_string(),
        96 => "21:9".to_string(),
        128 => "24:9".to_string(),
        w if w > 200 => {
            let ratio = w / 100;
            let frac = w % 100;
            if frac == 0 {
                format!("{ratio}:1")
            } else {
                format!("{ratio}:{frac}")
            }
        }
        w => format!("{w} col."),
    }
}

fn bso_summary_from_config(cfg: &sfcrecomp_core::widescreen::WidescreenConfig) -> (bool, String) {
    use sfcrecomp_core::widescreen::WsMode;
    match cfg.mode {
        WsMode::None => (false, "Désactivé".to_string()),
        WsMode::Mode7 => (true, format!("Mode 7 ({})", bso_width_label(cfg.width))),
        WsMode::All => (
            true,
            format!("Toutes scènes ({})", bso_width_label(cfg.width)),
        ),
    }
}

/// Charge le DAT local optionnel indiqué par `SFCRECOMP_DAT` (fichier XML
/// No-Intro/Redump ou TSV, jamais embarqué dans le dépôt). Renvoie la base et
/// une note affichée dans la fiche quand aucune correspondance n'est possible.
fn load_local_dat(chosen: Option<&Path>) -> (Option<RomDatabase>, String) {
    let forced = std::env::var_os("SFCRECOMP_DAT").filter(|v| !v.is_empty());
    let Some(path) = forced.map(PathBuf::from).or(chosen.map(Path::to_path_buf)) else {
        return (None, "Non configuré".to_string());
    };
    match RomDatabase::from_file(&path) {
        Ok(db) => (Some(db), String::new()),
        Err(e) => {
            eprintln!("sfcrecomp: DAT local ignoré ({}) : {e}", path.display());
            (None, "DAT illisible".to_string())
        }
    }
}

/// Libellé de la ligne DAT : jeu correspondant (badge vert) ou note
/// (`Non configuré`, `DAT illisible`, `Aucune correspondance`).
fn dat_label(
    db: Option<&RomDatabase>,
    identity: Option<&RomIdentity>,
    note: &str,
) -> (String, bool) {
    match (db, identity) {
        (Some(db), Some(id)) => match db.lookup(id) {
            Some(entry) if !entry.game.trim().is_empty() => (entry.game.trim().to_string(), true),
            Some(entry) => (entry.rom_name.trim().to_string(), true),
            None => ("Aucune correspondance".to_string(), false),
        },
        _ => (note.to_string(), false),
    }
}

fn compiled_project_dir(rom: &Path) -> Option<PathBuf> {
    let config = crate::config_path()?;
    let base = config.parent()?.join("recompiled");
    let raw_stem = rom.file_stem().and_then(|s| s.to_str()).unwrap_or("rom");
    let stem: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    let h = path_seed(rom) as u32;
    Some(base.join(format!("{stem}-{h:08x}")))
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    a == b
        || match (a.canonicalize(), b.canonicalize()) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
}

fn rom_pref_key(rom: &Path) -> String {
    rom.to_string_lossy().into_owned()
}

/// Projet C11 effectif pour cette ROM : choix manuel (dossier ou interpréteur
/// forcé via `""`), sinon projet par défaut du pipeline s'il existe.
fn effective_project_dir(rom: &Path, prefs: &LibraryPrefs) -> Option<PathBuf> {
    let key = rom_pref_key(rom);
    match prefs.projects.get(&key).map(String::as_str) {
        Some("") => None,
        Some(dir) => {
            let path = PathBuf::from(dir);
            path.join("manifest.json").is_file().then_some(path)
        }
        None => compiled_project_dir(rom).filter(|d| d.join("manifest.json").is_file()),
    }
}

fn recompile_log_path_for(rom: &Path, prefs: &LibraryPrefs) -> Option<PathBuf> {
    effective_project_dir(rom, prefs).map(|d| d.join("recompile.log"))
}

/// Écrit le journal de recompilation dans `<projet>/recompile.log`.
fn write_recompile_log(out_dir: &Path, logs: &[String]) -> std::io::Result<PathBuf> {
    fs::create_dir_all(out_dir)?;
    let path = out_dir.join("recompile.log");
    fs::write(&path, format!("{}\n", logs.join("\n")))?;
    Ok(path)
}

/// Lit un journal de recompilation (plafonné aux 2000 dernières lignes).
fn read_log_lines(path: &Path) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("lecture journal {} : {e}", path.display()))?;
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).collect();
    if lines.is_empty() {
        lines.push("(journal vide)".to_string());
    }
    const MAX_LINES: usize = 2000;
    if lines.len() > MAX_LINES {
        lines = lines.split_off(lines.len() - MAX_LINES);
    }
    Ok(lines)
}

/// Ajoute une ROM à la file de recompilation si elle n'y est pas déjà.
fn queue_recompile_entry(queue: &mut VecDeque<(PathBuf, String)>, rom: &Path, name: &str) -> bool {
    if queue.iter().any(|(p, _)| p == rom) {
        return false;
    }
    queue.push_back((rom.to_path_buf(), name.to_string()));
    true
}

/// Libellé compact du badge d'état de recompilation dans l'en-tête.
fn recompile_badge_label(percent: u8, queued: usize) -> String {
    if queued > 0 {
        format!("AOT {}% (+{queued})", percent.min(100))
    } else {
        format!("AOT {}%", percent.min(100))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectSummary {
    title: String,
    hash: String,
    rom_len: u64,
    abi_version: u32,
    blocks: usize,
}

fn json_string_field(text: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)?;
    let rest = &text[start + needle.len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                other => out.push(other),
            },
            _ => out.push(c),
        }
    }
    None
}

fn json_u64_field(text: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\"");
    let start = text.find(&needle)?;
    let rest = &text[start + needle.len()..];
    let colon = rest.find(':')?;
    let rest = rest[colon + 1..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn read_project_summary(dir: &Path) -> Option<ProjectSummary> {
    let text = fs::read_to_string(dir.join("manifest.json")).ok()?;
    let title = json_string_field(&text, "title").unwrap_or_else(|| "?".to_string());
    let hash = json_string_field(&text, "rom_fnv1a64")?;
    let rom_len = json_u64_field(&text, "rom_len")?;
    let abi_version = json_u64_field(&text, "abi_version").unwrap_or(0) as u32;
    let blocks = text.matches("\"function\"").count();
    Some(ProjectSummary {
        title,
        hash,
        rom_len,
        abi_version,
        blocks,
    })
}

#[derive(Debug, Clone)]
enum ProjectChoiceKind {
    Auto,
    Interpreter,
    Project { dir: PathBuf, compatible: bool },
}

type ProjectBadge = (String, (u8, u8, u8), (u8, u8, u8));

#[derive(Debug, Clone)]
struct ProjectChoice {
    label: String,
    detail: String,
    badge: Option<ProjectBadge>,
    kind: ProjectChoiceKind,
    current: bool,
}

struct ProjectPickerState {
    rom: PathBuf,
    title: String,
    choices: Vec<ProjectChoice>,
    selected: usize,
    scroll: usize,
    hits: Vec<Hit>,
    hit_use: Option<Hit>,
    hit_cancel: Option<Hit>,
    hit_close: Option<Hit>,
}

struct LogViewerState {
    title: String,
    path: PathBuf,
    lines: Vec<String>,
    scroll: usize,
    hit_close: Option<Hit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibView {
    Library,
    Settings,
}

#[derive(Debug, Clone, Copy)]
struct Hit {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    idx: usize,
}

impl Hit {
    fn new(x: f32, y: f32, w: f32, h: f32, idx: usize) -> Self {
        Self {
            x0: x,
            y0: y,
            x1: x + w,
            y1: y + h,
            idx,
        }
    }

    /// Indice de la zone sous le pointeur.
    fn find(hits: &[Hit], x: f32, y: f32) -> Option<usize> {
        hits.iter().find(|h| h.contains(x, y)).map(|h| h.idx)
    }

    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

#[derive(Debug, Clone)]
struct RecompileOutcome {
    library: String,
    compiler: String,
}

enum RecompileMsg {
    Progress(sfcrecomp_recomp::RecompileProgress),
    Done(Result<RecompileOutcome, String>),
}

struct RecompileJob {
    rx: Receiver<RecompileMsg>,
    cancel: Arc<AtomicBool>,
    started: Instant,
    rom: PathBuf,
    name: String,
    progress: sfcrecomp_recomp::RecompileProgress,
    logs: Vec<String>,
    finished: Option<Result<RecompileOutcome, String>>,
    elapsed: Option<f32>,
}

impl RecompileJob {
    fn is_running(&self) -> bool {
        self.finished.is_none()
    }
}

struct LibraryState {
    prefs: LibraryPrefs,
    entries: Vec<LibraryEntry>,
    filtered: Vec<usize>,
    selected: usize,
    scroll_row: usize,
    search: String,
    search_display: String,
    search_focused: bool,
    pending_text: String,
    /// Indice dans [`FILTERS`].
    filter: usize,
    sort: Sort,
    /// Un élément par entrée de `entries`.
    flags: Vec<EntryFlags>,
    view: LibView,
    settings: SettingsView,
    status: String,
    status_error: bool,
    status_until: Option<Instant>,
    detail: Option<DetailInfo>,
    detail_for: Option<usize>,
    hit_cards: Vec<Hit>,
    hit_sidebar: Vec<Hit>,
    hit_play: Option<Hit>,
    hit_recompile: Option<Hit>,
    hit_sort: Option<Hit>,
    hit_search: Option<Hit>,
    hit_tabs: Vec<Hit>,
    ui_k: f32,
    grid_cols: usize,
    grid_rows: usize,
    pending_click: Option<(f32, f32)>,
    last_click: Option<(Instant, usize)>,
    hover: Option<(f32, f32)>,
    prev_keys: u32,
    prev_pad: u16,
    recompile_job: Option<RecompileJob>,
    recompile_queue: VecDeque<(PathBuf, String)>,
    pipeline_open: bool,
    pipeline_show_logs: bool,
    hit_pipeline_close: Option<Hit>,
    hit_pipeline_cancel: Option<Hit>,
    hit_pipeline_logs: Option<Hit>,
    bso_editor: Option<BsoEditorState>,
    hit_bso: Option<Hit>,
    hit_projects: Option<Hit>,
    hit_engine: [Option<Hit>; 2],
    log_viewer: Option<LogViewerState>,
    project_picker: Option<ProjectPickerState>,
    /// Base d'identification locale optionnelle (`SFCRECOMP_DAT`).
    dat: Option<RomDatabase>,
    dat_note: String,
    frames: u64,
}

const BSO_EDITOR_ROWS: usize = 13;

#[derive(Debug, Clone)]
struct BsoEditorState {
    rom: PathBuf,
    title: String,
    config: WidescreenConfig,
    selected: usize,
    hits: Vec<Hit>,
    hit_save: Option<Hit>,
    hit_cancel: Option<Hit>,
    hit_close: Option<Hit>,
    message: Option<String>,
}

fn cycle_choice<T: Copy + PartialEq>(choices: &[T], current: T, dir: i32) -> T {
    let idx = choices
        .iter()
        .position(|x| *x == current)
        .unwrap_or_else(|| {
            if dir >= 0 {
                0
            } else {
                choices.len().saturating_sub(1)
            }
        });
    let next = (idx as i32 + dir).rem_euclid(choices.len() as i32) as usize;
    choices[next]
}

fn bso_width_choices(current: u16) -> Vec<u16> {
    let mut out = vec![0u16, 48, 64, 96, 128, 201, 1609, 2109];
    if !out.contains(&current) {
        out.push(current);
    }
    out
}

fn bso_editor_width_label(width: u16) -> String {
    match width {
        0 => "Natif (0)".to_string(),
        48 => "48 col. (352x224)".to_string(),
        64 => "64 col. (384x224)".to_string(),
        96 => "96 col. (448x224)".to_string(),
        128 => "128 col. (512x224)".to_string(),
        201 => "Ratio 2:1 (W=201)".to_string(),
        1609 => "Ratio 16:9 (W=1609)".to_string(),
        2109 => "Ratio 21:9 (W=2109)".to_string(),
        w => format!("Valeur W={w}"),
    }
}

const BSO_BG_POLICIES: [BgWs; 17] = [
    BgWs::Off,
    BgWs::On,
    BgWs::AutoHorVer,
    BgWs::AutoHor,
    BgWs::AfterLine(40),
    BgWs::AfterLine(80),
    BgWs::AfterLine(120),
    BgWs::AfterLine(160),
    BgWs::AfterLine(200),
    BgWs::BeforeLine(40),
    BgWs::BeforeLine(80),
    BgWs::BeforeLine(120),
    BgWs::BeforeLine(160),
    BgWs::BeforeLine(200),
    BgWs::Crop,
    BgWs::CropAuto,
    BgWs::Disable,
];

fn bso_bg_choices(current: BgWs) -> Vec<BgWs> {
    let mut out = BSO_BG_POLICIES.to_vec();
    if !out.contains(&current) {
        out.push(current);
    }
    out
}

fn bso_bg_label(policy: BgWs) -> String {
    match policy {
        BgWs::Off => "Off".to_string(),
        BgWs::On => "On".to_string(),
        BgWs::AutoHorVer => "Auto H+V".to_string(),
        BgWs::AutoHor => "Auto H".to_string(),
        BgWs::Crop => "Crop".to_string(),
        BgWs::CropAuto => "CropAuto".to_string(),
        BgWs::Disable => "Désactivée".to_string(),
        BgWs::BeforeLine(n) => format!("Avant ligne {n}"),
        BgWs::AfterLine(n) => format!("Après ligne {n}"),
    }
}

fn bso_marker_to_value(marker: WsMarker) -> u32 {
    match marker.kind {
        WsMarkerKind::Off => 0,
        WsMarkerKind::Lines => u32::from(marker.alpha.clamp(1, 10)),
        WsMarkerKind::Darken => 10 + u32::from(marker.alpha.clamp(1, 10)),
    }
}

fn bso_marker_from_value(value: u32) -> WsMarker {
    match value {
        1..=10 => WsMarker {
            kind: WsMarkerKind::Lines,
            alpha: value as u8,
        },
        11..=20 => WsMarker {
            kind: WsMarkerKind::Darken,
            alpha: (value - 10) as u8,
        },
        _ => WsMarker::default(),
    }
}

fn bso_marker_label(marker: WsMarker) -> String {
    match marker.kind {
        WsMarkerKind::Off => "Off".to_string(),
        WsMarkerKind::Lines => format!("Lignes (alpha {})", marker.alpha),
        WsMarkerKind::Darken => format!("Assombri (alpha {})", marker.alpha),
    }
}

fn bso_row_label(row: usize) -> &'static str {
    match row {
        0 => "Mode d'extension (w)",
        1 => "Largeur / ratio (W)",
        2 => "Sprites marges (s)",
        3 => "BG1 (b)",
        4 => "BG2 (B)",
        5 => "BG3 (c)",
        6 => "BG4 (C)",
        7 => "Fenêtres marges (i)",
        8 => "Repli fenêtres (I)",
        9 => "Stretch fenêtres (S)",
        10 => "Overscan (o)",
        11 => "PAR 8:7 (p)",
        _ => "Marqueur marges (m)",
    }
}

fn bso_row_value(cfg: &WidescreenConfig, row: usize) -> String {
    match row {
        0 => match cfg.mode {
            WsMode::None => "Désactivé (4:3)",
            WsMode::Mode7 => "Mode 7",
            WsMode::All => "Toutes scènes",
        }
        .to_string(),
        1 => bso_editor_width_label(cfg.width),
        2 => match cfg.sprites {
            WsObj::Safe => "Safe (0)",
            WsObj::Unsafe => "Unsafe (1)",
            WsObj::Clip => "Clip (2)",
        }
        .to_string(),
        3..=6 => bso_bg_label(cfg.bg[row - 3]),
        7 => match cfg.ignore_window {
            WsIgnoreWindow::None => "Aucune (0)",
            WsIgnoreWindow::Outside => "Outside (1)",
            WsIgnoreWindow::OutsideAlways => "Outside+always (2)",
            WsIgnoreWindow::All => "Toutes (3)",
        }
        .to_string(),
        8 => format!("{}", cfg.fallback_x),
        9 => if cfg.stretch_window { "Oui" } else { "Non" }.to_string(),
        10 => if cfg.overscan { "Oui" } else { "Non" }.to_string(),
        11 => if cfg.pixel_aspect { "Oui" } else { "Non" }.to_string(),
        _ => bso_marker_label(cfg.marker),
    }
}

fn bso_adjust_row(cfg: &mut WidescreenConfig, row: usize, dir: i32) {
    match row {
        0 => {
            cfg.mode = cycle_choice(&[WsMode::None, WsMode::Mode7, WsMode::All], cfg.mode, dir);
        }
        1 => {
            let choices = bso_width_choices(cfg.width);
            cfg.width = cycle_choice(&choices, cfg.width, dir);
        }
        2 => {
            cfg.sprites =
                cycle_choice(&[WsObj::Safe, WsObj::Unsafe, WsObj::Clip], cfg.sprites, dir);
        }
        3..=6 => {
            let slot = row - 3;
            let choices = bso_bg_choices(cfg.bg[slot]);
            cfg.bg[slot] = cycle_choice(&choices, cfg.bg[slot], dir);
        }
        7 => {
            cfg.ignore_window = cycle_choice(
                &[
                    WsIgnoreWindow::None,
                    WsIgnoreWindow::Outside,
                    WsIgnoreWindow::OutsideAlways,
                    WsIgnoreWindow::All,
                ],
                cfg.ignore_window,
                dir,
            );
        }
        8 => {
            cfg.fallback_x = (i32::from(cfg.fallback_x) + dir * 8).rem_euclid(256) as u8;
        }
        9 => cfg.stretch_window = !cfg.stretch_window,
        10 => cfg.overscan = !cfg.overscan,
        11 => cfg.pixel_aspect = !cfg.pixel_aspect,
        _ => {
            let next = (bso_marker_to_value(cfg.marker) as i32 + dir).rem_euclid(21) as u32;
            cfg.marker = bso_marker_from_value(next);
        }
    }
}

fn bso_editor_path(rom: &Path) -> PathBuf {
    discover_bso(rom).unwrap_or_else(|| rom.with_extension("bso"))
}

fn bso_editor_save(editor: &BsoEditorState) -> Result<PathBuf, String> {
    let path = bso_editor_path(&editor.rom);
    let tmp = path.with_extension("bso.tmp");
    let text = format!("{}\n", editor.config.to_bso_string());
    fs::write(&tmp, text).map_err(|e| format!("écriture {} : {e}", tmp.display()))?;
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("renommage {} : {e}", path.display())
    })?;
    Ok(path)
}

impl LibraryState {
    fn new(prefs: LibraryPrefs, entries: Vec<LibraryEntry>) -> Self {
        let (dat, dat_note) = load_local_dat(None);
        let flags = entries
            .iter()
            .map(|e| entry_flags(&e.path, &prefs))
            .collect();
        let mut st = Self {
            prefs,
            entries,
            filtered: Vec::new(),
            selected: 0,
            scroll_row: 0,
            search: String::new(),
            search_display: String::new(),
            search_focused: false,
            pending_text: String::new(),
            filter: 0,
            sort: Sort::default(),
            flags,
            view: LibView::Library,
            settings: SettingsView::default(),
            status: String::new(),
            status_error: false,
            status_until: None,
            detail: None,
            detail_for: None,
            hit_cards: Vec::new(),
            hit_sidebar: Vec::new(),
            hit_play: None,
            hit_recompile: None,
            hit_sort: None,
            hit_search: None,
            hit_tabs: Vec::new(),
            ui_k: 1.0,
            grid_cols: 3,
            grid_rows: 2,
            pending_click: None,
            last_click: None,
            hover: None,
            prev_keys: 0,
            prev_pad: 0,
            recompile_job: None,
            recompile_queue: VecDeque::new(),
            pipeline_open: false,
            pipeline_show_logs: false,
            hit_pipeline_close: None,
            hit_pipeline_cancel: None,
            hit_pipeline_logs: None,
            bso_editor: None,
            hit_bso: None,
            hit_projects: None,
            hit_engine: [None; 2],
            log_viewer: None,
            project_picker: None,
            dat,
            dat_note,
            frames: 0,
        };
        st.rebuild();
        st
    }

    /// Onglets de l'en-tête : bibliothèque, réglages, recompilation en cours.
    fn open_tab(&mut self, tab: usize) {
        self.search_focused = false;
        match tab {
            0 => self.view = LibView::Library,
            1 => {
                self.view = LibView::Settings;
                self.settings.refresh();
            }
            _ => self.pipeline_open = true,
        }
    }

    /// Recharge la base de noms, après un changement de fichier.
    fn reload_dat(&mut self, chosen: Option<&Path>) {
        (self.dat, self.dat_note) = load_local_dat(chosen);
        self.detail_for = None;
    }

    fn set_status(&mut self, msg: impl Into<String>, error: bool) {
        self.status = msg.into();
        self.status_error = error;
        self.status_until = Some(Instant::now() + Duration::from_secs(8));
    }

    fn rebuild(&mut self) {
        let filter = FILTERS[self.filter].0;
        let mut filtered: Vec<usize> = (0..self.entries.len())
            .filter(|&i| self.matches(i, filter))
            .filter(|&i| self.entries[i].search_key.contains(&self.search))
            .collect();
        let played = |i: usize| {
            let key = rom_pref_key(&self.entries[i].path);
            self.prefs.recent.get(&key).copied().unwrap_or(0)
        };
        match self.sort {
            // « Récents » n'a de sens que dans l'ordre des parties.
            Sort::Name if filter != Filter::Recent => {}
            Sort::Size => filtered.sort_by_key(|&i| std::cmp::Reverse(self.entries[i].size)),
            _ => filtered.sort_by_key(|&i| std::cmp::Reverse(played(i))),
        }
        self.filtered = filtered;
        if self.selected >= self.filtered.len() {
            self.selected = self.filtered.len().saturating_sub(1);
        }
        self.scroll_row = 0;
        self.detail_for = None;
    }

    fn current_entry(&self) -> Option<&LibraryEntry> {
        self.filtered
            .get(self.selected)
            .and_then(|&i| self.entries.get(i))
    }

    fn matches(&self, index: usize, filter: Filter) -> bool {
        let entry = &self.entries[index];
        match filter {
            Filter::All => true,
            Filter::Recent => self.prefs.recent.contains_key(&rom_pref_key(&entry.path)),
            Filter::Favorites => self.is_favorite(&entry.path),
            Filter::Compiled => self.flags[index].compiled,
            Filter::Wide => self.flags[index].wide,
            Filter::Region(region) => entry.region == region,
        }
    }

    fn count(&self, filter: Filter) -> usize {
        (0..self.entries.len())
            .filter(|&i| self.matches(i, filter))
            .count()
    }

    /// Relit les dossiers de jeux, en gardant la sélection si possible.
    fn rescan(&mut self) {
        let current = self.current_entry().map(|e| e.path.clone());
        self.entries = scan_library(&self.prefs.dirs);
        self.refresh_flags();
        self.settings.refresh();
        self.rebuild();
        if let Some(path) = current {
            if let Some(pos) = self
                .filtered
                .iter()
                .position(|&i| self.entries[i].path == path)
            {
                self.selected = pos;
            }
        }
    }

    fn refresh_flags(&mut self) {
        self.flags = self
            .entries
            .iter()
            .map(|e| entry_flags(&e.path, &self.prefs))
            .collect();
    }

    /// Ajoute un dossier de jeux choisi par l'utilisateur.
    fn add_folder(&mut self, dir: PathBuf) {
        if self.prefs.dirs.contains(&dir) {
            self.set_status("Ce dossier est déjà dans la bibliothèque.", false);
            return;
        }
        let before = self.entries.len();
        self.prefs.dirs.push(dir);
        self.prefs.save();
        self.rescan();
        match self.entries.len().saturating_sub(before) {
            0 => self.set_status("Aucun jeu .sfc ou .smc trouvé dans ce dossier.", true),
            1 => self.set_status("1 jeu ajouté.", false),
            n => self.set_status(format!("{} jeux ajoutés.", format_count(n)), false),
        }
    }

    /// Choisit le moteur du jeu sélectionné : code C ou interpréteur.
    fn choose_engine(&mut self, compiled: bool) {
        let Some(&idx) = self.filtered.get(self.selected) else {
            return;
        };
        if compiled && !self.flags[idx].available {
            self.set_status("Recompilez d’abord ce jeu pour utiliser son code C.", false);
            return;
        }
        if compiled == self.flags[idx].compiled {
            return;
        }
        let key = rom_pref_key(&self.entries[idx].path);
        if compiled {
            self.prefs.projects.remove(&key);
        } else {
            self.prefs.projects.insert(key, String::new());
        }
        self.prefs.save();
        self.detail_for = None;
    }

    fn toggle_favorite(&mut self) {
        let Some(key) = self.current_entry().map(|e| rom_pref_key(&e.path)) else {
            return;
        };
        if !self.prefs.favorites.remove(&key) {
            self.prefs.favorites.insert(key);
        }
        self.prefs.save();
        if FILTERS[self.filter].0 == Filter::Favorites {
            self.rebuild();
        }
    }

    /// Déplace la sélection de `rows` lignes (molette).
    fn scroll_by(&mut self, rows: isize) {
        if self.view == LibView::Settings {
            self.settings.scroll_by(rows);
            return;
        }
        let modal = self.pipeline_open || self.project_picker.is_some();
        if let Some(log) = self.log_viewer.as_mut() {
            log.scroll = log.scroll.saturating_add_signed(rows * 3);
        } else if !modal && self.bso_editor.is_none() && self.view == LibView::Library {
            let last = self.filtered.len().saturating_sub(1);
            let step = rows * self.grid_cols.max(1) as isize;
            let target = self.selected.saturating_add_signed(step);
            if rows != 0 && target <= last && self.selected as isize + step >= 0 {
                self.selected = target;
                self.detail_for = None;
            }
        }
    }

    fn is_favorite(&self, path: &Path) -> bool {
        self.prefs
            .favorites
            .contains(&path.to_string_lossy().into_owned())
    }
}

// ---------------------------------------------------------------------------
// Peintre vectoriel immédiat (rectangles, arrondis, dégradés, texte bitmap)
// ---------------------------------------------------------------------------

struct Ui<'a> {
    fe: &'a Frontend,
    k: f32,
}

/// Segments de pixels réels couverts par un polygone, par niveau d'opacité.
fn polygon_coverage(pts: &[(f32, f32)], k: f32) -> [(u8, Vec<FRect>); 4] {
    const SUB: i32 = 4;
    let mut out = [64u8, 128, 191, 255].map(|a| (a, Vec::new()));
    let pts: Vec<(f32, f32)> = pts.iter().map(|p| (p.0 * k, p.1 * k)).collect();
    if pts.len() < 3 {
        return out;
    }
    let bounds = |f: fn(&(f32, f32)) -> f32| {
        let (lo, hi) = pts
            .iter()
            .map(f)
            .fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        (lo.floor() as i32, hi.ceil() as i32)
    };
    let ((min_x, max_x), (min_y, max_y)) = (bounds(|p| p.0), bounds(|p| p.1));
    for row in min_y..max_y {
        let mut hits = vec![0i32; (max_x - min_x).max(0) as usize];
        for sub in 0..SUB {
            let cy = row as f32 + (sub as f32 + 0.5) / SUB as f32;
            let mut xs: Vec<f32> = (0..pts.len())
                .filter_map(|i| {
                    let ((x1, y1), (x2, y2)) = (pts[i], pts[(i + 1) % pts.len()]);
                    ((y1 <= cy) != (y2 <= cy)).then_some(x1 + (cy - y1) / (y2 - y1) * (x2 - x1))
                })
                .collect();
            xs.sort_by(f32::total_cmp);
            for pair in xs.chunks_exact(2) {
                // Échantillons dont le centre tombe entre les deux bords.
                let sample = |x: f32| ((x - min_x as f32) * SUB as f32 - 0.5).ceil() as i32;
                for s in sample(pair[0])..sample(pair[1]) {
                    if let Some(hit) = hits.get_mut((s / SUB) as usize) {
                        *hit += 1;
                    }
                }
            }
        }
        let level = |hit: i32| ((hit + 2) / SUB) as usize;
        let mut col = 0;
        while col < hits.len() {
            let (start, l) = (col, level(hits[col]));
            while col < hits.len() && level(hits[col]) == l {
                col += 1;
            }
            if l > 0 {
                out[l - 1].1.push(FRect {
                    x: (min_x + start as i32) as f32,
                    y: row as f32,
                    w: (col - start) as f32,
                    h: 1.0,
                });
            }
        }
    }
    out
}

fn lerp_color(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let t = t.clamp(0.0, 1.0);
    (
        (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
        (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
        (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
    )
}

fn corner_inset(radius: f32, dist: f32) -> f32 {
    if radius <= 0.0 || dist >= radius {
        return 0.0;
    }
    let d = radius - dist.max(0.0);
    radius - (radius * radius - d * d).max(0.0).sqrt()
}

fn clamp_radii(w: f32, h: f32, r: [f32; 4]) -> [f32; 4] {
    let max_r = (w.min(h) / 2.0).max(0.0);
    [
        r[0].clamp(0.0, max_r),
        r[1].clamp(0.0, max_r),
        r[2].clamp(0.0, max_r),
        r[3].clamp(0.0, max_r),
    ]
}

fn rounded_spans(x: f32, y: f32, w: f32, h: f32, r: [f32; 4], out: &mut Vec<FRect>) {
    let r = clamp_radii(w, h, r);
    let rows = h.ceil().max(1.0) as i32;
    for row in 0..rows {
        let y0 = row as f32;
        let y1 = ((row + 1) as f32).min(h);
        if y1 <= y0 {
            continue;
        }
        let cy = (y0 + y1) * 0.5;
        let il = corner_inset(r[0], cy).max(corner_inset(r[3], h - cy));
        let ir = corner_inset(r[1], cy).max(corner_inset(r[2], h - cy));
        let x0 = x + il;
        let x1 = x + w - ir;
        if x1 > x0 {
            out.push(FRect {
                x: x0,
                y: y + y0,
                w: x1 - x0,
                h: y1 - y0,
            });
        }
    }
}

const OAM_WIDTH: [u8; 16] = [8, 8, 8, 16, 16, 32, 16, 16, 16, 32, 64, 32, 64, 64, 32, 32];
const OAM_HEIGHT: [u8; 16] = [8, 8, 8, 16, 16, 32, 32, 32, 16, 32, 64, 32, 64, 64, 64, 32];

fn cgram_rgb(word: u16) -> (u8, u8, u8) {
    let expand = |c: u16| -> u8 {
        let c = (c & 0x1F) as u8;
        (c << 3) | (c >> 2)
    };
    (expand(word), expand(word >> 5), expand(word >> 10))
}

/// Pixel (x, y) d'une tuile VRAM dans le format demandé, `word_base` étant le
/// premier mot de la tuile (2/4/8bpp planaire ou 8bpp linéaire Mode 7).
fn decode_vram_pixel(
    vram: &[u16],
    format: DebugVramFormat,
    word_base: usize,
    x: usize,
    y: usize,
) -> u8 {
    if vram.is_empty() || x > 7 || y > 7 {
        return 0;
    }
    match format {
        DebugVramFormat::Mode7 => {
            let byte_off = y * 8 + x;
            let w = vram[(word_base + byte_off / 2) & 0x7FFF];
            if byte_off & 1 == 0 {
                (w & 0xFF) as u8
            } else {
                (w >> 8) as u8
            }
        }
        DebugVramFormat::Bpp2 => {
            let w = vram[(word_base + y) & 0x7FFF];
            let shift = 7 - x;
            (((w >> shift) & 1) as u8) | ((((w >> (shift + 8)) & 1) as u8) << 1)
        }
        DebugVramFormat::Bpp4 => {
            let w0 = vram[(word_base + y) & 0x7FFF];
            let w1 = vram[(word_base + 8 + y) & 0x7FFF];
            let shift = 7 - x;
            let lo = ((w0 >> shift) & 1) as u8 | ((((w0 >> (shift + 8)) & 1) as u8) << 1);
            let hi = ((w1 >> shift) & 1) as u8 | ((((w1 >> (shift + 8)) & 1) as u8) << 1);
            lo | (hi << 2)
        }
        DebugVramFormat::Bpp8 => {
            let mut color = 0u8;
            for g in 0..4usize {
                let w = vram[(word_base + g * 8 + y) & 0x7FFF];
                let shift = 7 - x;
                color |= (((w >> shift) & 1) as u8) << (g * 2);
                color |= (((w >> (shift + 8)) & 1) as u8) << (g * 2 + 1);
            }
            color
        }
    }
}

fn decode_4bpp_pixel(vram: &[u16], word_base: usize, x: usize, y: usize) -> u8 {
    decode_vram_pixel(vram, DebugVramFormat::Bpp4, word_base, x, y)
}

#[derive(Debug, Clone, Copy)]
struct OamDecoded {
    x9: u16,
    y: u8,
    tile: u16,
    palette: u8,
    priority: u8,
    hflip: bool,
    vflip: bool,
    width: u8,
    height: u8,
    table2: bool,
    x_msb: bool,
    flags: u8,
}

fn decode_oam_entry(oam: &[u8; 544], obsel: u8, index: usize) -> OamDecoded {
    let base = (index & 0x7F) * 4;
    let x_low = u16::from(oam[base]);
    let y = oam[base + 1];
    let tile_low = oam[base + 2];
    let flags = oam[base + 3];
    let high = (oam[0x200 | ((index & 0x7F) >> 2)] >> ((index << 1) & 6)) & 3;
    let x_msb = high & 1 != 0;
    let mode = ((obsel >> 5) & 7) | ((high & 2) << 2);
    OamDecoded {
        x9: x_low | (if x_msb { 0x100 } else { 0 }),
        y,
        tile: u16::from(tile_low) | (u16::from(flags & 1) << 8),
        palette: (flags >> 1) & 7,
        priority: (flags >> 4) & 3,
        hflip: flags & 0x40 != 0,
        vflip: flags & 0x80 != 0,
        width: OAM_WIDTH[mode as usize],
        height: OAM_HEIGHT[mode as usize],
        table2: flags & 1 != 0,
        x_msb,
        flags,
    }
}

/// Adresse VRAM (en mots) du premier mot d'une tuile 4bpp d'un sprite OAM.
fn sprite_tile_word_base(obsel: u8, tile: u16, table2: bool, col: usize, row: usize) -> usize {
    let base = ((obsel & 7) as usize) << 13;
    let offset = if table2 {
        ((((obsel >> 3) & 3) as usize) + 1) << 12
    } else {
        0
    };
    let tile_row = ((((tile & 0xF0) >> 4) as usize) + row) & 0x0F;
    let tile_col = (((tile & 0x0F) as usize) + col) & 0x0F;
    let tile_index = (tile_row << 4) | tile_col;
    (base + offset + (tile_index << 4)) & 0x7FFF
}

impl<'a> Ui<'a> {
    fn new(fe: &'a Frontend, k: f32) -> Self {
        Self { fe, k }
    }

    fn fill_logical(&self, rects: &[FRect], color: (u8, u8, u8), alpha: u8) {
        if rects.is_empty() {
            return;
        }
        let phys: Vec<FRect> = rects
            .iter()
            .filter_map(|r| {
                let x0 = (r.x * self.k).round();
                let y0 = (r.y * self.k).round();
                let x1 = ((r.x + r.w) * self.k).round();
                let y1 = ((r.y + r.h) * self.k).round();
                let w = x1 - x0;
                let h = y1 - y0;
                if w > 0.0 && h > 0.0 {
                    Some(FRect { x: x0, y: y0, w, h })
                } else {
                    None
                }
            })
            .collect();
        self.fe
            .fill_rects_rgba(&phys, color.0, color.1, color.2, alpha, alpha < 255);
    }

    fn fill(&self, x: f32, y: f32, w: f32, h: f32, color: (u8, u8, u8)) {
        self.fill_alpha(x, y, w, h, color, 255);
    }

    fn fill_alpha(&self, x: f32, y: f32, w: f32, h: f32, color: (u8, u8, u8), alpha: u8) {
        self.fill_logical(&[FRect { x, y, w, h }], color, alpha);
    }

    fn rounded(&self, x: f32, y: f32, w: f32, h: f32, radii: [f32; 4], color: (u8, u8, u8)) {
        self.rounded_alpha(x, y, w, h, radii, color, 255);
    }

    /// Dessine une forme lissée en coordonnées logiques ; `false` sans OpenGL.
    fn shape(&self, mut shape: Shape) -> bool {
        let Some(gl) = &self.fe.gl_backend else {
            return false;
        };
        let k = self.k;
        shape.center = (shape.center.0 * k, shape.center.1 * k);
        shape.half = (shape.half.0 * k, shape.half.1 * k);
        shape.radii = shape.radii.map(|r| r * k);
        shape.stroke *= k;
        let (ww, wh) = self.fe.ui_window_pixels();
        gl.draw_shape(&shape, ww, wh);
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn rounded_alpha(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radii: [f32; 4],
        color: (u8, u8, u8),
        alpha: u8,
    ) {
        // Bords calés sur les pixels réels, pour des côtés droits nets.
        let snap = |v: f32| (v * self.k).round() / self.k;
        let (x0, y0, x1, y1) = (snap(x), snap(y), snap(x + w), snap(y + h));
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let drawn = self.shape(Shape {
            center: ((x0 + x1) * 0.5, (y0 + y1) * 0.5),
            half: ((x1 - x0) * 0.5, (y1 - y0) * 0.5),
            radii: clamp_radii(w, h, radii),
            stroke: 0.0,
            angle: 0.0,
            color,
            alpha,
        });
        if !drawn {
            let mut spans = Vec::new();
            rounded_spans(x, y, w, h, radii, &mut spans);
            self.fill_logical(&spans, color, alpha);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rounded_border(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radii: [f32; 4],
        border_w: f32,
        border: (u8, u8, u8),
        fill: (u8, u8, u8),
    ) {
        self.rounded(x, y, w, h, radii, border);
        let r = clamp_radii(w, h, radii);
        let inner_r = [
            (r[0] - border_w).max(0.0),
            (r[1] - border_w).max(0.0),
            (r[2] - border_w).max(0.0),
            (r[3] - border_w).max(0.0),
        ];
        self.rounded(
            x + border_w,
            y + border_w,
            w - 2.0 * border_w,
            h - 2.0 * border_w,
            inner_r,
            fill,
        );
    }

    fn circle(&self, cx: f32, cy: f32, r: f32, color: (u8, u8, u8)) {
        self.rounded(cx - r, cy - r, 2.0 * r, 2.0 * r, [r; 4], color);
    }

    fn ring(&self, cx: f32, cy: f32, radius: f32, thickness: f32, color: (u8, u8, u8)) {
        if self.shape(Shape {
            center: (cx, cy),
            half: (radius, radius),
            radii: [radius; 4],
            stroke: thickness,
            angle: 0.0,
            color,
            alpha: 255,
        }) {
            return;
        }
        let mut rects = Vec::new();
        let r_out = radius;
        let r_in = (radius - thickness).max(0.0);
        let rows = (r_out * 2.0).ceil() as i32;
        for row in 0..rows {
            let dy = row as f32 + 0.5 - r_out;
            if dy.abs() > r_out {
                continue;
            }
            let xo = (r_out * r_out - dy * dy).max(0.0).sqrt();
            let y = cy - r_out + row as f32;
            if dy.abs() < r_in {
                let xi = (r_in * r_in - dy * dy).max(0.0).sqrt();
                if xo > xi + 0.05 {
                    rects.push(FRect {
                        x: cx - xo,
                        y,
                        w: xo - xi,
                        h: 1.0,
                    });
                    rects.push(FRect {
                        x: cx + xi,
                        y,
                        w: xo - xi,
                        h: 1.0,
                    });
                }
            } else {
                rects.push(FRect {
                    x: cx - xo,
                    y,
                    w: 2.0 * xo,
                    h: 1.0,
                });
            }
        }
        self.fill_logical(&rects, color, 255);
    }

    fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, color: (u8, u8, u8)) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len = (dx * dx + dy * dy).sqrt();
        if self.shape(Shape {
            center: ((x0 + x1) * 0.5, (y0 + y1) * 0.5),
            half: ((len + thickness) * 0.5, thickness * 0.5),
            radii: [thickness * 0.5; 4],
            stroke: 0.0,
            angle: dy.atan2(dx),
            color,
            alpha: 255,
        }) {
            return;
        }
        let steps_n = (len / (thickness * 0.5).max(0.75)).ceil().max(1.0) as i32;
        let half = thickness * 0.5;
        let mut rects = Vec::with_capacity(steps_n as usize);
        for i in 0..=steps_n {
            let t = i as f32 / steps_n as f32;
            let px = x0 + dx * t;
            let py = y0 + dy * t;
            rects.push(FRect {
                x: px - half,
                y: py - half,
                w: thickness,
                h: thickness,
            });
        }
        self.fill_logical(&rects, color, 255);
    }

    /// Polygone plein, lissé par 4 × 4 échantillons par pixel réel.
    fn polygon(&self, pts: &[(f32, f32)], color: (u8, u8, u8)) {
        for (alpha, rects) in polygon_coverage(pts, self.k) {
            self.fe
                .fill_rects_rgba(&rects, color.0, color.1, color.2, alpha, alpha < 255);
        }
    }

    fn text(&self, x: f32, y: f32, text: &str, style: TextStyle, color: (u8, u8, u8)) -> f32 {
        let clean = display_text(text);
        let scaled = TextStyle::new(style.size * self.k, style.face);
        self.fe
            .draw_text(&clean, x * self.k, y * self.k, scaled, color);
        text_width(&clean, style)
    }

    fn text_center(&self, cx: f32, y: f32, text: &str, style: TextStyle, color: (u8, u8, u8)) {
        let clean = display_text(text);
        let w = text_width(&clean, style);
        self.text(cx - w * 0.5, y, &clean, style, color);
    }

    fn text_right(&self, right: f32, y: f32, text: &str, style: TextStyle, color: (u8, u8, u8)) {
        let clean = display_text(text);
        let w = text_width(&clean, style);
        self.text(right - w, y, &clean, style, color);
    }
}

// ---------------------------------------------------------------------------
// Icônes et illustrations procédurales
// ---------------------------------------------------------------------------

fn icon_search(ui: &Ui, cx: f32, cy: f32, color: (u8, u8, u8)) {
    ui.ring(cx, cy, 7.0, 1.8, color);
    ui.line(cx + 4.6, cy + 4.6, cx + 9.0, cy + 9.0, 2.0, color);
}

fn star_points(cx: f32, cy: f32, r: f32) -> Vec<(f32, f32)> {
    let mut pts = Vec::with_capacity(10);
    for i in 0..10 {
        let a = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let rr = if i % 2 == 0 { r } else { r * 0.46 };
        pts.push((cx + a.cos() * rr, cy + a.sin() * rr));
    }
    pts
}

fn icon_play(ui: &Ui, cx: f32, cy: f32, size: f32, color: (u8, u8, u8)) {
    let h = size;
    let w = size * 0.92;
    ui.polygon(
        &[
            (cx - w * 0.38, cy - h * 0.55),
            (cx - w * 0.38, cy + h * 0.55),
            (cx + w * 0.62, cy),
        ],
        color,
    );
}

fn icon_chevron_left(ui: &Ui, cx: f32, cy: f32, color: (u8, u8, u8)) {
    ui.line(cx + 2.0, cy - 4.0, cx - 2.5, cy, 1.8, color);
    ui.line(cx - 2.5, cy, cx + 2.0, cy + 4.0, 1.8, color);
}

fn icon_chevron_right(ui: &Ui, cx: f32, cy: f32, color: (u8, u8, u8)) {
    ui.line(cx - 2.0, cy - 4.0, cx + 2.5, cy, 1.8, color);
    ui.line(cx + 2.5, cy, cx - 2.0, cy + 4.0, 1.8, color);
}

// ---------------------------------------------------------------------------
// Frontend : outils UI
// ---------------------------------------------------------------------------

impl Frontend {
    fn ui_start_text(&self) {
        if let Some(f) = self.sdl.start_text_input {
            unsafe {
                let _ = f(self.window);
            }
        }
    }

    fn ui_stop_text(&self) {
        if let Some(f) = self.sdl.stop_text_input {
            unsafe {
                f(self.window);
            }
        }
    }

    pub(super) fn ui_window_pixels(&self) -> (i32, i32) {
        let mut w = 0i32;
        let mut h = 0i32;
        let ok = unsafe { (self.sdl.get_window_size_in_pixels)(self.window, &mut w, &mut h) } != 0;
        if ok && w > 0 && h > 0 {
            (w, h)
        } else {
            let (pw, ph) = super::preset_dims(self.settings.window_preset);
            (pw.max(1), ph.max(1))
        }
    }

    fn ui_mouse_logical(&self, k: f32) -> Option<(f32, f32)> {
        let f = self.sdl.get_mouse_state?;
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        unsafe {
            let _ = f(&mut x, &mut y);
        }
        Some((x / k.max(0.1), y / k.max(0.1)))
    }

    /// Enregistre le tampon courant en BMP (outil de contrôle visuel :
    /// `SFCRECOMP_UI_SCREENSHOT=/chemin/ecran.bmp`).
    pub(super) fn ui_screenshot(&self, path: &Path) -> Result<(), String> {
        if let Some(gl) = &self.gl_backend {
            let (ww, wh) = self.ui_window_pixels();
            return gl.screenshot_bmp(path, ww, wh);
        }
        let read = self
            .sdl
            .render_read_pixels
            .ok_or_else(|| "SDL_RenderReadPixels indisponible".to_string())?;
        let save = self
            .sdl
            .save_bmp
            .ok_or_else(|| "SDL_SaveBMP indisponible".to_string())?;
        let destroy = self
            .sdl
            .destroy_surface
            .ok_or_else(|| "SDL_DestroySurface indisponible".to_string())?;
        let c_path = CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| "chemin de capture invalide".to_string())?;
        unsafe {
            let surface = read(self.renderer, std::ptr::null());
            if surface.is_null() {
                return Err(format!("SDL_RenderReadPixels: {}", self.sdl.err()));
            }
            let ok = save(surface, c_path.as_ptr());
            let err = if ok == 0 { Some(self.sdl.err()) } else { None };
            destroy(surface);
            match err {
                Some(e) => Err(format!("SDL_SaveBMP: {e}")),
                None => Ok(()),
            }
        }
    }

    fn refresh_library_detail(&self, state: &mut LibraryState) {
        let entry_idx = state.filtered.get(state.selected).copied();
        if state.detail_for == entry_idx {
            return;
        }
        state.detail_for = entry_idx;
        let Some(idx) = entry_idx else {
            state.detail = None;
            return;
        };
        state.flags[idx] = entry_flags(&state.entries[idx].path, &state.prefs);
        let entry = &state.entries[idx];
        let (bso_active, bso_summary) = match discover_bso(&entry.path) {
            Some(path) => match fs::read_to_string(&path) {
                Ok(text) => bso_summary_from_config(&parse_bso(&text).config),
                Err(_) => (true, "Profil illisible".to_string()),
            },
            None => (false, "Non".to_string()),
        };
        let patch_summary = match discover_patch(&entry.path) {
            Some(m) => {
                let stem = m
                    .path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("patch");
                format!("{} {}", display_text(stem), m.format)
            }
            None => "Aucun".to_string(),
        };
        let mut detail = DetailInfo {
            title: entry.name_display.clone(),
            mapping: "-".to_string(),
            checksum: "-".to_string(),
            crc32: "-".to_string(),
            dat: "-".to_string(),
            bso: bso_active,
            bso_summary,
            patch: patch_summary,
            chip: None,
            problem: None,
            seed: entry.seed,
        };
        match Cartridge::from_file(&entry.path) {
            Ok(cart) => {
                detail.mapping = cart.mapping.to_string();
                detail.checksum = if cart.checksum_valid {
                    "Valide".to_string()
                } else {
                    "Invalide".to_string()
                };
                let identity = if state.dat.is_some() {
                    Some(RomIdentity::from_bytes(&cart.rom))
                } else {
                    None
                };
                detail.crc32 = match &identity {
                    Some(id) => id.crc32_hex(),
                    None => format!("{:08x}", crc32(&cart.rom)),
                };
                detail.dat = dat_label(state.dat.as_ref(), identity.as_ref(), &state.dat_note).0;
                if let Some(chip) = cart.unsupported_chip() {
                    detail.chip = Some(chip.to_string());
                    detail.problem = Some(format!(
                        "La puce {chip} n’est pas encore prise en charge. Ce jeu ne peut pas être lancé."
                    ));
                } else if cart.coprocessor != Coprocessor::None {
                    detail.chip = Some(cart.coprocessor.to_string());
                }
            }
            Err(e) => {
                detail.problem = Some(format!("Ce fichier ne peut pas être lu : {e}."));
            }
        }
        state.detail = Some(detail);
    }

    fn load_cartridge_for_rom(&self, rom: &Path) -> Result<Cartridge, String> {
        let data = fs::read(rom).map_err(|e| format!("{}: {e}", rom.display()))?;
        if let Some(patch) = discover_patch(rom) {
            let patch_data = fs::read(&patch.path)
                .map_err(|e| format!("lecture patch {}: {e}", patch.path.display()))?;
            let patched = apply_patch(&data, &patch_data)
                .map_err(|e| format!("{} (patch {}) : {e}", rom.display(), patch.path.display()))?;
            Cartridge::from_bytes(patched.rom)
                .map_err(|e| format!("{} (après patch): {e}", rom.display()))
        } else {
            Cartridge::from_bytes(data).map_err(|e| format!("{}: {e}", rom.display()))
        }
    }

    /// Démarre immédiatement une recompilation (thread + progression) pour
    /// `rom`. Ouvre la modale si `open_modal`, sinon le job tourne en
    /// arrière-plan (badge `AOT` dans l'en-tête).
    fn start_job_now(
        &self,
        state: &mut LibraryState,
        rom: PathBuf,
        display_name: String,
        open_modal: bool,
    ) -> bool {
        let cart = match self.load_cartridge_for_rom(&rom) {
            Ok(c) => c,
            Err(e) => {
                state.set_status(format!("Recompilation impossible : {e}"), true);
                return false;
            }
        };
        let Some(out_dir) = compiled_project_dir(&rom) else {
            state.set_status(
                "Recompilation impossible : dossier config introuvable",
                true,
            );
            return false;
        };
        let profile = sfcrecomp_recomp::discover_override_profile(&rom);
        let options = self.compile_options();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);
        std::thread::spawn(move || {
            let res = sfcrecomp_recomp::recompile_cart_with_overrides_and_progress(
                &cart,
                &out_dir,
                profile.as_deref(),
                &options,
                |p| {
                    if cancel_thread.load(Ordering::Relaxed) {
                        return false;
                    }
                    let _ = tx.send(RecompileMsg::Progress(p));
                    true
                },
            );
            let mapped = res.map(|report| RecompileOutcome {
                library: report.library_path.display().to_string(),
                compiler: report.compiler,
            });
            if cancel_thread.load(Ordering::Relaxed) {
                let _ = tx.send(RecompileMsg::Done(Err("recompilation annulée".to_string())));
            } else {
                let _ = tx.send(RecompileMsg::Done(mapped));
            }
        });
        let progress = sfcrecomp_recomp::RecompileProgress {
            detail: "Préparation de la recompilation…".to_string(),
            ..Default::default()
        };
        state.recompile_job = Some(RecompileJob {
            rx,
            cancel,
            started: Instant::now(),
            rom,
            name: display_name,
            progress,
            logs: Vec::new(),
            finished: None,
            elapsed: None,
        });
        if open_modal {
            state.pipeline_open = true;
            state.pipeline_show_logs = false;
            state.status.clear();
            state.status_until = None;
        }
        true
    }

    /// Lance le prochain job de la file en arrière-plan (modale fermée si
    /// elle ne l'était pas). Renvoie vrai si un job a démarré.
    fn advance_recompile_queue(&self, state: &mut LibraryState) -> bool {
        while let Some((rom, name)) = state.recompile_queue.pop_front() {
            if self.start_job_now(state, rom, name.clone(), false) {
                let n = state.recompile_queue.len();
                let suffix = if n > 0 {
                    format!(" ({n} en attente)")
                } else {
                    String::new()
                };
                state.set_status(format!("Recompilation en cours : {name}{suffix}"), false);
                return true;
            }
        }
        false
    }

    /// Bouton Recompiler / touche R : démarre un job, enfile une autre ROM
    /// si une recompilation est déjà en cours, ou rouvre la modale pour la
    /// ROM en cours.
    fn start_recompile_job(&mut self, state: &mut LibraryState) {
        if let Some(current_rom) = state.recompile_job.as_ref().map(|j| j.rom.clone()) {
            let Some(entry) = state.current_entry() else {
                state.pipeline_open = true;
                return;
            };
            if entry.path == current_rom {
                state.pipeline_open = true;
                return;
            }
            let rom = entry.path.clone();
            let name = entry.name_display.clone();
            if queue_recompile_entry(&mut state.recompile_queue, &rom, &name) {
                let n = state.recompile_queue.len();
                state.set_status(format!("Ajouté à la file : {name} ({n} en attente)"), false);
            } else {
                state.set_status(format!("Déjà dans la file : {name}"), false);
            }
            return;
        }
        let Some(entry) = state.current_entry() else {
            return;
        };
        let rom = entry.path.clone();
        let name = entry.name_display.clone();
        self.start_job_now(state, rom, name, true);
    }

    /// Traite les messages du job courant. En arrière-plan (modale fermée),
    /// un job terminé est clôturé et le suivant de la file démarre aussitôt ;
    /// modale ouverte, le résultat reste affiché jusqu'à sa fermeture.
    fn poll_recompile_job(&self, state: &mut LibraryState) {
        let modal_open = state.pipeline_open;
        let mut msgs = Vec::new();
        let mut disconnected = false;
        if let Some(job) = state.recompile_job.as_ref() {
            loop {
                match job.rx.try_recv() {
                    Ok(msg) => msgs.push(msg),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut status_update: Option<(String, bool)> = None;
        let mut close_pipeline = false;
        let mut cancel_done = false;
        let mut background_done = false;
        if let Some(job) = state.recompile_job.as_mut() {
            for msg in msgs {
                match msg {
                    RecompileMsg::Progress(p) => {
                        if job.logs.last().map(String::as_str) != Some(p.detail.as_str()) {
                            job.logs.push(p.detail.clone());
                            if job.logs.len() > 200 {
                                job.logs.remove(0);
                            }
                        }
                        job.progress = p;
                    }
                    RecompileMsg::Done(res) => {
                        if job.elapsed.is_none() {
                            job.elapsed = Some(job.started.elapsed().as_secs_f32());
                        }
                        if let Ok(out) = &res {
                            job.progress.percent = 100;
                            job.progress.step = 4;
                            job.logs.push(format!(
                                "Bibliothèque prête : {} (compilateur {})",
                                out.library, out.compiler
                            ));
                            status_update =
                                Some((format!("Projet C compilé : {}", out.library), false));
                        } else if let Err(e) = &res {
                            job.logs.push(format!("Erreur : {e}"));
                            if e.contains("annulée") {
                                cancel_done = true;
                            } else {
                                status_update = Some((format!("Échec recompilation : {e}"), true));
                            }
                        }
                        if let Some(out_dir) = compiled_project_dir(&job.rom) {
                            match write_recompile_log(&out_dir, &job.logs) {
                                Ok(path) => job.logs.push(format!("Journal : {}", path.display())),
                                Err(e) => job.logs.push(format!("Journal non écrit : {e}")),
                            }
                        }
                        job.finished = Some(res);
                        if !modal_open {
                            background_done = true;
                        }
                    }
                }
            }
            if disconnected && job.finished.is_none() {
                job.finished = Some(Err("thread de recompilation interrompu".to_string()));
                job.elapsed = Some(job.started.elapsed().as_secs_f32());
                status_update = Some(("Échec recompilation : thread interrompu".to_string(), true));
                if !modal_open {
                    background_done = true;
                }
            }
        }
        if cancel_done {
            close_pipeline = true;
            status_update = Some(("Recompilation annulée".to_string(), false));
        }
        if close_pipeline || background_done {
            state.recompile_job = None;
            if close_pipeline {
                state.pipeline_open = false;
            }
        }
        if status_update.is_some() {
            state.refresh_flags();
            state.detail_for = None;
        }
        if let Some((msg, err)) = status_update {
            state.set_status(msg, err);
        }
        if background_done {
            self.advance_recompile_queue(state);
        }
    }

    /// Masque la modale sans interrompre le job ; si le job est terminé,
    /// ferme le résultat et lance le suivant de la file.
    fn hide_or_close_pipeline(&self, state: &mut LibraryState) {
        let running = state
            .recompile_job
            .as_ref()
            .map(|j| j.is_running())
            .unwrap_or(false);
        if running {
            state.pipeline_open = false;
            state.set_status(
                "Recompilation en arrière-plan (R sur la ROM ou clic sur AOT pour rouvrir)",
                false,
            );
            return;
        }
        state.recompile_job = None;
        state.pipeline_open = false;
        self.advance_recompile_queue(state);
    }

    /// Bouton Annuler : interrompt le job courant, vide la file et ferme.
    fn cancel_recompile_job(state: &mut LibraryState) {
        if let Some(job) = state.recompile_job.as_ref() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        state.recompile_queue.clear();
        state.recompile_job = None;
        state.pipeline_open = false;
        state.set_status("Recompilation annulée", false);
    }

    // -----------------------------------------------------------------------
    // Rendu bibliothèque / réglages
    // -----------------------------------------------------------------------

    fn draw_pipeline_modal(&self, ui: &Ui, state: &mut LibraryState) {
        let (ww, wh) = self.ui_window_pixels();
        let k = (wh as f32 / UI_HEIGHT).max(0.35);
        let lw = ww as f32 / k;
        let lh = wh as f32 / k;
        // Fond assombri.
        ui.fill_alpha(0.0, 0.0, lw, lh, (6, 7, 13), 132);
        let panel_w = (lw - 140.0).clamp(700.0, 820.0);
        let panel_h = 462.0;
        let px = ((lw - panel_w) * 0.5).max(12.0);
        let py = ((lh - panel_h) * 0.5).max(16.0);
        ui.rounded_alpha(
            px + 3.0,
            py + 8.0,
            panel_w,
            panel_h,
            [20.0; 4],
            (0, 0, 0),
            120,
        );
        ui.rounded_border(
            px,
            py,
            panel_w,
            panel_h,
            [16.0; 4],
            1.4,
            (68, 69, 75),
            (22, 23, 29),
        );
        ui.text(
            px + 28.0,
            py + 20.0,
            "PIPELINE DE RECOMPILATION AOT",
            STYLE_HEADING,
            (248, 249, 253),
        );
        let mut subtitle = match state.recompile_job.as_ref() {
            Some(job) => format!("{} — Code source SNES 65816 vers C11 natif", job.name),
            None => "Code source SNES 65816 vers C11 natif".to_string(),
        };
        if !state.recompile_queue.is_empty() {
            let next = state
                .recompile_queue
                .front()
                .map(|(_, n)| n.as_str())
                .unwrap_or("");
            subtitle.push_str(&format!(
                " — file : {} (prochain : {})",
                state.recompile_queue.len(),
                next
            ));
        }
        let subtitle = fit_text(&display_text(&subtitle), STYLE_SMALL, panel_w - 120.0);
        ui.text(
            px + 28.0,
            py + 51.0,
            &subtitle,
            STYLE_SMALL,
            (143, 144, 148),
        );
        let close_cx = px + panel_w - 30.0;
        let close_cy = py + 30.0;
        ui.line(
            close_cx - 5.0,
            close_cy - 5.0,
            close_cx + 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        ui.line(
            close_cx + 5.0,
            close_cy - 5.0,
            close_cx - 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        state.hit_pipeline_close = Some(Hit::new(close_cx - 14.0, close_cy - 14.0, 28.0, 28.0, 0));
        ui.fill(px + 20.0, py + 78.0, panel_w - 40.0, 1.0, (47, 48, 54));

        let job = state.recompile_job.as_ref();
        let running = job.map(|j| j.is_running()).unwrap_or(false);
        let finished_ok = job
            .and_then(|j| j.finished.as_ref())
            .map(|r| r.is_ok())
            .unwrap_or(false);
        let finished_err = job
            .and_then(|j| j.finished.as_ref())
            .map(|r| r.is_err())
            .unwrap_or(false);
        let progress = job.map(|j| j.progress.clone()).unwrap_or_default();
        let percent = if finished_ok {
            100u8
        } else {
            progress.percent.min(100)
        };
        let step = if finished_ok { 4u8 } else { progress.step };
        let elapsed = job
            .and_then(|j| j.elapsed)
            .or_else(|| job.map(|j| j.started.elapsed().as_secs_f32()))
            .unwrap_or(0.0);
        let blocks = progress.blocks;
        let instructions = progress.instructions;

        let left_x = px + 28.0;
        let left_w = panel_w * 0.54;
        let (status_text, status_color) = if !running && job.is_none() {
            ("Prêt à recompiler".to_string(), (232, 233, 237))
        } else if finished_ok {
            ("Recompilation terminée (100%)".to_string(), (132, 224, 172))
        } else if finished_err {
            ("Échec de la recompilation".to_string(), (244, 132, 124))
        } else {
            (
                format!("Compilation en cours... ({percent}%)"),
                (241, 242, 246),
            )
        };
        ui.text(left_x, py + 98.0, &status_text, STYLE_BODY, status_color);
        let bar_x = left_x;
        let bar_y = py + 124.0;
        let bar_w = left_w;
        ui.rounded(bar_x, bar_y, bar_w, 8.0, [4.0; 4], (40, 41, 47));
        if percent > 0 {
            let fill_w = (bar_w * percent as f32 / 100.0).max(6.0).min(bar_w);
            ui.rounded(bar_x, bar_y, fill_w, 8.0, [4.0; 4], C_ACCENT);
        }
        let detail_line = if running {
            format!(
                "{} ({percent}%) - {}",
                progress.detail,
                progress_step_detail(step)
            )
        } else if finished_ok {
            format!("{} ({percent}%) - {:.1} s", progress.detail, elapsed)
        } else if let Some(Err(e)) = job.and_then(|j| j.finished.as_ref()) {
            format!("{} ({percent}%) - {e}", progress.detail)
        } else {
            "Sélectionnez Recompiler (C11) pour lancer le pipeline.".to_string()
        };
        let fitted = fit_text(&detail_line, STYLE_SMALL, left_w);
        ui.text(left_x, py + 142.0, &fitted, STYLE_SMALL, (139, 140, 144));

        let area_y = py + 172.0;
        let area_h = panel_h - 172.0 - 68.0;
        if state.pipeline_show_logs {
            ui.rounded_border(
                left_x,
                area_y,
                left_w,
                area_h,
                [10.0; 4],
                1.0,
                (45, 46, 52),
                (17, 18, 24),
            );
            ui.text(
                left_x + 12.0,
                area_y + 9.0,
                "LOGS",
                STYLE_SMALL,
                (245, 197, 66),
            );
            let lines: Vec<String> = job
                .map(|j| j.logs.iter().rev().take(13).rev().cloned().collect())
                .unwrap_or_default();
            if lines.is_empty() {
                ui.text(
                    left_x + 12.0,
                    area_y + 30.0,
                    "Aucun log pour l'instant.",
                    STYLE_SMALL,
                    (126, 127, 131),
                );
            } else {
                let max_w = left_w - 24.0;
                for (i, line) in lines.iter().enumerate() {
                    let fit = fit_text(line, STYLE_SMALL, max_w);
                    ui.text(
                        left_x + 12.0,
                        area_y + 28.0 + i as f32 * 17.0,
                        &fit,
                        STYLE_SMALL,
                        (200, 201, 205),
                    );
                }
            }
        } else {
            let step_labels = [
                if blocks > 0 {
                    format!("Analyse CFG 65816 ({} blocs de base)", format_count(blocks))
                } else {
                    "Analyse CFG 65816".to_string()
                },
                "Génération C11 par banque (LoROM / HiROM)".to_string(),
                format!(
                    "Compilation C ({})",
                    if cfg!(target_os = "windows") {
                        "sfc_game.dll"
                    } else if cfg!(target_os = "macos") {
                        "libsfc_game.dylib"
                    } else {
                        "libsfc_game.so"
                    }
                ),
                "Liaison et vérification de la bibliothèque".to_string(),
                "Chargement dynamique (dlopen)".to_string(),
            ];
            for (i, label) in step_labels.iter().enumerate() {
                let y = area_y + i as f32 * 31.0;
                let is_done =
                    finished_ok || (step > i as u8) || (finished_err && progress.step > i as u8);
                let is_active = running && step == i as u8;
                let icon_cx = left_x + 8.0;
                let icon_cy = y + 6.0;
                if is_done {
                    ui.line(
                        icon_cx - 4.0,
                        icon_cy,
                        icon_cx - 1.0,
                        icon_cy + 3.5,
                        1.8,
                        (110, 220, 158),
                    );
                    ui.line(
                        icon_cx - 1.0,
                        icon_cy + 3.5,
                        icon_cx + 5.0,
                        icon_cy - 3.5,
                        1.8,
                        (110, 220, 158),
                    );
                } else if is_active {
                    ui.ring(icon_cx, icon_cy, 5.0, 1.7, (245, 197, 66));
                } else {
                    ui.rounded_border(
                        icon_cx - 4.5,
                        icon_cy - 4.5,
                        9.0,
                        9.0,
                        [2.0; 4],
                        1.4,
                        (97, 98, 104),
                        (29, 30, 36),
                    );
                }
                let fit = fit_text(label, STYLE_SMALL, left_w - 26.0);
                ui.text(
                    left_x + 20.0,
                    y,
                    &fit,
                    STYLE_SMALL,
                    if is_done {
                        (222, 223, 227)
                    } else if is_active {
                        (245, 246, 250)
                    } else {
                        (150, 151, 155)
                    },
                );
                if is_active && step == 2 {
                    ui.text(
                        left_x + 20.0,
                        y + 15.0,
                        "Compilation des modules natifs...",
                        STYLE_SMALL,
                        (123, 124, 128),
                    );
                }
            }
        }

        // Colonne droite : télémétrie + aperçu de code.
        let right_x = px + panel_w - 28.0 - 280.0;
        let card_w = 134.0;
        let card_h = 68.0;
        let cards: [PipelineCard; 4] = [
            (
                "Blocs C11",
                if blocks > 0 {
                    format_count(blocks)
                } else {
                    "—".to_string()
                },
                "traduits",
                (126, 222, 166),
            ),
            (
                "Instructions",
                if instructions > 0 {
                    format_count(instructions)
                } else {
                    "—".to_string()
                },
                "C11",
                (245, 197, 66),
            ),
            (
                "Temps écoulé",
                format!("{elapsed:.1} s"),
                if running { "en cours" } else { "total" },
                (161, 162, 166),
            ),
            (
                "Optimisations",
                opt_label(self.settings.opt_level).to_string(),
                "ABI v3",
                (161, 162, 166),
            ),
        ];
        for (i, (title, value, sub, sub_color)) in cards.iter().enumerate() {
            let cx = right_x + (i % 2) as f32 * (card_w + 12.0);
            let cy = py + 98.0 + (i / 2) as f32 * (card_h + 10.0);
            ui.rounded_border(
                cx,
                cy,
                card_w,
                card_h,
                [10.0; 4],
                1.0,
                (49, 50, 56),
                (32, 33, 39),
            );
            ui.text(cx + 11.0, cy + 8.0, title, STYLE_SMALL, (140, 141, 145));
            let value_fit = fit_text(value, STYLE_BODY, card_w - 22.0);
            ui.text(
                cx + 11.0,
                cy + 24.0,
                &value_fit,
                STYLE_BODY,
                (245, 246, 250),
            );
            ui.text(cx + 11.0, cy + 49.0, sub, STYLE_SMALL, *sub_color);
        }
        let code_x = right_x;
        let code_y = py + 98.0 + 2.0 * (card_h + 10.0) + 2.0;
        let code_w = card_w * 2.0 + 12.0;
        let code_h = area_y + area_h - code_y;
        ui.rounded_border(
            code_x,
            code_y,
            code_w,
            code_h,
            [10.0; 4],
            1.0,
            (45, 46, 52),
            (17, 18, 24),
        );
        let code_lines = [
            ("static void sfc_blk_80_8000(", (150, 198, 255)),
            ("    SfcCpuState *cpu,", (211, 212, 216)),
            ("    SfcRuntimeApi *rt) {", (211, 212, 216)),
            ("    sfc_exec_readop(cpu, rt,", (211, 212, 216)),
            ("        SFC_OP_LDA,", (211, 212, 216)),
            ("        SFC_MODE_IMM);", (211, 212, 216)),
            ("}", (211, 212, 216)),
        ];
        for (i, (line, color)) in code_lines.iter().enumerate() {
            let fit = fit_text(line, STYLE_SMALL, code_w - 20.0);
            ui.text(
                code_x + 10.0,
                code_y + 10.0 + i as f32 * 16.0,
                &fit,
                STYLE_SMALL,
                *color,
            );
        }

        // Pied : séparateur + boutons.
        let footer_y = py + panel_h - 58.0;
        ui.fill(px + 20.0, footer_y, panel_w - 40.0, 1.0, (47, 48, 54));
        let btn_y = footer_y + 13.0;
        let logs_label = if state.pipeline_show_logs {
            "Masquer les logs"
        } else {
            "Voir les logs"
        };
        let logs_w = text_width(&display_text(logs_label), STYLE_SMALL) + 28.0;
        let logs_x = px + panel_w - 26.0 - logs_w;
        ui.rounded_border(
            logs_x,
            btn_y,
            logs_w,
            32.0,
            [8.0; 4],
            1.1,
            (65, 66, 72),
            (38, 39, 45),
        );
        ui.text_center(
            logs_x + logs_w * 0.5,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            logs_label,
            STYLE_SMALL,
            (229, 230, 234),
        );
        state.hit_pipeline_logs = Some(Hit::new(logs_x, btn_y, logs_w, 32.0, 0));
        let cancel_label = if running { "Annuler" } else { "Fermer" };
        let cancel_w = text_width(&display_text(cancel_label), STYLE_SMALL) + 28.0;
        let cancel_x = logs_x - 10.0 - cancel_w;
        ui.rounded_border(
            cancel_x,
            btn_y,
            cancel_w,
            32.0,
            [8.0; 4],
            1.1,
            (65, 66, 72),
            (38, 39, 45),
        );
        ui.text_center(
            cancel_x + cancel_w * 0.5,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            cancel_label,
            STYLE_SMALL,
            (229, 230, 234),
        );
        state.hit_pipeline_cancel = Some(Hit::new(cancel_x, btn_y, cancel_w, 32.0, 0));
    }

    fn open_bso_editor(&self, state: &mut LibraryState) {
        let Some((rom, title)) = state
            .current_entry()
            .map(|e| (e.path.clone(), e.name_display.clone()))
        else {
            return;
        };
        let config = discover_bso(&rom)
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|t| parse_bso(&t).config)
            .unwrap_or_else(|| WidescreenConfig {
                // Nouveau profil : 352×224 en PAR 8:7 (lignes actives
                // complètes) pour remplir directement le cadre 16:9.
                overscan: true,
                pixel_aspect: true,
                ..WidescreenConfig::default()
            });
        state.bso_editor = Some(BsoEditorState {
            rom,
            title,
            config,
            selected: 0,
            hits: Vec::new(),
            hit_save: None,
            hit_cancel: None,
            hit_close: None,
            message: None,
        });
        state.status.clear();
        state.status_until = None;
    }

    fn save_bso_editor(&self, state: &mut LibraryState) {
        let Some((result, bso_text)) = state
            .bso_editor
            .as_ref()
            .map(|ed| (bso_editor_save(ed), ed.config.to_bso_string()))
        else {
            return;
        };
        match result {
            Ok(path) => {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("bso")
                    .to_string();
                state.status = format!("BSO enregistré : {name} ({bso_text})");
                state.status_error = false;
                state.status_until = Some(Instant::now() + Duration::from_secs(4));
                state.detail_for = None;
                state.bso_editor = None;
            }
            Err(e) => {
                if let Some(editor) = state.bso_editor.as_mut() {
                    editor.message = Some(e);
                }
            }
        }
    }

    fn open_project_picker(&self, state: &mut LibraryState) {
        let Some(entry) = state.current_entry().cloned() else {
            return;
        };
        let expected = self.load_cartridge_for_rom(&entry.path).ok().map(|cart| {
            (
                format!("{:016x}", sfcrecomp_recomp::codegen::fnv1a64(&cart.rom)),
                cart.rom.len() as u64,
            )
        });
        let mut projects: Vec<(PathBuf, ProjectSummary)> = Vec::new();
        if let Some(cfg) = crate::config_path() {
            if let Some(parent) = cfg.parent() {
                let base = parent.join("recompiled");
                if let Ok(read) = fs::read_dir(&base) {
                    for e in read.flatten() {
                        let dir = e.path();
                        if dir.is_dir() {
                            if let Some(summary) = read_project_summary(&dir) {
                                projects.push((dir, summary));
                            }
                        }
                    }
                }
            }
        }
        projects.sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
        let auto_dir =
            compiled_project_dir(&entry.path).filter(|d| d.join("manifest.json").is_file());
        let auto_summary = auto_dir.as_deref().and_then(read_project_summary);
        let key = rom_pref_key(&entry.path);
        let manual = state.prefs.projects.get(&key).cloned();
        let forced_interp = manual.as_deref() == Some("");
        let manual_dir = manual
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let auto_detail = match (&auto_dir, &auto_summary) {
            (Some(dir), Some(summary)) => format!(
                "Projet par défaut : {} — {} — {} blocs",
                dir.file_name().and_then(|n| n.to_str()).unwrap_or("projet"),
                summary.title,
                summary.blocks
            ),
            (Some(dir), None) => format!("Projet par défaut : {}", dir.display()),
            (None, _) => "Aucun projet par défaut (interpréteur)".to_string(),
        };
        let mut choices = vec![
            ProjectChoice {
                label: "Automatique".to_string(),
                detail: auto_detail,
                badge: None,
                kind: ProjectChoiceKind::Auto,
                current: manual.is_none(),
            },
            ProjectChoice {
                label: "Interpréteur (sans projet C11)".to_string(),
                detail: "Forcer le backend interpréteur pour cette ROM".to_string(),
                badge: None,
                kind: ProjectChoiceKind::Interpreter,
                current: forced_interp,
            },
        ];
        for (dir, summary) in projects {
            let compatible = expected
                .as_ref()
                .map(|(h, l)| *h == summary.hash && *l == summary.rom_len)
                .unwrap_or(false);
            let name = dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("projet")
                .to_string();
            let title = if summary.title.trim().is_empty() || summary.title == "?" {
                name.clone()
            } else {
                summary.title.clone()
            };
            let hash_short: String = summary.hash.chars().take(8).collect();
            let abi = if summary.abi_version == 3 {
                String::new()
            } else {
                format!(" — ABI v{}", summary.abi_version)
            };
            let detail = format!(
                "{} — {}… — {} blocs{}",
                title, hash_short, summary.blocks, abi
            );
            let badge = if compatible {
                Some(("Compatible".to_string(), (24, 60, 46), (126, 222, 166)))
            } else {
                Some(("Incompatible".to_string(), (74, 53, 30), (248, 186, 98)))
            };
            let current = manual_dir
                .as_ref()
                .map(|m| paths_equal(m, &dir))
                .unwrap_or(false);
            choices.push(ProjectChoice {
                label: name,
                detail,
                badge,
                kind: ProjectChoiceKind::Project { dir, compatible },
                current,
            });
        }
        let selected = choices.iter().position(|c| c.current).unwrap_or(0);
        state.project_picker = Some(ProjectPickerState {
            rom: entry.path,
            title: entry.name_display,
            choices,
            selected,
            scroll: 0,
            hits: Vec::new(),
            hit_use: None,
            hit_cancel: None,
            hit_close: None,
        });
        state.status.clear();
        state.status_until = None;
    }

    fn apply_project_picker(state: &mut LibraryState) {
        let Some(choice) = state
            .project_picker
            .as_ref()
            .and_then(|p| p.choices.get(p.selected))
            .cloned()
        else {
            return;
        };
        let Some(rom) = state.project_picker.as_ref().map(|p| p.rom.clone()) else {
            return;
        };
        let key = rom_pref_key(&rom);
        let msg = match choice.kind {
            ProjectChoiceKind::Auto => {
                state.prefs.projects.remove(&key);
                "Projet C11 : automatique".to_string()
            }
            ProjectChoiceKind::Interpreter => {
                state.prefs.projects.insert(key, String::new());
                "Projet C11 : interpréteur forcé".to_string()
            }
            ProjectChoiceKind::Project { dir, compatible } => {
                if !compatible {
                    state.set_status(
                        format!("Projet incompatible avec la ROM : {}", choice.label),
                        true,
                    );
                    return;
                }
                let saved = dir.to_string_lossy().into_owned();
                state.prefs.projects.insert(key, saved);
                format!(
                    "Projet C11 : {}",
                    dir.file_name().and_then(|n| n.to_str()).unwrap_or("projet")
                )
            }
        };
        state.prefs.save();
        state.project_picker = None;
        state.detail_for = None;
        state.set_status(msg, false);
    }

    fn draw_project_picker_modal(&self, ui: &Ui, state: &mut LibraryState) {
        let (ww, wh) = self.ui_window_pixels();
        let k = (wh as f32 / UI_HEIGHT).max(0.35);
        let lw = ww as f32 / k;
        let lh = wh as f32 / k;
        ui.fill_alpha(0.0, 0.0, lw, lh, (6, 7, 13), 132);
        let panel_w = (lw - 180.0).clamp(680.0, 880.0);
        let panel_h = (lh - 150.0).clamp(400.0, 520.0);
        let px = ((lw - panel_w) * 0.5).max(12.0);
        let py = ((lh - panel_h) * 0.5).max(16.0);
        ui.rounded_alpha(
            px + 3.0,
            py + 8.0,
            panel_w,
            panel_h,
            [20.0; 4],
            (0, 0, 0),
            120,
        );
        ui.rounded_border(
            px,
            py,
            panel_w,
            panel_h,
            [16.0; 4],
            1.4,
            (68, 69, 75),
            (22, 23, 29),
        );
        ui.text(
            px + 28.0,
            py + 20.0,
            "PROJETS RECOMPILES",
            STYLE_HEADING,
            (248, 249, 253),
        );
        let close_cx = px + panel_w - 30.0;
        let close_cy = py + 30.0;
        ui.line(
            close_cx - 5.0,
            close_cy - 5.0,
            close_cx + 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        ui.line(
            close_cx + 5.0,
            close_cy - 5.0,
            close_cx - 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        let close_hit = Hit::new(close_cx - 14.0, close_cy - 14.0, 28.0, 28.0, 0);
        ui.fill(px + 20.0, py + 78.0, panel_w - 40.0, 1.0, (47, 48, 54));

        let Some(picker) = state.project_picker.as_mut() else {
            return;
        };
        picker.hit_close = Some(close_hit);
        let subtitle = format!(
            "{} — {} projet(s) dans <config>/recompiled",
            picker.title,
            picker.choices.len().saturating_sub(2)
        );
        let subtitle = fit_text(&display_text(&subtitle), STYLE_SMALL, panel_w - 120.0);
        ui.text(
            px + 28.0,
            py + 52.0,
            &subtitle,
            STYLE_SMALL,
            (143, 144, 148),
        );

        let body_x = px + 24.0;
        let body_y = py + 88.0;
        let body_w = panel_w - 48.0;
        let body_h = panel_h - 88.0 - 70.0;
        ui.rounded_border(
            body_x,
            body_y,
            body_w,
            body_h,
            [10.0; 4],
            1.0,
            (45, 46, 52),
            (17, 18, 24),
        );
        let row_h = 44.0;
        let rows = (((body_h - 8.0) / row_h).floor() as usize).max(1);
        let total = picker.choices.len();
        if picker.selected < picker.scroll {
            picker.scroll = picker.selected;
        }
        if picker.selected >= picker.scroll + rows {
            picker.scroll = picker.selected + 1 - rows;
        }
        let max_scroll = total.saturating_sub(rows);
        picker.scroll = picker.scroll.min(max_scroll);
        picker.hits.clear();
        for i in 0..rows {
            let idx = picker.scroll + i;
            if idx >= total {
                break;
            }
            let row_y = body_y + 4.0 + i as f32 * row_h;
            let choice = &picker.choices[idx];
            let selected = idx == picker.selected;
            let bg = if selected { (38, 39, 45) } else { (27, 28, 34) };
            let border = if selected { C_ACCENT } else { (50, 51, 57) };
            ui.rounded_border(
                body_x + 4.0,
                row_y,
                body_w - 8.0,
                row_h - 4.0,
                [8.0; 4],
                1.2,
                border,
                bg,
            );
            let badge_text = if choice.current {
                if matches!(
                    choice.kind,
                    ProjectChoiceKind::Project {
                        compatible: false,
                        ..
                    }
                ) {
                    Some((
                        "Actuel · incompatible".to_string(),
                        (74, 53, 30),
                        (248, 186, 98),
                    ))
                } else {
                    Some(("Actuel".to_string(), (43, 44, 50), (204, 205, 209)))
                }
            } else {
                choice.badge.clone()
            };
            let badge_w = badge_text
                .as_ref()
                .map(|(t, _, _)| text_width(&display_text(t), STYLE_SMALL) + 18.0)
                .unwrap_or(0.0);
            let text_w = body_w - 8.0 - 24.0 - badge_w - 12.0;
            let label = fit_text(&choice.label, STYLE_BODY, text_w);
            ui.text(
                body_x + 16.0,
                row_y + 6.0,
                &label,
                STYLE_BODY,
                if selected {
                    (245, 246, 250)
                } else {
                    (222, 223, 227)
                },
            );
            let detail = fit_text(&choice.detail, STYLE_SMALL, text_w);
            ui.text(
                body_x + 16.0,
                row_y + 25.0,
                &detail,
                STYLE_SMALL,
                (143, 144, 148),
            );
            if let Some((text, bg, fg)) = badge_text {
                draw_badge_right(ui, body_x + body_w - 16.0, row_y + 9.0, &text, bg, fg);
            }
            picker.hits.push(Hit::new(
                body_x + 4.0,
                row_y,
                body_w - 8.0,
                row_h - 4.0,
                idx,
            ));
        }
        if total > rows {
            let track_x = body_x + body_w - 8.0;
            let track_y = body_y + 8.0;
            let track_h = body_h - 16.0;
            ui.rounded(track_x, track_y, 4.0, track_h, [2.0; 4], (33, 34, 40));
            let thumb_h = ((rows as f32 / total as f32) * track_h).max(22.0);
            let t = if max_scroll > 0 {
                picker.scroll as f32 / max_scroll as f32
            } else {
                0.0
            };
            let thumb_y = track_y + t.clamp(0.0, 1.0) * (track_h - thumb_h);
            ui.rounded(track_x, thumb_y, 4.0, thumb_h, [2.0; 4], C_ACCENT);
        }

        let btn_y = py + panel_h - 46.0;
        let use_label = "Utiliser";
        let use_w = text_width(&display_text(use_label), STYLE_SMALL) + 28.0;
        let use_x = px + panel_w - 24.0 - use_w;
        ui.rounded(use_x, btn_y, use_w, 32.0, [8.0; 4], C_ACCENT);
        ui.text_center(
            use_x + use_w * 0.5,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            use_label,
            STYLE_SMALL,
            (27, 22, 5),
        );
        picker.hit_use = Some(Hit::new(use_x, btn_y, use_w, 32.0, 0));
        let cancel_label = "Fermer (Échap)";
        let cancel_w = text_width(&display_text(cancel_label), STYLE_SMALL) + 28.0;
        let cancel_x = use_x - 10.0 - cancel_w;
        ui.rounded_border(
            cancel_x,
            btn_y,
            cancel_w,
            32.0,
            [8.0; 4],
            1.1,
            (65, 66, 72),
            (38, 39, 45),
        );
        ui.text_center(
            cancel_x + cancel_w * 0.5,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            cancel_label,
            STYLE_SMALL,
            (229, 230, 234),
        );
        picker.hit_cancel = Some(Hit::new(cancel_x, btn_y, cancel_w, 32.0, 0));
        ui.text(
            px + 28.0,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            "Flèches : choisir — Entrée : utiliser",
            STYLE_SMALL,
            (123, 124, 128),
        );
    }

    fn open_log_viewer(&self, state: &mut LibraryState) {
        let Some(entry) = state.current_entry().cloned() else {
            return;
        };
        let Some(path) = recompile_log_path_for(&entry.path, &state.prefs) else {
            state.set_status("Aucun journal de recompilation pour ce jeu", true);
            return;
        };
        match read_log_lines(&path) {
            Ok(lines) => {
                state.log_viewer = Some(LogViewerState {
                    title: entry.name_display.clone(),
                    path,
                    lines,
                    scroll: usize::MAX,
                    hit_close: None,
                });
                state.status.clear();
                state.status_until = None;
            }
            Err(_) => {
                state.set_status("Aucun journal de recompilation pour ce jeu", true);
            }
        }
    }

    fn draw_log_viewer_modal(&self, ui: &Ui, state: &mut LibraryState) {
        let (ww, wh) = self.ui_window_pixels();
        let k = (wh as f32 / UI_HEIGHT).max(0.35);
        let lw = ww as f32 / k;
        let lh = wh as f32 / k;
        ui.fill_alpha(0.0, 0.0, lw, lh, (6, 7, 13), 132);
        let panel_w = (lw - 120.0).clamp(700.0, 960.0);
        let panel_h = (lh - 120.0).clamp(420.0, 600.0);
        let px = ((lw - panel_w) * 0.5).max(12.0);
        let py = ((lh - panel_h) * 0.5).max(16.0);
        ui.rounded_alpha(
            px + 3.0,
            py + 8.0,
            panel_w,
            panel_h,
            [20.0; 4],
            (0, 0, 0),
            120,
        );
        ui.rounded_border(
            px,
            py,
            panel_w,
            panel_h,
            [16.0; 4],
            1.4,
            (68, 69, 75),
            (22, 23, 29),
        );
        ui.text(
            px + 28.0,
            py + 20.0,
            "JOURNAL DE RECOMPILATION",
            STYLE_HEADING,
            (248, 249, 253),
        );
        let close_cx = px + panel_w - 30.0;
        let close_cy = py + 30.0;
        ui.line(
            close_cx - 5.0,
            close_cy - 5.0,
            close_cx + 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        ui.line(
            close_cx + 5.0,
            close_cy - 5.0,
            close_cx - 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        let close_hit = Hit::new(close_cx - 14.0, close_cy - 14.0, 28.0, 28.0, 0);
        ui.fill(px + 20.0, py + 78.0, panel_w - 40.0, 1.0, (47, 48, 54));

        let body_x = px + 28.0;
        let body_y = py + 90.0;
        let body_w = panel_w - 56.0;
        let body_h = panel_h - 90.0 - 46.0;
        ui.rounded_border(
            body_x,
            body_y,
            body_w,
            body_h,
            [10.0; 4],
            1.0,
            (45, 46, 52),
            (17, 18, 24),
        );
        let Some(viewer) = state.log_viewer.as_mut() else {
            return;
        };
        viewer.hit_close = Some(close_hit);
        let subtitle = format!("{} — {}", viewer.title, viewer.path.display());
        let subtitle = fit_text(&display_text(&subtitle), STYLE_SMALL, panel_w - 120.0);
        ui.text(
            px + 28.0,
            py + 52.0,
            &subtitle,
            STYLE_SMALL,
            (143, 144, 148),
        );

        let line_h = 16.0;
        let rows = (((body_h - 16.0) / line_h).floor() as usize).max(1);
        let total = viewer.lines.len();
        let max_scroll = total.saturating_sub(rows);
        viewer.scroll = viewer.scroll.min(max_scroll);
        let text_x = body_x + 12.0;
        let text_w = body_w - 34.0;
        for i in 0..rows {
            let idx = viewer.scroll + i;
            if idx >= total {
                break;
            }
            let line = &viewer.lines[idx];
            let fit = fit_text(line, STYLE_SMALL, text_w);
            let color = if line.contains("Erreur")
                || line.contains("Échec")
                || line.contains("échec")
                || line.contains("illisible")
            {
                (244, 132, 124)
            } else if line.contains("Bibliothèque prête") || line.contains("Journal :") {
                (132, 224, 172)
            } else if line.contains("annul") || line.contains("Annul") {
                (240, 180, 110)
            } else {
                (207, 208, 212)
            };
            ui.text(
                text_x,
                body_y + 9.0 + i as f32 * line_h,
                &fit,
                STYLE_SMALL,
                color,
            );
        }
        if total > rows {
            let track_x = body_x + body_w - 10.0;
            let track_y = body_y + 8.0;
            let track_h = body_h - 16.0;
            ui.rounded(track_x, track_y, 4.0, track_h, [2.0; 4], (33, 34, 40));
            let thumb_h = ((rows as f32 / total as f32) * track_h).max(24.0);
            let t = if max_scroll > 0 {
                viewer.scroll as f32 / max_scroll as f32
            } else {
                0.0
            };
            let thumb_y = track_y + t.clamp(0.0, 1.0) * (track_h - thumb_h);
            ui.rounded(track_x, thumb_y, 4.0, thumb_h, [2.0; 4], C_ACCENT);
        }
        ui.text(
            px + 28.0,
            py + panel_h - 34.0,
            "Flèches / PgUp-PgDn / Home-Fin : défiler — Échap : fermer",
            STYLE_SMALL,
            (123, 124, 128),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_bso_editor_input(
        &mut self,
        state: &mut LibraryState,
        up: bool,
        down: bool,
        left: bool,
        right: bool,
        confirm: bool,
        back: bool,
    ) {
        let click = state.pending_click.take().map(|(mx, my)| {
            let k = state.ui_k.max(0.1);
            (mx / k, my / k)
        });
        let mut save = false;
        let mut cancel = false;
        if let Some(editor) = state.bso_editor.as_mut() {
            if confirm {
                save = true;
            }
            if back {
                cancel = true;
            }
            if !save && !cancel {
                if up {
                    editor.selected = (editor.selected + BSO_EDITOR_ROWS - 1) % BSO_EDITOR_ROWS;
                }
                if down {
                    editor.selected = (editor.selected + 1) % BSO_EDITOR_ROWS;
                }
                if left {
                    bso_adjust_row(&mut editor.config, editor.selected, -1);
                    editor.message = None;
                }
                if right {
                    bso_adjust_row(&mut editor.config, editor.selected, 1);
                    editor.message = None;
                }
                if let Some((vx, vy)) = click {
                    if editor
                        .hit_close
                        .map(|h| h.contains(vx, vy))
                        .unwrap_or(false)
                        || editor
                            .hit_cancel
                            .map(|h| h.contains(vx, vy))
                            .unwrap_or(false)
                    {
                        cancel = true;
                    } else if editor.hit_save.map(|h| h.contains(vx, vy)).unwrap_or(false) {
                        save = true;
                    } else {
                        for hit in &editor.hits {
                            if hit.contains(vx, vy) {
                                if editor.selected == hit.idx {
                                    bso_adjust_row(&mut editor.config, hit.idx, 1);
                                    editor.message = None;
                                } else {
                                    editor.selected = hit.idx;
                                }
                                break;
                            }
                        }
                    }
                }
            }
        }
        if cancel {
            state.bso_editor = None;
        } else if save {
            self.save_bso_editor(state);
        }
    }

    fn draw_bso_editor_modal(&self, ui: &Ui, state: &mut LibraryState) {
        let (ww, wh) = self.ui_window_pixels();
        let k = (wh as f32 / UI_HEIGHT).max(0.35);
        let lw = ww as f32 / k;
        let lh = wh as f32 / k;
        let Some(editor) = state.bso_editor.as_mut() else {
            return;
        };
        ui.fill_alpha(0.0, 0.0, lw, lh, (6, 7, 13), 140);
        let panel_w = (lw - 180.0).clamp(600.0, 760.0);
        let row_h = 30.0;
        let panel_h = 76.0 + BSO_EDITOR_ROWS as f32 * row_h + 120.0;
        let px = ((lw - panel_w) * 0.5).max(12.0);
        let py = ((lh - panel_h) * 0.5).max(8.0);
        ui.rounded_alpha(
            px + 3.0,
            py + 8.0,
            panel_w,
            panel_h,
            [20.0; 4],
            (0, 0, 0),
            120,
        );
        ui.rounded_border(
            px,
            py,
            panel_w,
            panel_h,
            [16.0; 4],
            1.4,
            (68, 69, 75),
            (22, 23, 29),
        );
        ui.text(
            px + 28.0,
            py + 20.0,
            "Éditeur BSO",
            STYLE_HEADING,
            (248, 249, 253),
        );
        let subtitle = fit_text(
            &format!("{} — widescreen par ROM (format bsnes-hd)", editor.title),
            STYLE_SMALL,
            panel_w - 92.0,
        );
        ui.text(
            px + 28.0,
            py + 49.0,
            &subtitle,
            STYLE_SMALL,
            (143, 144, 148),
        );
        let close_cx = px + panel_w - 30.0;
        let close_cy = py + 30.0;
        ui.line(
            close_cx - 5.0,
            close_cy - 5.0,
            close_cx + 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        ui.line(
            close_cx + 5.0,
            close_cy - 5.0,
            close_cx - 5.0,
            close_cy + 5.0,
            1.8,
            (169, 170, 174),
        );
        editor.hit_close = Some(Hit::new(close_cx - 14.0, close_cy - 14.0, 28.0, 28.0, 0));
        ui.fill(px + 20.0, py + 70.0, panel_w - 40.0, 1.0, (47, 48, 54));

        let rows_top = py + 80.0;
        let left = px + 28.0;
        let right = px + panel_w - 26.0;
        editor.hits.clear();
        for row in 0..BSO_EDITOR_ROWS {
            let ry = rows_top + row as f32 * row_h;
            let selected = row == editor.selected;
            if selected {
                ui.rounded_alpha(
                    px + 16.0,
                    ry,
                    panel_w - 32.0,
                    row_h - 2.0,
                    [7.0; 4],
                    (41, 42, 48),
                    170,
                );
            }
            let text_y = ry + (row_h - 2.0 - STYLE_SMALL.cap()) * 0.5;
            ui.text(
                left,
                text_y,
                bso_row_label(row),
                STYLE_SMALL,
                if selected {
                    (246, 247, 251)
                } else {
                    (212, 213, 217)
                },
            );
            let value = bso_row_value(&editor.config, row);
            let fit = fit_text(&value, STYLE_SMALL, panel_w * 0.46);
            ui.text_right(
                right - 36.0,
                text_y,
                &fit,
                STYLE_SMALL,
                if selected {
                    (238, 239, 243)
                } else {
                    (178, 179, 183)
                },
            );
            let chev_color = if selected {
                (150, 174, 235)
            } else {
                (113, 114, 120)
            };
            icon_chevron_left(ui, right - 24.0, ry + (row_h - 2.0) * 0.5, chev_color);
            icon_chevron_right(ui, right - 8.0, ry + (row_h - 2.0) * 0.5, chev_color);
            editor
                .hits
                .push(Hit::new(px + 16.0, ry, panel_w - 32.0, row_h - 2.0, row));
        }

        let hint_y = rows_top + BSO_EDITOR_ROWS as f32 * row_h + 6.0;
        if let Some(message) = &editor.message {
            let fit = fit_text(message, STYLE_SMALL, panel_w - 56.0);
            ui.text(px + 28.0, hint_y, &fit, STYLE_SMALL, (246, 138, 130));
        } else {
            let preview = format!(
                "{} : {}",
                bso_editor_path(&editor.rom)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(".bso"),
                editor.config.to_bso_string()
            );
            let fit = fit_text(&preview, STYLE_SMALL, panel_w - 56.0);
            ui.text(px + 28.0, hint_y, &fit, STYLE_SMALL, (129, 130, 134));
        }

        let btn_y = py + panel_h - 46.0;
        let save_label = "Enregistrer (Entrée)";
        let save_w = text_width(&display_text(save_label), STYLE_SMALL) + 30.0;
        let save_x = right - save_w;
        ui.rounded(save_x, btn_y, save_w, 32.0, [8.0; 4], C_ACCENT);
        ui.text_center(
            save_x + save_w * 0.5,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            save_label,
            STYLE_SMALL,
            (27, 22, 5),
        );
        editor.hit_save = Some(Hit::new(save_x, btn_y, save_w, 32.0, 0));
        let cancel_label = "Annuler (Échap)";
        let cancel_w = text_width(&display_text(cancel_label), STYLE_SMALL) + 30.0;
        let cancel_x = save_x - 10.0 - cancel_w;
        ui.rounded_border(
            cancel_x,
            btn_y,
            cancel_w,
            32.0,
            [8.0; 4],
            1.1,
            (64, 65, 71),
            (37, 38, 44),
        );
        ui.text_center(
            cancel_x + cancel_w * 0.5,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            cancel_label,
            STYLE_SMALL,
            (226, 227, 231),
        );
        editor.hit_cancel = Some(Hit::new(cancel_x, btn_y, cancel_w, 32.0, 0));
        ui.text(
            px + 28.0,
            btn_y + (32.0 - STYLE_SMALL.cap()) * 0.5,
            "Flèches : modifier",
            STYLE_SMALL,
            (119, 120, 124),
        );
    }

    // -----------------------------------------------------------------------
    // Événements et entrées
    // -----------------------------------------------------------------------

    fn poll_library_events(&mut self, state: &mut LibraryState) {
        let mut ev = [0u8; 256];
        loop {
            let has = unsafe { (self.sdl.poll_event)(ev.as_mut_ptr() as *mut c_void) };
            if has == 0 {
                break;
            }
            let ty = u32::from_le_bytes([ev[0], ev[1], ev[2], ev[3]]);
            match ty {
                SDL_EVENT_QUIT => {
                    self.quit = true;
                    self.window_close = true;
                }
                SDL_EVENT_TEXT_INPUT => {
                    if state.view == LibView::Library {
                        let e = unsafe {
                            std::ptr::read_unaligned(ev.as_ptr() as *const UiTextInputEvent)
                        };
                        if !e.text.is_null() {
                            let text = unsafe { CStr::from_ptr(e.text) }.to_string_lossy();
                            for ch in text.chars() {
                                if state.pending_text.len() >= 48 {
                                    break;
                                }
                                if ch.is_ascii_alphanumeric()
                                    || ch == ' '
                                    || ch == '-'
                                    || ch == '_'
                                    || ch == '\''
                                    || matches!(
                                        ch,
                                        'é' | 'è' | 'ê' | 'ë' | 'à' | 'â' | 'ç' | 'ù' | 'û'
                                    )
                                {
                                    state.pending_text.push(ch);
                                }
                            }
                        }
                    }
                }
                SDL_EVENT_MOUSE_BUTTON_DOWN => {
                    let e = unsafe {
                        std::ptr::read_unaligned(ev.as_ptr() as *const UiMouseButtonEvent)
                    };
                    if e.button == 1 && e.down != 0 {
                        state.pending_click = Some((e.x, e.y));
                    }
                }
                SDL_EVENT_MOUSE_WHEEL => {
                    // SDL_MouseWheelEvent : `y` suit type, réservé, horodatage,
                    // fenêtre, souris et `x`.
                    let y = f32::from_le_bytes([ev[28], ev[29], ev[30], ev[31]]);
                    state.scroll_by(-y.round() as isize);
                }
                _ => {}
            }
        }
    }

    fn library_key_mask(&self) -> u32 {
        let keys = [
            SC_UP,
            SC_DOWN,
            SC_LEFT,
            SC_RIGHT,
            SC_RETURN,
            SC_ESCAPE,
            SC_BACKSPACE,
            SC_TAB,
            SC_E,
            SC_F,
            SC_S,
            SC_T,
            SC_R,
            SC_PAGEUP,
            SC_PAGEDOWN,
            SC_HOME,
            SC_END,
            self.settings
                .bindings
                .shortcut(crate::bindings::Shortcut::Fullscreen),
            SC_J,
            SC_P,
        ];
        let mut mask = 0u32;
        for (bit, sc) in keys.iter().enumerate() {
            if self.key_down(*sc) {
                mask |= 1 << bit;
            }
        }
        mask
    }

    fn handle_library_input(&mut self, state: &mut LibraryState) -> Option<PathBuf> {
        let mask = self.library_key_mask();
        let edges = mask & !state.prev_keys;
        state.prev_keys = mask;
        const B_UP: u32 = 1 << 0;
        const B_DOWN: u32 = 1 << 1;
        const B_LEFT: u32 = 1 << 2;
        const B_RIGHT: u32 = 1 << 3;
        const B_RETURN: u32 = 1 << 4;
        const B_ESCAPE: u32 = 1 << 5;
        const B_BACKSPACE: u32 = 1 << 6;
        const B_TAB: u32 = 1 << 7;
        const B_E: u32 = 1 << 8;
        const B_F: u32 = 1 << 9;
        const B_S: u32 = 1 << 10;
        const B_T: u32 = 1 << 11;
        const B_R: u32 = 1 << 12;
        const B_PAGEUP: u32 = 1 << 13;
        const B_PAGEDOWN: u32 = 1 << 14;
        const B_HOME: u32 = 1 << 15;
        const B_END: u32 = 1 << 16;
        const B_F11: u32 = 1 << 17;
        const B_J: u32 = 1 << 18;
        const B_P: u32 = 1 << 19;

        let pads = self.poll_gamepads(&crate::bindings::DEFAULT_PADS);
        let pad = pads[0];
        let pad_edges = pad & !state.prev_pad;
        state.prev_pad = pad;
        let pad_up = pad_edges & (1 << 4) != 0;
        let pad_down = pad_edges & (1 << 5) != 0;
        let pad_left = pad_edges & (1 << 6) != 0;
        let pad_right = pad_edges & (1 << 7) != 0;
        let pad_confirm = pad_edges & (1 << 8) != 0 || pad_edges & (1 << 3) != 0;
        let pad_back = pad_edges & (1 << 0) != 0;

        if edges & B_F11 != 0 {
            self.toggle_fullscreen();
        }

        let up = edges & B_UP != 0 || pad_up;
        let down = edges & B_DOWN != 0 || pad_down;
        let left = edges & B_LEFT != 0 || pad_left;
        let right = edges & B_RIGHT != 0 || pad_right;
        let confirm = edges & B_RETURN != 0 || pad_confirm;
        let back = edges & B_ESCAPE != 0 || pad_back;

        let typed = std::mem::take(&mut state.pending_text);

        if state.project_picker.is_some() {
            if let Some((mx, my)) = state.pending_click.take() {
                let k = state.ui_k.max(0.1);
                let vx = mx / k;
                let vy = my / k;
                let (close_click, use_click, rows) = {
                    let p = state.project_picker.as_ref()?;
                    (
                        p.hit_close.map(|h| h.contains(vx, vy)).unwrap_or(false)
                            || p.hit_cancel.map(|h| h.contains(vx, vy)).unwrap_or(false),
                        p.hit_use.map(|h| h.contains(vx, vy)).unwrap_or(false),
                        p.hits.clone(),
                    )
                };
                if close_click {
                    state.project_picker = None;
                    return None;
                }
                if use_click {
                    Self::apply_project_picker(state);
                    return None;
                }
                for hit in rows {
                    if hit.contains(vx, vy) {
                        if let Some(p) = state.project_picker.as_mut() {
                            p.selected = hit.idx;
                        }
                        break;
                    }
                }
                return None;
            }
            let n = state
                .project_picker
                .as_ref()
                .map(|p| p.choices.len())
                .unwrap_or(0);
            let mut apply = false;
            let mut close = false;
            if let Some(p) = state.project_picker.as_mut() {
                if up && p.selected > 0 {
                    p.selected -= 1;
                }
                if down && p.selected + 1 < n {
                    p.selected += 1;
                }
                if edges & B_HOME != 0 {
                    p.selected = 0;
                }
                if edges & B_END != 0 {
                    p.selected = n.saturating_sub(1);
                }
                if edges & B_PAGEUP != 0 {
                    p.selected = p.selected.saturating_sub(5);
                }
                if edges & B_PAGEDOWN != 0 {
                    p.selected = (p.selected + 5).min(n.saturating_sub(1));
                }
                if confirm {
                    apply = true;
                }
                if back || edges & B_P != 0 {
                    close = true;
                }
            }
            if apply {
                Self::apply_project_picker(state);
            } else if close {
                state.project_picker = None;
            }
            return None;
        }

        if state.log_viewer.is_some() {
            if let Some((mx, my)) = state.pending_click.take() {
                let k = state.ui_k.max(0.1);
                let vx = mx / k;
                let vy = my / k;
                let close = state
                    .log_viewer
                    .as_ref()
                    .and_then(|v| v.hit_close)
                    .map(|h| h.contains(vx, vy))
                    .unwrap_or(false);
                if close {
                    state.log_viewer = None;
                    return None;
                }
            }
            let page = 16usize;
            let mut closed = false;
            if let Some(v) = state.log_viewer.as_mut() {
                if up {
                    v.scroll = v.scroll.saturating_sub(1);
                }
                if down {
                    v.scroll = v.scroll.saturating_add(1);
                }
                if edges & B_PAGEUP != 0 {
                    v.scroll = v.scroll.saturating_sub(page);
                }
                if edges & B_PAGEDOWN != 0 {
                    v.scroll = v.scroll.saturating_add(page);
                }
                if edges & B_HOME != 0 {
                    v.scroll = 0;
                }
                if edges & B_END != 0 {
                    v.scroll = usize::MAX;
                }
                if back || confirm || edges & B_J != 0 {
                    closed = true;
                }
            }
            if closed {
                state.log_viewer = None;
            }
            return None;
        }

        if state.pipeline_open {
            if let Some((mx, my)) = state.pending_click.take() {
                let k = state.ui_k.max(0.1);
                let vx = mx / k;
                let vy = my / k;
                if state
                    .hit_pipeline_close
                    .map(|h| h.contains(vx, vy))
                    .unwrap_or(false)
                {
                    self.hide_or_close_pipeline(state);
                } else if state
                    .hit_pipeline_cancel
                    .map(|h| h.contains(vx, vy))
                    .unwrap_or(false)
                {
                    let running = state
                        .recompile_job
                        .as_ref()
                        .map(|j| j.is_running())
                        .unwrap_or(false);
                    if running {
                        Self::cancel_recompile_job(state);
                    } else {
                        self.hide_or_close_pipeline(state);
                    }
                } else if state
                    .hit_pipeline_logs
                    .map(|h| h.contains(vx, vy))
                    .unwrap_or(false)
                {
                    state.pipeline_show_logs = !state.pipeline_show_logs;
                }
            }
            if back {
                self.hide_or_close_pipeline(state);
            } else if confirm {
                let finished = state
                    .recompile_job
                    .as_ref()
                    .map(|j| !j.is_running())
                    .unwrap_or(true);
                if finished {
                    self.hide_or_close_pipeline(state);
                }
            }
            return None;
        }

        if state.bso_editor.is_some() {
            self.handle_bso_editor_input(state, up, down, left, right, confirm, back);
            return None;
        }

        if state.view == LibView::Settings {
            if state.settings.is_capturing() {
                self.handle_settings_input(state, Nav::default());
                return None;
            }
            if back || edges & B_S != 0 {
                state.view = LibView::Library;
                state.search_focused = false;
                return None;
            }
            let axis = |less: bool, more: bool| i32::from(more) - i32::from(less);
            let nav = Nav {
                vertical: axis(up, down),
                horizontal: axis(left, right),
                page: axis(
                    pad_edges & (1 << 10) != 0,
                    pad_edges & (1 << 11) != 0 || edges & B_TAB != 0,
                ),
                confirm,
            };
            self.handle_settings_input(state, nav);
            return None;
        }

        // Recherche : saisie directe (sauf si le premier caractère est un
        // raccourci et que rien n'est encore filtré) ou après clic dans le champ.
        let mut hotkeys_allowed = !state.search_focused;
        if !typed.is_empty() {
            let lower = typed.to_ascii_lowercase();
            let first = lower.chars().next().unwrap_or(' ');
            let first_is_hotkey = matches!(first, 'f' | 's' | 't');
            let accept = state.search_focused || !state.search.is_empty() || !first_is_hotkey;
            if accept {
                state.search_focused = true;
                hotkeys_allowed = false;
                for ch in typed.chars() {
                    if state.search.len() >= 40 {
                        break;
                    }
                    let folded = search_key(&ch.to_string());
                    if !folded.is_empty() {
                        state.search.push_str(&folded);
                        let disp = display_text(&ch.to_string());
                        state.search_display.push_str(&disp);
                    }
                }
                state.rebuild();
            }
        }

        if back {
            if state.search_focused {
                state.search_focused = false;
                if !state.search.is_empty() {
                    state.search.clear();
                    state.search_display.clear();
                    state.rebuild();
                }
            } else if !state.search.is_empty() {
                state.search.clear();
                state.search_display.clear();
                state.rebuild();
            } else {
                self.quit = true;
            }
            return None;
        }
        if edges & B_BACKSPACE != 0 && !state.search.is_empty() {
            state.search.pop();
            state.search_display.pop();
            state.rebuild();
            return None;
        }
        if edges & B_TAB != 0 {
            state.filter = (state.filter + 1) % FILTERS.len();
            state.rebuild();
            return None;
        }
        if hotkeys_allowed && edges & B_S != 0 {
            state.open_tab(1);
            state.search_focused = false;
            return None;
        }
        if pad_edges & (1 << 10 | 1 << 11) != 0 {
            let step = if pad_edges & (1 << 11) != 0 {
                1
            } else {
                FILTERS.len() - 1
            };
            state.filter = (state.filter + step) % FILTERS.len();
            state.rebuild();
            return None;
        }
        if hotkeys_allowed && edges & B_T != 0 {
            state.sort = state.sort.next();
            state.rebuild();
            return None;
        }
        if hotkeys_allowed && edges & B_F != 0 || pad_edges & (1 << 1) != 0 {
            state.toggle_favorite();
            return None;
        }
        if hotkeys_allowed && edges & B_R != 0 {
            self.start_recompile_job(state);
            return None;
        }
        if hotkeys_allowed && edges & B_E != 0 || pad_edges & (1 << 9) != 0 {
            self.open_bso_editor(state);
            return None;
        }
        if hotkeys_allowed && edges & B_J != 0 {
            self.open_log_viewer(state);
            return None;
        }
        if hotkeys_allowed && edges & B_P != 0 {
            self.open_project_picker(state);
            return None;
        }

        // Clics souris.
        if let Some((mx, my)) = state.pending_click.take() {
            let k = state.ui_k.max(0.1);
            let vx = mx / k;
            let vy = my / k;
            let mut click_launch = false;
            let mut on_search = false;
            if let Some(hit) = state.hit_search {
                if hit.contains(vx, vy) {
                    state.search_focused = true;
                    on_search = true;
                }
            }
            if let Some(tab) = Hit::find(&state.hit_tabs, vx, vy) {
                state.open_tab(tab);
                return None;
            }
            if !on_search {
                state.search_focused = false;
            }
            if let Some(hit) = state.hit_sort {
                if hit.contains(vx, vy) {
                    state.sort = state.sort.next();
                    state.rebuild();
                    return None;
                }
            }
            match Hit::find(&state.hit_sidebar, vx, vy) {
                Some(ADD_FOLDER) => {
                    if !self.ask_path(super::Pick::GameFolder) {
                        state.set_status("Le choix de dossier n’est pas disponible ici.", true);
                    }
                    return None;
                }
                Some(filter) => {
                    state.filter = filter;
                    state.rebuild();
                    return None;
                }
                None => {}
            }
            if let Some(hit) = state.hit_play {
                if hit.contains(vx, vy) {
                    return state.current_entry().map(|e| e.path.clone());
                }
            }
            if let Some(hit) = state.hit_recompile {
                if hit.contains(vx, vy) {
                    self.start_recompile_job(state);
                    return None;
                }
            }
            if let Some(hit) = state.hit_bso {
                if hit.contains(vx, vy) {
                    self.open_bso_editor(state);
                    return None;
                }
            }
            if state.hit_projects.is_some_and(|h| h.contains(vx, vy)) {
                self.open_project_picker(state);
                return None;
            }
            for (i, hit) in state.hit_engine.into_iter().enumerate() {
                if hit.is_some_and(|h| h.contains(vx, vy)) {
                    state.choose_engine(i == 0);
                    return None;
                }
            }
            let cards = state.hit_cards.clone();
            for hit in &cards {
                if hit.contains(vx, vy) {
                    let now = Instant::now();
                    if let Some((t, prev)) = state.last_click {
                        if prev == hit.idx && now.duration_since(t) < Duration::from_millis(450) {
                            click_launch = true;
                        }
                    }
                    state.last_click = Some((now, hit.idx));
                    state.selected = hit.idx;
                    state.detail_for = None;
                    if click_launch {
                        return state.current_entry().map(|e| e.path.clone());
                    }
                    break;
                }
            }
            if click_launch {
                return state.current_entry().map(|e| e.path.clone());
            }
        }

        let cols = state.grid_cols.max(1);
        let rows = state.grid_rows.max(1);
        let len = state.filtered.len();
        if len > 0 {
            let mut sel = state.selected.min(len - 1);
            if left && sel % cols > 0 {
                sel -= 1;
            }
            if right && sel % cols + 1 < len && (sel + 1) / cols == sel / cols {
                sel += 1;
            }
            if up && sel >= cols {
                sel -= cols;
            }
            if down && sel + cols < len {
                sel += cols;
            }
            if edges & B_PAGEUP != 0 {
                sel = sel.saturating_sub(cols * rows);
            }
            if edges & B_PAGEDOWN != 0 {
                sel = (sel + cols * rows).min(len - 1);
            }
            if edges & B_HOME != 0 {
                sel = 0;
            }
            if edges & B_END != 0 {
                sel = len - 1;
            }
            if sel != state.selected {
                state.selected = sel;
                state.detail_for = None;
            }
            if confirm {
                return state.current_entry().map(|e| e.path.clone());
            }
        }
        None
    }

    // -----------------------------------------------------------------------
    // Overlay Réglages en jeu (F1) — onglets Vidéo / Entrées / Audio /
    // Recompilateur / Raccourcis
    // -----------------------------------------------------------------------

    pub(super) fn overlay_row_count(tab: usize) -> usize {
        match tab {
            0 => 6,
            1 => 2,
            2 => 3,
            3 => 3,
            4 => 8,
            _ => 0,
        }
    }

    fn cycle_port_device(device: InputDevice, dir: i32) -> InputDevice {
        const DEVICES: [InputDevice; 5] = [
            InputDevice::Standard,
            InputDevice::Mouse,
            InputDevice::Multitap,
            InputDevice::SuperScope,
            InputDevice::None,
        ];
        let idx = DEVICES.iter().position(|d| *d == device).unwrap_or(0) as i32;
        let next = (idx + dir).rem_euclid(DEVICES.len() as i32) as usize;
        DEVICES[next]
    }

    fn overlay_shader_choices(&self) -> Vec<(String, Option<(PathBuf, String)>)> {
        let mut out: Vec<(String, Option<(PathBuf, String)>)> = vec![("Aucun".to_string(), None)];
        let mut seen: Vec<PathBuf> = Vec::new();
        for entry in super::discover_shader_presets() {
            if seen.iter().any(|p| p == &entry.path) {
                continue;
            }
            seen.push(entry.path.clone());
            out.push((entry.label, Some((entry.path, entry.setting))));
        }
        if let Some(current) = &self.shader_preset {
            if !seen.iter().any(|p| p == current) {
                let name = current
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("shader");
                out.push((
                    format!("{name} (actif)"),
                    Some((current.clone(), super::shader_setting_value(current))),
                ));
            }
        }
        out
    }

    fn overlay_adjust_shader(&mut self, dir: i32) {
        let choices = self.overlay_shader_choices();
        if choices.is_empty() {
            return;
        }
        let current_path = self.shader_preset.clone();
        let cur = choices
            .iter()
            .position(|(_, p)| p.as_ref().map(|(path, _)| path) == current_path.as_ref())
            .unwrap_or(0);
        let next = (cur as i32 + dir).rem_euclid(choices.len() as i32) as usize;
        let (label, choice) = choices[next].clone();
        match choice {
            None => {
                self.clear_shader_preset();
                self.settings.shader = None;
                self.show_game_toast("Shader désactivé");
            }
            Some((path, setting)) => match self.set_shader_preset(&path) {
                Ok(()) => {
                    self.settings.shader = Some(setting);
                    self.show_game_toast(format!("Shader : {label}"));
                }
                Err(e) => {
                    eprintln!(
                        "sfcrecomp: preset de shader {} non chargé : {e}",
                        path.display()
                    );
                    self.show_game_toast(format!("Shader non chargé : {e}"));
                }
            },
        }
        self.settings.save();
    }

    pub(super) fn overlay_adjust(&mut self, tab: usize, row: usize, dir: i32) {
        match tab {
            0 => match row {
                0 => {
                    let n = super::RES_PRESETS.len() as i32;
                    self.settings.internal_res =
                        (self.settings.internal_res as i32 + dir).rem_euclid(n) as usize;
                }
                1 => {
                    self.settings.filter = if dir >= 0 {
                        self.settings.filter.next()
                    } else {
                        self.settings.filter.prev()
                    };
                }
                2 => {
                    self.settings.aspect = if dir >= 0 {
                        self.settings.aspect.next()
                    } else {
                        self.settings.aspect.prev()
                    };
                }
                3 => {
                    self.settings.ws_sprites =
                        (self.settings.ws_sprites as i32 + dir).rem_euclid(3) as u8;
                }
                4 => self.settings.show_ips = !self.settings.show_ips,
                5 => {
                    self.overlay_adjust_shader(dir);
                    return;
                }
                _ => return,
            },
            1 => match row {
                0 | 1 => {
                    self.port_devices[row] = Self::cycle_port_device(self.port_devices[row], dir);
                    self.settings.ports[row] = self.port_devices[row];
                }
                _ => return,
            },
            2 => match row {
                0 => self.settings.audio_enabled = !self.settings.audio_enabled,
                _ => return,
            },
            _ => return,
        }
        self.settings.save();
    }

    pub(super) fn overlay_set(&mut self, tab: usize, row: usize, value: usize) {
        match tab {
            0 => match row {
                0 => self.settings.internal_res = value.min(super::RES_PRESETS.len() - 1),
                1 => {
                    self.settings.filter = match value {
                        0 => super::FilterMode::Nearest,
                        1 => super::FilterMode::Linear,
                        _ => super::FilterMode::Scanlines,
                    };
                }
                2 => {
                    self.settings.aspect = match value {
                        0 => super::AspectMode::Widescreen16x9,
                        1 => super::AspectMode::Classic4x3,
                        _ => super::AspectMode::Native,
                    };
                }
                3 => self.settings.ws_sprites = value.min(2) as u8,
                4 => self.settings.show_ips = value != 0,
                _ => return,
            },
            1 => match row {
                0 | 1 => {
                    const DEVICES: [InputDevice; 5] = [
                        InputDevice::Standard,
                        InputDevice::Mouse,
                        InputDevice::Multitap,
                        InputDevice::SuperScope,
                        InputDevice::None,
                    ];
                    self.port_devices[row] = DEVICES[value.min(DEVICES.len() - 1)];
                    self.settings.ports[row] = self.port_devices[row];
                }
                _ => return,
            },
            2 => match row {
                0 => self.settings.audio_enabled = value != 0,
                _ => return,
            },
            _ => return,
        }
        self.settings.save();
    }

    pub(super) fn draw_debug_overlay(&mut self, win_w: i32, win_h: i32) {
        let k = (win_h as f32 / UI_HEIGHT).max(0.35);
        let lw = win_w as f32 / k;
        let lh = win_h as f32 / k;
        let Some(debug_state) = self.debug_view.as_ref() else {
            return;
        };
        let page = debug_state.page;
        let vram_sel = debug_state.vram_sel;
        let oam_sel = debug_state.oam_sel;
        let cgram_sel = debug_state.cgram_sel;
        let mut hits: Vec<(f32, f32, f32, f32, u8)> = Vec::new();
        {
            let ui = Ui::new(self, k);
            let snap = &self.debug_snapshot;
            ui.fill_alpha(0.0, 0.0, lw, lh, (6, 7, 13), 150);
            let panel_w = (lw - 100.0).clamp(760.0, 940.0);
            let panel_h = (lh - 110.0).clamp(500.0, 560.0);
            let px = ((lw - panel_w) * 0.5).max(10.0);
            let py = ((lh - panel_h) * 0.5).max(10.0);
            ui.rounded_alpha(
                px + 2.0,
                py + 6.0,
                panel_w,
                panel_h,
                [18.0; 4],
                (0, 0, 0),
                110,
            );
            ui.rounded_border(
                px,
                py,
                panel_w,
                panel_h,
                [16.0; 4],
                1.4,
                (64, 65, 71),
                (20, 21, 27),
            );
            ui.text(
                px + 24.0,
                py + 16.0,
                "VIEWERS DEBUG",
                STYLE_HEADING,
                (248, 249, 253),
            );
            let subtitle = format!(
                "Frame {} — BGMODE={:02X} TM={:02X} TS={:02X} INIDISP={:02X} OBSEL={:02X} SETINI={:02X} marge={}",
                snap.frame,
                snap.bgmode,
                snap.tm,
                snap.ts,
                snap.inidisp,
                snap.obsel,
                snap.setini,
                snap.frame_margin
            );
            let subtitle = fit_text(&subtitle, STYLE_SMALL, panel_w - 110.0);
            ui.text(
                px + 24.0,
                py + 44.0,
                &subtitle,
                STYLE_SMALL,
                (143, 144, 148),
            );
            let close_cx = px + panel_w - 28.0;
            let close_cy = py + 28.0;
            ui.line(
                close_cx - 5.0,
                close_cy - 5.0,
                close_cx + 5.0,
                close_cy + 5.0,
                1.8,
                (170, 171, 175),
            );
            ui.line(
                close_cx + 5.0,
                close_cy - 5.0,
                close_cx - 5.0,
                close_cy + 5.0,
                1.8,
                (170, 171, 175),
            );
            hits.push((close_cx - 14.0, close_cy - 14.0, 28.0, 28.0, 3));

            let tabs = [
                ("VRAM", DebugPage::Vram),
                ("OAM", DebugPage::Oam),
                ("CGRAM", DebugPage::Cgram),
            ];
            let mut tx = px + 24.0;
            let tab_y = py + 68.0;
            for (i, (label, tab_page)) in tabs.iter().enumerate() {
                let active = *tab_page == page;
                let tw = text_width(label, STYLE_BODY);
                ui.text(
                    tx,
                    tab_y,
                    label,
                    STYLE_BODY,
                    if active {
                        (247, 248, 252)
                    } else {
                        (139, 140, 144)
                    },
                );
                if active {
                    ui.rounded(tx, tab_y + 21.0, tw, 2.0, [1.0; 4], C_ACCENT);
                }
                hits.push((tx - 6.0, tab_y - 8.0, tw + 12.0, 34.0, i as u8));
                tx += tw + 28.0;
            }
            ui.fill(px + 20.0, py + 100.0, panel_w - 40.0, 1.0, (47, 48, 54));

            let body_x = px + 24.0;
            let body_y = py + 110.0;
            let body_w = panel_w - 48.0;
            match page {
                DebugPage::Vram => {
                    const COLS: usize = 16;
                    const ROWS: usize = 12;
                    const CELL: f32 = 28.0;
                    const TILE: f32 = 24.0;
                    const PIXEL: f32 = 3.0;
                    let fmt = debug_state.vram_format;
                    let words_per_tile = fmt.words_per_tile();
                    let max_tiles = fmt.max_tiles();
                    let vram_sel = vram_sel.min(max_tiles.saturating_sub(1));
                    let per_page = COLS * ROWS;
                    let page_start = (vram_sel / per_page) * per_page;
                    let grid_w = COLS as f32 * CELL;
                    let grid_h = ROWS as f32 * CELL;
                    let mut bg = Vec::with_capacity(per_page);
                    let max_colors = match fmt {
                        DebugVramFormat::Bpp2 => 4,
                        DebugVramFormat::Bpp4 => 16,
                        DebugVramFormat::Bpp8 | DebugVramFormat::Mode7 => 256,
                    };
                    let mut buckets: Vec<Vec<FRect>> =
                        (0..max_colors).map(|_| Vec::new()).collect();
                    for idx in 0..per_page {
                        let tile_idx = page_start + idx;
                        if tile_idx >= max_tiles {
                            break;
                        }
                        let col = idx % COLS;
                        let row = idx / COLS;
                        let cx = body_x + col as f32 * CELL;
                        let cy = body_y + row as f32 * CELL;
                        bg.push(FRect {
                            x: cx,
                            y: cy,
                            w: TILE,
                            h: TILE,
                        });
                        let word_base = tile_idx * words_per_tile;
                        for py_pix in 0..8 {
                            for px_pix in 0..8 {
                                let c =
                                    decode_vram_pixel(&snap.vram, fmt, word_base, px_pix, py_pix);
                                if c == 0 {
                                    continue;
                                }
                                buckets[c as usize].push(FRect {
                                    x: cx + px_pix as f32 * PIXEL,
                                    y: cy + py_pix as f32 * PIXEL,
                                    w: PIXEL,
                                    h: PIXEL,
                                });
                            }
                        }
                    }
                    ui.fill_logical(&bg, (14, 15, 21), 255);
                    for c in 1..max_colors {
                        let rgb = cgram_rgb(snap.cgram[c]);
                        ui.fill_logical(&buckets[c], rgb, 255);
                    }
                    let sel_page = vram_sel.saturating_sub(page_start);
                    if sel_page < per_page {
                        let col = sel_page % COLS;
                        let row = sel_page / COLS;
                        let cx = body_x + col as f32 * CELL - 1.0;
                        let cy = body_y + row as f32 * CELL - 1.0;
                        let bw = TILE + 2.0;
                        ui.fill(cx, cy, bw, 2.0, C_ACCENT);
                        ui.fill(cx, cy + bw - 2.0, bw, 2.0, C_ACCENT);
                        ui.fill(cx, cy, 2.0, bw, C_ACCENT);
                        ui.fill(cx + bw - 2.0, cy, 2.0, bw, C_ACCENT);
                    }
                    ui.fill(body_x, body_y, grid_w, 1.0, (50, 51, 57));
                    ui.fill(body_x, body_y + grid_h - 1.0, grid_w, 1.0, (50, 51, 57));
                    ui.fill(body_x, body_y, 1.0, grid_h, (50, 51, 57));
                    ui.fill(body_x + grid_w - 1.0, body_y, 1.0, grid_h, (50, 51, 57));

                    let right_x = body_x + grid_w + 24.0;
                    let _right_w = body_x + body_w - right_x;
                    let title = format!("VRAM — {}", fmt.label());
                    ui.text(right_x, body_y, &title, STYLE_BODY, (245, 246, 250));
                    let pages = max_tiles.div_ceil(per_page);
                    let mut lines: Vec<(String, (u8, u8, u8))> = Vec::new();
                    lines.push((
                        format!(
                            "Page {}/{} — tuiles 0x{:03X}..0x{:03X}",
                            page_start / per_page + 1,
                            pages,
                            page_start,
                            (page_start + per_page - 1).min(max_tiles - 1)
                        ),
                        (187, 188, 192),
                    ));
                    lines.push((
                        format!("Tuile sélectionnée : 0x{vram_sel:03X} / {max_tiles}"),
                        (218, 219, 223),
                    ));
                    let word_base = vram_sel * words_per_tile;
                    lines.push((
                        format!(
                            "Mots VRAM : 0x{word_base:04X}..0x{:04X}",
                            word_base + words_per_tile.min(16) - 1
                        ),
                        (187, 188, 192),
                    ));
                    lines.push((String::new(), (187, 188, 192)));
                    lines.push(("Mots de la tuile :".to_string(), (151, 152, 156)));
                    for row in 0..(words_per_tile / 4).min(4) {
                        let mut line = format!("  {:04X} :", word_base + row * 4);
                        for j in 0..4 {
                            let w = snap.vram[(word_base + row * 4 + j) & 0x7FFF];
                            line.push_str(&format!(" {w:04X}"));
                        }
                        lines.push((line, (219, 220, 224)));
                    }
                    lines.push((String::new(), (187, 188, 192)));
                    lines.push((
                        "Flèches : tuile (16 par ligne)".to_string(),
                        (131, 132, 136),
                    ));
                    lines.push((
                        "PgUp/PgDn : page de 192 tuiles".to_string(),
                        (131, 132, 136),
                    ));
                    lines.push((
                        "1/2/3/4 : 2bpp / 4bpp / 8bpp / Mode 7".to_string(),
                        (131, 132, 136),
                    ));
                    for (i, (line, color)) in lines.iter().enumerate() {
                        let fit = fit_text(line, STYLE_SMALL, _right_w);
                        ui.text(
                            right_x,
                            body_y + 30.0 + i as f32 * 18.0,
                            &fit,
                            STYLE_SMALL,
                            *color,
                        );
                    }
                }
                DebugPage::Oam => {
                    const ROWS: usize = 16;
                    const ROW_H: f32 = 21.0;
                    let table_w = 466.0;
                    let headers = [
                        ("IDX", 0.0),
                        ("X9", 48.0),
                        ("Y", 100.0),
                        ("TILE", 146.0),
                        ("PAL", 204.0),
                        ("PRI", 244.0),
                        ("TAILLE", 286.0),
                        ("FLIP", 380.0),
                    ];
                    for (label, dx) in headers {
                        ui.text(body_x + dx, body_y, label, STYLE_SMALL, (131, 132, 136));
                    }
                    let start = (oam_sel / ROWS) * ROWS;
                    for row in 0..ROWS {
                        let idx = start + row;
                        if idx >= 128 {
                            break;
                        }
                        let ry = body_y + 20.0 + row as f32 * ROW_H;
                        let selected = idx == oam_sel;
                        if selected {
                            ui.rounded_alpha(
                                body_x - 6.0,
                                ry - 2.0,
                                table_w + 8.0,
                                ROW_H - 2.0,
                                [6.0; 4],
                                (40, 41, 47),
                                210,
                            );
                        }
                        let d = decode_oam_entry(&snap.oam, snap.obsel, idx);
                        let flip = match (d.hflip, d.vflip) {
                            (true, true) => "HV",
                            (true, false) => "H",
                            (false, true) => "V",
                            (false, false) => "-",
                        };
                        let color = if selected {
                            (245, 246, 250)
                        } else {
                            (214, 215, 219)
                        };
                        ui.text(body_x, ry, &format!("{idx:03}"), STYLE_SMALL, color);
                        ui.text(
                            body_x + 48.0,
                            ry,
                            &format!("{:03}", d.x9),
                            STYLE_SMALL,
                            color,
                        );
                        ui.text(
                            body_x + 100.0,
                            ry,
                            &format!("{:03}", d.y),
                            STYLE_SMALL,
                            color,
                        );
                        ui.text(
                            body_x + 146.0,
                            ry,
                            &format!("{:03X}", d.tile),
                            STYLE_SMALL,
                            color,
                        );
                        ui.text(
                            body_x + 204.0,
                            ry,
                            &format!("{}", d.palette),
                            STYLE_SMALL,
                            color,
                        );
                        ui.text(
                            body_x + 244.0,
                            ry,
                            &format!("{}", d.priority),
                            STYLE_SMALL,
                            color,
                        );
                        ui.text(
                            body_x + 286.0,
                            ry,
                            &format!("{}x{}", d.width, d.height),
                            STYLE_SMALL,
                            color,
                        );
                        ui.text(body_x + 380.0, ry, flip, STYLE_SMALL, color);
                    }

                    let right_x = body_x + table_w + 24.0;
                    let right_w = body_x + body_w - right_x;
                    let d = decode_oam_entry(&snap.oam, snap.obsel, oam_sel);
                    ui.text(
                        right_x,
                        body_y,
                        &format!("OAM — sprite {oam_sel:03} / 128"),
                        STYLE_BODY,
                        (245, 246, 250),
                    );
                    let lines = [
                        format!("X9={:03} (0x{:03X})  Y={:03}", d.x9, d.x9, d.y),
                        format!(
                            "Tuile={:03X}  Pal={}  Prio={}",
                            d.tile, d.palette, d.priority
                        ),
                        format!(
                            "Taille={}x{}  Table2={}  Flags=0x{:02X}",
                            d.width, d.height, d.table2 as u8, d.flags
                        ),
                        format!(
                            "Hflip={}  Vflip={}  X8={}",
                            d.hflip as u8, d.vflip as u8, d.x_msb as u8
                        ),
                    ];
                    for (i, line) in lines.iter().enumerate() {
                        let fit = fit_text(line, STYLE_SMALL, right_w);
                        ui.text(
                            right_x,
                            body_y + 30.0 + i as f32 * 18.0,
                            &fit,
                            STYLE_SMALL,
                            (187, 188, 192),
                        );
                    }
                    let box_size = 160.0f32;
                    let box_x = right_x;
                    let box_y = body_y + 116.0;
                    ui.rounded_border(
                        box_x,
                        box_y,
                        box_size,
                        box_size,
                        [8.0; 4],
                        1.1,
                        (53, 54, 60),
                        (11, 12, 18),
                    );
                    let w = d.width as usize;
                    let h = d.height as usize;
                    let scale = if w.max(h) <= 32 { 3.0 } else { 2.0 };
                    let ox = box_x + ((box_size - w as f32 * scale) * 0.5).floor();
                    let oy = box_y + ((box_size - h as f32 * scale) * 0.5).floor();
                    let mut buckets: [Vec<FRect>; 16] = std::array::from_fn(|_| Vec::new());
                    for sy in 0..h {
                        for sx in 0..w {
                            let src_x = if d.hflip { w - 1 - sx } else { sx };
                            let src_y = if d.vflip { h - 1 - sy } else { sy };
                            let col = src_x / 8;
                            let row = src_y / 8;
                            let base =
                                sprite_tile_word_base(snap.obsel, d.tile, d.table2, col, row);
                            let c = decode_4bpp_pixel(&snap.vram, base, src_x % 8, src_y % 8);
                            if c == 0 {
                                continue;
                            }
                            buckets[c as usize].push(FRect {
                                x: ox + sx as f32 * scale,
                                y: oy + sy as f32 * scale,
                                w: scale,
                                h: scale,
                            });
                        }
                    }
                    for c in 1..16usize {
                        let word = snap.cgram[128 + (d.palette as usize) * 16 + c.min(15)];
                        let rgb = cgram_rgb(word);
                        ui.fill_logical(&buckets[c], rgb, 255);
                    }
                    ui.text(
                        right_x,
                        box_y + box_size + 8.0,
                        "Aperçu 4bpp — flèches : sprite / PgUp-PgDn : ±16",
                        STYLE_SMALL,
                        (131, 132, 136),
                    );
                }
                DebugPage::Cgram => {
                    const COLS: usize = 16;
                    const CELL_W: f32 = 26.0;
                    const CELL_H: f32 = 20.0;
                    const SWATCH_W: f32 = 24.0;
                    const SWATCH_H: f32 = 18.0;
                    let grid_w = COLS as f32 * CELL_W;
                    let grid_h = 16.0 * CELL_H;
                    for (idx, &word) in snap.cgram.iter().enumerate() {
                        let col = idx % COLS;
                        let row = idx / COLS;
                        let x = body_x + col as f32 * CELL_W;
                        let y = body_y + row as f32 * CELL_H;
                        ui.fill(x, y, SWATCH_W, SWATCH_H, cgram_rgb(word));
                    }
                    let col = cgram_sel % COLS;
                    let row = cgram_sel / COLS;
                    let sx = body_x + col as f32 * CELL_W - 1.0;
                    let sy = body_y + row as f32 * CELL_H - 1.0;
                    let bw = SWATCH_W + 2.0;
                    let bh = SWATCH_H + 2.0;
                    ui.fill(sx, sy, bw, 2.0, (255, 255, 255));
                    ui.fill(sx, sy + bh - 2.0, bw, 2.0, (255, 255, 255));
                    ui.fill(sx, sy, 2.0, bh, (255, 255, 255));
                    ui.fill(sx + bw - 2.0, sy, 2.0, bh, (255, 255, 255));
                    ui.fill(body_x - 2.0, body_y - 2.0, grid_w + 4.0, 1.0, (50, 51, 57));
                    ui.fill(
                        body_x - 2.0,
                        body_y + grid_h + 1.0,
                        grid_w + 4.0,
                        1.0,
                        (50, 51, 57),
                    );
                    ui.fill(body_x - 2.0, body_y - 2.0, 1.0, grid_h + 4.0, (50, 51, 57));
                    ui.fill(
                        body_x + grid_w + 1.0,
                        body_y - 2.0,
                        1.0,
                        grid_h + 4.0,
                        (50, 51, 57),
                    );

                    let right_x = body_x + grid_w + 24.0;
                    let right_w = body_x + body_w - right_x;
                    let word = snap.cgram[cgram_sel];
                    let (r, g, b) = cgram_rgb(word);
                    ui.text(
                        right_x,
                        body_y,
                        &format!("CGRAM — couleur 0x{cgram_sel:02X}"),
                        STYLE_BODY,
                        (245, 246, 250),
                    );
                    let lines = [
                        format!("Palette {}  entrée {}", cgram_sel / 16, cgram_sel % 16),
                        format!("BGR555 : 0x{word:04X}"),
                        format!("RGB : R={r:3} G={g:3} B={b:3}"),
                        format!("#{r:02X}{g:02X}{b:02X}"),
                    ];
                    for (i, line) in lines.iter().enumerate() {
                        let fit = fit_text(line, STYLE_SMALL, right_w);
                        ui.text(
                            right_x,
                            body_y + 30.0 + i as f32 * 18.0,
                            &fit,
                            STYLE_SMALL,
                            (187, 188, 192),
                        );
                    }
                    ui.rounded_border(
                        right_x,
                        body_y + 112.0,
                        128.0,
                        72.0,
                        [8.0; 4],
                        1.1,
                        (80, 81, 87),
                        (0, 0, 0),
                    );
                    ui.fill(right_x + 4.0, body_y + 116.0, 120.0, 64.0, (r, g, b));
                    ui.text(
                        right_x,
                        body_y + 196.0,
                        "Flèches : couleur (16 par ligne)",
                        STYLE_SMALL,
                        (131, 132, 136),
                    );
                    ui.text(
                        right_x,
                        body_y + 214.0,
                        "PgUp/PgDn : ±64",
                        STYLE_SMALL,
                        (131, 132, 136),
                    );
                }
            }

            let foot_y = py + panel_h - 32.0;
            ui.text(
                px + 24.0,
                foot_y,
                "Tab : page — Flèches : naviguer — PgUp/PgDn — F6/Échap : fermer",
                STYLE_SMALL,
                (123, 124, 128),
            );
            let pos = match page {
                DebugPage::Vram => {
                    let max = self
                        .debug_view
                        .as_ref()
                        .map(|d| d.vram_format.max_tiles())
                        .unwrap_or(0x800);
                    format!("tuile {:03X}/{:X}", vram_sel.min(max - 1), max)
                }
                DebugPage::Oam => format!("sprite {oam_sel:03}/128"),
                DebugPage::Cgram => format!("couleur {cgram_sel:02X}/FF"),
            };
            ui.text_right(
                px + panel_w - 24.0,
                foot_y,
                &pos,
                STYLE_SMALL,
                (163, 164, 168),
            );
        }
        self.debug_hits = hits;
    }

    pub(super) fn draw_game_menu_overlay(&mut self, win_w: i32, win_h: i32) {
        let k = (win_h as f32 / UI_HEIGHT).max(0.35);
        let lw = win_w as f32 / k;
        let lh = win_h as f32 / k;
        let settings = self.settings.clone();
        let port_devices = self.port_devices;
        let menu_tab = self.menu_tab.min(4);
        let menu_selected = self.menu_selected;
        let shader_choices = self.overlay_shader_choices();
        let shader_idx = shader_choices
            .iter()
            .position(|(_, p)| p.as_ref().map(|(path, _)| path) == self.shader_preset.as_ref())
            .unwrap_or(0);
        let shader_label = shader_choices[shader_idx].0.clone();
        let mut hits: Vec<(f32, f32, f32, f32, super::OverlayAction)> = Vec::new();
        {
            let ui = Ui::new(self, k);
            // Léger voile pour détacher le panneau du jeu (qui reste visible).
            ui.fill_alpha(0.0, 0.0, lw, lh, (7, 8, 14), 46);
            let panel_w = (lw - 120.0).clamp(620.0, 760.0);
            let panel_h = 432.0;
            let px = ((lw - panel_w) * 0.5).max(8.0);
            let py = ((lh - panel_h) * 0.5).max(8.0);
            ui.rounded_alpha(
                px + 2.0,
                py + 6.0,
                panel_w,
                panel_h,
                [18.0; 4],
                (0, 0, 0),
                110,
            );
            ui.rounded_border(
                px,
                py,
                panel_w,
                panel_h,
                [16.0; 4],
                1.4,
                (64, 65, 71),
                (20, 21, 27),
            );
            ui.text(
                px + 26.0,
                py + 20.0,
                "Réglages (F1)",
                STYLE_HEADING,
                (248, 249, 253),
            );
            // Bouton fermer (X).
            let close_cx = px + panel_w - 28.0;
            let close_cy = py + 30.0;
            ui.line(
                close_cx - 5.0,
                close_cy - 5.0,
                close_cx + 5.0,
                close_cy + 5.0,
                1.8,
                (170, 171, 175),
            );
            ui.line(
                close_cx + 5.0,
                close_cy - 5.0,
                close_cx - 5.0,
                close_cy + 5.0,
                1.8,
                (170, 171, 175),
            );
            hits.push((
                close_cx - 14.0,
                close_cy - 14.0,
                28.0,
                28.0,
                super::OverlayAction::Close,
            ));

            // Onglets.
            let tabs = ["VIDEO", "ENTREES", "AUDIO", "RECOMPILATEUR", "RACCOURCIS"];
            let mut tx = px + 26.0;
            let tab_y = py + 64.0;
            for (i, label) in tabs.iter().enumerate() {
                let active = i == menu_tab;
                let clean = display_text(label);
                let tw = text_width(&clean, STYLE_BODY);
                ui.text(
                    tx,
                    tab_y,
                    &clean,
                    STYLE_BODY,
                    if active {
                        (247, 248, 252)
                    } else {
                        (139, 140, 144)
                    },
                );
                if active {
                    ui.rounded(tx, tab_y + 21.0, tw, 2.0, [1.0; 4], C_ACCENT);
                }
                hits.push((
                    tx - 6.0,
                    tab_y - 8.0,
                    tw + 12.0,
                    34.0,
                    super::OverlayAction::Tab(i),
                ));
                tx += tw + 26.0;
            }
            ui.fill(px + 20.0, py + 96.0, panel_w - 40.0, 1.0, (47, 48, 54));

            // Lignes de l'onglet courant.
            let labels: Vec<&str> = match menu_tab {
                0 => vec![
                    "Résolution interne 16:9",
                    "Filtre d'image",
                    "Format d'écran",
                    "Mode Sprites BSO",
                    "Afficher IPS / Télémétrie",
                    "Shader GLSL",
                ],
                1 => vec!["Entrée Port 1", "Entrée Port 2"],
                2 => vec!["Sortie audio", "Fréquence S-DSP", "Tampon audio"],
                3 => vec!["Backend", "ABI cible", "Optimisation"],
                _ => vec![
                    "F1 / F6",
                    "F2 / F3",
                    "F4",
                    "F5 / F9",
                    "F7 / F8",
                    "F10 / F12",
                    "F11 / Echap",
                    "Z/X/A/S/C/Espace",
                ],
            };
            let rows_top = py + 112.0;
            let row_h = if menu_tab == 4 { 30.0 } else { 42.0 };
            let left = px + 26.0;
            let right = px + panel_w - 26.0;
            for (row, label) in labels.iter().enumerate() {
                let ry = rows_top + row as f32 * row_h;
                let selected = row == menu_selected;
                if selected {
                    ui.rounded_alpha(
                        px + 16.0,
                        ry - 2.0,
                        panel_w - 32.0,
                        row_h - 4.0,
                        [8.0; 4],
                        (41, 42, 48),
                        150,
                    );
                }
                let text_y = ry + (row_h - STYLE_BODY.cap()) * 0.5;
                ui.text(
                    left,
                    text_y,
                    label,
                    STYLE_BODY,
                    if selected {
                        (246, 247, 251)
                    } else {
                        (219, 220, 224)
                    },
                );
                let control_y = ry + (row_h - 28.0) * 0.5;
                match (menu_tab, row) {
                    (0, 0) => {
                        let opts = ["720p", "1080p", "1440p", "4K UHD"];
                        overlay_segments(
                            &ui,
                            &mut hits,
                            right,
                            control_y,
                            &opts,
                            settings.internal_res.min(3),
                            0,
                            0,
                            selected,
                        );
                    }
                    (0, 1) => {
                        let opts = ["Nearest", "Linéaire", "Scanlines CRT"];
                        let sel = match settings.filter {
                            super::FilterMode::Nearest => 0,
                            super::FilterMode::Linear => 1,
                            super::FilterMode::Scanlines => 2,
                        };
                        overlay_segments(
                            &ui, &mut hits, right, control_y, &opts, sel, 0, 1, selected,
                        );
                    }
                    (0, 2) => {
                        let opts = ["16:9 Actif (352x224)", "4:3 Natif", "Natif 256x239"];
                        let sel = match settings.aspect {
                            super::AspectMode::Widescreen16x9 => 0,
                            super::AspectMode::Classic4x3 => 1,
                            super::AspectMode::Native => 2,
                        };
                        overlay_segments(
                            &ui, &mut hits, right, control_y, &opts, sel, 0, 2, selected,
                        );
                    }
                    (0, 3) => {
                        let opts = ["Safe", "Unsafe", "Clip"];
                        overlay_segments(
                            &ui,
                            &mut hits,
                            right,
                            control_y,
                            &opts,
                            settings.ws_sprites.min(2) as usize,
                            0,
                            3,
                            selected,
                        );
                    }
                    (0, 4) => {
                        overlay_toggle(
                            &ui,
                            &mut hits,
                            right,
                            control_y,
                            settings.show_ips,
                            0,
                            4,
                            selected,
                        );
                    }
                    (0, 5) => {
                        overlay_pill_cycle(
                            &ui,
                            &mut hits,
                            right,
                            control_y,
                            &shader_label,
                            0,
                            5,
                            selected,
                        );
                    }
                    (1, 0) | (1, 1) => {
                        let port = row;
                        let label = match port_devices[port] {
                            InputDevice::Standard => "Manette Standard (XInput)",
                            InputDevice::Mouse => "Souris SNES",
                            InputDevice::Multitap => "Multitap (4 manettes)",
                            InputDevice::SuperScope => "SuperScope",
                            InputDevice::None => "Aucun",
                        };
                        overlay_pill_cycle(
                            &ui, &mut hits, right, control_y, label, 1, port, selected,
                        );
                    }
                    (2, 0) => {
                        overlay_toggle(
                            &ui,
                            &mut hits,
                            right,
                            control_y,
                            settings.audio_enabled,
                            2,
                            0,
                            selected,
                        );
                    }
                    (2, 1) => {
                        ui.text_right(
                            right - 8.0,
                            text_y,
                            "32 040 Hz",
                            STYLE_SMALL,
                            (161, 162, 166),
                        );
                    }
                    (2, 2) => {
                        ui.text_right(
                            right - 8.0,
                            text_y,
                            ["~32 ms", "~64 ms", "~128 ms"]
                                [usize::from(settings.audio_delay.min(2))],
                            STYLE_SMALL,
                            (161, 162, 166),
                        );
                    }
                    (3, 0) => {
                        ui.text_right(
                            right - 8.0,
                            text_y,
                            "Interpréteur + C11",
                            STYLE_SMALL,
                            (161, 162, 166),
                        );
                    }
                    (3, 1) => {
                        ui.text_right(right - 8.0, text_y, "v3", STYLE_SMALL, (161, 162, 166));
                    }
                    (3, 2) => {
                        let level = opt_label(settings.opt_level);
                        ui.text_right(right - 8.0, text_y, level, STYLE_SMALL, (161, 162, 166));
                    }
                    (4, _) => {
                        let desc = match row {
                            0 => "Réglages / viewers debug VRAM-OAM-CGRAM",
                            1 => "Télémétrie IPS / filtre image",
                            2 => "Rembobiner (maintenir)",
                            3 => "Sauver / charger le slot (1-5)",
                            4 => "Frame suivante / pause",
                            5 => "Replay : enregistrer / lire",
                            6 => "Plein écran / quitter",
                            _ => "Boutons SNES (AZERTY/QWERTY)",
                        };
                        ui.text_right(right - 8.0, text_y, desc, STYLE_SMALL, (161, 162, 166));
                    }
                    _ => {}
                }
                if !matches!(
                    (menu_tab, row),
                    (0, 0) | (0, 1) | (0, 2) | (0, 3) | (0, 4) | (0, 5) | (1, 0) | (1, 1) | (2, 0)
                ) {
                    hits.push((
                        px + 16.0,
                        ry - 2.0,
                        panel_w - 32.0,
                        row_h - 4.0,
                        super::OverlayAction::Row(row),
                    ));
                }
            }

            // Boutons bas : Fermer (Échap) / Appliquer (Entrée).
            let btn_y = py + panel_h - 50.0;
            let apply_label = "[Entrée] Appliquer";
            let apply_w = text_width(&display_text(apply_label), STYLE_SMALL) + 30.0;
            let apply_x = right - apply_w;
            ui.rounded(apply_x, btn_y, apply_w, 34.0, [8.0; 4], C_ACCENT);
            ui.text_center(
                apply_x + apply_w * 0.5,
                btn_y + (34.0 - STYLE_SMALL.cap()) * 0.5,
                apply_label,
                STYLE_SMALL,
                (27, 22, 5),
            );
            hits.push((apply_x, btn_y, apply_w, 34.0, super::OverlayAction::Apply));
            let close_label = "[Echap] Fermer";
            let close_w = text_width(&display_text(close_label), STYLE_SMALL) + 30.0;
            let close_x = apply_x - 10.0 - close_w;
            ui.rounded_border(
                close_x,
                btn_y,
                close_w,
                34.0,
                [8.0; 4],
                1.1,
                (64, 65, 71),
                (37, 38, 44),
            );
            ui.text_center(
                close_x + close_w * 0.5,
                btn_y + (34.0 - STYLE_SMALL.cap()) * 0.5,
                close_label,
                STYLE_SMALL,
                (226, 227, 231),
            );
            hits.push((close_x, btn_y, close_w, 34.0, super::OverlayAction::Close));
        }
        self.menu_hits = hits;
    }

    fn library_sram_path(rom: &Path) -> PathBuf {
        rom.with_extension("srm")
    }

    pub(super) fn draw_game_toast_overlay(&self, win_w: i32, win_h: i32) {
        let toast = self
            .game_toast
            .as_ref()
            .filter(|(_, t)| t.elapsed() < Duration::from_millis(2200));
        if !self.paused && toast.is_none() {
            return;
        }
        let k = (win_h as f32 / UI_HEIGHT).max(0.35);
        let lw = win_w as f32 / k;
        let lh = win_h as f32 / k;
        let ui = Ui::new(self, k);
        if self.paused {
            let text = "PAUSE — F7 : frame suivante, F8 : reprendre";
            let clean = display_text(text);
            let tw = text_width(&clean, STYLE_SMALL);
            let w = tw + 32.0;
            let x = (lw - w) * 0.5;
            let y = 18.0;
            ui.rounded_alpha(x + 1.0, y + 2.0, w, 30.0, [9.0; 4], (0, 0, 0), 90);
            ui.rounded_border(x, y, w, 30.0, [9.0; 4], 1.2, (245, 197, 66), (27, 28, 34));
            ui.text_center(
                lw * 0.5,
                y + (30.0 - STYLE_SMALL.cap()) * 0.5,
                &clean,
                STYLE_SMALL,
                (239, 240, 244),
            );
        }
        if let Some((msg, _)) = toast {
            let fit = fit_text(msg, STYLE_SMALL, (lw - 80.0).max(120.0));
            let tw = text_width(&fit, STYLE_SMALL);
            let w = (tw + 32.0).min(lw - 40.0);
            let x = (lw - w) * 0.5;
            let y = lh - 64.0;
            ui.rounded_alpha(x + 1.0, y + 2.0, w, 30.0, [9.0; 4], (0, 0, 0), 90);
            ui.rounded_border(x, y, w, 30.0, [9.0; 4], 1.2, (74, 62, 30), (27, 28, 34));
            ui.text_center(
                lw * 0.5,
                y + (30.0 - STYLE_SMALL.cap()) * 0.5,
                &fit,
                STYLE_SMALL,
                (236, 237, 241),
            );
        }
    }

    fn launch_library_game(
        &mut self,
        rom: &Path,
        project_dir: Option<&Path>,
    ) -> Result<(), String> {
        let mut cart = self.load_cartridge_for_rom(rom)?;
        if let Some(message) = sfcrecomp_core::firmware::attach_and_describe(&mut cart) {
            eprintln!("sfcrecomp: {message}");
        }
        let mut snes = Snes::new(cart, None);
        self.port_devices = self.settings.ports;
        for (port, device) in self.port_devices.iter().enumerate() {
            snes.set_port_device(port, *device);
        }
        let mut bso_attached = false;
        if let Some(bso) = discover_bso(rom) {
            if let Ok(text) = fs::read_to_string(&bso) {
                let parsed = parse_bso(&text);
                snes.bus.ppu.set_widescreen_config(parsed.config);
                bso_attached = true;
            }
        }
        // Fichier de triches associé à la ROM (`<rom>.cheats`, optionnel) :
        // chargé avant le reset ; les codes survivent au reset et aux états.
        if let Some(cheat_path) = sfcrecomp_core::cheats::discover_cheat_file(rom) {
            match sfcrecomp_core::cheats::load_cheat_file(&cheat_path) {
                Ok(cheats) => {
                    if !cheats.is_empty() {
                        eprintln!(
                            "sfcrecomp: {} code(s) de triche chargé(s) ({})",
                            cheats.len(),
                            cheat_path.display()
                        );
                        snes.bus.cheats = cheats;
                    }
                }
                Err(e) => eprintln!("sfcrecomp: fichier de triches ignoré : {e}"),
            }
        }
        // SRAM persistante identique au chemin CLI.
        let sram_enabled = std::env::var_os("SFCRECOMP_NO_SRAM").is_none();
        if sram_enabled && snes.has_battery_sram() {
            let srm = Self::library_sram_path(rom);
            if let Ok(sram) = fs::read(&srm) {
                if sram.len() == snes.sram_size() {
                    snes.load_sram(&sram);
                }
            }
        }
        // Backend C11 : projet effectif (choix manuel ou projet par défaut
        // du pipeline) ; en cas de manifeste/ROM invalide, repli interpréteur.
        if let Some(dir) = project_dir {
            match sfcrecomp_recomp::attach_recompiled(&mut snes, dir) {
                Ok(()) => eprintln!("sfcrecomp: backend recompilé actif ({})", dir.display()),
                Err(e) => eprintln!(
                    "sfcrecomp: projet recompilé {} ignoré, repli interpréteur : {e}",
                    dir.display()
                ),
            }
        }
        self.set_state_dir_for_rom(rom);
        self.set_bso_attached(bso_attached);
        self.ui_stop_text();
        self.menu_open = false;
        self.prev_hotkeys = 0;
        self.quit = false;
        let result = self.run(&mut snes, None);
        if sram_enabled && snes.has_battery_sram() && snes.take_sram_dirty() {
            let srm = Self::library_sram_path(rom);
            let _ = fs::write(&srm, snes.sram());
        }
        self.ui_start_text();
        self.prev_hotkeys = 0;
        result
    }

    /// Boucle de la bibliothèque (UI-1). `dirs` sont ajoutés aux dossiers
    /// persistés de `library.conf`. `SFCRECOMP_UI_FRAMES=N` permet un arrêt
    /// automatique après N rafraîchissements (smoke tests SDL `dummy`).
    pub fn run_library(&mut self, dirs: &[PathBuf]) -> Result<(), String> {
        let mut prefs = LibraryPrefs::load();
        for d in dirs {
            if !prefs.dirs.iter().any(|x| x == d) {
                prefs.dirs.push(d.clone());
            }
        }
        prefs.save();
        let entries = scan_library(&prefs.dirs);
        let mut state = LibraryState::new(prefs, entries);
        if self.settings.dat.is_some() {
            state.reload_dat(self.settings.dat.as_deref());
        }
        let start_mode = std::env::var("SFCRECOMP_UI_START").unwrap_or_default();
        if let Some(page) = start_mode.strip_prefix("settings") {
            // `settings` ou `settings:3` pour une catégorie précise.
            state.open_tab(1);
            let page = page.trim_start_matches(':').parse().unwrap_or(0);
            state.settings.open_page(page);
        }
        if start_mode.eq_ignore_ascii_case("bso") {
            self.open_bso_editor(&mut state);
        }
        if start_mode.eq_ignore_ascii_case("log") {
            self.open_log_viewer(&mut state);
        }
        if start_mode.eq_ignore_ascii_case("projects") {
            self.open_project_picker(&mut state);
        }
        let auto_pipeline = start_mode.eq_ignore_ascii_case("pipeline");
        self.quit = false;
        self.window_close = false;
        self.menu_open = false;
        self.prev_hotkeys = 0;
        self.ui_start_text();
        let frame_limit = std::env::var("SFCRECOMP_UI_FRAMES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok());
        let screenshot_path = std::env::var_os("SFCRECOMP_UI_SCREENSHOT").map(PathBuf::from);
        let screenshot_frame = std::env::var("SFCRECOMP_UI_SCREENSHOT_FRAME")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(2);
        // Essais automatiques : clics « x,y » en pixels, séparés par des
        // points-virgules, un toutes les trois images.
        let mut clicks: VecDeque<(f32, f32)> = std::env::var("SFCRECOMP_UI_CLICKS")
            .unwrap_or_default()
            .split(';')
            .filter_map(|c| {
                let (x, y) = c.split_once(',')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            })
            .collect();
        if auto_pipeline {
            self.start_recompile_job(&mut state);
        }
        let mut frame_no = 0u64;
        let mut next_frame = Instant::now() + Duration::from_millis(16);
        while !self.quit && !self.window_close {
            state.frames = frame_no;
            if let Some(until) = state.status_until {
                if Instant::now() >= until {
                    state.status.clear();
                    state.status_until = None;
                }
            }
            self.poll_recompile_job(&mut state);
            self.poll_library_events(&mut state);
            if frame_no % 3 == 2 {
                if let Some(click) = clicks.pop_front() {
                    state.pending_click = Some(click);
                }
            }
            if let Some((pick, path)) = super::take_chosen() {
                self.apply_chosen(&mut state, pick, path);
            }
            if frame_no > 0 {
                state.hover = self.ui_mouse_logical(state.ui_k);
            }
            let launch = if self.quit || self.window_close {
                None
            } else {
                self.handle_library_input(&mut state)
            };
            if let Some(path) = launch {
                state.search_focused = false;
                let project_dir = effective_project_dir(&path, &state.prefs);
                let problem = state.detail.as_ref().and_then(|d| d.problem.clone());
                let launched = match problem {
                    Some(reason) => Err(reason),
                    None => self.launch_library_game(&path, project_dir.as_deref()),
                };
                match launched {
                    Ok(()) => {
                        state
                            .prefs
                            .recent
                            .insert(rom_pref_key(&path), epoch_seconds());
                        state.prefs.save();
                        if state.sort == Sort::Played || FILTERS[state.filter].0 == Filter::Recent {
                            state.rebuild();
                            state.selected = 0;
                        }
                    }
                    Err(e) => {
                        eprintln!("sfcrecomp: {e}");
                        state.set_status(e, true);
                    }
                }
                if self.window_close {
                    break;
                }
                self.quit = false;
                state.detail_for = None;
                state.prev_keys = 0;
            }
            self.refresh_library_detail(&mut state);
            self.draw_library(&mut state);
            if let Some(path) = &screenshot_path {
                if frame_no + 1 == screenshot_frame {
                    if let Err(e) = self.ui_screenshot(path) {
                        eprintln!("sfcrecomp: capture d'écran impossible : {e}");
                    } else {
                        eprintln!("sfcrecomp: capture d'écran écrite : {}", path.display());
                    }
                }
            }
            self.present_screen();
            frame_no += 1;
            if let Some(limit) = frame_limit {
                if frame_no >= limit {
                    break;
                }
            }
            let now = Instant::now();
            if next_frame > now {
                let wait = next_frame - now;
                if wait < Duration::from_millis(20) {
                    std::thread::sleep(wait);
                }
            } else if now - next_frame > Duration::from_millis(100) {
                next_frame = now;
            }
            next_frame += Duration::from_millis(16);
        }
        self.ui_stop_text();
        Ok(())
    }
}

fn draw_badge_right(
    ui: &Ui,
    right: f32,
    y: f32,
    text: &str,
    bg: (u8, u8, u8),
    fg: (u8, u8, u8),
) -> f32 {
    let clean = display_text(text);
    let tw = text_width(&clean, STYLE_SMALL);
    let w = tw + 16.0;
    let x = right - w;
    ui.rounded(x, y, w, 20.0, [5.0; 4], bg);
    ui.text(
        x + 8.0,
        y + (20.0 - STYLE_SMALL.cap()) * 0.5,
        &clean,
        STYLE_SMALL,
        fg,
    );
    w
}

fn opt_label(level: sfcrecomp_recomp::OptLevel) -> &'static str {
    let found = super::OPT_LEVELS.iter().find(|(l, ..)| *l == level);
    found.map_or("", |(_, _, label)| label)
}

fn progress_step_detail(step: u8) -> &'static str {
    match step {
        0 => "Analyse CFG",
        1 => "Génération C11",
        2 => "Compilation C",
        3 => "Liaison",
        _ => "Bibliothèque prête",
    }
}

#[allow(clippy::too_many_arguments)]
fn overlay_segments(
    ui: &Ui,
    hits: &mut Vec<(f32, f32, f32, f32, super::OverlayAction)>,
    right: f32,
    y: f32,
    options: &[&str],
    selected: usize,
    tab: usize,
    row: usize,
    row_selected: bool,
) {
    let h = 28.0;
    let gap = 6.0;
    let widths: Vec<f32> = options
        .iter()
        .map(|o| text_width(&display_text(o), STYLE_SMALL) + 20.0)
        .collect();
    let total: f32 = widths.iter().sum::<f32>() + gap * (options.len().saturating_sub(1) as f32);
    let mut x = right - total;
    for (i, opt) in options.iter().enumerate() {
        let w = widths[i];
        if i == selected {
            if row_selected {
                ui.rounded(x, y, w, h, [7.0; 4], C_ACCENT);
            } else {
                ui.rounded(x, y, w, h, [7.0; 4], (74, 62, 30));
            }
            ui.rounded_border(x, y, w, h, [7.0; 4], 1.2, (245, 197, 66), (74, 62, 30));
        } else {
            ui.rounded_border(x, y, w, h, [7.0; 4], 1.0, (58, 59, 65), (38, 39, 45));
        }
        ui.text_center(
            x + w * 0.5,
            y + (h - STYLE_SMALL.cap()) * 0.5,
            opt,
            STYLE_SMALL,
            if i == selected {
                (249, 250, 254)
            } else {
                (186, 187, 191)
            },
        );
        hits.push((x, y, w, h, super::OverlayAction::Set { tab, row, value: i }));
        x += w + gap;
    }
}

#[allow(clippy::too_many_arguments)]
fn overlay_toggle(
    ui: &Ui,
    hits: &mut Vec<(f32, f32, f32, f32, super::OverlayAction)>,
    right: f32,
    y: f32,
    on: bool,
    tab: usize,
    row: usize,
    _row_selected: bool,
) {
    let w = 40.0;
    let h = 22.0;
    let x = right - w - 6.0;
    let cy = y + 14.0;
    let (track, border) = if on {
        ((245, 197, 66), (245, 197, 66))
    } else {
        ((44, 45, 51), (72, 73, 79))
    };
    ui.rounded_border(x, cy - h * 0.5, w, h, [11.0; 4], 1.0, border, track);
    let knob_x = if on { x + w - 11.0 } else { x + 11.0 };
    ui.circle(knob_x, cy, 7.5, (248, 249, 253));
    hits.push((
        x,
        cy - h * 0.5,
        w,
        h,
        super::OverlayAction::Set {
            tab,
            row,
            value: usize::from(!on),
        },
    ));
}

#[allow(clippy::too_many_arguments)]
fn overlay_pill_cycle(
    ui: &Ui,
    hits: &mut Vec<(f32, f32, f32, f32, super::OverlayAction)>,
    right: f32,
    y: f32,
    text: &str,
    tab: usize,
    row: usize,
    row_selected: bool,
) {
    let h = 30.0;
    let clean = display_text(text);
    let tw = text_width(&clean, STYLE_SMALL);
    let w = (tw + 52.0).max(210.0);
    let x = right - w;
    ui.rounded_border(
        x,
        y - 1.0,
        w,
        h,
        [8.0; 4],
        1.2,
        if row_selected {
            (245, 197, 66)
        } else {
            (60, 61, 67)
        },
        if row_selected {
            (43, 44, 50)
        } else {
            (36, 37, 43)
        },
    );
    ui.text_center(
        x + w * 0.5,
        y + (h - STYLE_SMALL.cap()) * 0.5 - 1.0,
        &clean,
        STYLE_SMALL,
        (236, 237, 241),
    );
    icon_chevron_left(ui, x + 13.0, y + 13.0, (171, 172, 176));
    icon_chevron_right(ui, x + w - 13.0, y + 13.0, (171, 172, 176));
    let half = w * 0.5;
    hits.push((
        x,
        y - 1.0,
        half,
        h,
        super::OverlayAction::Step {
            tab,
            row,
            delta: -1,
        },
    ));
    hits.push((
        x + half,
        y - 1.0,
        half,
        h,
        super::OverlayAction::Step { tab, row, delta: 1 },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_tags_and_ascii_display() {
        assert_eq!(region_from_name("Chrono Trigger (USA) (U) [!]"), "USA");
        assert_eq!(region_from_name("ActRaiser (E) [T+Fre]"), "EUROPE");
        assert_eq!(region_from_name("ActRaiser (J)"), "JAPON");
        assert_eq!(region_from_name("Hack (Beta)"), "AUTRES");
        assert_eq!(region_from_name("Jeu (F)"), "EUROPE");
        assert_eq!(display_text("Réglages & Entrée"), "Réglages & Entrée");
        assert_eq!(display_text("… — → ×"), "… — → ×");
        assert_eq!(search_key("ActRaiser (U)"), "actraiser (u)");
        assert_eq!(format_count(11337), "11 337");
        assert_eq!(format_size(196_608), "192 Ko");
    }

    #[test]
    fn filters_sorting_and_wheel_follow_the_library() {
        let entry = |name: &str, size| LibraryEntry {
            path: PathBuf::from(format!("/absent/{name}.sfc")),
            name_display: name.to_string(),
            search_key: search_key(name),
            region: region_from_name(name),
            size,
            seed: 1,
        };
        let entries = vec![
            entry("Alpha (U)", 3),
            entry("Bêta (E)", 9),
            entry("Gamma (J)", 5),
        ];
        let key = |name: &str| format!("/absent/{name}.sfc");
        let prefs = LibraryPrefs {
            favorites: BTreeSet::from([key("Gamma (J)")]),
            recent: BTreeMap::from([(key("Alpha (U)"), 10), (key("Gamma (J)"), 20)]),
            ..LibraryPrefs::default()
        };
        let mut state = LibraryState::new(prefs, entries);
        let mut shown = |filter: Filter, sort: Sort, search: &str| {
            state.filter = FILTERS.iter().position(|(f, _)| *f == filter).unwrap();
            state.sort = sort;
            state.search = search.to_string();
            state.rebuild();
            assert_eq!(state.count(Filter::All), 3);
            state.filtered.clone()
        };
        assert_eq!(shown(Filter::All, Sort::Name, ""), [0, 1, 2]);
        assert_eq!(shown(Filter::All, Sort::Size, ""), [1, 2, 0]);
        assert_eq!(shown(Filter::All, Sort::Played, ""), [2, 0, 1]);
        assert_eq!(shown(Filter::Recent, Sort::Name, ""), [2, 0]);
        assert_eq!(shown(Filter::Favorites, Sort::Name, ""), [2]);
        assert_eq!(shown(Filter::Region("EUROPE"), Sort::Name, ""), [1]);
        assert!(shown(Filter::Compiled, Sort::Name, "").is_empty());
        assert_eq!(shown(Filter::All, Sort::Name, "beta"), [1]);
        shown(Filter::All, Sort::Name, "");

        state.grid_cols = 2;
        state.scroll_by(-1);
        assert_eq!(state.selected, 0);
        state.scroll_by(1);
        assert_eq!(state.selected, 2);
        state.scroll_by(1);
        assert_eq!(state.selected, 2);
    }

    #[test]
    fn polygon_coverage_keeps_the_area() {
        let area = |pts: &[(f32, f32)], k: f32| -> f32 {
            polygon_coverage(pts, k)
                .iter()
                .flat_map(|(a, rects)| rects.iter().map(move |r| r.w * r.h * *a as f32 / 255.0))
                .sum()
        };
        let triangle = [(0.0, 0.0), (20.0, 10.0), (0.0, 20.0)];
        assert!((area(&triangle, 1.0) - 200.0).abs() < 8.0);
        assert!((area(&triangle, 2.0) - 800.0).abs() < 16.0);
        assert_eq!(
            area(&[(1.0, 1.0), (4.0, 1.0), (4.0, 3.0), (1.0, 3.0)], 1.0),
            6.0
        );
        assert_eq!(area(&triangle[..2], 1.0), 0.0);
    }

    #[test]
    fn prefs_roundtrip() {
        let prefs = LibraryPrefs {
            dirs: vec![PathBuf::from("/tmp/roms"), PathBuf::from("/home/x/jeux")],
            favorites: BTreeSet::from(["/tmp/roms/a.sfc".to_string()]),
            projects: BTreeMap::from([
                ("/tmp/roms/a.sfc".to_string(), "/proj/a".to_string()),
                ("/tmp/roms/b.sfc".to_string(), String::new()),
            ]),
            recent: BTreeMap::from([("/tmp/roms/a\u{e9} b.sfc".to_string(), 1_800_000_000)]),
        };
        let text = prefs.to_text();
        let parsed = LibraryPrefs::from_text(&text);
        assert_eq!(parsed.dirs, prefs.dirs);
        assert_eq!(parsed.favorites, prefs.favorites);
        assert_eq!(parsed.projects, prefs.projects);
        assert_eq!(parsed.recent, prefs.recent);
    }

    #[test]
    fn project_manifest_summary_and_engine_choice() {
        let dir =
            std::env::temp_dir().join(format!("sfcrecomp_project_picker_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let manifest = r#"{
  "format_version": 1,
  "abi_version": 3,
  "title": "Jeu \"Test\"",
  "rom_fnv1a64": "0123456789abcdef",
  "rom_len": 32768,
  "blocks": [
    {"function": "a"},
    {"function": "b"}
  ]
}"#;
        fs::write(dir.join("manifest.json"), manifest).unwrap();
        let summary = read_project_summary(&dir).expect("manifeste");
        assert_eq!(summary.title, "Jeu \"Test\"");
        assert_eq!(summary.hash, "0123456789abcdef");
        assert_eq!(summary.rom_len, 32768);
        assert_eq!(summary.abi_version, 3);
        assert_eq!(summary.blocks, 2);

        let rom = PathBuf::from("/tmp/rom-test.sfc");
        let key = rom_pref_key(&rom);
        let prefs = LibraryPrefs {
            projects: BTreeMap::from([(key.clone(), dir.to_string_lossy().into_owned())]),
            ..LibraryPrefs::default()
        };
        assert_eq!(
            effective_project_dir(&rom, &prefs).as_deref(),
            Some(dir.as_path())
        );
        assert!(entry_flags(&rom, &prefs).compiled);
        let forced = LibraryPrefs {
            projects: BTreeMap::from([(key, String::new())]),
            ..LibraryPrefs::default()
        };
        assert_eq!(effective_project_dir(&rom, &forced), None);
        assert!(!entry_flags(&rom, &forced).compiled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_and_filters() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_lib_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("Chrono (U).sfc"), b"x").unwrap();
        fs::write(dir.join("sub/ActRaiser (E).smc"), b"yy").unwrap();
        fs::write(dir.join("sub/readme.txt"), b"no").unwrap();
        let entries = scan_library(std::slice::from_ref(&dir));
        assert_eq!(entries.len(), 2);
        #[cfg(unix)]
        {
            // Un jeu lié compte une fois de plus, un lien cassé est ignoré.
            use std::os::unix::fs::symlink;
            symlink(dir.join("Chrono (U).sfc"), dir.join("sub/Lien (J).sfc")).unwrap();
            symlink(dir.join("absent.sfc"), dir.join("sub/Casse (J).sfc")).unwrap();
            assert_eq!(scan_library(std::slice::from_ref(&dir)).len(), 3);
        }
        let names: Vec<&str> = entries.iter().map(|e| e.search_key.as_str()).collect();
        assert_eq!(names, vec!["actraiser (e)", "chrono (u)"]);
        assert_eq!(entries[0].region, "EUROPE");
        assert_eq!(entries[1].region, "USA");
        let mut st = LibraryState::new(LibraryPrefs::default(), entries);
        assert_eq!(st.filtered.len(), 2);
        st.search = "chrono".to_string();
        st.rebuild();
        assert_eq!(st.filtered.len(), 1);
        st.search.clear();
        st.filter = FILTERS.iter().position(|(_, n)| *n == "USA").unwrap();
        st.rebuild();
        assert_eq!(st.filtered.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recompile_queue_dedupes_and_formats_badge() {
        let mut q = VecDeque::new();
        assert!(queue_recompile_entry(&mut q, Path::new("/roms/a.sfc"), "A"));
        assert!(queue_recompile_entry(&mut q, Path::new("/roms/b.sfc"), "B"));
        assert!(!queue_recompile_entry(
            &mut q,
            Path::new("/roms/a.sfc"),
            "A"
        ));
        assert_eq!(q.len(), 2);
        assert_eq!(q.pop_front().unwrap().1, "A");
        assert_eq!(q.pop_front().unwrap().1, "B");
        assert_eq!(recompile_badge_label(42, 0), "AOT 42%");
        assert_eq!(recompile_badge_label(42, 2), "AOT 42% (+2)");
        assert_eq!(recompile_badge_label(120, 1), "AOT 100% (+1)");
    }

    #[test]
    fn log_viewer_reads_and_bounds_recompile_log() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_log_viewer_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recompile.log");
        fs::write(&path, "Analyse CFG\nBibliothèque prête\n").unwrap();
        let lines = read_log_lines(&path).expect("journal");
        assert_eq!(lines, vec!["Analyse CFG", "Bibliothèque prête"]);
        fs::write(&path, "").unwrap();
        assert_eq!(read_log_lines(&path).unwrap(), vec!["(journal vide)"]);
        let mut big = String::new();
        for i in 0..2500 {
            big.push_str(&format!("ligne {i}\n"));
        }
        fs::write(&path, big).unwrap();
        let lines = read_log_lines(&path).unwrap();
        assert_eq!(lines.len(), 2000);
        assert_eq!(lines[0], "ligne 500");
        assert_eq!(lines[1999], "ligne 2499");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn debug_viewers_decode_cgram_tiles_and_oam() {
        assert_eq!(cgram_rgb(0x0000), (0, 0, 0));
        assert_eq!(cgram_rgb(0x7FFF), (255, 255, 255));
        assert_eq!(cgram_rgb(0x001F), (255, 0, 0));
        assert_eq!(cgram_rgb(0x03E0), (0, 255, 0));
        assert_eq!(cgram_rgb(0x7C00), (0, 0, 255));

        let mut vram = vec![0u16; 0x8000];
        // Tuile 4bpp : pixel (0,0) couleur 1 (plan 0 bit 7), (1,0) couleur 2
        // (plan 1 bit 6), (0,1) couleur 4 (plan 2 bit 7), (1,1) couleur 8
        // (plan 3 bit 6), reste transparent.
        vram[0] = 0x0080; // plan0 bit7, plan1 0
        vram[16] = 0x0040; // mot y=0 du second groupe : plan2 bit7, plan3 0
        assert_eq!(decode_4bpp_pixel(&vram, 0, 0, 0), 1);
        vram[0] |= 0x4000; // plan1 bit6 (octet haut)
        vram[0] |= 0x0040; // plan0 bit6
        vram[0] |= 0x0080; // plan0 bit7
        // pixel (1,0) : plan0 bit6=1 et plan1 bit6=1 -> couleur 3.
        assert_eq!(decode_4bpp_pixel(&vram, 0, 1, 0), 3);
        assert_eq!(decode_4bpp_pixel(&vram, 0, 2, 0), 0);
        // Plan 2 bit7 (mot 8) -> couleur 4 en (0,0) si plans 0/1 actifs : 1|4=5.
        vram[8] = 0x0080;
        assert_eq!(decode_4bpp_pixel(&vram, 0, 0, 0), 5);
        assert_eq!(decode_4bpp_pixel(&vram, 0, 8, 0), 0);
        // Format 2bpp : plan 0 bit7 + plan 1 bit7 (octet haut) -> couleur 3.
        let mut v2 = vec![0u16; 16];
        v2[0] = 0x8080;
        assert_eq!(decode_vram_pixel(&v2, DebugVramFormat::Bpp2, 0, 0, 0), 3);
        assert_eq!(decode_vram_pixel(&v2, DebugVramFormat::Bpp2, 0, 1, 0), 0);
        // Format 8bpp planaire : plans 0 et 7 (groupe 3 octet haut) -> 0x81.
        let mut v8 = vec![0u16; 32];
        v8[0] = 0x0080;
        v8[24] = 0x8000;
        assert_eq!(decode_vram_pixel(&v8, DebugVramFormat::Bpp8, 0, 0, 0), 0x81);
        // Mode 7 : octet linéaire (x=1,y=0) = octet haut du mot 0.
        let mut v7 = vec![0u16; 32];
        v7[0] = 0x3C12;
        assert_eq!(
            decode_vram_pixel(&v7, DebugVramFormat::Mode7, 0, 0, 0),
            0x12
        );
        assert_eq!(
            decode_vram_pixel(&v7, DebugVramFormat::Mode7, 0, 1, 0),
            0x3C
        );

        let mut oam = [0u8; 544];
        oam[0] = 0x40; // X low
        oam[1] = 0x20; // Y
        oam[2] = 0x12; // tuile 0x12
        oam[3] = 0x40 | (3 << 1) | (2 << 4); // Hflip, palette 3, prio 2, table2=0
        oam[0x200] = 0x01; // X msb pour sprite 0
        let obsel = (3 << 5) | 1; // taille 16x16 (mode 3), base 0
        let d = decode_oam_entry(&oam, obsel, 0);
        assert_eq!(d.x9, 0x140);
        assert_eq!(d.y, 0x20);
        assert_eq!(d.tile, 0x12);
        assert_eq!((d.palette, d.priority), (3, 2));
        assert!(d.hflip && !d.vflip && d.x_msb);
        assert_eq!((d.width, d.height), (16, 16));
        assert_eq!(sprite_tile_word_base(0, 0x12, false, 0, 0), 0x120);
        assert_eq!(sprite_tile_word_base(0, 0x12, false, 1, 0), 0x130);
        assert_eq!(sprite_tile_word_base(0, 0x12, true, 0, 0), 0x1120);
    }

    #[test]
    fn dat_label_matches_local_database() {
        let id = RomIdentity::from_bytes(b"rom-synthetique-locale");
        let tsv = format!(
            "Jeu Test\tJeu Test (Europe).sfc\t{}\t{}\t{}\t{}\n",
            id.size,
            id.crc32_hex(),
            id.sha1_hex(),
            id.sha256_hex()
        );
        let db = RomDatabase::parse(&tsv).expect("DAT TSV");
        assert_eq!(db.len(), 1);
        let (label, matched) = dat_label(Some(&db), Some(&id), "");
        assert!(matched);
        assert_eq!(label, "Jeu Test");
        let other = RomIdentity::from_bytes(b"autre-rom");
        let (label, matched) = dat_label(Some(&db), Some(&other), "");
        assert!(!matched);
        assert_eq!(label, "Aucune correspondance");
        assert_eq!(
            dat_label(None, None, "Non configuré"),
            ("Non configuré".to_string(), false)
        );
        assert_eq!(
            dat_label(None, Some(&id), "DAT illisible"),
            ("DAT illisible".to_string(), false)
        );
    }

    #[test]
    fn bso_editor_cycles_and_saves_canonical_file() {
        assert_eq!(bso_width_label(48), "16:9");
        assert_eq!(bso_width_label(64), "2:1");
        assert_eq!(bso_width_label(1609), "16:9");
        assert_eq!(bso_width_label(2109), "21:9");
        assert_eq!(bso_width_label(201), "2:1");
        assert_eq!(bso_width_label(403), "4:3");
        assert_eq!(bso_width_label(52), "52 col.");
        let mut cfg = WidescreenConfig::default();
        assert_eq!(bso_row_value(&cfg, 0), "Mode 7");
        assert_eq!(bso_row_value(&cfg, 1), "48 col. (352x224)");
        bso_adjust_row(&mut cfg, 1, 1);
        assert_eq!(cfg.width, 64);
        bso_adjust_row(&mut cfg, 2, 1);
        assert_eq!(cfg.sprites, WsObj::Unsafe);
        bso_adjust_row(&mut cfg, 3, 1);
        assert_eq!(cfg.bg[0], BgWs::AutoHor);
        bso_adjust_row(&mut cfg, 8, 1);
        assert_eq!(cfg.fallback_x, 136);
        bso_adjust_row(&mut cfg, 9, 1);
        assert!(cfg.stretch_window);
        bso_adjust_row(&mut cfg, 10, 1);
        assert!(cfg.overscan);
        bso_adjust_row(&mut cfg, 11, 1);
        assert!(cfg.pixel_aspect);
        // Politiques BG par ligne : après AutoHor viennent AfterLine 40..200
        // puis BeforeLine 40..200, Crop, CropAuto, Disable.
        for expected in [
            BgWs::AfterLine(40),
            BgWs::AfterLine(80),
            BgWs::AfterLine(120),
            BgWs::AfterLine(160),
            BgWs::AfterLine(200),
            BgWs::BeforeLine(40),
        ] {
            bso_adjust_row(&mut cfg, 3, 1);
            assert_eq!(cfg.bg[0], expected);
        }
        bso_adjust_row(&mut cfg, 12, 1);
        assert_eq!(cfg.marker.kind, WsMarkerKind::Lines);
        assert_eq!(cfg.marker.alpha, 1);
        // Aller-retour vers le bas (Off = 0) et vers le haut (Darken 10).
        bso_adjust_row(&mut cfg, 12, -1);
        assert_eq!(cfg.marker.kind, WsMarkerKind::Off);
        bso_adjust_row(&mut cfg, 12, -1);
        assert_eq!(cfg.marker.kind, WsMarkerKind::Darken);
        assert_eq!(cfg.marker.alpha, 10);

        // Largeur personnalisée conservée dans les choix.
        cfg.width = 77;
        let choices = bso_width_choices(cfg.width);
        assert!(choices.contains(&77));
        bso_adjust_row(&mut cfg, 1, 1);
        assert_eq!(cfg.width, 0);

        // Sauvegarde canonique dans <rom>.bso puis relecture.
        let dir = std::env::temp_dir().join(format!("sfcrecomp_bso_editor_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        fs::write(&rom, b"dummy").unwrap();
        let editor = BsoEditorState {
            rom: rom.clone(),
            title: "game".to_string(),
            config: cfg.clone(),
            selected: 0,
            hits: Vec::new(),
            hit_save: None,
            hit_cancel: None,
            hit_close: None,
            message: None,
        };
        let path = bso_editor_save(&editor).expect("sauvegarde");
        assert_eq!(path, dir.join("game.bso"));
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim(), cfg.to_bso_string());
        assert_eq!(parse_bso(&text).config, cfg);
        assert_eq!(bso_editor_path(&rom), path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn recompile_log_is_persisted_in_project_dir() {
        let dir =
            std::env::temp_dir().join(format!("sfcrecomp_recompile_log_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let logs = vec![
            "Analyse CFG 65816".to_string(),
            "Génération C11 par banque".to_string(),
            "Bibliothèque prête".to_string(),
        ];
        let path = write_recompile_log(&dir, &logs).expect("journal");
        assert_eq!(path, dir.join("recompile.log"));
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "Analyse CFG 65816\nGénération C11 par banque\nBibliothèque prête\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
