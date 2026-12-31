//! Interface graphique « option A » : UI immédiate SDL3 en Rust.
//!
//! MVP UI-1 : bibliothèque virtualisée (scan récursif, recherche, filtres
//! région/favoris, tri), panneau détails, page Réglages (réglages globaux
//! existants), lancement d'un jeu dans la même fenêtre et retour à la
//! bibliothèque sur Échap. Aucune dépendance nouvelle : on réutilise le
//! chargeur SDL3 dynamique, la police bitmap et les réglages du frontend.

use std::collections::BTreeSet;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sfcrecomp_core::Snes;
use sfcrecomp_core::cartridge::Cartridge;
use sfcrecomp_core::rom_patch::{apply_patch, discover_patch};
use sfcrecomp_core::widescreen::{discover_bso, parse_bso};

use super::{Frontend, InputDevice, SDL_EVENT_QUIT};

// Scancodes SDL3 utilisés par la bibliothèque.
const SC_F: c_int = 9;
const SC_S: c_int = 22;
const SC_T: c_int = 23;
const SC_RETURN: c_int = 40;
const SC_ESCAPE: c_int = 41;
const SC_BACKSPACE: c_int = 42;
const SC_TAB: c_int = 43;
const SC_F11: c_int = 68;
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

/// Convertit un texte en ASCII affichable par la police bitmap 5×7.
fn ascii_display(s: &str) -> String {
    s.chars().map(fold_ascii).collect()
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
    name_ascii: String,
    search_key: String,
    region: &'static str,
    size: u64,
}

#[derive(Debug, Clone, Default)]
struct LibraryPrefs {
    dirs: Vec<PathBuf>,
    favorites: BTreeSet<String>,
}

impl LibraryPrefs {
    fn from_text(text: &str) -> Self {
        let mut prefs = Self::default();
        for line in text.lines() {
            let line = line.trim();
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
        } else if ft.is_file() {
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
                name_ascii: ascii_display(&stem),
                search_key: search_key(&stem),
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
        format!("{:.1} MO", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KO", bytes / 1024)
    } else {
        format!("{bytes} O")
    }
}

fn wrap_title(name: &str, max_chars: usize) -> (String, String) {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars {
        return (chars.into_iter().collect(), String::new());
    }
    if chars.len() <= max_chars * 2 {
        let l1: String = chars[..max_chars].iter().collect();
        let l2: String = chars[max_chars..].iter().collect();
        return (l1, l2);
    }
    let l1: String = chars[..max_chars].iter().collect();
    let mut l2: String = chars[max_chars..max_chars * 2 - 1].iter().collect();
    l2.push('.');
    (l1, l2)
}

#[derive(Debug, Default)]
struct DetailInfo {
    title: String,
    mapping: String,
    region: String,
    checksum: String,
    bso: bool,
    patch: String,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LibView {
    Library,
    Settings,
}

struct LibraryState {
    prefs: LibraryPrefs,
    entries: Vec<LibraryEntry>,
    filtered: Vec<usize>,
    selected: usize,
    scroll_row: usize,
    search: String,
    filter: usize, // 0 Tous, 1 USA, 2 Europe, 3 Japon, 4 Autres, 5 Favoris
    sort_by_size: bool,
    view: LibView,
    settings_selected: usize,
    status: String,
    detail: Option<DetailInfo>,
    detail_for: Option<usize>,
    hit_cards: Vec<(i32, i32, i32, i32, usize)>,
    hit_sidebar: Vec<(i32, i32, i32, i32, usize)>,
    ui_scale: i32,
    grid_cols: usize,
    grid_rows: usize,
    pending_click: Option<(f32, f32)>,
    last_click: Option<(Instant, usize)>,
    prev_keys: u32,
    prev_pad: u16,
}

impl LibraryState {
    fn new(prefs: LibraryPrefs, entries: Vec<LibraryEntry>) -> Self {
        let mut st = Self {
            prefs,
            entries,
            filtered: Vec::new(),
            selected: 0,
            scroll_row: 0,
            search: String::new(),
            filter: 0,
            sort_by_size: false,
            view: LibView::Library,
            settings_selected: 0,
            status: String::new(),
            detail: None,
            detail_for: None,
            hit_cards: Vec::new(),
            hit_sidebar: Vec::new(),
            ui_scale: 1,
            grid_cols: 3,
            grid_rows: 4,
            pending_click: None,
            last_click: None,
            prev_keys: 0,
            prev_pad: 0,
        };
        st.rebuild();
        st
    }

    fn rebuild(&mut self) {
        let region = match self.filter {
            1 => Some("USA"),
            2 => Some("EUROPE"),
            3 => Some("JAPON"),
            4 => Some("AUTRES"),
            _ => None,
        };
        let fav_only = self.filter == 5;
        let favs = &self.prefs.favorites;
        let mut filtered: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if let Some(r) = region {
                    if e.region != r {
                        return false;
                    }
                }
                if fav_only && !favs.contains(&e.path.to_string_lossy().into_owned()) {
                    return false;
                }
                if !self.search.is_empty() && !e.search_key.contains(&self.search) {
                    return false;
                }
                true
            })
            .map(|(i, _)| i)
            .collect();
        if self.sort_by_size {
            filtered.sort_by_key(|&i| std::cmp::Reverse(self.entries[i].size));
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

    fn region_counts(&self) -> [usize; 4] {
        let mut counts = [0usize; 4];
        for e in &self.entries {
            match e.region {
                "USA" => counts[0] += 1,
                "EUROPE" => counts[1] += 1,
                "JAPON" => counts[2] += 1,
                _ => counts[3] += 1,
            }
        }
        counts
    }
}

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

    #[allow(clippy::too_many_arguments)]
    fn ui_fill(&self, s: i32, x: i32, y: i32, w: i32, h: i32, rgb: (u8, u8, u8), a: u8) {
        self.fill_rects_rgba(
            &[super::FRect {
                x: (x * s) as f32,
                y: (y * s) as f32,
                w: (w * s) as f32,
                h: (h * s) as f32,
            }],
            rgb.0,
            rgb.1,
            rgb.2,
            a,
            a < 255,
        );
    }

    fn ui_text(&self, s: i32, _style: i32, text: &str, x: i32, y: i32, rgb: (u8, u8, u8)) {
        self.draw_text(&ascii_display(text), x * s, y * s, s, rgb);
    }

    fn ui_text_small(&self, s: i32, style: i32, text: &str, x: i32, y: i32, rgb: (u8, u8, u8)) {
        let scale = if style >= 5 { s } else { (s / 2).max(1) };
        let x_px = (x * s) as f32;
        let y_px = (y * s) as f32;
        let clean = ascii_display(text);
        let mut rects = Vec::new();
        super::push_text(&mut rects, &clean, 0, 0, scale);
        if rects.is_empty() {
            return;
        }
        let mut shifted = Vec::with_capacity(rects.len());
        for r in rects {
            shifted.push(super::FRect {
                x: x_px + r.x,
                y: y_px + r.y,
                w: r.w,
                h: r.h,
            });
        }
        self.fill_rects_rgba(&shifted, rgb.0, rgb.1, rgb.2, 255, false);
    }

    fn ui_window_pixels(&self) -> (i32, i32) {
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
        let entry = &state.entries[idx];
        let mut detail = DetailInfo {
            title: entry.name_ascii.clone(),
            mapping: "-".to_string(),
            region: match entry.region {
                "USA" => "USA (NTSC)".to_string(),
                "EUROPE" => "EUROPE (PAL/NTSC)".to_string(),
                "JAPON" => "JAPON (NTSC)".to_string(),
                _ => "AUTRE".to_string(),
            },
            checksum: "-".to_string(),
            bso: discover_bso(&entry.path).is_some(),
            patch: discover_patch(&entry.path)
                .map(|m| {
                    format!(
                        "{} ({})",
                        m.path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("patch"),
                        m.format
                    )
                })
                .unwrap_or_else(|| "aucun".to_string()),
            error: None,
        };
        match Cartridge::from_file(&entry.path) {
            Ok(cart) => {
                if !cart.title.is_empty() {
                    detail.title = ascii_display(&cart.title);
                }
                detail.mapping = cart.mapping.to_string();
                detail.region = match cart.region {
                    sfcrecomp_core::Region::Ntsc => "NTSC".to_string(),
                    sfcrecomp_core::Region::Pal => "PAL".to_string(),
                };
                detail.checksum = if cart.checksum_valid {
                    "valide".to_string()
                } else {
                    "invalide".to_string()
                };
            }
            Err(e) => {
                detail.error = Some(e.to_string());
            }
        }
        state.detail = Some(detail);
    }

    fn draw_library(&self, state: &mut LibraryState) {
        let (ww, wh) = self.ui_window_pixels();
        let s = ((ww as f32 / 640.0).min(wh as f32 / 360.0))
            .max(1.0)
            .round() as i32;
        state.ui_scale = s;
        let lw = (ww / s).max(320);
        let lh = (wh / s).max(180);
        let bg = (14u8, 17u8, 24u8);
        let panel = (24u8, 28u8, 39u8);
        let panel2 = (31u8, 37u8, 52u8);
        let text = (232u8, 236u8, 243u8);
        let muted = (156u8, 168u8, 187u8);
        let accent = (84u8, 145u8, 255u8);
        let gold = (255u8, 220u8, 90u8);
        unsafe {
            let _ = (self.sdl.set_render_draw_blend_mode)(self.renderer, super::SDL_BLENDMODE_NONE);
            let _ = (self.sdl.set_draw_color)(self.renderer, bg.0, bg.1, bg.2, 255);
            let _ = (self.sdl.render_clear)(self.renderer);
        }

        // Barre supérieure.
        self.ui_fill(s, 0, 0, lw, 22, panel, 255);
        self.ui_text(s, 2, "SFCRecomp", 6, 5, gold);
        self.ui_text_small(s, 5, "BIBLIOTHEQUE", 62, 5, muted);
        let total = format!("{} ROMS", state.entries.len());
        let tw = super::text_width(&ascii_display(&total), (s / 2).max(1));
        let total_scale = (s / 2).max(1);
        self.draw_text(
            &ascii_display(&total),
            ww - tw - 6 * s,
            7 * s,
            total_scale,
            muted,
        );

        if state.view == LibView::Settings {
            self.draw_settings_page(state, s, lw, lh, panel, panel2, text, muted, accent, gold);
            self.ui_fill(s, 0, lh - 18, lw, 18, panel, 255);
            self.ui_text_small(
                s,
                1,
                "FLECHES: REGLER  ECHAP/S: RETOUR  F11: PLEIN ECRAN",
                6,
                lh - 12,
                muted,
            );
            return;
        }

        let sb_w = 124i32;
        let det_w = 190i32;
        let main_x = sb_w;
        let main_w = (lw - sb_w - det_w).max(180);
        let det_x = lw - det_w;

        // Barre latérale.
        self.ui_fill(s, 0, 22, sb_w, lh - 40, (19, 22, 32), 255);
        self.ui_text_small(s, 5, "BIBLIOTHEQUE", 6, 30, gold);
        let counts = state.region_counts();
        let filters: [(&str, usize); 6] = [
            ("TOUS", state.entries.len()),
            ("USA", counts[0]),
            ("EUROPE", counts[1]),
            ("JAPON", counts[2]),
            ("AUTRES", counts[3]),
            ("FAVORIS", state.prefs.favorites.len()),
        ];
        state.hit_sidebar.clear();
        let mut y = 42;
        for (i, (label, count)) in filters.iter().enumerate() {
            let selected = state.filter == i;
            if selected {
                self.ui_fill(s, 4, y - 2, sb_w - 8, 12, (44, 76, 130), 255);
            }
            self.ui_text_small(s, 1, label, 9, y, if selected { gold } else { text });
            let c = format!("{count}");
            let cw = super::text_width(&c, 1);
            let cscale = (s / 2).max(1);
            self.draw_text(
                &c,
                (sb_w - 8 - cw) * s,
                y * s,
                cscale,
                if selected { gold } else { muted },
            );
            state.hit_sidebar.push((4, y - 2, sb_w - 4, y + 12, i));
            y += 15;
        }
        y += 6;
        self.ui_text_small(s, 5, "OUTILS", 6, y, gold);
        y += 12;
        let settings_sel = false;
        self.ui_text_small(
            s,
            1,
            "REGLAGES (S)",
            9,
            y,
            if settings_sel { gold } else { text },
        );
        let _ = settings_sel;

        // Recherche et tri.
        let search_box = if state.search.is_empty() {
            "RECHERCHE: TAPEZ POUR FILTRER...".to_string()
        } else {
            format!("RECHERCHE: {}_", state.search.to_ascii_uppercase())
        };
        self.ui_fill(s, main_x + 4, 26, main_w - 8, 15, panel2, 255);
        self.ui_text_small(
            s,
            1,
            &search_box,
            main_x + 9,
            30,
            if state.search.is_empty() { muted } else { gold },
        );
        let sort_label = if state.sort_by_size {
            "TRI: TAILLE (T)"
        } else {
            "TRI: A-Z (T)"
        };
        // Grille.
        let grid_top = 46i32;
        let grid_h = lh - 18 - grid_top;
        let gap = 4i32;
        let cols = ((main_w - gap) / 108).max(1) as usize;
        let card_w = ((main_w - gap * (cols as i32 + 1)) / cols as i32).max(72);
        let card_h = 58i32;
        let rows = ((grid_h - gap) / (card_h + gap)).max(1) as usize;
        state.grid_cols = cols;
        state.grid_rows = rows;
        let sel_row = state.selected / cols;
        if sel_row < state.scroll_row {
            state.scroll_row = sel_row;
        } else if sel_row >= state.scroll_row + rows {
            state.scroll_row = sel_row + 1 - rows;
        }
        state.hit_cards.clear();
        let title_chars = ((card_w - 8) / 6).max(4) as usize;
        let start = state.scroll_row * cols;
        let end = (start + rows * cols).min(state.filtered.len());
        for pos in start..end {
            let grid_pos = pos - start;
            let col = grid_pos % cols;
            let row = grid_pos / cols;
            let x = main_x + gap + col as i32 * (card_w + gap);
            let cy = grid_top + gap + row as i32 * (card_h + gap);
            let entry = &state.entries[state.filtered[pos]];
            let selected = pos == state.selected;
            if selected {
                self.ui_fill(s, x - 1, cy - 1, card_w + 2, card_h + 2, accent, 255);
            }
            self.ui_fill(
                s,
                x,
                cy,
                card_w,
                card_h,
                if selected { (34, 49, 82) } else { panel },
                255,
            );
            let (l1, l2) = wrap_title(&entry.name_ascii, title_chars);
            self.ui_text(s, 2, &l1, x + 4, cy + 6, if selected { gold } else { text });
            if !l2.is_empty() {
                self.ui_text(
                    s,
                    2,
                    &l2,
                    x + 4,
                    cy + 19,
                    if selected { gold } else { text },
                );
            }
            let meta = format!("{}  {}", entry.region, format_size(entry.size));
            self.ui_text_small(s, 1, &meta, x + 4, cy + card_h - 12, muted);
            if state
                .prefs
                .favorites
                .contains(&entry.path.to_string_lossy().into_owned())
            {
                self.ui_text_small(s, 1, "*", x + card_w - 9, cy + 4, gold);
            }
            state.hit_cards.push((x, cy, x + card_w, cy + card_h, pos));
        }
        if state.filtered.is_empty() {
            self.ui_text(
                s,
                2,
                "AUCUNE ROM — AJOUTEZ UN DOSSIER: SFCRecomp library /chemin/roms",
                main_x + 10,
                grid_top + 24,
                muted,
            );
        }
        // Barre de défilement indicative.
        if state.filtered.len() > rows * cols {
            let total_rows = state.filtered.len().div_ceil(cols);
            let track_h = grid_h - 8;
            let thumb_h = ((rows as f32 / total_rows as f32) * track_h as f32).max(10.0) as i32;
            let max_scroll = total_rows.saturating_sub(rows).max(1);
            let thumb_y = grid_top
                + 4
                + ((state.scroll_row as f32 / max_scroll as f32) * (track_h - thumb_h) as f32)
                    as i32;
            self.ui_fill(
                s,
                main_x + main_w - 4,
                grid_top + 4,
                3,
                track_h,
                panel2,
                255,
            );
            self.ui_fill(s, main_x + main_w - 4, thumb_y, 3, thumb_h, accent, 255);
        }
        self.ui_text_small(s, 1, sort_label, main_x + 4, lh - 50, muted);
        if !state.status.is_empty() {
            let msg: String = ascii_display(&state.status)
                .chars()
                .take(((main_w - 16) / 3) as usize)
                .collect();
            self.ui_text_small(s, 1, &msg, main_x + 4, lh - 36, (255, 130, 120));
        }

        // Panneau détails.
        self.ui_fill(s, det_x, 22, det_w, lh - 40, (19, 22, 32), 255);
        self.ui_text_small(s, 5, "DETAILS", det_x + 8, 30, gold);
        if let Some(d) = &state.detail {
            let max_chars = ((det_w - 16) / 6).max(8) as usize;
            let (t1, t2) = wrap_title(&d.title, max_chars);
            self.ui_text(s, 2, &t1, det_x + 8, 44, text);
            if !t2.is_empty() {
                self.ui_text(s, 2, &t2, det_x + 8, 57, text);
            }
            let mut ly = 78;
            let lines = [
                format!("MAPPING: {}", d.mapping),
                format!("REGION : {}", d.region),
                format!(
                    "TAILLE : {}",
                    state
                        .current_entry()
                        .map(|e| format_size(e.size))
                        .unwrap_or_default()
                ),
                format!("CHECK  : {}", d.checksum),
                format!("B.S.O  : {}", if d.bso { "OUI" } else { "NON" }),
                format!("PATCH  : {}", d.patch),
            ];
            for line in lines {
                let short: String = line
                    .chars()
                    .take(((det_w - 16) / 3).max(8) as usize)
                    .collect();
                self.ui_text_small(s, 1, &short, det_x + 8, ly, muted);
                ly += 12;
            }
            if let Some(err) = &d.error {
                self.ui_text_small(s, 1, "ERREUR ROM", det_x + 8, ly + 4, (255, 130, 120));
                let short: String = ascii_display(err).chars().take(28).collect();
                self.ui_text_small(s, 1, &short, det_x + 8, ly + 16, (255, 130, 120));
            }
            if let Some(e) = state.current_entry() {
                let path_str = ascii_display(&e.path.to_string_lossy());
                let tail: String = path_str
                    .chars()
                    .rev()
                    .take(34)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                self.ui_text_small(s, 1, &tail, det_x + 8, lh - 42, muted);
            }
        } else {
            self.ui_text_small(s, 1, "AUCUNE SELECTION", det_x + 8, 46, muted);
        }

        // Pied de page.
        self.ui_fill(s, 0, lh - 18, lw, 18, panel, 255);
        self.ui_text_small(
            s,
            1,
            "FLECHES: CHOISIR  ENTREE: JOUER  TAB: FILTRE  F: FAVORI  T: TRI  S: REGLAGES  ECHAP: QUITTER",
            6,
            lh - 12,
            muted,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_settings_page(
        &self,
        state: &mut LibraryState,
        s: i32,
        lw: i32,
        lh: i32,
        panel: (u8, u8, u8),
        panel2: (u8, u8, u8),
        text: (u8, u8, u8),
        muted: (u8, u8, u8),
        accent: (u8, u8, u8),
        gold: (u8, u8, u8),
    ) {
        let (iw, ih) = super::preset_dims(self.settings.internal_res);
        let (int_label, _, _) =
            super::RES_PRESETS[self.settings.internal_res.min(super::RES_PRESETS.len() - 1)];
        let (ww, wh) = super::preset_dims(self.settings.window_preset);
        let items: [(&str, String); 6] = [
            ("RESOLUTION INTERNE", format!("{} {}X{}", int_label, iw, ih)),
            ("FILTRE", self.settings.filter.label().to_string()),
            ("ASPECT", self.settings.aspect.label().to_string()),
            ("TAILLE FENETRE", format!("{}X{}", ww, wh)),
            (
                "PLEIN ECRAN",
                if self.settings.fullscreen {
                    "OUI"
                } else {
                    "NON"
                }
                .to_string(),
            ),
            (
                "AFFICHER IPS",
                if self.settings.show_ips { "OUI" } else { "NON" }.to_string(),
            ),
        ];
        let pw = 360i32.min(lw - 20);
        let ph = 220i32.min(lh - 20);
        let px = (lw - pw) / 2;
        let py = (lh - ph) / 2;
        self.ui_fill(s, px - 1, py - 1, pw + 2, ph + 2, accent, 180);
        self.ui_fill(s, px, py, pw, ph, panel, 245);
        self.ui_text(s, 2, "REGLAGES", px + 12, py + 10, gold);
        let mut y = py + 34;
        for (i, (label, val)) in items.iter().enumerate() {
            let selected = i == state.settings_selected;
            if selected {
                self.ui_fill(s, px + 6, y - 3, pw - 12, 15, (44, 76, 130), 220);
            }
            self.ui_text_small(s, 1, label, px + 12, y, if selected { gold } else { text });
            let scale_meta = (s / 2).max(1);
            let vw_px = super::text_width(&ascii_display(val), scale_meta);
            self.draw_text(
                &ascii_display(val),
                (px + pw) * s - vw_px - 12 * s,
                y * s,
                scale_meta,
                if selected { gold } else { accent },
            );
            y += 24;
        }
        self.ui_text_small(
            s,
            1,
            "FLECHES HAUT/BAS: CHOISIR  GAUCHE/DROITE: REGLER",
            px + 12,
            py + ph - 24,
            muted,
        );
        let _ = panel2;
    }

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
                                if state.search.len() >= 40 {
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
                                    let c = fold_ascii(ch).to_ascii_lowercase();
                                    state.search.push(c);
                                }
                            }
                            if !text.is_empty() {
                                state.rebuild();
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
            SC_F,
            SC_S,
            SC_T,
            SC_PAGEUP,
            SC_PAGEDOWN,
            SC_HOME,
            SC_END,
            SC_F11,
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
        const B_F: u32 = 1 << 8;
        const B_S: u32 = 1 << 9;
        const B_T: u32 = 1 << 10;
        const B_PAGEUP: u32 = 1 << 11;
        const B_PAGEDOWN: u32 = 1 << 12;
        const B_HOME: u32 = 1 << 13;
        const B_END: u32 = 1 << 14;
        const B_F11: u32 = 1 << 15;

        let pads = self.poll_gamepads();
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

        if state.view == LibView::Settings {
            if down {
                state.settings_selected = (state.settings_selected + 1) % 6;
            }
            if up {
                state.settings_selected = (state.settings_selected + 5) % 6;
            }
            if left || right {
                self.menu_selected = state.settings_selected;
                self.adjust_setting(if right { 1 } else { -1 });
            }
            if back || edges & B_S != 0 {
                state.view = LibView::Library;
                self.settings.save();
            }
            return None;
        }

        if back {
            if !state.search.is_empty() {
                state.search.clear();
                state.rebuild();
            } else {
                self.quit = true;
            }
            return None;
        }
        if edges & B_BACKSPACE != 0 && !state.search.is_empty() {
            state.search.pop();
            state.rebuild();
            return None;
        }
        if edges & B_TAB != 0 {
            state.filter = (state.filter + 1) % 6;
            state.rebuild();
            return None;
        }
        if edges & B_S != 0 {
            state.view = LibView::Settings;
            state.settings_selected = 0;
            return None;
        }
        if edges & B_T != 0 {
            state.sort_by_size = !state.sort_by_size;
            state.rebuild();
            return None;
        }
        if edges & B_F != 0 {
            if let Some(e) = state.current_entry() {
                let key = e.path.to_string_lossy().into_owned();
                if !state.prefs.favorites.remove(&key) {
                    state.prefs.favorites.insert(key);
                }
                state.prefs.save();
                if state.filter == 5 {
                    state.rebuild();
                }
            }
            return None;
        }
        // Clic souris dans la grille ou la barre latérale.
        if let Some((mx, my)) = state.pending_click.take() {
            let s = state.ui_scale.max(1) as f32;
            let vx = (mx / s) as i32;
            let vy = (my / s) as i32;
            let mut click_launch = false;
            let sidebar = state.hit_sidebar.clone();
            for &(x0, y0, x1, y1, idx) in &sidebar {
                if vx >= x0 && vx < x1 && vy >= y0 && vy < y1 {
                    state.filter = idx;
                    state.rebuild();
                    break;
                }
            }
            let cards = state.hit_cards.clone();
            for &(x0, y0, x1, y1, pos) in &cards {
                if vx >= x0 && vx < x1 && vy >= y0 && vy < y1 {
                    let now = Instant::now();
                    if let Some((t, prev)) = state.last_click {
                        if prev == pos && now.duration_since(t) < Duration::from_millis(450) {
                            click_launch = true;
                        }
                    }
                    state.last_click = Some((now, pos));
                    state.selected = pos;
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
            state.selected = sel;
            if confirm {
                return state.current_entry().map(|e| e.path.clone());
            }
        }
        None
    }

    fn library_sram_path(rom: &Path) -> PathBuf {
        rom.with_extension("srm")
    }

    fn launch_library_game(&mut self, rom: &Path) -> Result<(), String> {
        let data = fs::read(rom).map_err(|e| format!("{}: {e}", rom.display()))?;
        let cart = if let Some(patch) = discover_patch(rom) {
            let patch_data = fs::read(&patch.path)
                .map_err(|e| format!("lecture patch {}: {e}", patch.path.display()))?;
            let patched = apply_patch(&data, &patch_data)
                .map_err(|e| format!("{} (patch {}) : {e}", rom.display(), patch.path.display()))?;
            Cartridge::from_bytes(patched.rom)
                .map_err(|e| format!("{} (après patch): {e}", rom.display()))?
        } else {
            Cartridge::from_bytes(data).map_err(|e| format!("{}: {e}", rom.display()))?
        };
        let mut snes = Snes::new(cart, None);
        snes.set_port_device(0, InputDevice::Standard);
        snes.set_port_device(1, InputDevice::Standard);
        if let Some(bso) = discover_bso(rom) {
            if let Ok(text) = fs::read_to_string(&bso) {
                let parsed = parse_bso(&text);
                snes.bus.ppu.set_widescreen_config(parsed.config);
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
        self.quit = false;
        self.window_close = false;
        self.menu_open = false;
        self.prev_hotkeys = 0;
        self.ui_start_text();
        let frame_limit = std::env::var("SFCRECOMP_UI_FRAMES")
            .ok()
            .and_then(|v| v.parse::<u64>().ok());
        let mut frame_no = 0u64;
        let mut next_frame = Instant::now() + Duration::from_millis(16);
        while !self.quit && !self.window_close {
            self.poll_library_events(&mut state);
            let launch = if self.quit || self.window_close {
                None
            } else {
                self.handle_library_input(&mut state)
            };
            if let Some(path) = launch {
                if let Err(e) = self.launch_library_game(&path) {
                    state.status = e;
                    eprintln!("sfcrecomp: {}", state.status);
                }
                if self.window_close {
                    break;
                }
                self.quit = false;
                // Recharge le détail au retour (le jeu a pu modifier la config).
                state.detail_for = None;
            }
            self.refresh_library_detail(&mut state);
            self.draw_library(&mut state);
            unsafe {
                let _ = (self.sdl.render_present)(self.renderer);
            }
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
        assert_eq!(ascii_display("Écran déjà vu"), "ECRAN DEJA VU");
        assert_eq!(search_key("ActRaiser (U)"), "actraiser (u)");
    }

    #[test]
    fn prefs_roundtrip() {
        let prefs = LibraryPrefs {
            dirs: vec![PathBuf::from("/tmp/roms"), PathBuf::from("/home/x/jeux")],
            favorites: BTreeSet::from(["/tmp/roms/a.sfc".to_string()]),
        };
        let text = prefs.to_text();
        let parsed = LibraryPrefs::from_text(&text);
        assert_eq!(parsed.dirs, prefs.dirs);
        assert_eq!(parsed.favorites, prefs.favorites);
    }

    #[test]
    fn scan_filters_and_wrap() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_lib_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("Chrono (U).sfc"), b"x").unwrap();
        fs::write(dir.join("sub/ActRaiser (E).smc"), b"yy").unwrap();
        fs::write(dir.join("sub/readme.txt"), b"no").unwrap();
        let entries = scan_library(std::slice::from_ref(&dir));
        assert_eq!(entries.len(), 2);
        let names: Vec<&str> = entries.iter().map(|e| e.name_ascii.as_str()).collect();
        assert_eq!(names, vec!["ACTRAISER (E)", "CHRONO (U)"]);
        assert_eq!(entries[0].region, "EUROPE");
        assert_eq!(entries[1].region, "USA");
        let mut st = LibraryState::new(LibraryPrefs::default(), entries);
        assert_eq!(st.filtered.len(), 2);
        st.search = "chrono".to_string();
        st.rebuild();
        assert_eq!(st.filtered.len(), 1);
        st.search.clear();
        st.filter = 1;
        st.rebuild();
        assert_eq!(st.filtered.len(), 1);
        let (l1, l2) = wrap_title("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789", 10);
        assert_eq!(l1.chars().count(), 10);
        assert_eq!(l2.chars().count(), 10);
        assert!(l2.ends_with('.'));
        let _ = fs::remove_dir_all(&dir);
    }
}
