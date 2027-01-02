//! PPU SNES (S-PPU1 / S-PPU2) en Rust.
//!
//! Jalon M2 : registres, VRAM 64 Ko, CGRAM, OAM, rendu pixel par pixel
//! (modes BG 0–7, sprites, fenêtres, color math, mosaic, mode 7, brightness,
//! pseudo-hi-res/hi-res partiel) et framebuffer RGB24. Le timing fin (VBlank,
//! HBlank, HDMA, IRQ H/V) est piloté par `Bus`, qui appelle `render_span` sur
//! les portions de ligne à registres constants et `prepare_line` au début de
//! chaque ligne visible. `render_pixel` est la version dot par dot de référence.

use crate::Region;
use crate::state::{StateReader, StateWriter, region_from_u8, region_to_u8};
use crate::widescreen::{
    BgWs, WidescreenConfig, WorldTileProvider, WsIgnoreWindow, WsMarkerKind, WsMode, WsObj,
};
use std::ops::Range;
use std::sync::Arc;

/// Marge horizontale (en dots basse résolution) du profil par défaut (`W` =
/// 48) : 256 + 2×48 = 352 dots, soit 16:9 étiré avec le PAR SNES (référence
/// SNESLab/bsnes-hd : 352×224, 48 colonnes ajoutées de chaque côté). La marge
/// effective d'une trame est dynamique (0..=128) : voir
/// [`WidescreenConfig::margin`].
pub const WIDESCREEN_MARGIN: usize = 48;
pub use crate::widescreen::WIDESCREEN_MAX_MARGIN;
/// Décalage d'indexation des buffers sprite étendus : un dot virtuel
/// `x ∈ [-128, 384)` est stocké à l'indice `x + SPRITE_X_OFFSET`.
const SPRITE_X_OFFSET: usize = WIDESCREEN_MAX_MARGIN;
/// Largeur des buffers sprite étendus (zone visible maximale : 512 dots).
const SPRITE_BUF_W: usize = 256 + 2 * WIDESCREEN_MAX_MARGIN;
/// Capacité maximale des framebuffers : 512×224 en basse résolution
/// (marge 128) et 1024×478 en hi-res/entrelacé avec overscan.
const FB_MAX_W: usize = 512 + WIDESCREEN_MAX_MARGIN * 4;
const FB_MAX_H: usize = 478;
const FB_MAX_BYTES: usize = FB_MAX_W * FB_MAX_H * 3;

/// Politique d'affichage des sprites pour la trame courante (M5-A3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpriteWindow {
    /// 4:3 natif (marge nulle) : décodage signé historique et zone [0, 256).
    Native,
    /// Widescreen : décodage anneau 9 bits façon bsnes-hd ; `margin` est la
    /// marge horizontale de la trame (≤ [`WIDESCREEN_MAX_MARGIN`]).
    Wide { mode: WsObj, margin: i32 },
}

/// Parcours du plan Mode 7 le long d'une ligne d'écran (coordonnées 24.8).
struct Mode7Line {
    x: i32,
    y: i32,
    x_step: i32,
    y_step: i32,
}

impl Mode7Line {
    fn position(&self, x: i32) -> (i32, i32) {
        (
            self.x.wrapping_add(self.x_step.wrapping_mul(x)),
            self.y.wrapping_add(self.y_step.wrapping_mul(x)),
        )
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct LayerPixel {
    r: u8,
    g: u8,
    b: u8,
    layer: u8,
    rank: u8,
    obj_palette: u8,
}

/// Données de prélecture d'une colonne de tuile BG (modèle Mesen
/// `TileData`). Le pipeline de fetch est décalé de ~22 pixels par rapport au
/// rendu : les changements de registre en cours de ligne peuvent donc laisser
/// des données périmées (glitchs INIDISP/early-read).
#[derive(Debug, Clone, Copy, Default)]
struct TileData {
    tilemap_data: u16,
    vscroll: u16,
    chr_data: [u16; 4],
}

#[derive(Debug, Clone, Copy, Default)]
struct SpriteInfo {
    x: i16,
    y: u8,
    index: u8,
    width: u8,
    height: u8,
    horizontal_mirror: bool,
    priority: u8,
    palette: u8,
    column_offset: i8,
    draw_x: i16,
    fetch_address: u16,
    chr_data: [u16; 2],
}

#[derive(Debug, Clone)]
pub struct Ppu {
    region: Region,

    // Mémoires internes.
    pub vram: Box<[u16; 0x8000]>,
    pub cgram: [u16; 0x100],
    pub oam: [u8; 544],

    // Registres $2100-$2133.
    pub inidisp: u8,
    pub obsel: u8,
    pub oamadd_l: u8,
    pub oamadd_h: u8,
    pub oam_internal: u16,
    pub oam_latch: u8,
    pub bgmode: u8,
    pub mosaic: u8,
    pub bgsc: [u8; 4],
    pub bg_nba: [u8; 4],
    pub bg_hofs: [u16; 4],
    pub bg_vofs: [u16; 4],
    pub scroll_ofs_latch: u8,
    pub scroll_hofs_latch: u8,
    pub vmain: u8,
    pub vmadd: u16,
    pub vram_latch: u16,
    pub vram_write_latch: u8,
    pub m7sel: u8,
    pub m7_latch: u8,
    pub m7: [i16; 4],
    pub m7b_factor: i8,
    pub mpy: i32,
    pub m7x: i16,
    pub m7y: i16,
    pub m7hofs: i16,
    pub m7vofs: i16,
    m7_h_latch: i16,
    m7_v_latch: i16,
    pub cgadd: u16,
    pub cgram_byte: bool,
    pub cgram_latch: u8,
    pub w12sel: u8,
    pub w34sel: u8,
    pub wobjsel: u8,
    pub wh: [u8; 4],
    pub wbglog: u8,
    pub wobjlog: u8,
    pub tm: u8,
    pub ts: u8,
    pub tmw: u8,
    pub tsw: u8,
    pub cgwsel: u8,
    pub cgadsub: u8,
    pub coldata: [u8; 3],
    pub setini: u8,

    // Compteurs/statuts.
    pub vblank: bool,
    pub field: bool,
    pub slhv_latch: bool,
    pub ophct: u16,
    pub opvct: u16,
    pub ophct_toggle: bool,
    pub opvct_toggle: bool,
    pub time_over: bool,
    pub range_over: bool,
    /// Dernière valeur lue sur les registres PPU1 ($2134-6, $2138-A, $213E).
    /// Visible sur les lectures miroirs (masque `addr & $210F`) et dans
    /// STAT77 bit 4, indépendamment de l'open bus CPU externe.
    pub ppu1_open_bus: u8,
    /// Dernière valeur lue sur les registres PPU2 ($213B-D, $213F).
    /// Fournit le bit 7 de RDCGRAM haut et les bits inutilisés des compteurs
    /// H/V et de STAT78 bit 5.
    pub ppu2_open_bus: u8,

    // Pipeline de prélecture BG (modèle Mesen).
    layer_data: [[TileData; 33]; 4],
    h_offset: u16,
    v_offset: u16,
    fetch_bg_start: u16,
    fetch_bg_end: u16,
    pub cur_scanline: u16,
    pub cur_h_clock: u16,
    internal_cgram_address: u16,

    // Pipeline d'évaluation/fetch des sprites (modèle Mesen).
    current_sprite: SpriteInfo,
    oam_evaluation_index: u8,
    oam_time_index: u8,
    fetch_sprite_start: u16,
    fetch_sprite_end: u16,
    sprite_eval_start: u16,
    sprite_eval_end: u16,
    sprite_fetching_done: bool,
    sprite_indexes: [u8; 32],
    sprite_count: u8,
    sprite_tile_count: u8,
    /// Buffers sprite étendus à la zone visible widescreen maximale :
    /// indexés par `x + SPRITE_X_OFFSET` pour `x ∈ [-128, 384)`.
    sprite_priority_copy: [u8; SPRITE_BUF_W],
    sprite_colors_copy: [u8; SPRITE_BUF_W],
    sprite_palette_copy: [u8; SPRITE_BUF_W],
    sprite_priority: [u8; SPRITE_BUF_W],
    sprite_colors: [u8; SPRITE_BUF_W],
    sprite_palette: [u8; SPRITE_BUF_W],

    // Framebuffer RGB24.
    fb: Vec<u8>,
    pub width: usize,
    pub height: usize,
    pub visible_lines: usize,
    pub row_offset: usize,
    pub hires: bool,
    pub high_res_output: bool,
    pub screen_interlace: bool,
    interlaced_frame: bool,
    hires_mosaic_color: [u16; 4],
    hires_mosaic_priority: [u8; 4],
    hires_prev_main: [u8; 3],
    hires_prev_allow: bool,
    hires_prev_sub_present: bool,
    fb_backup: Vec<u8>,
    overscan_frame: bool,
    sprite_row: Vec<u16>,
    line_prepared: bool,
    line_drawn: usize,
    mosaic_counter: u8,
    line_v: u16,
    /// État par ligne du `cropAuto` bsnes-hd : suite de pixels noirs amorcée
    /// dans la zone de crop gauche, par couche BG et par demi-pixel hi-res
    /// (0 = sous-écran/gauche, 1 = écran principal/droite). Remis à zéro à
    /// chaque ligne visible.
    crop_auto_black: [[bool; 2]; 4],
    /// Extension 16:9 demandée (appliquée à la trame suivante).
    widescreen_requested: bool,
    /// Configuration widescreen chargée (fichier `.bso`/CLI) : le mode `w`
    /// est appliqué à la trame suivante ; les autres clés sont consommées par
    /// les jalons M5-A2+ (elles sont stockées ici dès M5-A1).
    widescreen_config: WidescreenConfig,
    /// Marge horizontale de la trame courante (0 en mode natif).
    frame_margin: usize,
    /// Trame considérée comme « scène Mode 7 » pour la clé BSO `w=2` :
    /// vraie si le mode BG courant est 7 ou si la trame précédente a vu au
    /// moins une ligne Mode 7 (jeux qui changent de mode BG par HDMA pendant
    /// la trame, ex. F-Zero : bande HUD/ciel non-Mode 7 + piste Mode 7).
    /// Non sérialisé : reconstruit par `begin_frame`/`prepare_line`.
    frame_mode7: bool,
    /// Indique qu'une ligne Mode 7 a été vue dans la trame en cours (sert à
    /// amorcer `frame_mode7` de la trame suivante).
    frame_saw_mode7: bool,
    /// Fournisseur optionnel de tuiles monde pour les marges wide (C5,
    /// option B). Transitoire : non sérialisé dans les save states ; le
    /// runtime recompilé le réinstalle si nécessaire. `None` = comportement
    /// historique (anneau VRAM/backdrop).
    world_tile_provider: Option<Arc<dyn WorldTileProvider>>,
}

impl Ppu {
    /// Sérialise l'état complet du PPU pour un save state (M5-D) : mémoires
    /// (VRAM, CGRAM, OAM), registres, latches, pipelines BG/sprites, sprites,
    /// framebuffers (double tampon), état de ligne et configuration
    /// widescreen. Tous les champs sont inclus pour restaurer exactement les
    /// frames suivantes.
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.u8(region_to_u8(self.region));
        // VRAM 64 Ko (u16 LE), CGRAM, OAM.
        w.u16_slice(&self.vram[..]);
        w.u16_slice(&self.cgram);
        w.bytes(&self.oam);

        // Registres $2100-$2133.
        w.u8(self.inidisp);
        w.u8(self.obsel);
        w.u8(self.oamadd_l);
        w.u8(self.oamadd_h);
        w.u16(self.oam_internal);
        w.u8(self.oam_latch);
        w.u8(self.bgmode);
        w.u8(self.mosaic);
        w.bytes(&self.bgsc);
        w.bytes(&self.bg_nba);
        w.u16_slice(&self.bg_hofs);
        w.u16_slice(&self.bg_vofs);
        w.u8(self.scroll_ofs_latch);
        w.u8(self.scroll_hofs_latch);
        w.u8(self.vmain);
        w.u16(self.vmadd);
        w.u16(self.vram_latch);
        w.u8(self.vram_write_latch);
        w.u8(self.m7sel);
        w.u8(self.m7_latch);
        for &v in &self.m7 {
            w.i16(v);
        }
        w.i8(self.m7b_factor);
        w.i32(self.mpy);
        w.i16(self.m7x);
        w.i16(self.m7y);
        w.i16(self.m7hofs);
        w.i16(self.m7vofs);
        w.i16(self.m7_h_latch);
        w.i16(self.m7_v_latch);
        w.u16(self.cgadd);
        w.bool(self.cgram_byte);
        w.u8(self.cgram_latch);
        w.u8(self.w12sel);
        w.u8(self.w34sel);
        w.u8(self.wobjsel);
        w.bytes(&self.wh);
        w.u8(self.wbglog);
        w.u8(self.wobjlog);
        w.u8(self.tm);
        w.u8(self.ts);
        w.u8(self.tmw);
        w.u8(self.tsw);
        w.u8(self.cgwsel);
        w.u8(self.cgadsub);
        w.bytes(&self.coldata);
        w.u8(self.setini);

        // Compteurs/statuts.
        w.bool(self.vblank);
        w.bool(self.field);
        w.bool(self.slhv_latch);
        w.u16(self.ophct);
        w.u16(self.opvct);
        w.bool(self.ophct_toggle);
        w.bool(self.opvct_toggle);
        w.bool(self.time_over);
        w.bool(self.range_over);
        w.u8(self.ppu1_open_bus);
        w.u8(self.ppu2_open_bus);

        // Pipeline de prélecture BG.
        for layer in &self.layer_data {
            for td in layer {
                w.u16(td.tilemap_data);
                w.u16(td.vscroll);
                w.u16_slice(&td.chr_data);
            }
        }
        w.u16(self.h_offset);
        w.u16(self.v_offset);
        w.u16(self.fetch_bg_start);
        w.u16(self.fetch_bg_end);
        w.u16(self.cur_scanline);
        w.u16(self.cur_h_clock);
        w.u16(self.internal_cgram_address);

        // Pipeline sprites.
        let sp = &self.current_sprite;
        w.i16(sp.x);
        w.u8(sp.y);
        w.u8(sp.index);
        w.u8(sp.width);
        w.u8(sp.height);
        w.bool(sp.horizontal_mirror);
        w.u8(sp.priority);
        w.u8(sp.palette);
        w.i8(sp.column_offset);
        w.i16(sp.draw_x);
        w.u16(sp.fetch_address);
        w.u16_slice(&sp.chr_data);
        w.u8(self.oam_evaluation_index);
        w.u8(self.oam_time_index);
        w.u16(self.fetch_sprite_start);
        w.u16(self.fetch_sprite_end);
        w.u16(self.sprite_eval_start);
        w.u16(self.sprite_eval_end);
        w.bool(self.sprite_fetching_done);
        w.bytes(&self.sprite_indexes);
        w.u8(self.sprite_count);
        w.u8(self.sprite_tile_count);
        w.bytes(&self.sprite_priority_copy);
        w.bytes(&self.sprite_colors_copy);
        w.bytes(&self.sprite_palette_copy);
        w.bytes(&self.sprite_priority);
        w.bytes(&self.sprite_colors);
        w.bytes(&self.sprite_palette);

        // Framebuffer et état de rendu.
        w.bytes(&self.fb);
        w.u32(self.width as u32);
        w.u32(self.height as u32);
        w.u32(self.visible_lines as u32);
        w.u32(self.row_offset as u32);
        w.bool(self.hires);
        w.bool(self.high_res_output);
        w.bool(self.screen_interlace);
        w.bool(self.interlaced_frame);
        w.u16_slice(&self.hires_mosaic_color);
        w.bytes(&self.hires_mosaic_priority);
        w.bytes(&self.hires_prev_main);
        w.bool(self.hires_prev_allow);
        w.bool(self.hires_prev_sub_present);
        w.bytes(&self.fb_backup);
        w.bool(self.overscan_frame);
        w.u16_slice(&self.sprite_row);
        w.bool(self.line_prepared);
        w.u32(self.line_drawn as u32);
        w.u8(self.mosaic_counter);
        w.u16(self.line_v);
        for layer in &self.crop_auto_black {
            for &v in layer {
                w.bool(v);
            }
        }
        w.bool(self.widescreen_requested);
        self.widescreen_config.write_state(w);
        w.u32(self.frame_margin as u32);
    }

    /// Relit un état PPU complet depuis un save state (validations de bornes
    /// et de longueurs avant retour ; construit un nouveau PPU).
    pub(crate) fn read_state(r: &mut StateReader, expect_region: Region) -> Result<Ppu, String> {
        let region = region_from_u8(r.u8()?)?;
        if region != expect_region {
            return Err(format!(
                "état incompatible : région PPU {region:?} != {expect_region:?}"
            ));
        }
        let mut ppu = Ppu::new(region);
        r.fill_u16(&mut ppu.vram[..])?;
        r.fill_u16(&mut ppu.cgram)?;
        r.fill_u8(&mut ppu.oam)?;

        ppu.inidisp = r.u8()?;
        ppu.obsel = r.u8()?;
        ppu.oamadd_l = r.u8()?;
        ppu.oamadd_h = r.u8()?;
        ppu.oam_internal = r.u16()?;
        ppu.oam_latch = r.u8()?;
        ppu.bgmode = r.u8()?;
        ppu.mosaic = r.u8()?;
        r.fill_u8(&mut ppu.bgsc)?;
        r.fill_u8(&mut ppu.bg_nba)?;
        r.fill_u16(&mut ppu.bg_hofs)?;
        r.fill_u16(&mut ppu.bg_vofs)?;
        ppu.scroll_ofs_latch = r.u8()?;
        ppu.scroll_hofs_latch = r.u8()?;
        ppu.vmain = r.u8()?;
        ppu.vmadd = r.u16()?;
        ppu.vram_latch = r.u16()?;
        ppu.vram_write_latch = r.u8()?;
        ppu.m7sel = r.u8()?;
        ppu.m7_latch = r.u8()?;
        for slot in &mut ppu.m7 {
            *slot = r.i16()?;
        }
        ppu.m7b_factor = r.i8()?;
        ppu.mpy = r.i32()?;
        ppu.m7x = r.i16()?;
        ppu.m7y = r.i16()?;
        ppu.m7hofs = r.i16()?;
        ppu.m7vofs = r.i16()?;
        ppu.m7_h_latch = r.i16()?;
        ppu.m7_v_latch = r.i16()?;
        ppu.cgadd = r.u16()?;
        ppu.cgram_byte = r.bool()?;
        ppu.cgram_latch = r.u8()?;
        ppu.w12sel = r.u8()?;
        ppu.w34sel = r.u8()?;
        ppu.wobjsel = r.u8()?;
        r.fill_u8(&mut ppu.wh)?;
        ppu.wbglog = r.u8()?;
        ppu.wobjlog = r.u8()?;
        ppu.tm = r.u8()?;
        ppu.ts = r.u8()?;
        ppu.tmw = r.u8()?;
        ppu.tsw = r.u8()?;
        ppu.cgwsel = r.u8()?;
        ppu.cgadsub = r.u8()?;
        r.fill_u8(&mut ppu.coldata)?;
        ppu.setini = r.u8()?;

        ppu.vblank = r.bool()?;
        ppu.field = r.bool()?;
        ppu.slhv_latch = r.bool()?;
        ppu.ophct = r.u16()?;
        ppu.opvct = r.u16()?;
        ppu.ophct_toggle = r.bool()?;
        ppu.opvct_toggle = r.bool()?;
        ppu.time_over = r.bool()?;
        ppu.range_over = r.bool()?;
        ppu.ppu1_open_bus = r.u8()?;
        ppu.ppu2_open_bus = r.u8()?;

        for layer in &mut ppu.layer_data {
            for td in layer {
                td.tilemap_data = r.u16()?;
                td.vscroll = r.u16()?;
                r.fill_u16(&mut td.chr_data)?;
            }
        }
        ppu.h_offset = r.u16()?;
        ppu.v_offset = r.u16()?;
        ppu.fetch_bg_start = r.u16()?;
        ppu.fetch_bg_end = r.u16()?;
        ppu.cur_scanline = r.u16()?;
        ppu.cur_h_clock = r.u16()?;
        ppu.internal_cgram_address = r.u16()?;

        let sp = &mut ppu.current_sprite;
        sp.x = r.i16()?;
        sp.y = r.u8()?;
        sp.index = r.u8()?;
        sp.width = r.u8()?;
        sp.height = r.u8()?;
        sp.horizontal_mirror = r.bool()?;
        sp.priority = r.u8()?;
        sp.palette = r.u8()?;
        sp.column_offset = r.i8()?;
        sp.draw_x = r.i16()?;
        sp.fetch_address = r.u16()?;
        r.fill_u16(&mut sp.chr_data)?;
        ppu.oam_evaluation_index = r.u8()?;
        ppu.oam_time_index = r.u8()?;
        ppu.fetch_sprite_start = r.u16()?;
        ppu.fetch_sprite_end = r.u16()?;
        ppu.sprite_eval_start = r.u16()?;
        ppu.sprite_eval_end = r.u16()?;
        ppu.sprite_fetching_done = r.bool()?;
        r.fill_u8(&mut ppu.sprite_indexes)?;
        ppu.sprite_count = r.u8()?;
        ppu.sprite_tile_count = r.u8()?;
        r.fill_u8(&mut ppu.sprite_priority_copy)?;
        r.fill_u8(&mut ppu.sprite_colors_copy)?;
        r.fill_u8(&mut ppu.sprite_palette_copy)?;
        r.fill_u8(&mut ppu.sprite_priority)?;
        r.fill_u8(&mut ppu.sprite_colors)?;
        r.fill_u8(&mut ppu.sprite_palette)?;

        let fb = r.bytes(FB_MAX_BYTES)?;
        ppu.fb = fb.to_vec();
        ppu.width = r.u32()? as usize;
        ppu.height = r.u32()? as usize;
        ppu.visible_lines = r.u32()? as usize;
        ppu.row_offset = r.u32()? as usize;
        if ppu.width == 0
            || ppu.width > FB_MAX_W
            || ppu.height == 0
            || ppu.height > FB_MAX_H
            || ppu.visible_lines > 239
            || ppu.row_offset > 32
        {
            return Err(format!(
                "état invalide : dimensions PPU {}×{} (visible {}, offset {})",
                ppu.width, ppu.height, ppu.visible_lines, ppu.row_offset
            ));
        }
        ppu.hires = r.bool()?;
        ppu.high_res_output = r.bool()?;
        ppu.screen_interlace = r.bool()?;
        ppu.interlaced_frame = r.bool()?;
        r.fill_u16(&mut ppu.hires_mosaic_color)?;
        r.fill_u8(&mut ppu.hires_mosaic_priority)?;
        r.fill_u8(&mut ppu.hires_prev_main)?;
        ppu.hires_prev_allow = r.bool()?;
        ppu.hires_prev_sub_present = r.bool()?;
        let fb_backup = r.bytes(FB_MAX_BYTES)?;
        ppu.fb_backup = fb_backup.to_vec();
        ppu.overscan_frame = r.bool()?;
        r.fill_u16(&mut ppu.sprite_row)?;
        ppu.line_prepared = r.bool()?;
        ppu.line_drawn = r.u32()? as usize;
        ppu.mosaic_counter = r.u8()?;
        ppu.line_v = r.u16()?;
        for layer in &mut ppu.crop_auto_black {
            r.fill_bool(layer)?;
        }
        ppu.widescreen_requested = r.bool()?;
        ppu.widescreen_config = WidescreenConfig::read_state(r)?;
        ppu.frame_margin = r.u32()? as usize;
        if ppu.frame_margin > WIDESCREEN_MAX_MARGIN {
            return Err(format!(
                "état invalide : marge widescreen {} > {WIDESCREEN_MAX_MARGIN}",
                ppu.frame_margin
            ));
        }
        if ppu.line_drawn > FB_MAX_W {
            return Err(format!("état invalide : line_drawn {}", ppu.line_drawn));
        }
        ppu.frame_mode7 = (ppu.bgmode & 7) == 7;
        ppu.frame_saw_mode7 = ppu.frame_mode7;
        Ok(ppu)
    }

    pub fn new(region: Region) -> Self {
        let height = match region {
            Region::Ntsc => 224,
            Region::Pal => 239,
        };
        Self {
            region,
            vram: Box::new([0u16; 0x8000]),
            cgram: [0u16; 0x100],
            oam: [0u8; 544],
            inidisp: 0x80,
            obsel: 0,
            oamadd_l: 0,
            oamadd_h: 0,
            oam_internal: 0,
            oam_latch: 0,
            bgmode: 0,
            mosaic: 0,
            bgsc: [0; 4],
            bg_nba: [0; 4],
            bg_hofs: [0; 4],
            bg_vofs: [0; 4],
            scroll_ofs_latch: 0,
            scroll_hofs_latch: 0,
            vmain: 0,
            vmadd: 0,
            vram_latch: 0,
            vram_write_latch: 0,
            m7sel: 0,
            m7_latch: 0,
            m7: [0; 4],
            m7b_factor: 0,
            mpy: 0,
            m7x: 0,
            m7y: 0,
            m7hofs: 0,
            m7vofs: 0,
            m7_h_latch: 0,
            m7_v_latch: 0,
            cgadd: 0,
            cgram_byte: false,
            cgram_latch: 0,
            w12sel: 0,
            w34sel: 0,
            wobjsel: 0,
            wh: [0; 4],
            wbglog: 0,
            wobjlog: 0,
            tm: 0,
            ts: 0,
            tmw: 0,
            tsw: 0,
            cgwsel: 0,
            cgadsub: 0,
            coldata: [0; 3],
            setini: 0,
            vblank: false,
            field: false,
            slhv_latch: false,
            ophct: 0,
            opvct: 0,
            ophct_toggle: false,
            opvct_toggle: false,
            time_over: false,
            range_over: false,
            ppu1_open_bus: 0,
            ppu2_open_bus: 0,
            layer_data: [[TileData::default(); 33]; 4],
            h_offset: 0,
            v_offset: 0,
            fetch_bg_start: 0,
            fetch_bg_end: 0,
            cur_scanline: 0,
            cur_h_clock: 0,
            internal_cgram_address: 0,
            current_sprite: SpriteInfo::default(),
            oam_evaluation_index: 0,
            oam_time_index: 0,
            fetch_sprite_start: 0,
            fetch_sprite_end: 0,
            sprite_eval_start: 0,
            sprite_eval_end: 0,
            sprite_fetching_done: false,
            sprite_indexes: [0xFF; 32],
            sprite_count: 0,
            sprite_tile_count: 0,
            sprite_priority_copy: [0xFF; SPRITE_BUF_W],
            sprite_colors_copy: [0; SPRITE_BUF_W],
            sprite_palette_copy: [0; SPRITE_BUF_W],
            sprite_priority: [0xFF; SPRITE_BUF_W],
            sprite_colors: [0; SPRITE_BUF_W],
            sprite_palette: [0; SPRITE_BUF_W],
            fb: vec![0u8; FB_MAX_BYTES],
            fb_backup: vec![0u8; FB_MAX_BYTES],
            width: 256,
            height: 239,
            visible_lines: height,
            row_offset: 7,
            hires: false,
            high_res_output: false,
            screen_interlace: false,
            interlaced_frame: false,
            hires_mosaic_color: [0; 4],
            hires_mosaic_priority: [0; 4],
            hires_prev_main: [0; 3],
            hires_prev_allow: false,
            hires_prev_sub_present: false,
            overscan_frame: false,
            sprite_row: vec![0u16; 512],
            line_prepared: false,
            line_drawn: 0,
            mosaic_counter: 0,
            line_v: 0,
            crop_auto_black: [[false; 2]; 4],
            widescreen_requested: false,
            widescreen_config: WidescreenConfig::default(),
            frame_margin: 0,
            frame_mode7: false,
            frame_saw_mode7: false,
            world_tile_provider: None,
        }
    }

    /// Installe (ou retire avec `None`) le fournisseur optionnel de tuiles
    /// monde utilisé dans les marges widescreen (C5 option B). Sans effet en
    /// 4:3 (`frame_margin == 0` : aucun appel au fournisseur).
    pub fn set_world_tile_provider(&mut self, provider: Option<Arc<dyn WorldTileProvider>>) {
        self.world_tile_provider = provider;
    }

    /// Vrai si un fournisseur de tuiles monde est actuellement installé.
    pub fn has_world_tile_provider(&self) -> bool {
        self.world_tile_provider.is_some()
    }

    /// Active ou désactive l'extension horizontale 16:9 (BG élargis sur les
    /// côtés). Sans effet sur le timing CPU/PPU ; appliquée à `begin_frame`.
    /// L'activation effective dépend aussi du mode `w` de la
    /// [`WidescreenConfig`] courante : `off` force le 4:3 même si `enabled`.
    pub fn set_widescreen(&mut self, enabled: bool) {
        self.widescreen_requested = enabled;
    }

    /// Applique une configuration widescreen (fichier `.bso` ou CLI). Le
    /// changement est pris en compte à la trame suivante.
    pub fn set_widescreen_config(&mut self, config: WidescreenConfig) {
        self.widescreen_config = config;
    }

    /// Configuration widescreen courante (défaut : Mode 7, 352×224).
    pub fn widescreen_config(&self) -> &WidescreenConfig {
        &self.widescreen_config
    }

    pub fn widescreen(&self) -> bool {
        self.frame_margin != 0
    }

    pub fn frame_margin(&self) -> usize {
        self.frame_margin
    }

    pub fn reset(&mut self) {
        self.vram.fill(0);
        self.cgram.fill(0);
        self.oam.fill(0);
        self.inidisp = 0x80;
        self.obsel = 0;
        self.oamadd_l = 0;
        self.oamadd_h = 0;
        self.oam_internal = 0;
        self.oam_latch = 0;
        self.bgmode = 0;
        self.mosaic = 0;
        self.mosaic_counter = 0;
        self.line_v = 0;
        self.bgsc = [0; 4];
        self.bg_nba = [0; 4];
        self.bg_hofs = [0; 4];
        self.bg_vofs = [0; 4];
        self.scroll_ofs_latch = 0;
        self.scroll_hofs_latch = 0;
        self.vmain = 0;
        self.vmadd = 0;
        self.vram_latch = 0;
        self.vram_write_latch = 0;
        self.m7sel = 0;
        self.m7_latch = 0;
        self.m7 = [0; 4];
        self.m7b_factor = 0;
        self.mpy = 0;
        self.m7x = 0;
        self.m7y = 0;
        self.m7hofs = 0;
        self.m7vofs = 0;
        self.m7_h_latch = 0;
        self.m7_v_latch = 0;
        self.cgadd = 0;
        self.cgram_byte = false;
        self.cgram_latch = 0;
        self.w12sel = 0;
        self.w34sel = 0;
        self.wobjsel = 0;
        self.wh = [0; 4];
        self.wbglog = 0;
        self.wobjlog = 0;
        self.tm = 0;
        self.ts = 0;
        self.tmw = 0;
        self.tsw = 0;
        self.cgwsel = 0;
        self.cgadsub = 0;
        self.coldata = [0; 3];
        self.setini = 0;
        self.vblank = false;
        self.field = false;
        self.slhv_latch = false;
        self.ophct_toggle = false;
        self.opvct_toggle = false;
        self.time_over = false;
        self.range_over = false;
        self.ppu1_open_bus = 0;
        self.ppu2_open_bus = 0;
        self.layer_data = [[TileData::default(); 33]; 4];
        self.h_offset = 0;
        self.v_offset = 0;
        self.fetch_bg_start = 0;
        self.fetch_bg_end = 0;
        self.cur_scanline = 0;
        self.cur_h_clock = 0;
        self.internal_cgram_address = 0;
        self.current_sprite = SpriteInfo::default();
        self.oam_evaluation_index = 0;
        self.oam_time_index = 0;
        self.fetch_sprite_start = 0;
        self.fetch_sprite_end = 0;
        self.sprite_eval_start = 0;
        self.sprite_eval_end = 0;
        self.sprite_fetching_done = false;
        self.sprite_indexes = [0xFF; 32];
        self.sprite_count = 0;
        self.sprite_tile_count = 0;
        self.sprite_priority_copy = [0xFF; SPRITE_BUF_W];
        self.sprite_colors_copy = [0; SPRITE_BUF_W];
        self.sprite_palette_copy = [0; SPRITE_BUF_W];
        self.sprite_priority = [0xFF; SPRITE_BUF_W];
        self.sprite_colors = [0; SPRITE_BUF_W];
        self.sprite_palette = [0; SPRITE_BUF_W];
        self.fb.fill(0);
        self.fb_backup.fill(0);
        self.overscan_frame = false;
        self.high_res_output = false;
        self.screen_interlace = false;
        self.interlaced_frame = false;
        self.hires_mosaic_color = [0; 4];
        self.hires_mosaic_priority = [0; 4];
        self.hires_prev_main = [0; 3];
        self.hires_prev_allow = false;
        self.hires_prev_sub_present = false;
        self.width = 256;
        self.height = 239;
        self.crop_auto_black = [[false; 2]; 4];
        self.frame_margin = 0;
        self.frame_mode7 = false;
        self.frame_saw_mode7 = false;
        self.line_prepared = false;
        self.line_drawn = 0;
        // Fournisseur transitoire : après un reset matériel, le runtime
        // recompilé le réinstalle (et réinitialise son état monde) au pas
        // suivant, comme après un chargement d'état.
        self.world_tile_provider = None;
    }

    // ------------------------------------------------------- framebuffer

    fn live_double_width(&self) -> bool {
        (self.setini & 0x08) != 0 || matches!(self.bgmode & 7, 5 | 6)
    }

    fn live_screen_interlace(&self) -> bool {
        (self.setini & 0x01) != 0
    }

    /// ConvertToHiRes de Mesen : si le mode hi-res/entrelacé est activé en
    /// cours de trame active, convertit le buffer 256×239 déjà dessiné vers
    /// la disposition 512×478 et bascule immédiatement la sortie.
    fn maybe_convert_to_hires(&mut self) {
        let live_dw = self.live_double_width();
        let live_int = self.live_screen_interlace();
        let base_w = 256 + self.frame_margin * 2;
        let base_h = if self.frame_margin > 0 {
            self.height
        } else {
            239
        };
        if self.high_res_output
            || !(live_dw || live_int)
            || self.cur_scanline == 0
            || self.vblank
            || self.width != base_w
            || self.height != base_h
        {
            return;
        }
        let old = self.fb[..base_w * base_h * 3].to_vec();
        let new_w = base_w * 2;
        let new_h = base_h * 2;
        let mut newfb = vec![0u8; FB_MAX_BYTES];
        let scanline = (self.cur_scanline as usize).saturating_sub(1) + self.row_offset;
        if scanline < base_h {
            let mut copy_row = |i: usize, prefix: usize| {
                if i >= base_h {
                    return;
                }
                let src_base = i * base_w * 3;
                let dst_even = (i * 2) * new_w * 3;
                let dst_odd = (i * 2 + 1) * new_w * 3;
                for x in 0..prefix.min(base_w) {
                    let s = src_base + x * 3;
                    let r = old[s];
                    let g = old[s + 1];
                    let b = old[s + 2];
                    let d0 = dst_even + (x * 2) * 3;
                    newfb[d0] = r;
                    newfb[d0 + 1] = g;
                    newfb[d0 + 2] = b;
                    newfb[d0 + 3] = r;
                    newfb[d0 + 4] = g;
                    newfb[d0 + 5] = b;
                    let d1 = dst_odd + (x * 2) * 3;
                    newfb[d1] = r;
                    newfb[d1 + 1] = g;
                    newfb[d1 + 2] = b;
                    newfb[d1 + 3] = r;
                    newfb[d1 + 4] = g;
                    newfb[d1 + 5] = b;
                }
            };
            for i in 0..scanline {
                copy_row(i, base_w);
            }
            if scanline < base_h && self.line_drawn > 0 {
                copy_row(scanline, self.line_drawn);
            }
        }
        self.fb = newfb;
        self.width = new_w;
        self.height = new_h;
        self.high_res_output = true;
        self.hires = live_dw;
        self.screen_interlace = live_int;
    }

    /// Prépare une frame : sortie 256×239 comme Mesen (zone active centrée
    /// avec 7 lignes noires en haut et 8 en bas si l'overscan est désactivé ;
    /// plein cadre 239 lignes si overscan activé).
    ///
    /// Reproduit le double tampon de Mesen : la trame est dessinée dans le
    /// tampon courant après échange avec le tampon précédent ; si la trame
    /// précédente était entrelacée, le contenu précédent est recopié pour
    /// conserver l'autre champ. Le nettoyage des bandes noires est différé à
    /// `send_frame` (après le hash de trame), comme `SendFrame` de Mesen.
    pub fn begin_frame(&mut self, visible_lines: usize, overscan: bool) {
        let start_mode7 = (self.bgmode & 7) == 7;
        self.frame_mode7 = start_mode7 || self.frame_saw_mode7;
        self.frame_saw_mode7 = start_mode7;
        std::mem::swap(&mut self.fb, &mut self.fb_backup);
        if self.interlaced_frame {
            self.fb[..FB_MAX_BYTES].copy_from_slice(&self.fb_backup[..FB_MAX_BYTES]);
        }
        let mode = self.bgmode & 7;
        let double_width = (self.setini & 0x08) != 0 || mode == 5 || mode == 6;
        let screen_interlace = self.setini & 0x01 != 0;
        let high_res_output = double_width || screen_interlace;
        self.hires = double_width;
        self.high_res_output = high_res_output;
        self.screen_interlace = screen_interlace;
        self.frame_margin =
            if self.widescreen_requested && self.widescreen_config.mode != WsMode::None {
                self.widescreen_config.margin()
            } else {
                0
            };
        let active_lines = visible_lines.min(239);
        if self.frame_margin > 0 {
            // Widescreen : largeur étendue (marge dynamique 0..=128 issue de
            // `W`), lignes actives recadrées (pas de bandes noires d'overscan
            // intégrées) ; même taille de pixel qu'en 4:3.
            self.width = if high_res_output {
                512 + self.frame_margin * 4
            } else {
                256 + self.frame_margin * 2
            };
            self.height = if high_res_output {
                active_lines * 2
            } else {
                active_lines
            };
            self.visible_lines = active_lines;
            self.row_offset = 0;
        } else {
            self.width = if high_res_output { 512 } else { 256 };
            self.height = if high_res_output { 478 } else { 239 };
            self.visible_lines = active_lines;
            self.row_offset = if overscan { 0 } else { 7 };
        }
        self.overscan_frame = overscan;
        self.time_over = false;
        self.range_over = false;
        self.line_prepared = false;
        self.line_drawn = 0;
        self.interlaced_frame = screen_interlace;
        self.hires_prev_main = [0; 3];
        self.hires_prev_allow = false;
        self.hires_prev_sub_present = false;
    }

    /// Fin de trame côté affichage (`SendFrame` de Mesen) : efface les bandes
    /// noires haute/basse si la trame n'est pas en overscan. Appelé après le
    /// hash de fin de trame (Mesen émet EndFrame avant SendFrame).
    pub fn send_frame(&mut self) {
        if self.overscan_frame || self.frame_margin > 0 {
            return;
        }
        let top = if self.high_res_output { 14 } else { 7 };
        let bottom = if self.high_res_output { 16 } else { 8 };
        let bytes = self.width * self.height * 3;
        if bytes > self.fb.len() {
            return;
        }
        let top_bytes = (self.width * top * 3).min(bytes);
        let bottom_bytes = (self.width * bottom * 3).min(bytes);
        self.fb[..top_bytes].fill(0);
        self.fb[bytes - bottom_bytes..bytes].fill(0);
    }

    pub fn frame_rgb(&self) -> &[u8] {
        let bytes = self.width * self.height * 3;
        &self.fb[..bytes]
    }

    /// Hash FNV-1a 64 canonique (protocole du harnais, voir docs/TESTING.md).
    pub fn frame_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut feed = |b: u8| {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        };
        for &b in b"SFCF" {
            feed(b);
        }
        for b in (self.width as u32).to_le_bytes() {
            feed(b);
        }
        for b in (self.height as u32).to_le_bytes() {
            feed(b);
        }
        for &b in self.frame_rgb() {
            feed(b);
        }
        h
    }

    // ------------------------------------------------------------ VRAM

    pub fn map_vram_addr(&self, addr: u16) -> u16 {
        let a = addr & 0x7FFF;
        match (self.vmain >> 2) & 3 {
            0 => a,
            1 => {
                // 2bpp: rrrrrrrr YYYccccc -> rrrrrrrr cccccYYY
                (a & 0xFF00) | ((a & 0x001F) << 3) | ((a & 0x00E0) >> 5)
            }
            2 => {
                // 4bpp: rrrrrrrY YYcccccP -> rrrrrrrc ccccPYYY
                (a & 0xFE00) | ((a & 0x003E) << 3) | ((a & 0x0001) << 3) | ((a >> 6) & 0x0007)
            }
            _ => {
                // 8bpp: rrrrrrYY YcccccPP -> rrrrrrcc cccPPYYY
                (a & 0xFC00) | ((a & 0x007C) << 3) | ((a & 0x0003) << 3) | ((a >> 7) & 0x0007)
            }
        }
    }

    fn vram_step(&self) -> u16 {
        match self.vmain & 3 {
            0 => 1,
            1 => 32,
            _ => 128,
        }
    }

    /// Première scanline de VBlank de la trame courante (225 ou 240 en
    /// overscan), comme `_vblankStartScanline`/`_nmiScanline` de Mesen.
    fn vblank_start_scanline(&self) -> u16 {
        if self.overscan_frame { 240 } else { 225 }
    }

    fn in_vblank_window(&self) -> bool {
        self.vblank || self.cur_scanline >= self.vblank_start_scanline()
    }

    /// Recharge le buffer de lecture VRAM depuis l'adresse courante (après
    /// `$2116/$2117` ou avant incrément sur lecture `$2139/$213A`).
    /// Hors période d'accès VRAM (rendu actif sans forced blank), le buffer
    /// est vidé à 0 comme dans MesenCE.
    fn update_vram_read_buffer(&mut self) {
        self.vram_latch = if self.vram_accessible() {
            let mapped = self.map_vram_addr(self.vmadd);
            self.vram[mapped as usize]
        } else {
            0
        };
    }

    /// Incrémente l'adresse VRAM sans toucher au buffer de prélecture
    /// (les écritures `$2118/$2119` ne déclenchent aucun prefetch).
    fn vram_inc(&mut self) {
        let step = self.vram_step();
        self.vmadd = self.vmadd.wrapping_add(step) & 0x7FFF;
    }

    fn vram_accessible(&self) -> bool {
        self.inidisp & 0x80 != 0 || self.in_vblank_window()
    }

    fn can_access_cgram(&self) -> bool {
        self.in_vblank_window()
            || self.cur_scanline == 0
            || self.inidisp & 0x80 != 0
            || self.cur_h_clock < 88
            || self.cur_h_clock >= 1096
    }

    // -------------------------------------------- pipeline de fetch BG

    fn is_double_height(&self) -> bool {
        (self.setini & 1) != 0 && matches!(self.bgmode & 7, 5 | 6)
    }

    fn real_y_for_fetch(&self, layer: usize, _for_chr: bool) -> u16 {
        let mut real_y = if self.is_double_height() {
            if self.field {
                (self.cur_scanline << 1) + 1
            } else {
                self.cur_scanline << 1
            }
        } else {
            self.cur_scanline
        };
        let mask = self.mosaic & 0x0F;
        if mask != 0 && (mask & (1 << layer)) != 0 {
            // Négatif si la taille a été réduite en cours de bloc.
            let delta = u16::from(self.mosaic_size()).wrapping_sub(self.mosaic_counter.into());
            real_y = real_y.wrapping_sub(delta);
            if self.is_double_height() {
                real_y = real_y.wrapping_sub(delta.wrapping_add(self.field.into()));
            }
        }
        real_y
    }

    fn get_tilemap_data(&mut self, layer: u8, column_index: u16, hi_res: bool) {
        let li = layer as usize;
        let mode = self.bgmode & 7;
        let tilemap_addr = ((self.bgsc[li] & 0x7C) as u16) << 8;
        let double_width = self.bgsc[li] & 1 != 0;
        let double_height = self.bgsc[li] & 2 != 0;
        let large_tiles = self.bgmode & (0x10 << li) != 0;
        let mut hscroll = self.bg_hofs[li];
        let mut vscroll = self.bg_vofs[li];
        if hi_res {
            hscroll <<= 1;
        }
        if self.h_offset != 0 || self.v_offset != 0 {
            let enable_bit = if layer == 0 { 0x2000 } else { 0x4000 };
            if mode == 4 {
                if self.h_offset & 0x8000 == 0 && self.h_offset & enable_bit != 0 {
                    hscroll = (hscroll & 0x07) | (self.h_offset & 0x3F8);
                }
                if self.h_offset & 0x8000 != 0 && self.h_offset & enable_bit != 0 {
                    vscroll = self.h_offset & 0x3FF;
                }
            } else {
                if self.h_offset & enable_bit != 0 {
                    hscroll = (hscroll & 0x07) | (self.h_offset & 0x3F8);
                }
                if self.v_offset & enable_bit != 0 {
                    vscroll = self.v_offset & 0x3FF;
                }
            }
        }
        if hi_res {
            hscroll >>= 1;
        }
        let real_y = self.real_y_for_fetch(li, false);
        let row = (real_y.wrapping_add(vscroll)) >> if large_tiles { 4 } else { 3 };
        let addr_vertical = if double_height {
            (row & 0x20) << if double_width { 6 } else { 5 }
        } else {
            0
        };
        let base_offset = tilemap_addr
            .wrapping_add(addr_vertical)
            .wrapping_add((row & 0x1F) << 5);
        let mut column = column_index.wrapping_add(hscroll >> 3);
        if !hi_res && large_tiles {
            column >>= 1;
        }
        let addr = base_offset
            .wrapping_add(column & 0x1F)
            .wrapping_add(if double_width {
                (column & 0x20) << 5
            } else {
                0
            });
        let tilemap_data = self.vram[(addr & 0x7FFF) as usize];
        let idx = column_index as usize;
        if idx < 33 {
            self.layer_data[li][idx].tilemap_data = tilemap_data;
            self.layer_data[li][idx].vscroll = vscroll;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn get_chr_data(
        &mut self,
        layer: u8,
        column: u16,
        plane: u8,
        bpp: u8,
        hi_res: bool,
        second_tile: bool,
    ) {
        let li = layer as usize;
        let idx = column as usize;
        if idx >= 33 {
            return;
        }
        let tilemap_data = self.layer_data[li][idx].tilemap_data;
        let vscroll = self.layer_data[li][idx].vscroll;
        let large_tiles = self.bgmode & (0x10 << li) != 0;
        let chr_addr = (self.bg_nba[li] as u16) << 12;
        let large_tile_width = hi_res || large_tiles;
        let v_mirror = tilemap_data & 0x8000 != 0;
        let h_mirror = tilemap_data & 0x4000 != 0;
        let real_y = self.real_y_for_fetch(li, true);
        let mut use_second = second_tile;
        if !hi_res && large_tiles {
            use_second = (((column << 3) + self.bg_hofs[li]) & 0x08) == 0x08;
        }
        let mut tile_index = tilemap_data & 0x3FF;
        if large_tiles {
            let ybit = (real_y.wrapping_add(vscroll) & 0x08) != 0;
            if ybit {
                tile_index = tile_index.wrapping_add(if v_mirror { 0 } else { 16 });
            } else {
                tile_index = tile_index.wrapping_add(if v_mirror { 16 } else { 0 });
            }
        }
        if large_tile_width {
            tile_index = tile_index.wrapping_add(if use_second {
                if h_mirror { 0 } else { 1 }
            } else if h_mirror {
                1
            } else {
                0
            });
        }
        tile_index &= 0x3FF;
        let tile_start = chr_addr.wrapping_add(tile_index.wrapping_mul(4 * bpp as u16));
        let base_y_offset = (real_y.wrapping_add(vscroll) & 0x07) as u8;
        let y_offset = if v_mirror {
            7 - base_y_offset
        } else {
            base_y_offset
        } as u16;
        let pixel_start = tile_start
            .wrapping_add(y_offset)
            .wrapping_add((plane as u16) << 3);
        let word = self.vram[(pixel_start & 0x7FFF) as usize];
        let off = plane as usize + if second_tile { (bpp / 2) as usize } else { 0 };
        if off < 4 {
            self.layer_data[li][idx].chr_data[off] = word;
        }
    }

    fn get_horizontal_offset_byte(&mut self, column_index: u16) {
        let tilemap_addr = ((self.bgsc[2] & 0x7C) as u16) << 8;
        let double_width = self.bgsc[2] & 1 != 0;
        let double_height = self.bgsc[2] & 2 != 0;
        let column_offset = ((((column_index as u32) << 3) + (self.bg_hofs[2] as u32 & !7)) >> 3)
            & if double_width { 0x3F } else { 0x1F };
        let row_offset = (self.bg_vofs[2] as u32 >> 3) & if double_height { 0x3F } else { 0x1F };
        let addr = tilemap_addr
            .wrapping_add(column_offset as u16)
            .wrapping_add(((row_offset << 5) as u16) & 0x7FFF);
        self.h_offset = self.vram[(addr & 0x7FFF) as usize];
    }

    fn get_vertical_offset_byte(&mut self, column_index: u16) {
        let tilemap_addr = ((self.bgsc[2] & 0x7C) as u16) << 8;
        let double_width = self.bgsc[2] & 1 != 0;
        let double_height = self.bgsc[2] & 2 != 0;
        let column_offset = ((((column_index as u32) << 3) + (self.bg_hofs[2] as u32 & !7)) >> 3)
            & if double_width { 0x3F } else { 0x1F };
        let row_offset = (self.bg_vofs[2] as u32 >> 3) & if double_height { 0x3F } else { 0x1F };
        let tile_offset = column_offset + (row_offset << 5);
        let v_offset_addr = tilemap_addr.wrapping_add(
            ((tile_offset as u16).wrapping_add(0x20)) & if double_height { 0x7FF } else { 0x3FF },
        );
        self.v_offset = self.vram[(v_offset_addr & 0x7FFF) as usize];
    }

    fn fetch_bg_step(&mut self, x: u16) {
        let mode = self.bgmode & 7;
        let phase = x & 7;
        let col = x >> 3;
        match mode {
            0 => match phase {
                0 => self.get_tilemap_data(3, col, false),
                1 => self.get_tilemap_data(2, col, false),
                2 => self.get_tilemap_data(1, col, false),
                3 => self.get_tilemap_data(0, col, false),
                4 => self.get_chr_data(3, col, 0, 2, false, false),
                5 => self.get_chr_data(2, col, 0, 2, false, false),
                6 => self.get_chr_data(1, col, 0, 2, false, false),
                _ => self.get_chr_data(0, col, 0, 2, false, false),
            },
            1 => match phase {
                0 => self.get_tilemap_data(2, col, false),
                1 => self.get_tilemap_data(1, col, false),
                2 => self.get_tilemap_data(0, col, false),
                3 => self.get_chr_data(2, col, 0, 2, false, false),
                4 => self.get_chr_data(1, col, 0, 4, false, false),
                5 => self.get_chr_data(1, col, 1, 4, false, false),
                6 => self.get_chr_data(0, col, 0, 4, false, false),
                _ => self.get_chr_data(0, col, 1, 4, false, false),
            },
            2 => match phase {
                0 => self.get_tilemap_data(1, col, false),
                1 => self.get_tilemap_data(0, col, false),
                2 => self.get_horizontal_offset_byte(col),
                3 => self.get_vertical_offset_byte(col),
                4 => self.get_chr_data(1, col, 0, 4, false, false),
                5 => self.get_chr_data(1, col, 1, 4, false, false),
                6 => self.get_chr_data(0, col, 0, 4, false, false),
                _ => self.get_chr_data(0, col, 1, 4, false, false),
            },
            3 => match phase {
                0 => self.get_tilemap_data(1, col, false),
                1 => self.get_tilemap_data(0, col, false),
                2 => self.get_chr_data(1, col, 0, 4, false, false),
                3 => self.get_chr_data(1, col, 1, 4, false, false),
                4 => self.get_chr_data(0, col, 0, 8, false, false),
                5 => self.get_chr_data(0, col, 1, 8, false, false),
                6 => self.get_chr_data(0, col, 2, 8, false, false),
                _ => self.get_chr_data(0, col, 3, 8, false, false),
            },
            4 => match phase {
                0 => self.get_tilemap_data(1, col, false),
                1 => self.get_tilemap_data(0, col, false),
                2 => self.get_horizontal_offset_byte(col),
                3 => self.get_chr_data(1, col, 0, 2, false, false),
                4 => self.get_chr_data(0, col, 0, 8, false, false),
                5 => self.get_chr_data(0, col, 1, 8, false, false),
                6 => self.get_chr_data(0, col, 2, 8, false, false),
                _ => self.get_chr_data(0, col, 3, 8, false, false),
            },
            5 => match phase {
                0 => self.get_tilemap_data(1, col, true),
                1 => self.get_tilemap_data(0, col, true),
                2 => self.get_chr_data(1, col, 0, 2, true, false),
                3 => self.get_chr_data(1, col, 0, 2, true, true),
                4 => self.get_chr_data(0, col, 0, 4, true, false),
                5 => self.get_chr_data(0, col, 1, 4, true, false),
                6 => self.get_chr_data(0, col, 0, 4, true, true),
                _ => self.get_chr_data(0, col, 1, 4, true, true),
            },
            6 => match phase {
                0 => self.get_tilemap_data(1, col, true),
                1 => self.get_tilemap_data(0, col, true),
                2 => self.get_horizontal_offset_byte(col),
                3 => self.get_vertical_offset_byte(col),
                4 => self.get_chr_data(0, col, 0, 4, true, false),
                5 => self.get_chr_data(0, col, 1, 4, true, false),
                6 => self.get_chr_data(0, col, 0, 4, true, true),
                _ => self.get_chr_data(0, col, 1, 4, true, true),
            },
            _ => {}
        }
    }

    fn fetch_bg_to(&mut self, hpos: u16) {
        let end = hpos.min(263);
        self.fetch_bg_end = end;
        if self.fetch_bg_start <= end {
            let start = self.fetch_bg_start;
            if start == 0 {
                self.h_offset = 0;
                self.v_offset = 0;
            }
            if self.inidisp & 0x80 == 0 {
                for x in start..=end {
                    self.fetch_bg_step(x);
                }
            }
            self.fetch_bg_start = end + 1;
        }
    }

    // ------------------------------------------ pipeline sprites (Mesen)

    /// Politique sprite de la trame courante (M5-A3).
    ///
    /// En 4:3 natif (marge nulle) : [`SpriteWindow::Native`] (comportement
    /// Mesen inchangé). En widescreen : clé `s` du `.bso`, sauf en mode
    /// `Mode 7` où une scène non-Mode 7 reste clippée à la zone native
    /// (parité bsnes-hd : `wsOverride()` force `wsobj = 3` = clip).
    fn sprite_window(&self) -> SpriteWindow {
        if self.frame_margin == 0 {
            return SpriteWindow::Native;
        }
        let margin = self.frame_margin.min(WIDESCREEN_MAX_MARGIN) as i32;
        let mode = match self.widescreen_config.mode {
            WsMode::None => return SpriteWindow::Native,
            WsMode::Mode7 if !(self.frame_mode7 || (self.bgmode & 7) == 7) => WsObj::Clip,
            _ => self.widescreen_config.sprites,
        };
        SpriteWindow::Wide { mode, margin }
    }

    /// Décode la coordonnée X OAM (9 bits : `high` = bit 8, `low` = octet) en
    /// coordonnée écran.
    ///
    /// - 4:3 natif : interprétation signée historique (bit 8 = signe, cas
    ///   particulier `-256`), strictement inchangée pour la parité Mesen ;
    /// - widescreen : anneau 9 bits façon bsnes-hd dimensionné pour la marge
    ///   max 128 : `0..=383` restent positifs (dont `256..=383` = marge droite)
    ///   et `384..=511` deviennent `-128..=-1` (marge gauche).
    fn decode_oam_x(high: bool, low: u8, wide: bool) -> i16 {
        if wide {
            let raw = (u16::from(high) << 8) | u16::from(low);
            if raw >= 384 {
                raw as i16 - 512
            } else {
                raw as i16
            }
        } else if high {
            (low as i16) | (0xFF00u16 as i16)
        } else {
            low as i16
        }
    }

    /// Bornes horizontales `[left, right)` des pixels sprite écrits dans les
    /// buffers pour la trame courante.
    fn sprite_draw_bounds(&self) -> (i32, i32) {
        match self.sprite_window() {
            SpriteWindow::Native => (0, 256),
            SpriteWindow::Wide { mode, margin } => match mode {
                WsObj::Clip => (0, 256),
                WsObj::Safe | WsObj::Unsafe => (-margin, 256 + margin),
            },
        }
    }

    fn fetch_sprite_position(&mut self, sprite_index: u8) {
        const OAM_WIDTH: [u8; 16] = [8, 8, 8, 16, 16, 32, 16, 16, 16, 32, 64, 32, 64, 64, 32, 32];
        const OAM_HEIGHT: [u8; 16] = [8, 8, 8, 16, 16, 32, 32, 32, 16, 32, 64, 32, 64, 64, 64, 32];
        let idx = sprite_index as usize;
        let high = self.oam[0x200 | (idx >> 2)] >> ((idx << 1) & 0x06);
        self.current_sprite.x =
            Self::decode_oam_x(high & 1 != 0, self.oam[idx << 2], self.frame_margin > 0);
        self.current_sprite.y = self.oam[(idx << 2) + 1];
        let mode = ((self.obsel >> 5) & 7) | ((high & 0x02) << 2);
        self.current_sprite.width = OAM_WIDTH[mode as usize];
        self.current_sprite.height = OAM_HEIGHT[mode as usize];
        if sprite_index != self.current_sprite.index {
            self.current_sprite.index = sprite_index;
            let mut col = (self.current_sprite.width / 8) as i8;
            match self.sprite_window() {
                SpriteWindow::Native => {
                    // Interprétation Mesen historique (4:3), cas -256 inclus.
                    if self.current_sprite.x <= -8 && self.current_sprite.x != -256 {
                        col = col.wrapping_add((self.current_sprite.x / 8) as i8);
                    }
                }
                SpriteWindow::Wide { .. } => {
                    let (left, _) = self.sprite_draw_bounds();
                    let x = i32::from(self.current_sprite.x);
                    if x < left {
                        // Tuiles de tête entièrement à gauche de la zone visible.
                        col = col.wrapping_sub(((left - x) / 8) as i8);
                    }
                }
            }
            self.current_sprite.column_offset = col;
        }
    }

    fn fetch_sprite_attributes(&mut self, oam_address: u16) {
        self.sprite_tile_count = self.sprite_tile_count.wrapping_add(1);
        if self.sprite_tile_count > 34 {
            self.time_over = true;
        }
        let addr = oam_address as usize;
        let flags = self.oam[addr + 1];
        let use_second_table = flags & 0x01 != 0;
        self.current_sprite.palette = (flags >> 1) & 0x07;
        self.current_sprite.priority = (flags >> 4) & 0x03;
        self.current_sprite.horizontal_mirror = flags & 0x40 != 0;
        self.current_sprite.column_offset = self.current_sprite.column_offset.wrapping_sub(1);

        let mut y_gap = self.cur_scanline as i32 - self.current_sprite.y as i32;
        if self.setini & 0x02 != 0 {
            y_gap <<= 1;
            y_gap |= if self.field { 1 } else { 0 };
        }
        let vertical_mirror = flags & 0x80 != 0;
        let width = self.current_sprite.width as i32;
        let (y_offset, row_offset) = if vertical_mirror {
            let pos = if y_gap < width {
                width - 1 - y_gap
            } else {
                width * 3 - 1 - y_gap
            };
            ((pos & 7) as u16, pos >> 3)
        } else {
            ((y_gap & 7) as u16, y_gap >> 3)
        };
        let column_count = (self.current_sprite.width / 8) as i32;
        let oam_tile = self.oam[addr];
        let tile_row = (oam_tile & 0xF0) >> 4;
        let tile_column = oam_tile & 0x0F;
        let row = ((tile_row as i32 + row_offset) & 0x0F) as u16;
        let col_off_signed = self.current_sprite.column_offset as i32;
        let column_offset = if self.current_sprite.horizontal_mirror {
            col_off_signed
        } else {
            column_count - col_off_signed - 1
        };
        let tile_index =
            ((row << 4) | (((tile_column as i32 + column_offset) & 0x0F) as u16)) & 0xFF;
        let oam_base = ((self.obsel & 0x07) as u16) << 13;
        let oam_offset = ((((self.obsel >> 3) & 0x03) as u16) + 1) << 12;
        let tile_start = oam_base
            .wrapping_add(tile_index << 4)
            .wrapping_add(if use_second_table { oam_offset } else { 0 });
        self.current_sprite.fetch_address = tile_start.wrapping_add(y_offset) & 0x7FFF;

        let (x, right_bound) = match self.sprite_window() {
            SpriteWindow::Native => (
                if self.current_sprite.x == -256 {
                    0
                } else {
                    self.current_sprite.x
                },
                256,
            ),
            SpriteWindow::Wide { mode, margin } => (
                self.current_sprite.x,
                match mode {
                    WsObj::Clip => 256,
                    WsObj::Safe | WsObj::Unsafe => 256 + margin,
                },
            ),
        };
        let end_tile_x = x as i32 + ((column_count - col_off_signed - 1) << 3) + 8;
        self.current_sprite.draw_x =
            self.current_sprite.x + (((column_count - col_off_signed - 1) << 3) as i16);
        if self.current_sprite.column_offset == 0 || end_tile_x >= right_bound {
            if self.sprite_count > 0 {
                self.sprite_count -= 1;
            }
            self.current_sprite.column_offset = 0;
        }
    }

    fn fetch_sprite_tile(&mut self, second_cycle: bool) {
        let word = self.vram[(self.current_sprite.fetch_address & 0x7FFF) as usize];
        self.current_sprite.chr_data[second_cycle as usize] = word;
        if !second_cycle {
            self.current_sprite.fetch_address = (self.current_sprite.fetch_address + 8) & 0x7FFF;
        } else {
            let x_pos = self.current_sprite.draw_x as i32;
            let chr_data = [
                self.current_sprite.chr_data[0],
                self.current_sprite.chr_data[1],
                0,
                0,
            ];
            let (left, right) = self.sprite_draw_bounds();
            for x in 0..8i32 {
                let px = x_pos + x;
                if px < left || px >= right {
                    continue;
                }
                let x_offset = if self.current_sprite.horizontal_mirror {
                    (7 - x) & 7
                } else {
                    x
                };
                let color = tile_pixel_color(4, &chr_data, (7 - x_offset) as u32);
                if color != 0 {
                    let i = (px + SPRITE_X_OFFSET as i32) as usize;
                    self.sprite_colors_copy[i] = color;
                    self.sprite_priority_copy[i] = self.current_sprite.priority;
                    self.sprite_palette_copy[i] = self.current_sprite.palette;
                }
            }
        }
    }

    fn evaluate_next_line_sprites(&mut self, start: u16, end: u16) {
        if start == 0 {
            self.sprite_count = 0;
            self.oam_evaluation_index = if self.oamadd_h & 0x80 != 0 {
                ((self.oam_internal & 0x1FC) >> 2) as u8
            } else {
                0
            };
        }
        if self.inidisp & 0x80 != 0 {
            return;
        }
        let scanline = self.cur_scanline;
        let interlace = self.setini & 0x02 != 0;
        for i in start..=end {
            if i & 1 != 0 {
                let sp = &self.current_sprite;
                let visible_x = match self.sprite_window() {
                    SpriteWindow::Native => {
                        sp.x == -256 || (sp.x + sp.width as i16 > 0 && sp.x <= 255)
                    }
                    SpriteWindow::Wide { mode, margin } => {
                        let x = i32::from(sp.x);
                        let w = i32::from(sp.width);
                        match mode {
                            // safe/clip : le sprite doit intersecter la zone native.
                            WsObj::Safe | WsObj::Clip => x + w > 0 && x < 256,
                            // unsafe : tout sprite intersectant la zone visible étendue.
                            WsObj::Unsafe => x + w > -margin && x < 256 + margin,
                        }
                    }
                };
                let end_y = sp.y as u16
                    + if interlace {
                        (sp.height >> 1) as u16
                    } else {
                        sp.height as u16
                    };
                let visible_y = (scanline >= sp.y as u16 && scanline < end_y)
                    || ((end_y as u8) < sp.y && scanline < (end_y as u8) as u16);
                if visible_x && visible_y {
                    if self.sprite_count < 32 {
                        self.sprite_indexes[self.sprite_count as usize] = self.oam_evaluation_index;
                        self.sprite_count += 1;
                    } else {
                        self.range_over = true;
                    }
                }
                self.oam_evaluation_index = (self.oam_evaluation_index + 1) & 0x7F;
            } else {
                let idx = self.oam_evaluation_index;
                self.fetch_sprite_position(idx);
            }
        }
    }

    fn fetch_sprite_data(&mut self, start: u16, end: u16) {
        if start == 0 {
            self.sprite_priority_copy.fill(0xFF);
            self.sprite_tile_count = 0;
            self.current_sprite.index = 0xFF;
            if self.sprite_count == 0 {
                self.sprite_fetching_done = true;
                return;
            }
            self.oam_time_index = self.sprite_indexes[(self.sprite_count - 1) as usize];
        }
        let mut x = start;
        while x <= end {
            if x >= 2 {
                if self.inidisp & 0x80 == 0 {
                    self.fetch_sprite_tile(x & 1 != 0);
                }
                if x & 1 != 0 && self.sprite_count == 0 && self.current_sprite.column_offset == 0 {
                    self.sprite_fetching_done = true;
                    break;
                }
            }
            if self.sprite_count > 0 {
                if x & 1 != 0 {
                    let addr = ((self.oam_time_index as u16) << 2) | 0x02;
                    self.fetch_sprite_attributes(addr);
                    if self.sprite_count > 0 {
                        self.oam_time_index = self.sprite_indexes[(self.sprite_count - 1) as usize];
                    }
                } else {
                    let idx = self.oam_time_index;
                    self.fetch_sprite_position(idx);
                }
            }
            x += 1;
        }
    }

    /// Avance le pipeline de prélecture PPU jusqu'à la position horizontale
    /// Mesen `hpos` (GetCycle) pour la scanline `v_line`.
    pub fn line_tick(&mut self, v_line: u16, hpos: u16) {
        self.cur_scanline = v_line;
        self.fetch_bg_to(hpos);

        // Évaluation des sprites pour la ligne suivante (hPos 0..255).
        let eval_end = hpos.min(255);
        if self.sprite_eval_start <= eval_end {
            let start = self.sprite_eval_start;
            self.sprite_eval_end = eval_end;
            self.evaluate_next_line_sprites(start, eval_end);
            self.sprite_eval_start = eval_end + 1;
        }

        // Fetch des données de sprites (hPos 270..339, 70 cycles max).
        if hpos >= 270 && !self.sprite_fetching_done {
            let end = (hpos - 270).min(69);
            if self.fetch_sprite_start <= end {
                let start = self.fetch_sprite_start;
                self.fetch_sprite_end = end;
                self.fetch_sprite_data(start, end);
                self.fetch_sprite_start = end + 1;
            }
        }
    }

    // ------------------------------------------------------- registres

    pub fn write_reg(&mut self, reg: u16, val: u8) {
        match reg {
            0x00 => {
                if self.inidisp & 0x80 != 0 && self.cur_scanline == self.vblank_start_scanline() {
                    // Forced blank écrit sur la première ligne de VBlank :
                    // réinitialise l'adresse OAM interne (Mesen/hardware).
                    self.oam_internal = (self.oam_word_addr() & 0x1FF) << 1;
                }
                self.inidisp = val;
            }
            0x01 => self.obsel = val,
            0x02 => {
                self.oamadd_l = val;
                self.oam_internal = (self.oam_word_addr() & 0x1FF) << 1;
            }
            0x03 => {
                self.oamadd_h = val;
                self.oam_internal = (self.oam_word_addr() & 0x1FF) << 1;
            }
            0x04 => self.write_oamdata(val),
            0x05 => {
                self.bgmode = val;
                self.maybe_convert_to_hires();
            }
            0x06 => {
                let old_enabled = self.mosaic & 0x0F != 0;
                self.mosaic = val;
                let new_enabled = val & 0x0F != 0;
                if !old_enabled && new_enabled {
                    // Mesen : si le mosaic est activé en cours de trame, le
                    // bloc vertical courant démarre à la scanline courante.
                    self.mosaic_counter = self.mosaic_size().saturating_add(1);
                }
            }
            0x07..=0x0A => self.bgsc[(reg - 0x07) as usize] = val,
            0x0B => {
                self.bg_nba[0] = val & 0x0F;
                self.bg_nba[1] = (val >> 4) & 0x0F;
            }
            0x0C => {
                self.bg_nba[2] = val & 0x0F;
                self.bg_nba[3] = (val >> 4) & 0x0F;
            }
            0x0D..=0x14 => self.write_scroll(reg, val),
            0x15 => self.vmain = val,
            0x16 => {
                self.vmadd = (self.vmadd & 0x7F00) | val as u16;
                self.update_vram_read_buffer();
            }
            0x17 => {
                self.vmadd = (self.vmadd & 0x00FF) | (((val & 0x7F) as u16) << 8);
                self.update_vram_read_buffer();
            }
            0x18 => {
                self.vram_write_latch = val;
                let mapped = self.map_vram_addr(self.vmadd) as usize;
                if self.vram_accessible() {
                    self.vram[mapped] = (self.vram[mapped] & 0xFF00) | val as u16;
                }
                if self.vmain & 0x80 == 0 {
                    self.vram_inc();
                }
            }
            0x19 => {
                let mapped = self.map_vram_addr(self.vmadd) as usize;
                if self.vram_accessible() {
                    self.vram[mapped] = (self.vram[mapped] & 0x00FF) | ((val as u16) << 8);
                }
                if self.vmain & 0x80 != 0 {
                    self.vram_inc();
                }
            }
            0x1A => self.m7sel = val,
            0x1B..=0x20 => self.write_m7(reg, val),
            0x21 => {
                self.cgadd = val as u16;
                self.cgram_byte = false;
            }
            0x22 => {
                if !self.cgram_byte {
                    self.cgram_latch = val;
                    self.cgram_byte = true;
                } else {
                    let v = val & 0x7F;
                    let cg_addr = if self.can_access_cgram() {
                        self.cgadd
                    } else {
                        self.internal_cgram_address
                    };
                    self.cgram[(cg_addr & 0xFF) as usize] =
                        ((v as u16) << 8) | self.cgram_latch as u16;
                    self.cgadd = (self.cgadd + 1) & 0xFF;
                    self.cgram_byte = false;
                }
            }
            0x23 => self.w12sel = val,
            0x24 => self.w34sel = val,
            0x25 => self.wobjsel = val,
            0x26..=0x29 => self.wh[(reg - 0x26) as usize] = val,
            0x2A => self.wbglog = val,
            0x2B => self.wobjlog = val,
            0x2C => self.tm = val,
            0x2D => self.ts = val,
            0x2E => self.tmw = val,
            0x2F => self.tsw = val,
            0x30 => self.cgwsel = val,
            0x31 => self.cgadsub = val,
            0x32 => {
                let v = val & 0x1F;
                if val & 0x20 != 0 {
                    self.coldata[0] = v;
                }
                if val & 0x40 != 0 {
                    self.coldata[1] = v;
                }
                if val & 0x80 != 0 {
                    self.coldata[2] = v;
                }
            }
            0x33 => {
                self.setini = val;
                self.maybe_convert_to_hires();
            }
            _ => {}
        }
    }

    fn oam_word_addr(&self) -> u16 {
        ((self.oamadd_h as u16 & 1) << 8) | self.oamadd_l as u16
    }

    fn get_oam_address(&self) -> u16 {
        if self.inidisp & 0x80 != 0 || self.cur_scanline >= self.vblank_start_scanline() {
            self.oam_internal
        } else if self.cur_h_clock <= 255 * 4 {
            (self.oam_evaluation_index as u16) << 2
        } else {
            (self.oam_time_index as u16) << 2
        }
    }

    fn write_oamdata(&mut self, val: u8) {
        let mut oam_addr = self.get_oam_address();
        if oam_addr < 512 {
            if oam_addr & 1 != 0 {
                let lo = (oam_addr - 1) as usize;
                let latch = self.oam_latch;
                self.oam[lo] = latch;
                self.oam[lo + 1] = val;
            } else {
                self.oam_latch = val;
            }
        }
        if self.inidisp & 0x80 == 0 && self.cur_scanline < self.vblank_start_scanline() {
            oam_addr = 0x200 | ((oam_addr & 0x1F0) >> 4);
        }
        if oam_addr >= 512 {
            let address = (0x200 | (oam_addr & 0x1F)) as usize;
            if oam_addr & 1 == 0 {
                self.oam_latch = val;
            }
            if address < 544 {
                self.oam[address] = val;
            }
        }
        self.oam_internal = (self.oam_internal + 1) & 0x3FF;
    }

    fn write_scroll(&mut self, reg: u16, val: u8) {
        // $210D-$2114 : BG1..BG4 HOFS/VOFS (2 octets partagés).
        if reg == 0x0D || reg == 0x0E {
            // Adresses partagées avec M7HOFS/M7VOFS.
            if reg == 0x0D {
                self.m7hofs = ((val as i16) << 8) | (self.m7_latch as i16);
            } else {
                self.m7vofs = ((val as i16) << 8) | (self.m7_latch as i16);
            }
            self.m7_latch = val;
        }
        let is_h = (reg & 1) == 1;
        let layer = ((reg - 0x0D) / 2) as usize;
        if is_h {
            let v = (val as u16) << 8
                | (self.scroll_ofs_latch as u16 & !7)
                | (self.scroll_hofs_latch as u16 & 7);
            self.bg_hofs[layer] = v & 0x03FF;
            self.scroll_ofs_latch = val;
            self.scroll_hofs_latch = val;
        } else {
            let v = (val as u16) << 8 | self.scroll_ofs_latch as u16;
            self.bg_vofs[layer] = v & 0x03FF;
            self.scroll_ofs_latch = val;
        }
    }

    fn write_m7(&mut self, reg: u16, val: u8) {
        let v = ((val as i16) << 8) | self.m7_latch as i16;
        self.m7_latch = val;
        match reg {
            0x1B => {
                self.m7[0] = v;
                self.update_mpy();
            }
            0x1C => {
                self.m7[1] = v;
                self.m7b_factor = val as i8;
                self.update_mpy();
            }
            0x1D => self.m7[2] = v,
            0x1E => self.m7[3] = v,
            0x1F => self.m7x = v & 0x1FFF,
            0x20 => self.m7y = v & 0x1FFF,
            _ => {}
        }
    }

    fn update_mpy(&mut self) {
        self.mpy = self.m7_multiply_result();
    }

    /// Produit Mode 7 signé lu par `$2134-$2136` :
    /// `(int16)M7A * ((int16)M7B >> 8)`, calculé à la lecture comme MesenCE.
    fn m7_multiply_result(&self) -> i32 {
        (self.m7[0] as i32) * ((self.m7[1] as i32) >> 8)
    }

    /// Lecture d'un registre PPU routé par le bus B (`$2000-$2FFF`, hors
    /// ports APU/WRAM). `addr` est l'adresse 16 bits complète ; `wrio_bit7`
    /// indique si `$4201.7` est à 1 (condition de latch SLHV et de son
    /// acquittement par STAT78).
    ///
    /// Reproduit le décodage partiel `addr & $210F` de MesenCE pour les
    /// miroirs des registres en écriture seule (retour de l'open bus PPU1) et
    /// les open bus internes PPU1/PPU2.
    pub fn read_reg(&mut self, addr: u16, open_bus: u8, wrio_bit7: bool) -> u8 {
        match addr {
            0x2134 => {
                let v = (self.m7_multiply_result() & 0xFF) as u8;
                self.ppu1_open_bus = v;
                v
            }
            0x2135 => {
                let v = ((self.m7_multiply_result() >> 8) & 0xFF) as u8;
                self.ppu1_open_bus = v;
                v
            }
            0x2136 => {
                let v = ((self.m7_multiply_result() >> 16) & 0xFF) as u8;
                self.ppu1_open_bus = v;
                v
            }
            0x2137 => {
                // SLHV : le latch lui-même est déclenché par le Bus avant
                // l'appel, uniquement si $4201.7 est à 1. La lecture renvoie
                // l'open bus CPU externe sans toucher aux open bus PPU.
                open_bus
            }
            0x2138 => {
                let oam_addr = self.get_oam_address();
                let v = if oam_addr < 512 {
                    self.oam[oam_addr as usize]
                } else {
                    self.oam[(0x200 | (oam_addr & 0x1F)) as usize]
                };
                self.oam_internal = (self.oam_internal + 1) & 0x3FF;
                self.ppu1_open_bus = v;
                v
            }
            0x2139 => {
                let v = self.vram_latch as u8;
                if self.vmain & 0x80 == 0 {
                    // Prefetch AVANT incrément, depuis l'adresse courante
                    // (puis l'adresse avance sans re-prefetch).
                    self.update_vram_read_buffer();
                    self.vram_inc();
                }
                self.ppu1_open_bus = v;
                v
            }
            0x213A => {
                let v = (self.vram_latch >> 8) as u8;
                if self.vmain & 0x80 != 0 {
                    self.update_vram_read_buffer();
                    self.vram_inc();
                }
                self.ppu1_open_bus = v;
                v
            }
            0x213B => {
                let cg_addr = if self.can_access_cgram() {
                    self.cgadd
                } else {
                    self.internal_cgram_address
                };
                let w = self.cgram[(cg_addr & 0xFF) as usize];
                let v = if !self.cgram_byte {
                    self.cgram_byte = true;
                    // Octet bas complet (pas d'injection d'open bus).
                    (w & 0xFF) as u8
                } else {
                    self.cgram_byte = false;
                    let hi = ((w >> 8) & 0x7F) as u8;
                    self.cgadd = (self.cgadd + 1) & 0xFF;
                    hi | (self.ppu2_open_bus & 0x80)
                };
                self.ppu2_open_bus = v;
                v
            }
            0x213C => {
                let v = if !self.ophct_toggle {
                    self.ophct_toggle = true;
                    (self.ophct & 0xFF) as u8
                } else {
                    self.ophct_toggle = false;
                    ((self.ophct >> 8) & 0x01) as u8 | (self.ppu2_open_bus & 0xFE)
                };
                self.ppu2_open_bus = v;
                v
            }
            0x213D => {
                let v = if !self.opvct_toggle {
                    self.opvct_toggle = true;
                    (self.opvct & 0xFF) as u8
                } else {
                    self.opvct_toggle = false;
                    ((self.opvct >> 8) & 0x01) as u8 | (self.ppu2_open_bus & 0xFE)
                };
                self.ppu2_open_bus = v;
                v
            }
            0x213E => {
                let mut v = 0x01u8; // version PPU1 (5c77)
                if self.range_over {
                    v |= 0x40;
                }
                if self.time_over {
                    v |= 0x80;
                }
                v |= self.ppu1_open_bus & 0x10;
                self.ppu1_open_bus = v;
                v
            }
            0x213F => {
                let mut v = 0x03u8; // version PPU2 (5c78)
                if self.field {
                    v |= 0x80;
                }
                if self.slhv_latch {
                    v |= 0x40;
                }
                v |= self.ppu2_open_bus & 0x20;
                if matches!(self.region, Region::Pal) {
                    v |= 0x10;
                }
                // Le latch H/V n'est acquitté que si WRIO.7 est à 1.
                if wrio_bit7 {
                    self.slhv_latch = false;
                }
                // Les sélecteurs bas/haut sont toujours remis à zéro.
                self.ophct_toggle = false;
                self.opvct_toggle = false;
                self.ppu2_open_bus = v;
                v
            }
            _ => {
                // MesenCE : $21x4-6 et $21x8-A (décodage partiel
                // `addr & $210F`) renvoient l'open bus PPU1 complet ; les
                // autres registres en écriture seule renvoient l'open bus CPU.
                let reg = addr & 0x210F;
                if matches!(reg, 0x2104..=0x2106 | 0x2108..=0x210A) {
                    self.ppu1_open_bus
                } else {
                    open_bus
                }
            }
        }
    }

    /// Au début du VBlank, l'adresse OAM interne est réinitialisée à partir
    /// de OAMADDR si l'écran n'est pas en blanking forcé (nécessaire à la
    /// rotation de priorité OAM).
    pub fn on_vblank_start(&mut self) {
        if self.inidisp & 0x80 == 0 {
            self.oam_internal = (self.oam_word_addr() & 0x1FF) << 1;
        }
    }

    /// Met à jour les compteurs H/V verrouillés (appelé par le Bus sur $2137).
    pub fn latch_counters(&mut self, h: u16, v: u16) {
        self.ophct = h & 0x1FF;
        self.opvct = v & 0x1FF;
        self.slhv_latch = true;
    }

    // ------------------------------------------------------ rendu ligne

    /// Prépare les données de sprites pour la ligne visible `v_line`
    /// (1..=hauteur visible). `row` = v_line - 1.
    fn mosaic_size(&self) -> u8 {
        (self.mosaic >> 4) + 1
    }

    /// Fin de scanline visible : compteur de mosaic et réinitialisation du
    /// pipeline de prélecture (ProcessEndOfScanline de Mesen).
    pub fn finish_scanline(&mut self, v_line: u16) {
        if v_line == 0 {
            self.mosaic_counter = if self.mosaic & 0x0F != 0 {
                self.mosaic_size().saturating_add(1)
            } else {
                0
            };
        }
        if self.mosaic_counter != 0 {
            self.mosaic_counter -= 1;
            if self.mosaic & 0x0F != 0 && self.mosaic_counter == 0 {
                self.mosaic_counter = self.mosaic_size();
            }
        }
        self.fetch_bg_start = 0;
        self.fetch_bg_end = 0;
        self.fetch_sprite_start = 0;
        self.fetch_sprite_end = 0;
        self.sprite_eval_start = 0;
        self.sprite_eval_end = 0;
        self.sprite_fetching_done = false;
        self.sprite_priority = self.sprite_priority_copy;
        self.sprite_palette = self.sprite_palette_copy;
        self.sprite_colors = self.sprite_colors_copy;
        self.sprite_indexes = [0xFF; 32];
    }

    /// Marqueur de marges actif pour la trame courante (clé `m`, M5-A2).
    /// Masqué en 4:3, sans marqueur, ou en mode `Mode 7` hors scène Mode 7
    /// (parité bsnes-hd : `wsm = 0` quand `widescreen() == 0 || wsOverride()`).
    fn wide_marker_active(&self) -> bool {
        self.frame_margin > 0
            && self.widescreen_config.marker.kind != WsMarkerKind::Off
            && !(self.widescreen_config.mode == WsMode::Mode7
                && !(self.frame_mode7 || (self.bgmode & 7) == 7))
    }

    /// Applique le marqueur `m` à un pixel de sortie (ligne `row`, colonne
    /// `col` du framebuffer) après composition. Les motifs sont évalués en
    /// dots virtuels (largeur `256 + 2·marge`) :
    /// - `Lines` : colonnes adjacentes à la zone native (dots `marge−1` et
    ///   `marge+256`), pointillés `b = 0` / `255` par blocs de 4 lignes ;
    /// - `Darken` : toutes les colonnes des marges (`b = 0`).
    ///
    /// Mélange bsnes-hd : `(canal·alpha + b) / (alpha + 1)` avec `alpha`
    /// 1..=10 (poids de l'original). Jamais appliqué en 4:3.
    fn apply_wide_marker(&self, row: usize, col: usize, rgb: (u8, u8, u8)) -> (u8, u8, u8) {
        if !self.wide_marker_active() {
            return rgb;
        }
        let margin = self.frame_margin;
        let dot = if self.high_res_output { col / 2 } else { col };
        let marker = self.widescreen_config.marker;
        let inside = match marker.kind {
            WsMarkerKind::Off => false,
            WsMarkerKind::Lines => dot == margin - 1 || dot == margin + 256,
            WsMarkerKind::Darken => dot < margin || dot >= margin + 256,
        };
        if !inside {
            return rgb;
        }
        let b: u32 = match marker.kind {
            WsMarkerKind::Lines => {
                if (row / 4) % 2 == 0 {
                    0
                } else {
                    255
                }
            }
            _ => 0,
        };
        let alpha = u32::from(marker.alpha.clamp(1, 10));
        let blend = |c: u8| -> u8 { ((u32::from(c) * alpha + b) / (alpha + 1)) as u8 };
        (blend(rgb.0), blend(rgb.1), blend(rgb.2))
    }

    pub fn prepare_line(&mut self, v_line: u16, _row: usize) {
        if (self.bgmode & 7) == 7 {
            self.frame_saw_mode7 = true;
        }
        self.line_prepared = true;
        self.line_v = v_line;
        self.line_drawn = 0;
        self.crop_auto_black = [[false; 2]; 4];
        self.m7_h_latch = self.m7hofs;
        self.m7_v_latch = self.m7vofs;
        self.sprite_row[..SPRITE_BUF_W].fill(0);
        for i in 0..SPRITE_BUF_W {
            let prio = self.sprite_priority[i];
            if prio < 4 {
                let color = self.sprite_colors[i] & 0x0F;
                if color != 0 {
                    let palette = self.sprite_palette[i] & 7;
                    self.sprite_row[i] =
                        color as u16 | ((palette as u16) << 4) | ((prio as u16) << 7);
                }
            }
        }
        self.hires_prev_main = [0; 3];
        self.hires_prev_allow = false;
        self.hires_prev_sub_present = false;
        if self.frame_margin > 0 && _row < self.visible_lines {
            let margin = self.frame_margin;
            let double_width = self.live_double_width();
            if self.high_res_output && double_width {
                for i in 0..margin {
                    let vx = -(margin as i32) + i as i32;
                    self.render_wide_hires_dot(vx, _row, i, i == 0);
                }
            } else if self.high_res_output {
                let interlace = self.live_screen_interlace();
                let scanline = _row + self.row_offset;
                let y0 = scanline * 2;
                let write_pair = |ppu: &mut Ppu, out_dot: usize, rgb: (u8, u8, u8)| {
                    let left = ppu.apply_wide_marker(_row, out_dot * 2, rgb);
                    let right = ppu.apply_wide_marker(_row, out_dot * 2 + 1, rgb);
                    if interlace {
                        let y = y0 + if ppu.field { 1 } else { 0 };
                        ppu.write_pixel(y, out_dot * 2, left);
                        ppu.write_pixel(y, out_dot * 2 + 1, right);
                    } else {
                        for y in [y0, y0 + 1] {
                            ppu.write_pixel(y, out_dot * 2, left);
                            ppu.write_pixel(y, out_dot * 2 + 1, right);
                        }
                    }
                };
                for i in 0..margin {
                    let vx = -(margin as i32) + i as i32;
                    let rgb = self.compute_wide_rgb(vx, _row);
                    write_pair(self, i, rgb);
                }
                for i in 0..margin {
                    let vx = 256 + i as i32;
                    let rgb = self.compute_wide_rgb(vx, _row);
                    write_pair(self, 256 + margin + i, rgb);
                }
            } else {
                let out_row = _row + self.row_offset;
                for i in 0..margin {
                    let vx = -(margin as i32) + i as i32;
                    let rgb = self.compute_wide_rgb(vx, _row);
                    let rgb = self.apply_wide_marker(_row, i, rgb);
                    self.write_pixel(out_row, i, rgb);
                }
                for i in 0..margin {
                    let vx = 256 + i as i32;
                    let rgb = self.compute_wide_rgb(vx, _row);
                    let out_col = 256 + margin + i;
                    let rgb = self.apply_wide_marker(_row, out_col, rgb);
                    self.write_pixel(out_row, out_col, rgb);
                }
                self.line_drawn = self.width;
            }
        }
    }

    fn cgram_rgb(&self, idx: u8) -> (u8, u8, u8) {
        let c = self.cgram[idx as usize];
        (
            (c & 0x1F) as u8,
            ((c >> 5) & 0x1F) as u8,
            ((c >> 10) & 0x1F) as u8,
        )
    }

    fn direct_color(pixel: u8, palette: u8, m7: bool) -> (u8, u8, u8) {
        if m7 {
            let r = (pixel & 0x07) << 2;
            let g = ((pixel >> 3) & 0x07) << 2;
            let b = ((pixel >> 6) & 0x03) << 3;
            (r, g, b)
        } else {
            let r = ((pixel & 0x07) << 2) | ((palette & 1) << 1);
            let g = (((pixel >> 3) & 0x07) << 2) | (palette & 2);
            let b = (((pixel >> 6) & 0x03) << 3) | (palette & 4);
            (r, g, b)
        }
    }

    fn mode_rank(&self, layer: u8, prio_bit: u8) -> u8 {
        let mode = self.bgmode & 7;
        match mode {
            0 => match (layer, prio_bit != 0) {
                (0, true) => 115,
                (0, false) => 100,
                (1, true) => 110,
                (1, false) => 95,
                (2, true) => 85,
                (2, false) => 70,
                (3, true) => 80,
                (3, false) => 65,
                _ => 0,
            },
            1 => {
                let bg3_hi = self.bgmode & 0x08 != 0;
                match layer {
                    0 => {
                        if prio_bit != 0 {
                            115
                        } else {
                            100
                        }
                    }
                    1 => {
                        if prio_bit != 0 {
                            110
                        } else {
                            95
                        }
                    }
                    2 => {
                        if prio_bit != 0 {
                            if bg3_hi { 125 } else { 85 }
                        } else {
                            70
                        }
                    }
                    _ => 0,
                }
            }
            2..=6 => match (layer, prio_bit != 0) {
                (0, true) => 115,
                (0, false) => 95,
                (1, true) => 105,
                (1, false) => 85,
                _ => 0,
            },
            7 => {
                let extbg = self.setini & 0x40 != 0;
                match layer {
                    0 => 95,
                    1 => {
                        if !extbg {
                            0
                        } else if prio_bit != 0 {
                            105
                        } else {
                            85
                        }
                    }
                    _ => 0,
                }
            }
            _ => 0,
        }
    }

    fn obj_rank(&self, prio: u8) -> u8 {
        let mode = self.bgmode & 7;
        match mode {
            0 => match prio {
                3 => 120,
                2 => 105,
                1 => 90,
                _ => 75,
            },
            1 => match prio {
                3 => 120,
                2 => 105,
                1 => 90,
                _ => 75,
            },
            6 => match prio {
                // Mode 6 : BG1 priorité normale 1, OBJ 2/3/4, BG1 haute 5, OBJ 6.
                3 => 118,
                2 => 110,
                1 => 103,
                _ => 97,
            },
            7 => match prio {
                3 => 120,
                2 => 110,
                1 => 100,
                _ => 90,
            },
            _ => match prio {
                3 => 120,
                2 => 110,
                1 => 100,
                _ => 90,
            },
        }
    }

    fn sample_bg(&self, layer: usize, x: u16, row: usize) -> Option<LayerPixel> {
        let mode = self.bgmode & 7;
        if mode == 7 {
            return self.sample_mode7(layer, x as i32, row);
        }
        if mode == 5 || mode == 6 {
            return None;
        }
        let bpp = match (mode, layer) {
            (0, 0..=3) => 2,
            (1, 0 | 1) => 4,
            (1, 2) => 2,
            (2, 0 | 1) => 4,
            (3, 0) => 8,
            (3, 1) => 4,
            (4, 0) => 8,
            (4, 1) => 2,
            _ => return None,
        };
        let mosaic_en = (self.mosaic & (1 << layer)) != 0;
        let mosaic_size = self.mosaic_size() as u32;
        let sx = if mosaic_en {
            (x as u32 / mosaic_size) * mosaic_size
        } else {
            x as u32
        };
        let hscroll = self.bg_hofs[layer] as u32;
        let lookup_index = ((sx + (hscroll & 0x07)) >> 3) as usize;
        if lookup_index >= 33 {
            return None;
        }
        let td = self.layer_data[layer][lookup_index];
        let tilemap_data = td.tilemap_data;
        let hmirror = tilemap_data & 0x4000 != 0;
        let xoffset = (sx + hscroll) & 0x07;
        let shift = if hmirror { xoffset } else { 7 - xoffset };
        let color = tile_pixel_color(bpp, &td.chr_data, shift);
        if color == 0 {
            return None;
        }
        let palette = ((tilemap_data >> 10) & 7) as u8;
        let prio = ((tilemap_data >> 13) & 1) as u8;
        self.bg_pixel_to_layer(mode, layer, color, palette, prio)
    }

    fn bg_pixel_to_layer(
        &self,
        mode: u8,
        layer: usize,
        color: u8,
        palette: u8,
        prio: u8,
    ) -> Option<LayerPixel> {
        if color == 0 {
            return None;
        }
        let bpp = match (mode, layer) {
            (0, 0..=3) => 2,
            (1, 0 | 1) => 4,
            (1, 2) => 2,
            (2, 0 | 1) => 4,
            (3, 0) => 8,
            (3, 1) => 4,
            (4, 0) => 8,
            (4, 1) => 2,
            (5, 0) => 4,
            (5, 1) => 2,
            (6, 0) => 4,
            _ => return None,
        };
        let (r, g, b) = if bpp == 8 {
            if self.cgwsel & 1 != 0 && (mode == 3 || mode == 4) {
                Self::direct_color(color, palette, false)
            } else {
                self.cgram_rgb(color)
            }
        } else if bpp == 4 {
            let idx = palette as usize * 16 + color as usize;
            self.cgram_rgb(idx as u8)
        } else {
            let base = if mode == 0 { layer * 32 } else { 0 };
            let idx = base + palette as usize * 4 + color as usize;
            self.cgram_rgb(idx as u8)
        };
        let rank = self.mode_rank(layer as u8, prio);
        Some(LayerPixel {
            r,
            g,
            b,
            layer: layer as u8,
            rank,
            obj_palette: 0,
        })
    }

    fn sample_mode7(&self, layer: usize, x: i32, row: usize) -> Option<LayerPixel> {
        let extbg = self.setini & 0x40 != 0;
        if layer == 1 && !extbg {
            return None;
        }
        if layer > 1 {
            return None;
        }
        if (self.bgmode & 7) != 7 {
            return None;
        }
        let m7 = self.mode7_line(row);
        let (px, py) = m7.position(x);
        let pixel = self.mode7_pixel(px >> 8, py >> 8);
        if pixel == 0 {
            return None;
        }
        let (color_idx, rank) = if layer == 0 {
            (pixel, self.mode_rank(0, 0))
        } else {
            let col = pixel & 0x7F;
            if col == 0 {
                return None;
            }
            let prio_bit = if pixel & 0x80 != 0 { 1 } else { 0 };
            (col, self.mode_rank(1, prio_bit))
        };
        let (r, g, b) = if layer == 0 && (self.cgwsel & 1 != 0) {
            Self::direct_color(pixel, 0, true)
        } else {
            self.cgram_rgb(color_idx)
        };
        Some(LayerPixel {
            r,
            g,
            b,
            layer: layer as u8,
            rank,
            obj_palette: 0,
        })
    }

    fn mode7_line(&self, row: usize) -> Mode7Line {
        let sign13 = |v: i16| (v << 3 >> 3) as i32;
        let clip = |v: i32| {
            if v & 0x2000 != 0 {
                v | !0x3FF
            } else {
                v & 0x3FF
            }
        };
        let (cx, cy) = (sign13(self.m7x), sign13(self.m7y));
        let dx = clip(sign13(self.m7_h_latch) - cx);
        let dy = clip(sign13(self.m7_v_latch) - cy);
        let scanline = row as i32 + 1;
        let y = if self.m7sel & 2 != 0 {
            255 - scanline
        } else {
            scanline
        };
        let [a, b, c, d] = self.m7.map(i32::from);
        let origin = |h: i32, v: i32, center: i32| {
            (h.wrapping_mul(dx) & !63)
                .wrapping_add(v.wrapping_mul(y) & !63)
                .wrapping_add(v.wrapping_mul(dy) & !63)
                .wrapping_add(center << 8)
        };
        let line = Mode7Line {
            x: origin(a, b, cx),
            y: origin(c, d, cy),
            x_step: a,
            y_step: c,
        };
        if self.m7sel & 1 == 0 {
            return line;
        }
        let (x, y) = line.position(255);
        Mode7Line {
            x,
            y,
            x_step: -a,
            y_step: -c,
        }
    }

    /// Texel aux coordonnées du plan Mode 7, 0 hors de la carte si elle ne se
    /// répète pas.
    fn mode7_pixel(&self, tx: i32, ty: i32) -> u8 {
        let outside = (tx | ty) & !0x3FF != 0;
        match self.m7sel >> 6 {
            2 if outside => 0,
            3 if outside => {
                let word = self.vram[((ty & 7) * 8 + (tx & 7)) as usize];
                (word >> 8) as u8
            }
            _ => self.mode7_texel(tx, ty),
        }
    }

    fn mode7_texel(&self, tx: i32, ty: i32) -> u8 {
        let tx = tx as u32 & 0x3FF;
        let ty = ty as u32 & 0x3FF;
        let tile_x = tx >> 3;
        let tile_y = ty >> 3;
        let map_word = tile_y * 128 + tile_x;
        let tile = self.vram[(map_word & 0x3FFF) as usize] as u8;
        let px = (tx & 7) as u16;
        let py = (ty & 7) as u16;
        let word = (tile as u16) * 64 + py * 8 + px;
        (self.vram[(word & 0x7FFF) as usize] >> 8) as u8
    }

    // --------------------------------------------------- fenêtres / couleurs

    fn window_inside(&self, x: u16, win: usize) -> bool {
        let left = self.wh[win * 2] as u16;
        let right = self.wh[win * 2 + 1] as u16;
        left <= x && x <= right
    }

    /// Combinaison logique des fenêtres 1 et 2 (WBGLOG/WOBJLOG).
    fn combine_window(en1: bool, en2: bool, logic: u8, v1: bool, v2: bool) -> bool {
        match (en1, en2) {
            (false, false) => false,
            (true, false) => v1,
            (false, true) => v2,
            (true, true) => match logic & 3 {
                0 => v1 || v2,
                1 => v1 && v2,
                2 => v1 ^ v2,
                _ => !(v1 ^ v2),
            },
        }
    }

    /// Vrai si le type de masque CGWSEL `mask_type` (0 = always, 1 = inside,
    /// 2 = outside, 3 = never) déclenche l'« ignore window » pour les pixels
    /// des marges, selon `WidescreenConfig.ignore_window` (sémantique
    /// bsnes-hd `winXad` : `outside` → masque 2 ; `outside&always` → masques 2
    /// et 0 ; `all` → tous).
    fn ignore_window_applies(&self, mask_type: u8) -> bool {
        match self.widescreen_config.ignore_window {
            WsIgnoreWindow::None => false,
            WsIgnoreWindow::Outside => mask_type == 2,
            WsIgnoreWindow::OutsideAlways => mask_type == 2 || mask_type == 0,
            WsIgnoreWindow::All => true,
        }
    }

    /// Coordonnée utilisée pour évaluer une fenêtre au pixel virtuel `vx` en
    /// trame élargie :
    /// - centre `[0, 256)` : `vx` inchangé (fenêtres natives, non ignorées ;
    ///   seul le stretch S2 transforme alors les bornes) ;
    /// - marge ignorée : `fallback_x` (clé `I`, repli au pixel de référence) ;
    /// - marge normale avec stretch `S2` : `vx` (bornes transformées par
    ///   `f(x) = 2x − 128`) ;
    /// - marge normale sans stretch : pixel natif le plus proche (`vx` borné
    ///   à `[0, 255]`, équivalent à l'extension de bord de bsnes-hd).
    fn window_eval_x(&self, vx: i32, ignore: bool) -> i32 {
        if (0..256).contains(&vx) {
            return vx;
        }
        if ignore {
            return i32::from(self.widescreen_config.fallback_x);
        }
        if self.widescreen_config.stretch_window {
            vx
        } else {
            vx.clamp(0, 255)
        }
    }

    /// `window_inside` évalué au pixel virtuel `vx` avec la sémantique
    /// widescreen (M5-A5). En trame 4:3 native (`frame_margin == 0`), reprend
    /// strictement `window_inside` : aucune politique n'est appliquée.
    fn window_inside_eval(&self, vx: i32, win: usize, ignore: bool) -> bool {
        if self.frame_margin == 0 {
            return (0..=255).contains(&vx) && self.window_inside(vx as u16, win);
        }
        let x = self.window_eval_x(vx, ignore);
        let left = i32::from(self.wh[win * 2]);
        let right = i32::from(self.wh[win * 2 + 1]);
        if self.widescreen_config.stretch_window {
            // BSO S2 : coordonnées de fenêtre étirées autour du centre 128,
            // f(x) = 2x − 128 → bornes virtuelles [2L−128, 2R−128].
            let l = (left << 1) - 128;
            let r = (right << 1) - 128;
            l <= x && x <= r
        } else {
            left <= x && x <= right
        }
    }

    /// Masque de fenêtre (groupe enable/invert + logique) évalué au pixel
    /// virtuel `vx` (M5-A5).
    fn window_mask_eval(&self, vx: i32, group: u8, logic: u8, ignore: bool) -> bool {
        let en1 = group & 0x02 != 0;
        let inv1 = group & 0x01 != 0;
        let en2 = group & 0x08 != 0;
        let inv2 = group & 0x04 != 0;
        let v1 = if en1 {
            self.window_inside_eval(vx, 0, ignore) ^ inv1
        } else {
            false
        };
        let v2 = if en2 {
            self.window_inside_eval(vx, 1, ignore) ^ inv2
        } else {
            false
        };
        Self::combine_window(en1, en2, logic, v1, v2)
    }

    fn bg_window_group(&self, layer: usize) -> u8 {
        match layer {
            0 => self.w12sel & 0x0F,
            1 => self.w12sel >> 4,
            2 => self.w34sel & 0x0F,
            3 => self.w34sel >> 4,
            _ => self.wobjsel & 0x0F,
        }
    }

    /// Masque de fenêtre d'une couche BG (0–3) ou OBJ (4) au pixel virtuel
    /// `vx`, avec l'ignore-window du côté écran `mask_type` (CGWSEL : bits
    /// 6–7 `aboveMask` pour l'écran principal, bits 4–5 `belowMask` pour le
    /// secondaire ; bsnes-hd `winXad`).
    fn layer_win_mask_at(&self, layer: usize, vx: i32, mask_type: u8) -> bool {
        let group = self.bg_window_group(layer);
        let logic = if layer < 4 {
            (self.wbglog >> (layer * 2)) & 3
        } else {
            self.wobjlog & 3
        };
        self.window_mask_eval(vx, group, logic, self.ignore_window_applies(mask_type))
    }

    fn above_color_mask(&self) -> u8 {
        (self.cgwsel >> 6) & 3
    }

    fn below_color_mask(&self) -> u8 {
        (self.cgwsel >> 4) & 3
    }

    /// Fenêtre couleur (WOBJSEL bits 4–7, logique WOBJLOG bits 2–3) au pixel
    /// virtuel `vx`. En marge, le repli s'applique si l'un des deux masques
    /// CGWSEL (principal ou secondaire) déclenche l'ignore : un seul booléen
    /// `inside` alimente clip et prévention dans l'émulation native.
    fn color_window_inside(&self, vx: i32) -> bool {
        let group = self.wobjsel >> 4;
        let logic = (self.wobjlog >> 2) & 3;
        let ignore = self.ignore_window_applies(self.above_color_mask())
            || self.ignore_window_applies(self.below_color_mask());
        self.window_mask_eval(vx, group, logic, ignore)
    }

    /// Pixel OBJ du dot natif `x ∈ [0, 256)`.
    fn sprite_pixel_at(&self, x: usize) -> Option<LayerPixel> {
        self.sprite_pixel_at_virtual(x as i32)
    }

    /// Pixel OBJ d'un dot virtuel widescreen (`x ∈ [-128, 384)`) :
    /// `sprite_row` est indexé avec [`SPRITE_X_OFFSET`]. En 4:3, seuls les
    /// indices natifs `[128, 384)` sont alimentés, ce qui reproduit
    /// exactement l'ancien buffer de 256 px.
    fn sprite_pixel_at_virtual(&self, x: i32) -> Option<LayerPixel> {
        let idx = x + SPRITE_X_OFFSET as i32;
        if idx < 0 || idx >= SPRITE_BUF_W as i32 {
            return None;
        }
        let packed = self.sprite_row[idx as usize];
        if packed == 0 {
            return None;
        }
        let color = (packed & 0x0F) as u8;
        let palette = ((packed >> 4) & 7) as u8;
        let prio = ((packed >> 7) & 3) as u8;
        let cidx = 128 + palette as usize * 16 + color as usize;
        let (r, g, b) = self.cgram_rgb(cidx as u8);
        Some(LayerPixel {
            r,
            g,
            b,
            layer: 4,
            rank: self.obj_rank(prio),
            obj_palette: palette,
        })
    }

    fn sample_bg_halves(
        &mut self,
        layer: usize,
        x: u16,
        row_active: usize,
    ) -> (Option<LayerPixel>, Option<LayerPixel>) {
        let mode = self.bgmode & 7;
        if mode == 5 || mode == 6 {
            return self.sample_bg_hires_halves(layer, x, row_active);
        }
        let px = self.sample_bg(layer, x, row_active);
        (px, px)
    }

    /// Échantillonne les deux demi-pixels d'un dot pour les modes 5/6 à partir
    /// du cache de prélecture (`layer_data`), comme RenderTilemap<hiResMode> de
    /// Mesen : le demi-pixel droit (impair) alimente l'écran principal et le
    /// demi-pixel gauche (pair) l'écran secondaire.
    fn sample_bg_hires_halves(
        &mut self,
        layer: usize,
        x: u16,
        _row_active: usize,
    ) -> (Option<LayerPixel>, Option<LayerPixel>) {
        let mode = self.bgmode & 7;
        let bpp = match (mode, layer) {
            (5, 0) => 4,
            (5, 1) => 2,
            (6, 0) => 4,
            _ => return (None, None),
        };
        let xd = x as u32;
        let hscroll_orig = self.bg_hofs[layer] as u32;
        let lookup = ((xd + (hscroll_orig & 0x07)) >> 2) as usize;
        let chr_offset = (lookup & 1) * (bpp as usize) / 2;
        let lookup_idx = lookup >> 1;
        if lookup_idx >= 33 {
            return (None, None);
        }
        let td = self.layer_data[layer][lookup_idx];
        let tilemap_data = td.tilemap_data;
        let hmirror = tilemap_data & 0x4000 != 0;
        let hscroll = hscroll_orig << 1;
        let main_shift = {
            let xo = ((xd << 1) + 1 + hscroll) & 0x07;
            if hmirror { xo } else { 7 - xo }
        };
        let sub_shift = {
            let xo = ((xd << 1) + hscroll) & 0x07;
            if hmirror { xo } else { 7 - xo }
        };
        let mut main_color = tile_pixel_color_off(bpp, &td.chr_data, chr_offset, main_shift);
        let mut sub_color = tile_pixel_color_off(bpp, &td.chr_data, chr_offset, sub_shift);
        let mut palette = ((tilemap_data >> 10) & 7) as u8;
        let mut prio = ((tilemap_data >> 13) & 1) as u8;

        let apply_mosaic = ((self.mosaic & (1 << layer)) != 0)
            && (self.mosaic_size() > 1 || mode == 5 || mode == 6);
        if apply_mosaic {
            let size = self.mosaic_size() as u32;
            let counter = xd % size;
            if counter == 0 {
                main_color = sub_color;
                self.hires_mosaic_color[layer] = ((palette as u16) << 8) | main_color as u16;
                self.hires_mosaic_priority[layer] = prio;
            } else {
                let saved = self.hires_mosaic_color[layer];
                main_color = (saved & 0xFF) as u8;
                palette = (saved >> 8) as u8;
                prio = self.hires_mosaic_priority[layer];
                sub_color = main_color;
            }
        }
        let main_px = if main_color == 0 {
            None
        } else {
            self.bg_pixel_to_layer(mode, layer, main_color, palette, prio)
        };
        let sub_px = if sub_color == 0 {
            None
        } else {
            self.bg_pixel_to_layer(mode, layer, sub_color, palette, prio)
        };
        (main_px, sub_px)
    }

    // ------------------------------------------------ widescreen (16:9)

    /// Politique `bg[layer]` effective pour la scène courante, ou `None` si
    /// les réglages par couche ne s'appliquent pas :
    /// - 4:3 natif (marge nulle) : aucune politique (rendu natif inchangé) ;
    /// - scène Mode 7 : toujours étendue, `bg[]` ignoré (parité bsnes-hd,
    ///   `renderBackground` délègue à `renderMode7` avant `wsbg`) ;
    /// - mode `Mode 7` hors scène Mode 7 : aucune extension ;
    /// - mode `All` sur les modes 0–6 : `bg[layer]` est appliqué.
    fn effective_bg_policy(&self, layer: usize) -> Option<BgWs> {
        if self.frame_margin == 0 || (self.bgmode & 7) == 7 {
            return None;
        }
        match self.widescreen_config.mode {
            WsMode::All => Some(self.widescreen_config.bg[layer]),
            // Trame Mode 7 mixte (changement de mode par HDMA, ex. F-Zero) :
            // les lignes non-Mode 7 de la bande HUD/ciel suivent les
            // politiques bg[] de la scène Mode 7. Une trame non-Mode 7
            // (menus) reste sans extension en mode `w2`.
            WsMode::Mode7 if self.frame_mode7 => Some(self.widescreen_config.bg[layer]),
            _ => None,
        }
    }

    /// La couche `layer` est-elle étendue dans les marges pour la ligne
    /// active `row` (0 = première ligne visible) ?
    ///
    /// — Mode 7 : toujours étendu quand le mode l'autorise (marge > 0).
    /// — Modes 0–6 : politique `bg[layer]` (règles bsnes-hd vérifiées dans
    ///   `ppu-fast/background.cpp`) :
    ///   * `On` : étendu ; `Off` : natif seul ;
    ///   * `AutoHor` : coupé si tuiles 8×8 et `hoffset == 0` ;
    ///   * `AutoHorVer` : coupé si tuiles 8×8 et `hoffset == 0` et
    ///     `voffset == 0` ;
    ///   * `Crop`/`CropAuto` : pas d'extension (le rendu natif est filtré) ;
    ///   * `Disable` : couche masquée (rendu natif aussi) ;
    ///   * `BeforeLine(n)` : étendu si `row < n` (haut de l'écran) ;
    ///   * `AfterLine(n)` : étendu si `row >= n` (bas de l'écran).
    fn wide_bg_layer_enabled(&self, layer: usize, row: usize) -> bool {
        if (self.bgmode & 7) == 7 {
            return true;
        }
        let Some(policy) = self.effective_bg_policy(layer) else {
            return false;
        };
        let large_tiles = self.bgmode & (0x10 << layer) != 0;
        match policy {
            BgWs::On => true,
            BgWs::Off | BgWs::Crop | BgWs::CropAuto | BgWs::Disable => false,
            BgWs::AutoHor => !(!large_tiles && self.bg_hofs[layer] == 0),
            BgWs::AutoHorVer => {
                !(!large_tiles && self.bg_hofs[layer] == 0 && self.bg_vofs[layer] == 0)
            }
            BgWs::BeforeLine(n) => row < usize::from(n),
            BgWs::AfterLine(n) => row >= usize::from(n),
        }
    }

    /// Filtre de politique `bg[layer]` sur un échantillon du rendu natif
    /// `x ∈ [0, 256)` : `Disable` masque la couche, `Crop` retire les 8 px
    /// extrêmes gauche/droite ([0, 8) et [248, 256)), `CropAuto` retire en
    /// plus les pixels noirs des zones de crop et la suite contiguë de noirs
    /// amorcée à gauche (sémantique `autoCrop` de bsnes-hd).
    fn filter_native_bg_sample(
        &mut self,
        layer: usize,
        x: usize,
        half: usize,
        sample: Option<LayerPixel>,
    ) -> Option<LayerPixel> {
        let Some(policy) = self.effective_bg_policy(layer) else {
            return sample;
        };
        match policy {
            BgWs::Disable => None,
            BgWs::Crop => {
                if (8..248).contains(&x) {
                    sample
                } else {
                    None
                }
            }
            BgWs::CropAuto => {
                let state = &mut self.crop_auto_black[layer][half & 1];
                match sample {
                    None => {
                        *state = false;
                        None
                    }
                    Some(px) => {
                        let black = px.r == 0 && px.g == 0 && px.b == 0;
                        if black && (*state || !(8..248).contains(&x)) {
                            *state = true;
                            None
                        } else {
                            *state = false;
                            Some(px)
                        }
                    }
                }
            }
            _ => sample,
        }
    }

    /// Vérifie qu'une colonne de tuile demandée dans une marge tombe bien
    /// dans la tilemap 64 tuiles (512 px) sans rebouclage de bord.
    fn wide_column_in_map(&self, layer: usize, column: i32) -> bool {
        if (self.bgmode & 7) == 7 {
            return true;
        }
        // Trame Mode 7 mixte (ex. bande HUD/ciel de F-Zero en mode `w2`) :
        // les lignes non-Mode 7 font partie d'une scène Mode 7 et leur
        // tilemap 64 tuiles est statique ; le rebouclage matériel de la
        // carte est autorisé comme pour une carte 32 tuiles. Les scènes 2D
        // streamées (mode `w1`) restent fail-closed hors carte.
        if self.widescreen_config.mode == WsMode::Mode7 && self.frame_mode7 {
            return true;
        }
        if self.bgsc[layer] & 1 == 0 {
            // Tilemap 32 tuiles (256 px) : pas de contenu hors écran ; si la
            // politique `bg[layer]` demande explicitement l'extension (on /
            // auto autorisé), l'échantillonnage reboucle sur la carte comme
            // le pipeline natif et bsnes-hd (le défaut `autoHor`/`off` évite
            // ce rebouclage sur les écrans fixes).
            return true;
        }
        let hscroll = (self.bg_hofs[layer] & 0x01FF) as i32;
        let raw = column + (hscroll >> 3);
        let large_tiles = self.bgmode & (0x10u8 << layer) != 0;
        if large_tiles {
            let big = raw >> 1;
            (0..32).contains(&big)
        } else {
            (0..64).contains(&raw)
        }
    }

    fn tile_offsets_at(&self, column_index: u16) -> (u16, u16) {
        let mode = self.bgmode & 7;
        if !matches!(mode, 2 | 4) {
            return (0, 0);
        }
        let tilemap_addr = ((self.bgsc[2] & 0x7C) as u16) << 8;
        let double_width = self.bgsc[2] & 1 != 0;
        let double_height = self.bgsc[2] & 2 != 0;
        let column_offset = ((((column_index as u32) << 3) + (self.bg_hofs[2] as u32 & !7)) >> 3)
            & if double_width { 0x3F } else { 0x1F };
        let row_offset = (self.bg_vofs[2] as u32 >> 3) & if double_height { 0x3F } else { 0x1F };
        let h_addr = tilemap_addr
            .wrapping_add(column_offset as u16)
            .wrapping_add(((row_offset << 5) as u16) & 0x7FFF);
        let h_offset = self.vram[(h_addr & 0x7FFF) as usize];
        let tile_offset = column_offset + (row_offset << 5);
        let v_offset_addr = tilemap_addr.wrapping_add(
            ((tile_offset as u16).wrapping_add(0x20)) & if double_height { 0x7FF } else { 0x3FF },
        );
        let v_offset = self.vram[(v_offset_addr & 0x7FFF) as usize];
        (h_offset, v_offset)
    }

    /// Version pure de `get_tilemap_data` pour un pixel latéral (hors
    /// pipeline de fetch), avec les mêmes formules de tuile/scroll.
    fn tilemap_data_at(&self, layer: usize, column_index: u16, hi_res: bool) -> (u16, u16) {
        let li = layer;
        let mode = self.bgmode & 7;
        let tilemap_addr = ((self.bgsc[li] & 0x7C) as u16) << 8;
        let double_width = self.bgsc[li] & 1 != 0;
        let double_height = self.bgsc[li] & 2 != 0;
        let large_tiles = self.bgmode & (0x10 << li) != 0;
        let mut hscroll = self.bg_hofs[li];
        let mut vscroll = self.bg_vofs[li];
        if hi_res {
            hscroll <<= 1;
        }
        let (h_offset, v_offset) = if hi_res {
            (0, 0)
        } else {
            self.tile_offsets_at(column_index)
        };
        if h_offset != 0 || v_offset != 0 {
            let enable_bit = if layer == 0 { 0x2000 } else { 0x4000 };
            if mode == 4 {
                if h_offset & 0x8000 == 0 && h_offset & enable_bit != 0 {
                    hscroll = (hscroll & 0x07) | (h_offset & 0x3F8);
                }
                if h_offset & 0x8000 != 0 && h_offset & enable_bit != 0 {
                    vscroll = h_offset & 0x3FF;
                }
            } else {
                if h_offset & enable_bit != 0 {
                    hscroll = (hscroll & 0x07) | (h_offset & 0x3F8);
                }
                if v_offset & enable_bit != 0 {
                    vscroll = v_offset & 0x3FF;
                }
            }
        }
        if hi_res {
            hscroll >>= 1;
        }
        let real_y = self.real_y_for_fetch(li, false);
        let row = (real_y.wrapping_add(vscroll)) >> if large_tiles { 4 } else { 3 };
        let addr_vertical = if double_height {
            (row & 0x20) << if double_width { 6 } else { 5 }
        } else {
            0
        };
        let base_offset = tilemap_addr
            .wrapping_add(addr_vertical)
            .wrapping_add((row & 0x1F) << 5);
        let mut column = column_index.wrapping_add(hscroll >> 3);
        if !hi_res && large_tiles {
            column >>= 1;
        }
        let addr = base_offset
            .wrapping_add(column & 0x1F)
            .wrapping_add(if double_width {
                (column & 0x20) << 5
            } else {
                0
            });
        let tilemap_data = self.vram[(addr & 0x7FFF) as usize];
        (tilemap_data, vscroll)
    }

    /// Version pure de `get_chr_data` (écrit `chr_data[off]` dans `td`).
    #[allow(clippy::too_many_arguments)]
    fn fill_chr_direct(
        &self,
        td: &mut TileData,
        layer: usize,
        column: u16,
        plane: u8,
        bpp: u8,
        hi_res: bool,
        second_tile: bool,
    ) {
        let li = layer;
        let tilemap_data = td.tilemap_data;
        let vscroll = td.vscroll;
        let large_tiles = self.bgmode & (0x10 << li) != 0;
        let chr_addr = (self.bg_nba[li] as u16) << 12;
        let large_tile_width = hi_res || large_tiles;
        let v_mirror = tilemap_data & 0x8000 != 0;
        let h_mirror = tilemap_data & 0x4000 != 0;
        let real_y = self.real_y_for_fetch(li, true);
        let mut use_second = second_tile;
        if !hi_res && large_tiles {
            use_second = (((column << 3) + self.bg_hofs[li]) & 0x08) == 0x08;
        }
        let mut tile_index = tilemap_data & 0x3FF;
        if large_tiles {
            let ybit = (real_y.wrapping_add(vscroll) & 0x08) != 0;
            if ybit {
                tile_index = tile_index.wrapping_add(if v_mirror { 0 } else { 16 });
            } else {
                tile_index = tile_index.wrapping_add(if v_mirror { 16 } else { 0 });
            }
        }
        if large_tile_width {
            tile_index = tile_index.wrapping_add(if use_second {
                if h_mirror { 0 } else { 1 }
            } else if h_mirror {
                1
            } else {
                0
            });
        }
        tile_index &= 0x3FF;
        let tile_start = chr_addr.wrapping_add(tile_index.wrapping_mul(4 * bpp as u16));
        let base_y_offset = (real_y.wrapping_add(vscroll) & 0x07) as u8;
        let y_offset = if v_mirror {
            7 - base_y_offset
        } else {
            base_y_offset
        } as u16;
        let pixel_start = tile_start
            .wrapping_add(y_offset)
            .wrapping_add((plane as u16) << 3);
        let word = self.vram[(pixel_start & 0x7FFF) as usize];
        let off = plane as usize + if second_tile { (bpp / 2) as usize } else { 0 };
        if off < 4 {
            td.chr_data[off] = word;
        }
    }

    fn load_tile_direct(&self, layer: usize, column: u16, hi_res: bool) -> TileData {
        let (tilemap_data, vscroll) = self.tilemap_data_at(layer, column, hi_res);
        self.load_tile_with_word(layer, tilemap_data, vscroll, column, hi_res)
    }

    /// Construit les données de tuile (mot tilemap + plans CHR) à partir d'un
    /// mot de tilemap déjà connu, avec la même logique de plans que
    /// [`Self::load_tile_direct`] (utilisé par le fournisseur monde C5).
    fn load_tile_with_word(
        &self,
        layer: usize,
        tilemap_data: u16,
        vscroll: u16,
        column: u16,
        _hi_res: bool,
    ) -> TileData {
        let mut td = TileData {
            tilemap_data,
            vscroll,
            chr_data: [0; 4],
        };
        let mode = self.bgmode & 7;
        match mode {
            0 => self.fill_chr_direct(&mut td, layer, column, 0, 2, false, false),
            1 => match layer {
                0 | 1 => {
                    self.fill_chr_direct(&mut td, layer, column, 0, 4, false, false);
                    self.fill_chr_direct(&mut td, layer, column, 1, 4, false, false);
                }
                2 => self.fill_chr_direct(&mut td, layer, column, 0, 2, false, false),
                _ => {}
            },
            2 => {
                if layer < 2 {
                    self.fill_chr_direct(&mut td, layer, column, 0, 4, false, false);
                    self.fill_chr_direct(&mut td, layer, column, 1, 4, false, false);
                }
            }
            3 => match layer {
                0 => {
                    for plane in 0..4 {
                        self.fill_chr_direct(&mut td, layer, column, plane, 8, false, false);
                    }
                }
                1 => {
                    self.fill_chr_direct(&mut td, layer, column, 0, 4, false, false);
                    self.fill_chr_direct(&mut td, layer, column, 1, 4, false, false);
                }
                _ => {}
            },
            4 => match layer {
                0 => {
                    for plane in 0..4 {
                        self.fill_chr_direct(&mut td, layer, column, plane, 8, false, false);
                    }
                }
                1 => self.fill_chr_direct(&mut td, layer, column, 0, 2, false, false),
                _ => {}
            },
            5 => match layer {
                0 => {
                    self.fill_chr_direct(&mut td, layer, column, 0, 4, true, false);
                    self.fill_chr_direct(&mut td, layer, column, 1, 4, true, false);
                    self.fill_chr_direct(&mut td, layer, column, 0, 4, true, true);
                    self.fill_chr_direct(&mut td, layer, column, 1, 4, true, true);
                }
                1 => {
                    self.fill_chr_direct(&mut td, layer, column, 0, 2, true, false);
                    self.fill_chr_direct(&mut td, layer, column, 0, 2, true, true);
                }
                _ => {}
            },
            6 if layer == 0 => {
                self.fill_chr_direct(&mut td, layer, column, 0, 4, true, false);
                self.fill_chr_direct(&mut td, layer, column, 1, 4, true, false);
                self.fill_chr_direct(&mut td, layer, column, 0, 4, true, true);
                self.fill_chr_direct(&mut td, layer, column, 1, 4, true, true);
            }
            _ => {}
        }
        td
    }

    /// Interroge le fournisseur de tuiles monde pour un pixel de marge wide,
    /// si les conditions fail-closed sont réunies : marge > 0, fournisseur
    /// installé, mode BG à tuiles 8×8 géré (0, 1, 3) et grandes tuiles 16×16
    /// désactivées pour cette couche. Les coordonnées monde sont calculées
    /// depuis le scroll de la ligne (`bg_hofs`/`bg_vofs`, HDMA comprise) :
    /// `tx = floor((sx + hscroll) / 8)`, `ty = floor((real_y + vscroll) / 8)`.
    fn world_tile_provider_word(&self, layer: usize, sx: i32) -> Option<u16> {
        let provider = self.world_tile_provider.as_ref()?;
        if self.frame_margin == 0 {
            return None;
        }
        if !matches!(self.bgmode & 7, 0 | 1 | 3) {
            return None;
        }
        if (self.bgmode & (0x10u8 << layer)) != 0 {
            return None; // grandes tuiles 16×16 : hors périmètre du fournisseur
        }
        let hscroll = self.bg_hofs[layer] as i32;
        let vscroll = self.bg_vofs[layer] as i32;
        let real_y = self.real_y_for_fetch(layer, false) as i32;
        let tile_x = (sx + hscroll).div_euclid(8);
        let tile_y = (real_y + vscroll).div_euclid(8);
        provider.tile_word(layer, tile_x, tile_y)
    }

    /// Échantillonne une BG hors pipeline de fetch pour les colonnes latérales
    /// (modes 0–4 et 7). Les sprites restent limités à la zone native 256 px.
    fn sample_bg_wide(&self, layer: usize, x: i32, row: usize) -> Option<LayerPixel> {
        let mode = self.bgmode & 7;
        if mode == 7 {
            return self.sample_mode7(layer, x, row);
        }
        if mode == 5 || mode == 6 {
            return None;
        }
        let bpp = match (mode, layer) {
            (0, 0..=3) => 2,
            (1, 0 | 1) => 4,
            (1, 2) => 2,
            (2, 0 | 1) => 4,
            (3, 0) => 8,
            (3, 1) => 4,
            (4, 0) => 8,
            (4, 1) => 2,
            _ => return None,
        };
        let mosaic_en = (self.mosaic & (1 << layer)) != 0;
        let mosaic_size = self.mosaic_size() as i32;
        let sx = if mosaic_en {
            x.div_euclid(mosaic_size) * mosaic_size
        } else {
            x
        };
        let hscroll = self.bg_hofs[layer] as i32;
        let lookup = (sx + (hscroll & 7)).div_euclid(8);
        // C5 option B : le fournisseur monde est prioritaire dans les marges
        // s'il renvoie une tuile valide ; sinon repli fail-closed sur l'anneau
        // VRAM existant (dans la carte) ou le backdrop (hors carte).
        let td = if let Some(word) = self.world_tile_provider_word(layer, sx) {
            self.load_tile_with_word(layer, word, self.bg_vofs[layer], lookup as u16, false)
        } else {
            if !self.wide_column_in_map(layer, lookup) {
                return None;
            }
            self.load_tile_direct(layer, lookup as u16, false)
        };
        let tilemap_data = td.tilemap_data;
        let hmirror = tilemap_data & 0x4000 != 0;
        let xoffset = ((sx + hscroll) & 7) as u32;
        let shift = if hmirror { xoffset } else { 7 - xoffset };
        let color = tile_pixel_color(bpp, &td.chr_data, shift);
        if color == 0 {
            return None;
        }
        let palette = ((tilemap_data >> 10) & 7) as u8;
        let prio = ((tilemap_data >> 13) & 1) as u8;
        self.bg_pixel_to_layer(mode, layer, color, palette, prio)
    }

    fn sample_bg_halves_wide(
        &mut self,
        layer: usize,
        x: i32,
        row: usize,
    ) -> (Option<LayerPixel>, Option<LayerPixel>) {
        let mode = self.bgmode & 7;
        if mode != 5 && mode != 6 {
            let px = self.sample_bg_wide(layer, x, row);
            return (px, px);
        }
        let bpp = match (mode, layer) {
            (5, 0) => 4,
            (5, 1) => 2,
            (6, 0) => 4,
            _ => return (None, None),
        };
        let xd = x;
        let hscroll_orig = self.bg_hofs[layer] as i32;
        let lookup = (xd + (hscroll_orig & 0x07)) >> 2;
        let chr_offset = ((lookup & 1) * (bpp as i32) / 2) as usize;
        let lookup_idx = lookup >> 1;
        if !self.wide_column_in_map(layer, lookup_idx) {
            return (None, None);
        }
        let td = self.load_tile_direct(layer, lookup_idx as u16, true);
        let tilemap_data = td.tilemap_data;
        let hmirror = tilemap_data & 0x4000 != 0;
        let hscroll = hscroll_orig << 1;
        let main_shift = {
            let xo = (((xd << 1) + 1 + hscroll) & 0x07) as u32;
            if hmirror { xo } else { 7 - xo }
        };
        let sub_shift = {
            let xo = (((xd << 1) + hscroll) & 0x07) as u32;
            if hmirror { xo } else { 7 - xo }
        };
        let mut main_color = tile_pixel_color_off(bpp, &td.chr_data, chr_offset, main_shift);
        let mut sub_color = tile_pixel_color_off(bpp, &td.chr_data, chr_offset, sub_shift);
        let mut palette = ((tilemap_data >> 10) & 7) as u8;
        let mut prio = ((tilemap_data >> 13) & 1) as u8;
        let apply_mosaic = ((self.mosaic & (1 << layer)) != 0)
            && (self.mosaic_size() > 1 || mode == 5 || mode == 6);
        if apply_mosaic {
            let size = self.mosaic_size() as i32;
            let counter = xd.rem_euclid(size);
            if counter == 0 {
                main_color = sub_color;
                self.hires_mosaic_color[layer] = ((palette as u16) << 8) | main_color as u16;
                self.hires_mosaic_priority[layer] = prio;
            } else {
                let saved = self.hires_mosaic_color[layer];
                main_color = (saved & 0xFF) as u8;
                palette = (saved >> 8) as u8;
                prio = self.hires_mosaic_priority[layer];
                sub_color = main_color;
            }
        }
        let main_px = if main_color == 0 {
            None
        } else {
            self.bg_pixel_to_layer(mode, layer, main_color, palette, prio)
        };
        let sub_px = if sub_color == 0 {
            None
        } else {
            self.bg_pixel_to_layer(mode, layer, sub_color, palette, prio)
        };
        (main_px, sub_px)
    }

    fn sample_screens_wide_halves(
        &mut self,
        x: i32,
        row_active: usize,
    ) -> (Option<LayerPixel>, Option<LayerPixel>) {
        let mut main: Option<LayerPixel> = None;
        let mut sub: Option<LayerPixel> = None;
        let above_mask = self.above_color_mask();
        let below_mask = self.below_color_mask();
        for layer in 0..4 {
            let bit = 1u8 << layer;
            if (self.tm | self.ts) & bit == 0 || !self.wide_bg_layer_enabled(layer, row_active) {
                continue;
            }
            let (m, s) = self.sample_bg_halves_wide(layer, x, row_active);
            let win_main = self.layer_win_mask_at(layer, x, above_mask);
            let win_sub = self.layer_win_mask_at(layer, x, below_mask);
            if let Some(px) = m {
                if self.tm & bit != 0
                    && (self.tmw & bit == 0 || !win_main)
                    && main.is_none_or(|c| px.rank > c.rank)
                {
                    main = Some(px);
                }
            }
            if let Some(px) = s {
                if self.ts & bit != 0
                    && (self.tsw & bit == 0 || !win_sub)
                    && sub.is_none_or(|c| px.rank > c.rank)
                {
                    sub = Some(px);
                }
            }
        }
        if (self.tm | self.ts) & 0x10 != 0 {
            if let Some(px) = self.sprite_pixel_at_virtual(x) {
                let win_main = self.layer_win_mask_at(4, x, above_mask);
                let win_sub = self.layer_win_mask_at(4, x, below_mask);
                if self.tm & 0x10 != 0
                    && (self.tmw & 0x10 == 0 || !win_main)
                    && main.is_none_or(|c| px.rank > c.rank)
                {
                    main = Some(px);
                }
                if self.ts & 0x10 != 0
                    && (self.tsw & 0x10 == 0 || !win_sub)
                    && sub.is_none_or(|c| px.rank > c.rank)
                {
                    sub = Some(px);
                }
            }
        }
        (main, sub)
    }

    fn compute_wide_rgb(&self, x: i32, row_active: usize) -> (u8, u8, u8) {
        let mut bg_samples: [Option<LayerPixel>; 4] = [None; 4];
        for (layer, sample) in bg_samples.iter_mut().enumerate() {
            if (self.tm | self.ts) & (1 << layer) == 0
                || !self.wide_bg_layer_enabled(layer, row_active)
            {
                continue;
            }
            *sample = self.sample_bg_wide(layer, x, row_active);
        }
        let sprite_sample = if (self.tm | self.ts) & 0x10 != 0 {
            self.sprite_pixel_at_virtual(x)
        } else {
            None
        };
        let above_mask = self.above_color_mask();
        let below_mask = self.below_color_mask();
        let mut main: Option<LayerPixel> = None;
        let mut sub: Option<LayerPixel> = None;
        for (layer, sample) in bg_samples.iter().enumerate() {
            if let Some(px) = *sample {
                let win_main = self.layer_win_mask_at(layer, x, above_mask);
                let win_sub = self.layer_win_mask_at(layer, x, below_mask);
                if self.tm & (1 << layer) != 0
                    && (self.tmw & (1 << layer) == 0 || !win_main)
                    && main.is_none_or(|m| px.rank > m.rank)
                {
                    main = Some(px);
                }
                if self.ts & (1 << layer) != 0
                    && (self.tsw & (1 << layer) == 0 || !win_sub)
                    && sub.is_none_or(|m| px.rank > m.rank)
                {
                    sub = Some(px);
                }
            }
        }
        if let Some(px) = sprite_sample {
            let win_main = self.layer_win_mask_at(4, x, above_mask);
            let win_sub = self.layer_win_mask_at(4, x, below_mask);
            if self.tm & 0x10 != 0
                && (self.tmw & 0x10 == 0 || !win_main)
                && main.is_none_or(|m| px.rank > m.rank)
            {
                main = Some(px);
            }
            if self.ts & 0x10 != 0
                && (self.tsw & 0x10 == 0 || !win_sub)
                && sub.is_none_or(|m| px.rank > m.rank)
            {
                sub = Some(px);
            }
        }
        let backdrop = LayerPixel {
            r: self.cgram[0] as u8 & 0x1F,
            g: ((self.cgram[0] >> 5) & 0x1F) as u8,
            b: ((self.cgram[0] >> 10) & 0x1F) as u8,
            layer: 5,
            rank: 0,
            obj_palette: 0,
        };
        let sub_present = sub.is_some();
        let main = main.unwrap_or(backdrop);
        let sub = sub.unwrap_or(backdrop);
        let inside_color = self.color_window_inside(x);
        let math_layer_enabled = match main.layer {
            0..=3 => (self.cgadsub & (1 << main.layer)) != 0,
            4 => (self.cgadsub & 0x10) != 0 && main.obj_palette >= 4,
            5 => (self.cgadsub & 0x20) != 0,
            _ => false,
        };
        let mut main_c = [main.r, main.g, main.b];
        let sub_c = [sub.r, sub.g, sub.b];
        self.apply_color_math_pixel(
            &mut main_c,
            sub_c,
            math_layer_enabled,
            inside_color,
            sub_present,
        );
        let brightness = self.inidisp & 0x0F;
        if self.inidisp & 0x80 != 0 || brightness == 0 {
            (0, 0, 0)
        } else {
            (
                Self::scale_channel(main_c[0], brightness),
                Self::scale_channel(main_c[1], brightness),
                Self::scale_channel(main_c[2], brightness),
            )
        }
    }

    fn render_wide_hires_dot(
        &mut self,
        virtual_x: i32,
        row_active: usize,
        out_dot: usize,
        first: bool,
    ) {
        if self.inidisp & 0x80 != 0 {
            self.hires_prev_main = [0; 3];
            self.hires_prev_allow = false;
            self.hires_prev_sub_present = false;
            let sub = self.apply_wide_marker(row_active, out_dot * 2, (0, 0, 0));
            let main = self.apply_wide_marker(row_active, out_dot * 2 + 1, (0, 0, 0));
            self.write_highres_pair(out_dot, row_active, sub, main);
            return;
        }
        let backdrop = LayerPixel {
            r: self.cgram[0] as u8 & 0x1F,
            g: ((self.cgram[0] >> 5) & 0x1F) as u8,
            b: ((self.cgram[0] >> 10) & 0x1F) as u8,
            layer: 5,
            rank: 0,
            obj_palette: 0,
        };
        let (main_opt, sub_opt) = self.sample_screens_wide_halves(virtual_x, row_active);
        let main_allow = match main_opt {
            Some(px) => match px.layer {
                0..=3 => (self.cgadsub & (1 << px.layer)) != 0,
                4 => (self.cgadsub & 0x10) != 0 && px.obj_palette >= 4,
                _ => false,
            },
            None => (self.cgadsub & 0x20) != 0,
        };
        let sub_present = sub_opt.is_some();
        let main_px = main_opt.unwrap_or(backdrop);
        let sub_px = sub_opt.unwrap_or(backdrop);
        let main_orig = [main_px.r, main_px.g, main_px.b];
        let mut main_c = main_orig;
        let sub_orig = [sub_px.r, sub_px.g, sub_px.b];
        let mut sub_c = sub_orig;
        let is_inside = self.color_window_inside(virtual_x);
        if first {
            self.apply_color_math_pixel(&mut sub_c, [0; 3], main_allow, is_inside, sub_present);
        } else {
            let prev_main = self.hires_prev_main;
            let prev_allow = self.hires_prev_allow;
            let prev_sub = self.hires_prev_sub_present;
            self.apply_color_math_pixel(&mut sub_c, prev_main, prev_allow, is_inside, prev_sub);
        }
        self.apply_color_math_pixel(&mut main_c, sub_orig, main_allow, is_inside, sub_present);
        let brightness = self.inidisp & 0x0F;
        let scale5 = |v: u8| -> u8 { ((v as u32 * brightness as u32) / 15).min(31) as u8 };
        let main5 = [scale5(main_c[0]), scale5(main_c[1]), scale5(main_c[2])];
        let sub5 = [scale5(sub_c[0]), scale5(sub_c[1]), scale5(sub_c[2])];
        self.hires_prev_main = main_orig;
        self.hires_prev_allow = main_allow;
        self.hires_prev_sub_present = sub_present;
        let sub = self.apply_wide_marker(row_active, out_dot * 2, Self::rgb_from_5(sub5));
        let main = self.apply_wide_marker(row_active, out_dot * 2 + 1, Self::rgb_from_5(main5));
        self.write_highres_pair(out_dot, row_active, sub, main);
    }

    fn sample_screens_hires(
        &mut self,
        x: u16,
        row_active: usize,
    ) -> (Option<LayerPixel>, Option<LayerPixel>) {
        let mut main: Option<LayerPixel> = None;
        let mut sub: Option<LayerPixel> = None;
        let vx = i32::from(x);
        let above_mask = self.above_color_mask();
        let below_mask = self.below_color_mask();
        for layer in 0..4 {
            let bit = 1u8 << layer;
            if (self.tm | self.ts) & bit == 0 {
                continue;
            }
            let (m, s) = self.sample_bg_halves(layer, x, row_active);
            let m = self.filter_native_bg_sample(layer, usize::from(x), 1, m);
            let s = self.filter_native_bg_sample(layer, usize::from(x), 0, s);
            let win_main = self.layer_win_mask_at(layer, vx, above_mask);
            let win_sub = self.layer_win_mask_at(layer, vx, below_mask);
            if let Some(px) = m {
                if self.tm & bit != 0
                    && (self.tmw & bit == 0 || !win_main)
                    && main.is_none_or(|c| px.rank > c.rank)
                {
                    main = Some(px);
                }
            }
            if let Some(px) = s {
                if self.ts & bit != 0
                    && (self.tsw & bit == 0 || !win_sub)
                    && sub.is_none_or(|c| px.rank > c.rank)
                {
                    sub = Some(px);
                }
            }
        }
        if (self.tm | self.ts) & 0x10 != 0 {
            if let Some(px) = self.sprite_pixel_at(x as usize) {
                let win_main = self.layer_win_mask_at(4, vx, above_mask);
                let win_sub = self.layer_win_mask_at(4, vx, below_mask);
                if self.tm & 0x10 != 0
                    && (self.tmw & 0x10 == 0 || !win_main)
                    && main.is_none_or(|c| px.rank > c.rank)
                {
                    main = Some(px);
                }
                if self.ts & 0x10 != 0
                    && (self.tsw & 0x10 == 0 || !win_sub)
                    && sub.is_none_or(|c| px.rank > c.rank)
                {
                    sub = Some(px);
                }
            }
        }
        (main, sub)
    }

    fn apply_color_math_pixel(
        &self,
        pixel: &mut [u8; 3],
        other: [u8; 3],
        allow: bool,
        is_inside: bool,
        other_present: bool,
    ) {
        let mut half = self.cgadsub & 0x40 != 0;
        let clip_mode = (self.cgwsel >> 6) & 3;
        // Mesen : Outside/Inside annulent aussi la division par 2 ; Always
        // met seulement le pixel à zéro et conserve halfShift.
        match clip_mode {
            1 if !is_inside => {
                *pixel = [0, 0, 0];
                half = false;
            }
            2 if is_inside => {
                *pixel = [0, 0, 0];
                half = false;
            }
            3 => {
                *pixel = [0, 0, 0];
            }
            _ => {}
        }
        if !allow {
            return;
        }
        let prevent_mode = (self.cgwsel >> 4) & 3;
        let prevented = match prevent_mode {
            1 => !is_inside,
            2 => is_inside,
            3 => true,
            _ => false,
        };
        if prevented {
            return;
        }
        let mut other = other;
        if self.cgwsel & 0x02 != 0 {
            if !other_present {
                other = self.coldata;
                half = false;
            }
        } else {
            other = self.coldata;
        }
        let subtract = self.cgadsub & 0x80 != 0;
        for i in 0..3 {
            let a = pixel[i] as i32;
            let b = other[i] as i32;
            let v = if subtract {
                let mut d = (a - b).max(0);
                if half {
                    d >>= 1;
                }
                d
            } else {
                let mut s = a + b;
                if half {
                    s >>= 1;
                }
                s.min(31)
            };
            pixel[i] = v as u8;
        }
    }

    fn write_pixel(&mut self, row: usize, col: usize, rgb: (u8, u8, u8)) {
        if row >= self.height || col >= self.width {
            return;
        }
        let off = (row * self.width + col) * 3;
        if off + 2 < self.fb.len() {
            self.fb[off] = rgb.0;
            self.fb[off + 1] = rgb.1;
            self.fb[off + 2] = rgb.2;
        }
    }

    fn expand_channel(c5: u8) -> u8 {
        (c5 << 3) | (c5 >> 2)
    }

    fn rgb_from_5(c: [u8; 3]) -> (u8, u8, u8) {
        (
            Self::expand_channel(c[0]),
            Self::expand_channel(c[1]),
            Self::expand_channel(c[2]),
        )
    }

    fn write_highres_pair(
        &mut self,
        x: usize,
        row_active: usize,
        sub_rgb: (u8, u8, u8),
        main_rgb: (u8, u8, u8),
    ) {
        let scanline = row_active + self.row_offset;
        let y0 = scanline * 2;
        if self.live_screen_interlace() {
            let y = y0 + if self.field { 1 } else { 0 };
            self.write_pixel(y, x * 2, sub_rgb);
            self.write_pixel(y, x * 2 + 1, main_rgb);
        } else {
            for y in [y0, y0 + 1] {
                self.write_pixel(y, x * 2, sub_rgb);
                self.write_pixel(y, x * 2 + 1, main_rgb);
            }
        }
    }

    fn render_hires_dot(&mut self, x: usize, row_active: usize) {
        let x16 = x as u16;
        let out_x = x + self.frame_margin;
        if self.inidisp & 0x80 != 0 {
            self.hires_prev_main = [0; 3];
            self.hires_prev_allow = false;
            self.hires_prev_sub_present = false;
            self.write_highres_pair(out_x, row_active, (0, 0, 0), (0, 0, 0));
            return;
        }
        let backdrop = LayerPixel {
            r: self.cgram[0] as u8 & 0x1F,
            g: ((self.cgram[0] >> 5) & 0x1F) as u8,
            b: ((self.cgram[0] >> 10) & 0x1F) as u8,
            layer: 5,
            rank: 0,
            obj_palette: 0,
        };
        let (main_opt, sub_opt) = self.sample_screens_hires(x16, row_active);
        let main_allow = match main_opt {
            Some(px) => match px.layer {
                0..=3 => (self.cgadsub & (1 << px.layer)) != 0,
                4 => (self.cgadsub & 0x10) != 0 && px.obj_palette >= 4,
                _ => false,
            },
            None => (self.cgadsub & 0x20) != 0,
        };
        let sub_present = sub_opt.is_some();
        let main_px = main_opt.unwrap_or(backdrop);
        let sub_px = sub_opt.unwrap_or(backdrop);
        let main_orig = [main_px.r, main_px.g, main_px.b];
        let mut main_c = main_orig;
        let sub_orig = [sub_px.r, sub_px.g, sub_px.b];
        let mut sub_c = sub_orig;

        let is_inside = self.color_window_inside(x as i32);

        if x == 0 && self.frame_margin == 0 {
            self.apply_color_math_pixel(&mut sub_c, [0; 3], main_allow, is_inside, sub_present);
        } else {
            let prev_main = self.hires_prev_main;
            let prev_allow = self.hires_prev_allow;
            let prev_sub = self.hires_prev_sub_present;
            self.apply_color_math_pixel(&mut sub_c, prev_main, prev_allow, is_inside, prev_sub);
        }
        self.apply_color_math_pixel(&mut main_c, sub_orig, main_allow, is_inside, sub_present);

        let brightness = self.inidisp & 0x0F;
        let scale5 = |v: u8| -> u8 { ((v as u32 * brightness as u32) / 15).min(31) as u8 };
        let main5 = [scale5(main_c[0]), scale5(main_c[1]), scale5(main_c[2])];
        let sub5 = [scale5(sub_c[0]), scale5(sub_c[1]), scale5(sub_c[2])];
        // MesenCE utilise la couleur principale brute du dot précédent
        // (avant color math et brillance) pour le color math du sous-écran.
        self.hires_prev_main = main_orig;
        self.hires_prev_allow = main_allow;
        self.hires_prev_sub_present = sub_present;
        if self.ts == 0 {
            self.internal_cgram_address = 0;
        }
        self.write_highres_pair(
            out_x,
            row_active,
            Self::rgb_from_5(sub5),
            Self::rgb_from_5(main5),
        );
    }

    const fn scale_channel(c5: u8, brightness: u8) -> u8 {
        // Calibré sur Mesen : out5 = (c5 * brightness) / 15, puis expansion
        // 5 bits -> 8 bits (c << 3) | (c >> 2).
        let b5 = (c5 as u32 * brightness as u32) / 15;
        ((b5 << 3) | (b5 >> 2)) as u8
    }

    fn compute_standard_rgb(&mut self, x: usize, row_active: usize) -> (u8, u8, u8) {
        let x16 = x as u16;

        let mut bg_samples: [Option<LayerPixel>; 4] = [None; 4];
        for (layer, sample) in bg_samples.iter_mut().enumerate() {
            if (self.tm | self.ts) & (1 << layer) == 0 {
                continue;
            }
            let px = self.sample_bg(layer, x16, row_active);
            *sample = self.filter_native_bg_sample(layer, x, 0, px);
        }
        let sprite_sample = if (self.tm | self.ts) & 0x10 != 0 {
            self.sprite_pixel_at(x)
        } else {
            None
        };

        let mut main: Option<LayerPixel> = None;
        let mut sub: Option<LayerPixel> = None;
        let vx = x as i32;
        let above_mask = self.above_color_mask();
        let below_mask = self.below_color_mask();

        for (layer, sample) in bg_samples.iter().enumerate() {
            if let Some(px) = *sample {
                let win_main = self.layer_win_mask_at(layer, vx, above_mask);
                let win_sub = self.layer_win_mask_at(layer, vx, below_mask);
                if self.tm & (1 << layer) != 0
                    && (self.tmw & (1 << layer) == 0 || !win_main)
                    && main.is_none_or(|m| px.rank > m.rank)
                {
                    main = Some(px);
                }
                if self.ts & (1 << layer) != 0
                    && (self.tsw & (1 << layer) == 0 || !win_sub)
                    && sub.is_none_or(|m| px.rank > m.rank)
                {
                    sub = Some(px);
                }
            }
        }
        if let Some(px) = sprite_sample {
            let win_main = self.layer_win_mask_at(4, vx, above_mask);
            let win_sub = self.layer_win_mask_at(4, vx, below_mask);
            if self.tm & 0x10 != 0
                && (self.tmw & 0x10 == 0 || !win_main)
                && main.is_none_or(|m| px.rank > m.rank)
            {
                main = Some(px);
            }
            if self.ts & 0x10 != 0
                && (self.tsw & 0x10 == 0 || !win_sub)
                && sub.is_none_or(|m| px.rank > m.rank)
            {
                sub = Some(px);
            }
        }

        let backdrop = LayerPixel {
            r: self.cgram[0] as u8 & 0x1F,
            g: ((self.cgram[0] >> 5) & 0x1F) as u8,
            b: ((self.cgram[0] >> 10) & 0x1F) as u8,
            layer: 5,
            rank: 0,
            obj_palette: 0,
        };
        let sub_present = sub.is_some();
        let main = main.unwrap_or(backdrop);
        let sub = sub.unwrap_or(backdrop);

        // Fenêtre couleur.
        let inside_color = self.color_window_inside(vx);

        let math_layer_enabled = match main.layer {
            0..=3 => (self.cgadsub & (1 << main.layer)) != 0,
            4 => (self.cgadsub & 0x10) != 0 && main.obj_palette >= 4,
            5 => (self.cgadsub & 0x20) != 0,
            _ => false,
        };
        let mut main_c = [main.r, main.g, main.b];
        let sub_c = [sub.r, sub.g, sub.b];
        self.apply_color_math_pixel(
            &mut main_c,
            sub_c,
            math_layer_enabled,
            inside_color,
            sub_present,
        );

        let brightness = self.inidisp & 0x0F;
        let (or, og, ob) = if self.inidisp & 0x80 != 0 || brightness == 0 {
            (0u8, 0u8, 0u8)
        } else {
            (
                Self::scale_channel(main_c[0], brightness),
                Self::scale_channel(main_c[1], brightness),
                Self::scale_channel(main_c[2], brightness),
            )
        };
        (or, og, ob)
    }

    /// Dessine les dots actifs `dots` de la ligne visible `row_active`, tous
    /// les registres étant constants sur cette portion.
    pub fn render_span(&mut self, dots: Range<usize>, row_active: usize) {
        if dots.is_empty() {
            return;
        }
        // Le filtrage des bords (16:9) et la double largeur ont un état par
        // pixel : ils restent rendus dot par dot.
        let filtered = (0..4).any(|layer| {
            matches!(
                self.effective_bg_policy(layer),
                Some(BgWs::Disable | BgWs::Crop | BgWs::CropAuto)
            )
        });
        if filtered
            || (self.high_res_output && self.live_double_width())
            || row_active >= self.visible_lines
        {
            for x in dots {
                self.render_pixel(x, row_active);
            }
            return;
        }

        if self.live_screen_interlace() {
            self.interlaced_frame = true;
        }
        let mut line = [[0u8; 3]; 256];
        let line = &mut line[dots.clone()];
        self.compose_span(dots.start, row_active, line);
        if self.ts == 0 && self.inidisp & 0x80 == 0 {
            self.internal_cgram_address = 0;
        }

        let out_x = dots.start + self.frame_margin;
        let scanline = row_active + self.row_offset;
        if !self.high_res_output {
            let start = (scanline * self.width + out_x) * 3;
            if let Some(out) = self.fb.get_mut(start..start + line.len() * 3) {
                out.copy_from_slice(line.as_flattened());
            }
        } else {
            // Image standard doublée en largeur, et en hauteur sans entrelacement.
            let rows = match (self.live_screen_interlace(), self.field) {
                (true, field) => {
                    scanline * 2 + usize::from(field)..scanline * 2 + usize::from(field) + 1
                }
                (false, _) => scanline * 2..scanline * 2 + 2,
            };
            for y in rows {
                for (i, &[r, g, b]) in line.iter().enumerate() {
                    self.write_pixel(y, (out_x + i) * 2, (r, g, b));
                    self.write_pixel(y, (out_x + i) * 2 + 1, (r, g, b));
                }
            }
        }
        self.line_drawn = self.line_drawn.max(dots.end + self.frame_margin);
    }

    /// Compose les pixels natifs à partir du dot `x0`. Équivalent à
    /// [`Self::compute_standard_rgb`] pixel par pixel.
    fn compose_span(&self, x0: usize, row: usize, out: &mut [[u8; 3]]) {
        let brightness = self.inidisp & 0x0F;
        if self.inidisp & 0x80 != 0 || brightness == 0 {
            out.fill([0; 3]);
            return;
        }
        let math = |bit: u8| {
            if self.cgadsub & bit != 0 {
                PACKED_MATH
            } else {
                0
            }
        };
        let backdrop = (self.cgram[0] as Packed & 0x7FFF) | math(0x20);
        // L'écran secondaire ne se voit qu'à travers les calculs de couleur.
        let clip_mode = self.above_color_mask();
        let blending = self.below_color_mask() != 3 && self.cgadsub & 0x3F != 0;
        let ts = if blending && self.cgwsel & 2 != 0 {
            self.ts
        } else {
            0
        };
        let (mut main, mut sub) = ([backdrop; 256], [backdrop; 256]);
        let (main, sub) = (&mut main[..out.len()], &mut sub[..out.len()]);

        let mut layer_pixels = [0; 256];
        for layer in 0..5 {
            let bit = 1u8 << layer;
            if (self.tm | ts) & bit == 0 {
                continue;
            }
            let pixels = &mut layer_pixels[..out.len()];
            pixels.fill(0);
            if layer == 4 {
                self.sprite_span(x0, pixels);
            } else if self.bgmode & 7 == 7 {
                self.mode7_span(layer, x0, row, math(bit), pixels);
            } else {
                self.bg_span(layer, x0, math(bit), pixels);
            }
            let mut window = [false; 256];
            let windowed = (self.tmw | self.tsw) & bit != 0
                && self.window_span(
                    self.bg_window_group(layer),
                    self.layer_logic(layer),
                    x0,
                    &mut window,
                );
            for (screen, enabled, masked) in [
                (&mut *main, self.tm & bit != 0, self.tmw & bit != 0),
                (&mut *sub, ts & bit != 0, self.tsw & bit != 0),
            ] {
                if !enabled {
                    continue;
                }
                if windowed && masked {
                    for ((s, &p), &hidden) in screen.iter_mut().zip(&*pixels).zip(&window) {
                        *s = if hidden { *s } else { (*s).max(p) };
                    }
                } else {
                    for (s, &p) in screen.iter_mut().zip(&*pixels) {
                        *s = (*s).max(p);
                    }
                }
            }
        }

        let scale = &BRIGHTNESS[brightness as usize];
        if clip_mode == 0 && !blending {
            for (o, &p) in out.iter_mut().zip(&*main) {
                *o = unpack_color(p).map(|c| scale[c as usize]);
            }
            return;
        }
        let mut inside = [false; 256];
        self.window_span(self.wobjsel >> 4, (self.wobjlog >> 2) & 3, x0, &mut inside);
        for (i, o) in out.iter_mut().enumerate() {
            let mut color = unpack_color(main[i]);
            self.apply_color_math_pixel(
                &mut color,
                unpack_color(sub[i]),
                main[i] & PACKED_MATH != 0,
                inside[i],
                sub[i] >> 24 != 0,
            );
            *o = color.map(|c| scale[c as usize]);
        }
    }

    fn layer_logic(&self, layer: usize) -> u8 {
        if layer < 4 {
            (self.wbglog >> (layer * 2)) & 3
        } else {
            self.wobjlog & 3
        }
    }

    /// Masque de fenêtre à partir du dot `x0`. Renvoie `false`, sans toucher à
    /// `mask`, si aucune fenêtre n'est active.
    fn window_span(&self, group: u8, logic: u8, x0: usize, mask: &mut [bool; 256]) -> bool {
        if group & 0x0A == 0 {
            return false;
        }
        for (i, hidden) in mask[..256 - x0].iter_mut().enumerate() {
            *hidden = self.window_mask_eval((x0 + i) as i32, group, logic, false);
        }
        true
    }

    fn sprite_span(&self, x0: usize, out: &mut [Packed]) {
        let row = &self.sprite_row[x0 + SPRITE_X_OFFSET..];
        for (o, &packed) in out.iter_mut().zip(row) {
            if packed != 0 {
                let palette = (packed >> 4) & 7;
                let color = self.cgram[usize::from(128 + palette * 16 + (packed & 0x0F))];
                let math = self.cgadsub & 0x10 != 0 && palette >= 4;
                *o = (self.obj_rank(((packed >> 7) & 3) as u8) as Packed) << 24
                    | if math { PACKED_MATH } else { 0 }
                    | (color as Packed & 0x7FFF);
            }
        }
    }

    /// Couche de fond en modes 0 à 4 (les modes 5 et 6 passent par la haute
    /// résolution).
    fn bg_span(&self, layer: usize, x0: usize, math: Packed, out: &mut [Packed]) {
        let mode = self.bgmode & 7;
        let bpp = match (mode, layer) {
            (0, _) | (1, 2) | (4, 1) => 2,
            (1 | 2, 0 | 1) | (3, 1) => 4,
            (3 | 4, 0) => 8,
            _ => return,
        };
        let ranks = [0, 1].map(|p| (self.mode_rank(layer as u8, p) as Packed) << 24 | math);
        let direct = bpp == 8 && self.cgwsel & 1 != 0;
        let decode = |column: usize| {
            let tile = &self.layer_data[layer][column];
            let word = tile.tilemap_data;
            let palette = ((word >> 10) & 7) as u8;
            let rank = ranks[usize::from((word >> 13) & 1)];
            let base = match bpp {
                8 => 0,
                4 => palette * 16,
                _ if mode == 0 => layer as u8 * 32 + palette * 4,
                _ => palette * 4,
            };
            let mut pixels = [0; 8];
            let indexes = tile_row_colors(bpp, &tile.chr_data, word & 0x4000 != 0);
            for (pixel, color) in pixels.iter_mut().zip(indexes) {
                *pixel = if color == 0 {
                    0
                } else if direct {
                    let (r, g, b) = Self::direct_color(color, palette, false);
                    rank | pack_color(r, g, b)
                } else {
                    rank | (self.cgram[usize::from(base + color)] as Packed & 0x7FFF)
                };
            }
            pixels
        };

        let fine_scroll = usize::from(self.bg_hofs[layer] & 7);
        if self.mosaic & (1 << layer) != 0 {
            let size = usize::from(self.mosaic_size());
            let mut column = usize::MAX;
            let mut pixels = [0; 8];
            for (i, o) in out.iter_mut().enumerate() {
                let x = (x0 + i) / size * size + fine_scroll;
                if x >> 3 != column {
                    column = x >> 3;
                    pixels = decode(column);
                }
                *o = pixels[x & 7];
            }
            return;
        }
        let start = x0 + fine_scroll;
        let (first, tiles) = out.split_at_mut((8 - (start & 7)).min(out.len()));
        for (o, &p) in first.iter_mut().zip(&decode(start >> 3)[start & 7..]) {
            *o = p;
        }
        for (i, chunk) in tiles.chunks_mut(8).enumerate() {
            chunk.copy_from_slice(&decode((start >> 3) + 1 + i)[..chunk.len()]);
        }
    }

    fn mode7_span(&self, layer: usize, x0: usize, row: usize, math: Packed, out: &mut [Packed]) {
        let extbg = self.setini & 0x40 != 0;
        if layer > 1 || (layer == 1 && !extbg) {
            return;
        }
        let m7 = self.mode7_line(row);
        let ranks = [0, 1].map(|p| (self.mode_rank(layer as u8, p) as Packed) << 24 | math);
        let direct = layer == 0 && self.cgwsel & 1 != 0;
        let (mut x, mut y) = m7.position(x0 as i32);
        for o in out {
            let pixel = self.mode7_pixel(x >> 8, y >> 8);
            x = x.wrapping_add(m7.x_step);
            y = y.wrapping_add(m7.y_step);
            let (color, rank) = match layer {
                0 => (pixel, ranks[0]),
                _ => (pixel & 0x7F, ranks[usize::from(pixel >> 7)]),
            };
            if color == 0 {
                continue;
            }
            *o = rank
                | if direct {
                    let (r, g, b) = Self::direct_color(color, 0, true);
                    pack_color(r, g, b)
                } else {
                    self.cgram[usize::from(color)] as Packed & 0x7FFF
                };
        }
    }

    /// Calcule le(s) pixel(s) d'un dot actif de la ligne visible et l'écrit
    /// dans le framebuffer (256×239 ou 512×478 selon le mode hi-res/interlace).
    pub fn render_pixel(&mut self, x: usize, row_active: usize) {
        if row_active >= self.visible_lines || x >= 256 {
            return;
        }
        if self.live_screen_interlace() {
            self.interlaced_frame = true;
        }
        let margin = self.frame_margin;
        if !self.high_res_output {
            let rgb = self.compute_standard_rgb(x, row_active);
            if self.ts == 0 && self.inidisp & 0x80 == 0 {
                self.internal_cgram_address = 0;
            }
            let row = row_active + self.row_offset;
            self.write_pixel(row, x + margin, rgb);
            self.line_drawn = self.line_drawn.max(x + margin + 1);
            return;
        }
        let double_width = self.live_double_width();
        let interlace = self.live_screen_interlace();
        if double_width {
            self.render_hires_dot(x, row_active);
            if x == 255 && margin > 0 {
                for i in 0..margin {
                    let vx = 256 + i as i32;
                    self.render_wide_hires_dot(vx, row_active, 256 + margin + i, false);
                }
            }
        } else {
            // Entrelacement ou pseudo hi-res sans double largeur : image
            // standard dupliquée horizontalement (et verticalement si non
            // entrelacé, comme ApplyHiResMode de Mesen).
            let rgb = self.compute_standard_rgb(x, row_active);
            if self.ts == 0 && self.inidisp & 0x80 == 0 {
                self.internal_cgram_address = 0;
            }
            let scanline = row_active + self.row_offset;
            let y0 = scanline * 2;
            let out_dot = x + margin;
            if interlace {
                let y = y0 + if self.field { 1 } else { 0 };
                self.write_pixel(y, out_dot * 2, rgb);
                self.write_pixel(y, out_dot * 2 + 1, rgb);
            } else {
                for y in [y0, y0 + 1] {
                    self.write_pixel(y, out_dot * 2, rgb);
                    self.write_pixel(y, out_dot * 2 + 1, rgb);
                }
            }
        }
        self.line_drawn = self.line_drawn.max(x + margin + 1);
    }
}

/// Pixel composé : rang de priorité (bits 24-31, 0 = fond), participation aux
/// calculs de couleur (bit 16) et couleur 15 bits. Les rangs des couches étant
/// tous différents, le pixel visible est simplement le maximum.
type Packed = u32;
const PACKED_MATH: Packed = 1 << 16;

/// Canal 8 bits par luminosité puis canal 5 bits.
const BRIGHTNESS: [[u8; 32]; 16] = {
    let mut table = [[0; 32]; 16];
    let mut i = 0;
    while i < 16 * 32 {
        table[i / 32][i % 32] = Ppu::scale_channel((i % 32) as u8, (i / 32) as u8);
        i += 1;
    }
    table
};

fn pack_color(r: u8, g: u8, b: u8) -> Packed {
    r as Packed | (g as Packed) << 5 | (b as Packed) << 10
}

fn unpack_color(p: Packed) -> [u8; 3] {
    [
        p as u8 & 0x1F,
        (p >> 5) as u8 & 0x1F,
        (p >> 10) as u8 & 0x1F,
    ]
}

/// Étale les bits d'un octet de plan sur huit pixels, de gauche à droite.
const PLANE_SPREAD: [u64; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut bit = 0;
        while bit < 8 {
            if i & (0x80 >> bit) != 0 {
                table[i] |= 1 << (8 * bit);
            }
            bit += 1;
        }
        i += 1;
    }
    table
};

/// Couleurs des huit pixels d'une ligne de tuile, de gauche à droite.
fn tile_row_colors(bpp: u8, chr_data: &[u16; 4], hmirror: bool) -> [u8; 8] {
    let mut row = 0u64;
    for (g, word) in chr_data.iter().take(bpp as usize / 2).enumerate() {
        let [low, high] = word.to_le_bytes();
        row |= PLANE_SPREAD[low as usize] << (2 * g);
        row |= PLANE_SPREAD[high as usize] << (2 * g + 1);
    }
    if hmirror {
        row.to_be_bytes()
    } else {
        row.to_le_bytes()
    }
}

fn tile_pixel_color_off(bpp: u8, chr_data: &[u16; 4], offset: usize, shift: u32) -> u8 {
    let mut color = 0u8;
    let groups = match bpp {
        2 => 1,
        4 => 2,
        _ => 4,
    };
    for g in 0..groups {
        let w = chr_data.get(offset + g).copied().unwrap_or(0);
        color |= (((w >> shift) & 1) as u8) << (g * 2);
        color |= (((w >> (shift + 8)) & 1) as u8) << (g * 2 + 1);
    }
    color
}

fn tile_pixel_color(bpp: u8, chr_data: &[u16; 4], shift: u32) -> u8 {
    let mut color = 0u8;
    let groups = match bpp {
        2 => 1,
        4 => 2,
        _ => 4,
    };
    for (g, &w) in chr_data.iter().take(groups).enumerate() {
        color |= (((w >> shift) & 1) as u8) << (g * 2);
        color |= (((w >> (shift + 8)) & 1) as u8) << (g * 2 + 1);
    }
    color
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Region;
    use crate::widescreen::{
        BgWs, WidescreenConfig, WorldTileProvider, WsIgnoreWindow, WsMarker, WsMarkerKind, WsMode,
        WsObj,
    };
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// Le rendu par portions doit être identique au rendu dot par dot, quels
    /// que soient les registres et le découpage de la ligne.
    #[test]
    fn rendu_par_portions_identique_au_rendu_par_dot() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 16) as u32
        };
        let configs = [
            None,
            Some(WidescreenConfig::default()),
            Some(WidescreenConfig {
                mode: WsMode::All,
                stretch_window: true,
                ignore_window: WsIgnoreWindow::All,
                bg: [BgWs::On, BgWs::Crop, BgWs::CropAuto, BgWs::Disable],
                ..WidescreenConfig::default()
            }),
            Some(WidescreenConfig {
                mode: WsMode::All,
                bg: [BgWs::On; 4],
                ..WidescreenConfig::default()
            }),
        ];
        let mut lit = 0;
        for case in 0..60 {
            let mut ppu = Ppu::new(Region::Ntsc);
            if let Some(config) = &configs[case % configs.len()] {
                ppu.set_widescreen_config(config.clone());
                ppu.set_widescreen(true);
            }
            ppu.setini = if rnd() % 3 == 0 { rnd() as u8 } else { 0 };
            ppu.bgmode = rnd() as u8;
            ppu.field = rnd() & 1 != 0;
            ppu.begin_frame(224, false);
            if rnd() % 4 == 0 {
                // Changement de mode en cours de trame.
                ppu.setini ^= rnd() as u8 & 0x49;
                ppu.bgmode = rnd() as u8;
            }
            for word in ppu.vram.iter_mut() {
                *word = (rnd() & rnd()) as u16;
            }
            for color in ppu.cgram.iter_mut() {
                *color = rnd() as u16 & 0x7FFF;
            }
            for layer in &mut ppu.layer_data {
                for tile in layer.iter_mut() {
                    tile.tilemap_data = rnd() as u16;
                    for word in &mut tile.chr_data {
                        *word = (rnd() & rnd()) as u16;
                    }
                }
            }
            let row = (rnd() % 224) as usize;
            ppu.prepare_line(row as u16 + 1, row);
            for pixel in ppu.sprite_row.iter_mut() {
                if rnd() % 3 == 0 {
                    *pixel = (rnd() & 0x1F0) as u16 | (1 + rnd() % 15) as u16;
                }
            }
            for _ in 0..1 + rnd() % 3 {
                ppu.inidisp = if rnd() % 8 == 0 {
                    rnd() as u8
                } else {
                    1 + (rnd() % 15) as u8
                };
                ppu.mosaic = if rnd() & 1 == 0 { rnd() as u8 } else { 0 };
                for hofs in &mut ppu.bg_hofs {
                    *hofs = rnd() as u16 & 0x3FF;
                }
                (ppu.tm, ppu.ts) = (rnd() as u8 & 0x1F, rnd() as u8 & 0x1F);
                (ppu.tmw, ppu.tsw) = (rnd() as u8 & 0x1F, rnd() as u8 & 0x1F);
                (ppu.w12sel, ppu.w34sel) = (rnd() as u8, rnd() as u8);
                (ppu.wobjsel, ppu.wbglog, ppu.wobjlog) = (rnd() as u8, rnd() as u8, rnd() as u8);
                for bound in &mut ppu.wh {
                    *bound = rnd() as u8;
                }
                (ppu.cgwsel, ppu.cgadsub) = (rnd() as u8, rnd() as u8);
                ppu.coldata = [rnd(), rnd(), rnd()].map(|c| c as u8 & 0x1F);
                ppu.m7sel = rnd() as u8;
                let shift = rnd() % 8;
                for coefficient in &mut ppu.m7 {
                    *coefficient = rnd() as i16 >> shift;
                }
                (ppu.m7x, ppu.m7y) = (rnd() as i16, rnd() as i16);

                let mut reference = ppu.clone();
                let mut x = (rnd() % 64) as usize;
                let start = x;
                while x < 256 {
                    let end = (x + 1 + (rnd() % 200) as usize).min(256);
                    ppu.render_span(x..end, row);
                    x = end;
                }
                for x in start..256 {
                    reference.render_pixel(x, row);
                }
                if let Some(i) = (0..ppu.fb.len()).find(|&i| ppu.fb[i] != reference.fb[i]) {
                    panic!(
                        "cas {case} : octet {i} (ligne {row}, mode {}, hi-res {})",
                        ppu.bgmode & 7,
                        ppu.high_res_output
                    );
                }
                assert_eq!(ppu.line_drawn, reference.line_drawn, "cas {case}");
                assert_eq!(ppu.interlaced_frame, reference.interlaced_frame);
                assert_eq!(ppu.internal_cgram_address, reference.internal_cgram_address);
                lit += ppu.fb.iter().filter(|&&byte| byte != 0).count();
            }
        }
        assert!(lit > 30_000, "scènes de test trop vides : {lit}");
    }

    /// Fournisseur de test C5 : table monde explicite + compteurs d'appels
    /// et journal des coordonnées demandées.
    #[derive(Debug)]
    struct TestWorldProvider {
        tiles: Mutex<HashMap<(usize, i32, i32), u16>>,
        calls: AtomicUsize,
        log: Mutex<Vec<(usize, i32, i32)>>,
    }

    impl TestWorldProvider {
        fn new() -> Self {
            Self {
                tiles: Mutex::new(HashMap::new()),
                calls: AtomicUsize::new(0),
                log: Mutex::new(Vec::new()),
            }
        }
        fn insert(&self, layer: usize, tx: i32, ty: i32, word: u16) {
            self.tiles.lock().unwrap().insert((layer, tx, ty), word);
        }
        fn remove(&self, layer: usize, tx: i32, ty: i32) {
            self.tiles.lock().unwrap().remove(&(layer, tx, ty));
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::Relaxed)
        }
        fn take_log(&self) -> Vec<(usize, i32, i32)> {
            std::mem::take(&mut *self.log.lock().unwrap())
        }
    }

    impl WorldTileProvider for TestWorldProvider {
        fn tile_word(&self, layer: usize, tile_x: i32, tile_y: i32) -> Option<u16> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.log.lock().unwrap().push((layer, tile_x, tile_y));
            self.tiles
                .lock()
                .unwrap()
                .get(&(layer, tile_x, tile_y))
                .copied()
        }
    }

    fn install_test_provider(ppu: &mut Ppu) -> Arc<TestWorldProvider> {
        let prov = Arc::new(TestWorldProvider::new());
        ppu.set_world_tile_provider(Some(prov.clone()));
        prov
    }

    /// Scène synthétique mode 1, BG1 4bpp 64 tuiles, tilemap VRAM vide
    /// (transparente) et CHR connues :
    /// tuile 0 = couleur 1, tuile 1 = couleur 2, tuile 2 = transparente,
    /// tuile 3 = moitié gauche seulement (pour tester HFLIP).
    /// Palette 0/1 color 1 : rouge/vert ; palette 2 color 1 : cyan.
    fn provider_bg_scene(width: u16) -> Ppu {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1;
        ppu.bgsc[0] = 0x11; // tilemap 0x1000, 64 tuiles
        ppu.bg_nba[0] = 0;
        ppu.tm = 0x01;
        ppu.inidisp = 0x0F;
        ppu.cur_scanline = 0;
        ppu.cgram[0] = 0x7C00; // backdrop bleu
        ppu.cgram[1] = 0x001F; // palette 0, couleur 1 : rouge
        ppu.cgram[2] = 0x03E0; // palette 0, couleur 2 : vert
        ppu.cgram[17] = 0x03E0; // palette 1, couleur 1 : vert
        ppu.cgram[33] = 0x7FE0; // palette 2, couleur 1 : cyan
        ppu.vram[0] = 0x00FF; // tuile 0, plan 0 plein -> couleur 1
        ppu.vram[16 + 8] = 0x00FF; // tuile 1, plan 1 plein -> couleur 2
        ppu.vram[3 * 16] = 0x000F; // tuile 3, moitié gauche -> couleur 1
        ppu.vram[4 * 16] = 0x00FF; // tuile 4, ligne 0 toute couleur 1
        ppu.vram[4 * 16 + 7] = 0xFF00; // tuile 4, ligne 7 toute couleur 2
        for w in &mut ppu.vram[0x1000..0x1800] {
            *w = 2; // tilemap native : tuile 2 transparente
        }
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            width,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            ..WidescreenConfig::default()
        });
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        ppu
    }

    /// Scène synthétique sprite : backdrop bleu, tuile 0 pleine couleur 1
    /// (rouge en palette 0, vert en palette 1), OBJ seuls, luminosité max.
    fn sprite_scene(mode: WsMode, sprites: WsObj) -> Ppu {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1;
        ppu.obsel = 0;
        ppu.tm = 0x10; // OBJ seulement
        ppu.inidisp = 0x0F;
        ppu.cgram[0] = 0x7C00; // backdrop bleu (5 bits)
        ppu.cgram[128 + 1] = 0x001F; // palette 0, couleur 1 : rouge
        ppu.cgram[128 + 16 + 1] = 0x03E0; // palette 1, couleur 1 : vert
        ppu.cgram[128 + 64 + 1] = 0x03FF; // palette 4, couleur 1 : cyan
        ppu.vram[0] = 0x00FF; // tuile 0 : plan 0 plein sur 8 px
        ppu.vram[8] = 0;
        // Parquer les 128 entrées OAM hors écran (y = 240) pour que seuls les
        // sprites placés par le test existent.
        for i in 0..128 {
            ppu.oam[i * 4 + 1] = 0xF0;
        }
        ppu.set_widescreen_config(WidescreenConfig {
            mode,
            sprites,
            ..WidescreenConfig::default()
        });
        ppu.set_widescreen(true);
        ppu
    }

    /// Place un sprite 8×8 (tuile 0, priorité 3) à la position X OAM 9 bits
    /// `x9`, palette `palette` (bits 1–3 des flags), sur la ligne y.
    fn place_sprite(ppu: &mut Ppu, index: usize, x9: u16, palette: u8) {
        let base = index * 4;
        ppu.oam[base] = (x9 & 0xFF) as u8;
        ppu.oam[base + 1] = 0;
        ppu.oam[base + 2] = 0;
        ppu.oam[base + 3] = (palette << 1) | 0x30;
        if x9 & 0x100 != 0 {
            ppu.oam[0x200 + (index >> 2)] |= 1 << ((index & 3) * 2);
        }
    }

    /// Exécute évaluation + fetch + rendu complet de la ligne 0 et renvoie
    /// les pixels RGB de la ligne produite (largeur = `ppu.width`).
    fn render_sprite_line(ppu: &mut Ppu) -> Vec<(u8, u8, u8)> {
        ppu.begin_frame(224, false);
        ppu.cur_scanline = 0;
        ppu.oamadd_h = 0;
        ppu.oam_internal = 0;
        ppu.line_tick(0, 340);
        ppu.finish_scanline(0);
        ppu.prepare_line(1, 0);
        for x in 0..256 {
            ppu.render_pixel(x, 0);
        }
        let row = ppu.row_offset;
        let w = ppu.width;
        (0..w)
            .map(|col| {
                let off = (row * w + col) * 3;
                (ppu.fb[off], ppu.fb[off + 1], ppu.fb[off + 2])
            })
            .collect()
    }

    const RED: (u8, u8, u8) = (0xFF, 0x00, 0x00);
    const GREEN: (u8, u8, u8) = (0x00, 0xFF, 0x00);
    const BLUE: (u8, u8, u8) = (0x00, 0x00, 0xFF);

    #[test]
    fn decode_oam_x_widescreen_ring_and_native_signed() {
        // Widescreen : 0..383 positifs, 384..511 -> -128..-1.
        for ranked in [(true, 0u8, 256i16), (true, 47, 303), (false, 200, 200)] {
            assert_eq!(super::Ppu::decode_oam_x(ranked.0, ranked.1, true), ranked.2);
        }
        for ranged in [(true, 128u8, -128i16), (true, 160, -96), (true, 255, -1)] {
            assert_eq!(super::Ppu::decode_oam_x(ranged.0, ranged.1, true), ranged.2);
        }
        assert_eq!(super::Ppu::decode_oam_x(true, 127, true), 383);
        // Natif : interprétation signée historique (parité Mesen).
        assert_eq!(super::Ppu::decode_oam_x(true, 0, false), -256);
        assert_eq!(super::Ppu::decode_oam_x(true, 128, false), -128);
        assert_eq!(super::Ppu::decode_oam_x(true, 255, false), -1);
        assert_eq!(super::Ppu::decode_oam_x(false, 200, false), 200);
    }

    /// Vérifie que `row[range]` vaut `expected` (indices de ligne écran).
    fn assert_span(
        row: &[(u8, u8, u8)],
        range: std::ops::Range<usize>,
        expected: (u8, u8, u8),
        what: &str,
    ) {
        for (i, &px) in row.iter().enumerate().take(range.end).skip(range.start) {
            assert_eq!(px, expected, "{what} x={i}");
        }
    }

    /// Vérifie que toute la ligne vaut `expected`.
    fn assert_all(row: &[(u8, u8, u8)], expected: (u8, u8, u8), what: &str) {
        for (i, &px) in row.iter().enumerate() {
            assert_eq!(px, expected, "{what} x={i}");
        }
    }

    /// Scène BG1 synthétique (BGMODE 1, 4 bpp, tuiles 8×8, CHR à 0x0000,
    /// tilemap à 0x1000) : tuile 0 = couleur 1 (rouge), tuile 1 = couleur 2
    /// (noire), tuile 2 = transparente ; backdrop bleu. `bgsc` choisit 0x10
    /// (32 tuiles) ou 0x11 (64 tuiles).
    fn bg_scene(bgsc: u8, hofs: u16, vofs: u16) -> Ppu {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1;
        ppu.bgsc[0] = bgsc;
        ppu.bg_nba[0] = 0;
        ppu.bg_hofs[0] = hofs;
        ppu.bg_vofs[0] = vofs;
        ppu.tm = 0x01;
        ppu.inidisp = 0x0F;
        ppu.cgram[0] = 0x7C00; // backdrop bleu
        ppu.cgram[1] = 0x001F; // couleur 1 : rouge
        ppu.cgram[2] = 0x0000; // couleur 2 : noire
        ppu.vram[0] = 0x00FF; // tuile 0, plan 0 : couleur 1 sur la ligne 0
        ppu.vram[16 + 8] = 0x00FF; // tuile 1, plan 1 : couleur 2 (noire)
        // Tilemap ligne 0 : toutes les colonnes = tuile 0 (rouge).
        for col in 0..64usize {
            ppu.vram[0x1000 + col] = 0;
        }
        ppu
    }

    /// Renseigne la tuile de la ligne 0 de tilemap pour la colonne `col`.
    fn set_map_col(ppu: &mut Ppu, col: usize, tile: u16) {
        ppu.vram[0x1000 + col] = tile;
    }

    /// Remplit le cache de prélecture BG de la ligne 0 (pour `sample_bg` /
    /// `compute_standard_rgb`).
    fn prefetch_bg_line(ppu: &mut Ppu) {
        ppu.cur_scanline = 0;
        ppu.h_offset = 0;
        ppu.v_offset = 0;
        ppu.fetch_bg_start = 0;
        ppu.fetch_bg_end = 0;
        ppu.fetch_bg_to(263);
    }

    /// Configuration `mode = All` avec seule la politique BG1 choisie.
    fn all_bg1(policy: BgWs) -> WidescreenConfig {
        WidescreenConfig {
            mode: WsMode::All,
            bg: [policy, BgWs::Off, BgWs::Off, BgWs::Off],
            ..WidescreenConfig::default()
        }
    }

    #[test]
    fn safe_sprite_overflows_from_native_into_right_margin() {
        // Sprite à x=252 (252..259) : safe le garde car il intersecte la
        // zone native, et ses pixels débordent dans la marge droite (marge 48,
        // dot virtuel 256..259 -> index 48+256.. dans la ligne de 352 px).
        let mut ppu = sprite_scene(WsMode::All, WsObj::Safe);
        place_sprite(&mut ppu, 0, 252, 0);
        let row = render_sprite_line(&mut ppu);
        assert_eq!(row.len(), 352);
        assert_span(&row, 48 + 252..48 + 260, RED, "safe débord");
        assert_eq!(row[48 + 251], BLUE);
        assert_eq!(row[48 + 260], BLUE);
    }

    #[test]
    fn safe_sprite_entirely_in_margin_is_absent_unsafe_present() {
        // Sprite à x=260..267 (entièrement dans la marge droite).
        let mut safe = sprite_scene(WsMode::All, WsObj::Safe);
        place_sprite(&mut safe, 0, 260, 0);
        let row = render_sprite_line(&mut safe);
        assert_all(&row, BLUE, "safe");

        let mut unsafe_ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        place_sprite(&mut unsafe_ppu, 0, 260, 0);
        let row = render_sprite_line(&mut unsafe_ppu);
        assert_span(&row, 48 + 260..48 + 268, RED, "unsafe");
        assert_eq!(row[48 + 259], BLUE);
        assert_eq!(row[48 + 268], BLUE);
    }

    #[test]
    fn unsafe_sprite_in_left_margin_and_safe_absent() {
        // x9=384 -> x=-128 (marge gauche max) ; x9=504 -> x=-8 (8..-1).
        let mut safe = sprite_scene(WsMode::All, WsObj::Safe);
        place_sprite(&mut safe, 0, 504, 0);
        let row = render_sprite_line(&mut safe);
        assert_all(&row, BLUE, "safe");

        let mut unsafe_ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        place_sprite(&mut unsafe_ppu, 0, 504, 0);
        let row = render_sprite_line(&mut unsafe_ppu);
        // Dot virtuel -8..-1 -> index de ligne 48-8 .. 47.
        assert_span(&row, 40..48, RED, "unsafe gauche");
        assert_eq!(row[39], BLUE);
        assert_eq!(row[48], BLUE);

        // Mapping gauche x9=416 -> -96 : entièrement hors zone visible (marge 48).
        let mut far = sprite_scene(WsMode::All, WsObj::Unsafe);
        place_sprite(&mut far, 0, 416, 0);
        let row = render_sprite_line(&mut far);
        assert_all(&row, BLUE, "hors zone");
    }

    #[test]
    fn unsafe_sprite_straddling_left_native_edge() {
        // x9=508 -> x=-4 : pixels -4..3 ; unsafe déborde à gauche, clip coupe.
        let mut unsafe_ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        place_sprite(&mut unsafe_ppu, 0, 508, 0);
        let row = render_sprite_line(&mut unsafe_ppu);
        assert_span(&row, 44..52, RED, "unsafe chevauche");
        assert_eq!(row[43], BLUE);
        assert_eq!(row[52], BLUE);

        let mut clip = sprite_scene(WsMode::All, WsObj::Clip);
        place_sprite(&mut clip, 0, 508, 0);
        let row = render_sprite_line(&mut clip);
        assert_span(&row, 48..52, RED, "clip");
        assert_span(&row, 44..48, BLUE, "clip gauche");
    }

    #[test]
    fn clip_cuts_sprite_at_native_bounds() {
        // Sprite 252..259 : clip ne rend que 252..255, pas la marge.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Clip);
        place_sprite(&mut ppu, 0, 252, 0);
        let row = render_sprite_line(&mut ppu);
        assert_span(&row, 48 + 252..48 + 256, RED, "clip centre");
        assert_span(&row, 48 + 256..48 + 260, BLUE, "clip marge");
        // Sprite entièrement en marge : absent en clip.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Clip);
        place_sprite(&mut ppu, 0, 260, 0);
        let row = render_sprite_line(&mut ppu);
        assert_all(&row, BLUE, "clip entièrement marge");
    }

    #[test]
    fn mode7_default_clips_sprites_outside_mode7_scenes() {
        // Mode par défaut (Mode 7) : une scène Mode 1 n'étend pas les sprites
        // (clip implicite façon bsnes-hd wsOverride -> wsobj 3).
        let mut ppu = sprite_scene(WsMode::Mode7, WsObj::Safe);
        ppu.bgmode = 1;
        place_sprite(&mut ppu, 0, 252, 0);
        let row = render_sprite_line(&mut ppu);
        assert_span(&row, 48 + 252..48 + 256, RED, "centre");
        assert_span(
            &row,
            48 + 256..48 + 260,
            BLUE,
            "marge non étirée hors Mode 7",
        );
        // En scène Mode 7 (bgmode=7), safe déborde dans la marge droite.
        let mut ppu = sprite_scene(WsMode::Mode7, WsObj::Safe);
        ppu.bgmode = 7;
        place_sprite(&mut ppu, 0, 252, 0);
        let row = render_sprite_line(&mut ppu);
        assert_span(&row, 48 + 252..48 + 260, RED, "Mode 7");
    }

    #[test]
    fn sprite_priority_palette_and_color_math_in_margin() {
        // Deux sprites superposés en marge droite (x=260) : l'index OAM le plus
        // petit gagne, avec sa palette.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        place_sprite(&mut ppu, 0, 260, 0); // rouge
        place_sprite(&mut ppu, 1, 260, 1); // vert, écrasé par le sprite 0
        let row = render_sprite_line(&mut ppu);
        assert_span(&row, 48 + 260..48 + 268, RED, "priorité OAM");
        // Sprite seul en palette 1 -> vert.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        place_sprite(&mut ppu, 1, 260, 1);
        let row = render_sprite_line(&mut ppu);
        assert_span(&row, 48 + 260..48 + 268, GREEN, "palette");

        // Color math OBJ : palette >= 4 active (0x10), ajout de COLDATA rouge 8.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.cgram[128 + 64 + 1] = 0x0010; // rouge 5 bits = 16
        ppu.cgadsub = 0x10; // math activé pour OBJ, addition, sans halve
        ppu.cgwsel = 0;
        ppu.coldata = [8, 0, 0];
        place_sprite(&mut ppu, 0, 260, 4);
        let row = render_sprite_line(&mut ppu);
        // (16 + 8) = 24 -> scale_channel(24, 15) = 24<<3 | 24>>2 = 198.
        assert_span(&row, 48 + 260..48 + 268, (198, 0, 0), "color math");
    }

    #[test]
    fn sprite_scanline_limit_is_32_including_margins() {
        // 32 sprites en marge (rouge, x=260) + un 33e à x=290 (vert) : le 33e
        // est ignoré (limite 32/scanline), range_over est armé.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        for i in 0..32 {
            place_sprite(&mut ppu, i, 260, 0);
        }
        place_sprite(&mut ppu, 32, 290, 1);
        assert_eq!(ppu.oam[32 * 4], 34); // low byte de 290
        let row = render_sprite_line(&mut ppu);
        assert_span(&row, 48 + 260..48 + 268, RED, "32 sprites");
        assert_span(&row, 48 + 290..48 + 298, BLUE, "33e sprite ignoré");
        assert!(ppu.range_over, "range_over doit être armé");
    }

    #[test]
    fn hires_mode5_sprites_in_right_margin() {
        // Mode 5 (hi-res 512 dots, 704 px en 16:9) : un sprite à x=252 déborde
        // en marge droite (dots 256..259). Chaque dot hi-res produit deux
        // pixels : sous-écran (pair) puis écran principal (impair) ; l'OBJ
        // actif (tm=0x10) n'alimente que le principal.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Safe);
        ppu.bgmode = 5;
        place_sprite(&mut ppu, 0, 252, 0);
        let row = render_sprite_line(&mut ppu);
        assert_eq!(row.len(), 704);
        let start = 252 * 2 + 96;
        let end = 260 * 2 + 96;
        for (i, pair) in row[start..end].chunks(2).enumerate() {
            assert_eq!(pair[0], BLUE, "sous-écran dot {}", 252 + i);
            assert_eq!(pair[1], RED, "principal dot {}", 252 + i);
        }
        assert_eq!(row[251 * 2 + 97], BLUE);
        assert_eq!(row[260 * 2 + 97], BLUE);
    }

    #[test]
    fn native_4_3_sprite_behaviour_is_unchanged() {
        // Marge nulle : décodage signé historique, aucun pixel dans les buffers
        // étendus.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.set_widescreen(false);
        // x9=508 -> décodage signé -4 : pixels 0..3 rendus dans la zone native.
        place_sprite(&mut ppu, 0, 508, 0);
        let row = render_sprite_line(&mut ppu);
        assert_eq!(row.len(), 256);
        assert_span(&row, 0..4, RED, "natif");
        assert_eq!(row[4], BLUE);
        // x9=504 -> -8 : entièrement hors écran à gauche, rien de rendu.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.set_widescreen(false);
        place_sprite(&mut ppu, 0, 504, 0);
        let row = render_sprite_line(&mut ppu);
        assert_all(&row, BLUE, "natif hors écran");
        // Cas historique x9=256 (-256) : toujours traité comme avant.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.set_widescreen(false);
        place_sprite(&mut ppu, 0, 256, 0);
        let row = render_sprite_line(&mut ppu);
        assert_all(&row, BLUE, "quirk -256 natif");
    }

    /// Configuration widescreen A5 (fenêtres) pour les tests.
    fn ws_window_config(ignore: WsIgnoreWindow, fallback_x: u8, stretch: bool) -> WidescreenConfig {
        WidescreenConfig {
            ignore_window: ignore,
            fallback_x,
            stretch_window: stretch,
            ..WidescreenConfig::default()
        }
    }

    #[test]
    fn ignore_window_modes_on_margins() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.wh[0] = 100;
        ppu.wh[1] = 150; // fenêtre 1 : 100..150
        ppu.w12sel = 0x02; // BG1 : fenêtre 1 activée, non inversée
        ppu.wbglog = 0;
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::None, 128, false));
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), WIDESCREEN_MARGIN);

        // i=None : la marge utilise le pixel natif le plus proche (255 à droite,
        // 0 à gauche), donc hors de 100..150 -> pas de masque.
        assert!(!ppu.layer_win_mask_at(0, 260, 2));
        assert!(!ppu.layer_win_mask_at(0, -10, 2));
        // Le centre garde la fenêtre native : 120 est dans 100..150.
        assert!(ppu.layer_win_mask_at(0, 120, 2));

        // i=Outside avec aboveMask=2 (outside) : repli fallback_x=128 -> dans
        // la fenêtre -> masque actif dans les marges.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::Outside, 128, false));
        assert!(ppu.layer_win_mask_at(0, 260, 2));
        assert!(ppu.layer_win_mask_at(0, -10, 2));
        // fallback_x=40 : hors fenêtre -> pas de masque.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::Outside, 40, false));
        assert!(!ppu.layer_win_mask_at(0, 260, 2));
        // Masques 1 (inside) et 3 (never) : non ignorés par Outside.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::Outside, 128, false));
        assert!(!ppu.layer_win_mask_at(0, 260, 1));
        assert!(!ppu.layer_win_mask_at(0, 260, 3));

        // i=OutsideAlways : masques 0 (always) et 2 ignorés, pas 1 ni 3.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::OutsideAlways, 128, false));
        assert!(ppu.layer_win_mask_at(0, 260, 0));
        assert!(ppu.layer_win_mask_at(0, 260, 2));
        assert!(!ppu.layer_win_mask_at(0, 260, 1));
        assert!(!ppu.layer_win_mask_at(0, 260, 3));

        // i=All : tous les masques ignorés dans les marges.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::All, 128, false));
        for mask in 0..4u8 {
            assert!(ppu.layer_win_mask_at(0, 260, mask), "mask {mask}");
        }

        // Le centre n'est jamais ignoré, même i=All + fallback 40.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::All, 40, false));
        assert!(ppu.layer_win_mask_at(0, 120, 2));
        assert!(!ppu.layer_win_mask_at(0, 20, 2));

        // Écrans principal/secondaire indépendants : above=inside (non ignoré
        // par Outside), below=outside (ignoré).
        ppu.cgwsel = (1 << 6) | (2 << 4);
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::Outside, 128, false));
        assert!(!ppu.layer_win_mask_at(0, 260, ppu.above_color_mask()));
        assert!(ppu.layer_win_mask_at(0, 260, ppu.below_color_mask()));
    }

    #[test]
    fn ignore_window_bg_and_color_windows_end_to_end() {
        // Fenêtre BG1 sur l'écran principal (TMW) + aboveMask=2 (outside) :
        // en marge, i=Outside -> évaluée à fallback_x (128, dans 100..150 ->
        // couche masquée -> backdrop bleu) ; fallback 40 ou i=None (255 natif)
        // -> hors fenêtre -> couche visible (rouge).
        let all_on = |ignore, fallback_x| WidescreenConfig {
            mode: WsMode::All,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            ignore_window: ignore,
            fallback_x,
            ..WidescreenConfig::default()
        };
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.w12sel = 0x02;
        ppu.wh[0] = 100;
        ppu.wh[1] = 150;
        ppu.tmw = 0x01;
        ppu.cgwsel = 2 << 6; // aboveMask = outside
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::Outside, 128));
        ppu.begin_frame(224, false);
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        assert_eq!(ppu.compute_wide_rgb(-10, 0), BLUE);
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::Outside, 40));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::None, 128));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        // Centre : jamais ignoré (120 dans 100..150 -> masqué -> bleu).
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::All, 40));
        assert_eq!(ppu.compute_wide_rgb(120, 0), BLUE);
        assert_eq!(ppu.compute_wide_rgb(200, 0), RED);

        // Fenêtre couleur (WOBJSEL bit 5) + clip aboveMask=2 : à l'intérieur
        // de la fenêtre le pixel est noirci ; en marge, le repli 128 (dans la
        // fenêtre) noircit, fallback 40 ou i=None (255) laisse le rouge.
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.wobjsel = 0x20; // fenêtre 1 activée pour la couleur
        ppu.wobjlog = 0;
        ppu.wh[0] = 100;
        ppu.wh[1] = 150;
        ppu.cgwsel = 2 << 6;
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::Outside, 128));
        ppu.begin_frame(224, false);
        assert_eq!(ppu.compute_wide_rgb(260, 0), (0, 0, 0));
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::Outside, 40));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::None, 128));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        ppu.set_widescreen_config(all_on(WsIgnoreWindow::All, 40));
        assert_eq!(ppu.compute_wide_rgb(120, 0), (0, 0, 0));
        assert_eq!(ppu.compute_wide_rgb(200, 0), RED);
    }

    #[test]
    fn stretch_window_s2_coordinates() {
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.wh[0] = 64;
        ppu.wh[1] = 192; // fenêtre native 64..192
        ppu.set_widescreen(true);

        // S off : bornes 64..192 dans l'espace virtuel.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::None, 128, false));
        ppu.begin_frame(224, false);
        assert!(ppu.window_inside_eval(100, 0, false));
        assert!(!ppu.window_inside_eval(200, 0, false));

        // S2 : f(x)=2x−128 -> bornes virtuelles 2*64−128=0 .. 2*192−128=256.
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::None, 128, true));
        assert!(ppu.window_inside_eval(10, 0, false));
        assert!(ppu.window_inside_eval(200, 0, false));
        assert!(ppu.window_inside_eval(256, 0, false));
        assert!(!ppu.window_inside_eval(-1, 0, false));
        assert!(!ppu.window_inside_eval(257, 0, false));
        // Marge : non ignorée -> coordonnée virtuelle vx (pas de clamp).
        assert!(ppu.window_inside_eval(256, 0, false));

        // S2 + ignore : le repli fallback_x est comparé aux bornes étirées.
        // Fenêtre 192..255 -> bornes étirées 256..382 ; fallback 100 -> dehors.
        ppu.wh[0] = 192;
        ppu.wh[1] = 255;
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::All, 100, true));
        assert!(!ppu.window_inside_eval(300, 0, true));
        assert!(!ppu.window_inside_eval(100, 0, false));
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::None, 100, true));
        assert!(ppu.window_inside_eval(300, 0, false));
        assert!(ppu.window_inside_eval(256, 0, false));
        assert!(!ppu.window_inside_eval(255, 0, false));

        // End-to-end BG1 masqué par la fenêtre étirée 0..256 :
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.tmw = 0x01;
        ppu.w12sel = 0x02;
        ppu.wh[0] = 64;
        ppu.wh[1] = 192;
        ppu.cgwsel = 2 << 6;
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            ignore_window: WsIgnoreWindow::None,
            stretch_window: true,
            ..WidescreenConfig::default()
        });
        ppu.begin_frame(224, false);
        assert_eq!(ppu.compute_wide_rgb(120, 0), BLUE); // centre 120 dans 0..256
        assert_eq!(ppu.compute_wide_rgb(256, 0), BLUE); // marge droite 256 inclus
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED); // hors fenêtre -> visible
        assert_eq!(ppu.compute_wide_rgb(-10, 0), RED); // marge gauche hors fenêtre

        // 4:3 natif (marge nulle) : S2/ignore/fallback sans effet.
        ppu.set_widescreen(false);
        ppu.set_widescreen_config(ws_window_config(WsIgnoreWindow::All, 40, true));
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), 0);
        assert!(ppu.window_inside_eval(100, 0, false)); // 64..192 natif
        assert!(!ppu.window_inside_eval(200, 0, false));
    }

    #[test]
    fn window_registers_live_per_line_for_hdma() {
        // i=None : la marge utilise le pixel natif le plus proche (0 à gauche,
        // 255 à droite) ; modifier WH entre deux lignes (comme HDMA) change
        // immédiatement le résultat des marges.
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.tmw = 0x01;
        ppu.w12sel = 0x02;
        ppu.cgwsel = 2 << 6;
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            ignore_window: WsIgnoreWindow::None,
            ..WidescreenConfig::default()
        });
        ppu.begin_frame(224, false);
        // Ligne A : fenêtre 200..255 -> marge droite (255) masquée, gauche (0) visible.
        ppu.write_reg(0x26, 200);
        ppu.write_reg(0x27, 255);
        assert_eq!(ppu.compute_wide_rgb(-10, 0), RED);
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        // Ligne B (écriture type HDMA) : fenêtre 0..100 -> gauche masquée, droite visible.
        ppu.write_reg(0x26, 0);
        ppu.write_reg(0x27, 100);
        assert_eq!(ppu.compute_wide_rgb(-10, 1), BLUE);
        assert_eq!(ppu.compute_wide_rgb(260, 1), RED);
    }

    #[test]
    fn widescreen_geometry_variable_margin() {
        // W = 48/64/96/128 : géométrie basse résolution, hi-res et overscan.
        for (w, margin) in [(48u16, 48usize), (64, 64), (96, 96), (128, 128)] {
            let mut ppu = Ppu::new(Region::Ntsc);
            ppu.set_widescreen(true);
            ppu.set_widescreen_config(WidescreenConfig {
                width: w,
                ..WidescreenConfig::default()
            });
            ppu.bgmode = 1;
            ppu.begin_frame(224, false);
            assert_eq!(ppu.frame_margin(), margin, "W={w}");
            let wpx = 256 + margin * 2;
            assert_eq!((ppu.width, ppu.height, ppu.row_offset), (wpx, 224, 0));
            assert_eq!(ppu.frame_rgb().len(), wpx * 224 * 3);
            // Overscan : 239 lignes actives conservées.
            ppu.begin_frame(239, true);
            assert_eq!((ppu.width, ppu.height), (wpx, 239));
            // Hi-res mode 5 : 2 pixels par dot, 448 lignes ; 478 avec overscan.
            ppu.bgmode = 5;
            let hw = 512 + margin * 4;
            ppu.begin_frame(224, false);
            assert_eq!((ppu.width, ppu.height), (hw, 448));
            assert_eq!(ppu.frame_rgb().len(), hw * 448 * 3);
            ppu.begin_frame(239, true);
            assert_eq!((ppu.width, ppu.height), (hw, 478));
            if margin == 128 {
                assert_eq!((wpx, hw), (512, 1024)); // maxima 512×224 / 1024×478
            }
            // Retour natif 4:3 inchangé (256×239 / 512×478).
            ppu.bgmode = 1;
            ppu.set_widescreen(false);
            ppu.begin_frame(224, false);
            assert_eq!((ppu.width, ppu.height, ppu.row_offset), (256, 239, 7));
            ppu.bgmode = 5;
            ppu.begin_frame(224, false);
            assert_eq!((ppu.width, ppu.height, ppu.row_offset), (512, 478, 7));
        }
        // Ratios décimaux (p/o par défaut off) : 16:9 -> 64, 2:1 -> 88,
        // 21:9 -> 120.
        for (w, margin) in [(1609u16, 64usize), (201, 88), (2109, 120)] {
            let mut ppu = Ppu::new(Region::Ntsc);
            ppu.set_widescreen(true);
            ppu.set_widescreen_config(WidescreenConfig {
                width: w,
                ..WidescreenConfig::default()
            });
            ppu.begin_frame(224, false);
            assert_eq!(ppu.frame_margin(), margin, "W={w}");
            assert_eq!(ppu.width, 256 + 2 * margin);
            assert_eq!(ppu.height, 224);
        }
        // Ratio 16:9 avec p+o -> 48 (352×224, profil par défaut).
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(WidescreenConfig {
            width: 1609,
            pixel_aspect: true,
            overscan: true,
            ..WidescreenConfig::default()
        });
        ppu.begin_frame(224, false);
        assert_eq!((ppu.frame_margin(), ppu.width), (48, 352));
        // Marge nulle (W=250 -> ratio 2:50 trop étroit) : 4:3 natif.
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(WidescreenConfig {
            width: 250,
            ..WidescreenConfig::default()
        });
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), 0);
        assert_eq!((ppu.width, ppu.height, ppu.row_offset), (256, 239, 7));
    }

    fn marker_ppu(mode: WsMode, bgmode: u8, marker: WsMarker) -> Ppu {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = bgmode;
        ppu.tm = 0; // backdrop seul
        ppu.inidisp = 0x0F;
        ppu.cgram[0] = 0x7C00; // backdrop bleu
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(WidescreenConfig {
            mode,
            marker,
            ..WidescreenConfig::default()
        });
        ppu
    }

    fn render_marker_line(ppu: &mut Ppu, row_active: usize) -> Vec<(u8, u8, u8)> {
        ppu.prepare_line(row_active as u16 + 1, row_active);
        for x in 0..256 {
            ppu.render_pixel(x, row_active);
        }
        let y = row_active + ppu.row_offset;
        let w = ppu.width;
        (0..w)
            .map(|col| {
                let off = (y * w + col) * 3;
                (ppu.fb[off], ppu.fb[off + 1], ppu.fb[off + 2])
            })
            .collect()
    }

    #[test]
    fn widescreen_markers_lines_darken_and_suppression() {
        // Lignes pointillées alpha 1, marge 48 : colonnes 47 et 304.
        let mut ppu = marker_ppu(
            WsMode::All,
            1,
            WsMarker {
                kind: WsMarkerKind::Lines,
                alpha: 1,
            },
        );
        ppu.begin_frame(224, false);
        let row0 = render_marker_line(&mut ppu, 0);
        assert_eq!(row0.len(), 352);
        // Ligne 0 : (0/4)%2 == 0 -> b=0 -> bleu (0,0,255) -> (0,0,127).
        assert_eq!(row0[47], (0, 0, 127));
        assert_eq!(row0[304], (0, 0, 127));
        assert_eq!(row0[46], BLUE);
        assert_eq!(row0[305], BLUE);
        assert_eq!(row0[48 + 10], BLUE); // centre jamais marqué
        // Ligne 4 : (4/4)%2 == 1 -> b=255 -> (127,127,255).
        let row4 = render_marker_line(&mut ppu, 4);
        assert_eq!(row4[47], (127, 127, 255));
        assert_eq!(row4[304], (127, 127, 255));
        assert_eq!(row4[46], BLUE);

        // Assombrissement alpha 2 : toute la largeur des marges, b=0,
        // (255*2)/3 = 170 ; centre intact.
        let mut ppu = marker_ppu(
            WsMode::All,
            1,
            WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 2,
            },
        );
        ppu.begin_frame(224, false);
        let row = render_marker_line(&mut ppu, 0);
        for col in [0usize, 46, 47, 304, 351] {
            assert_eq!(row[col], (0, 0, 170), "darken col {col}");
        }
        assert_eq!(row[48], BLUE);
        assert_eq!(row[303], BLUE);

        // Mode 7 par défaut : marqueurs masqués hors scène Mode 7 (scène 1).
        let mut ppu = marker_ppu(
            WsMode::Mode7,
            1,
            WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 2,
            },
        );
        ppu.begin_frame(224, false);
        let row = render_marker_line(&mut ppu, 0);
        assert_eq!(row[0], BLUE);
        assert_eq!(row[351], BLUE);
        // En scène Mode 7, les marqueurs sont actifs.
        ppu.bgmode = 7;
        let row = render_marker_line(&mut ppu, 0);
        assert_eq!(row[0], (0, 0, 170));
        assert_eq!(row[351], (0, 0, 170));

        // 4:3 natif : aucun marqueur, même avec la clé m.
        let mut ppu = marker_ppu(
            WsMode::All,
            1,
            WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 1,
            },
        );
        ppu.set_widescreen(false);
        ppu.begin_frame(224, false);
        let row = render_marker_line(&mut ppu, 0);
        assert_eq!(row.len(), 256);
        assert_all(&row, BLUE, "4:3 marqueur ignoré");

        // Hi-res mode 5 : marqueurs par dot (colonnes 2*dot et 2*dot+1) à
        // 2*(marge-1)=94..95 et 2*(marge+256)=608..609 (largeur 704).
        let mut ppu = marker_ppu(
            WsMode::All,
            5,
            WsMarker {
                kind: WsMarkerKind::Lines,
                alpha: 1,
            },
        );
        ppu.begin_frame(224, false);
        let row = render_marker_line(&mut ppu, 0);
        assert_eq!(row.len(), 704);
        for col in [94usize, 95, 608, 609] {
            assert_eq!(row[col], (0, 0, 127), "hires marqueur col {col}");
        }
        for col in [92usize, 93, 96, 97, 606, 607, 610] {
            assert_eq!(row[col], BLUE, "hires hors marqueur col {col}");
        }
    }

    #[test]
    fn wide_variable_margin_direct_sampling_and_sprites() {
        // Marge 128 (512×224) : échantillonnage direct BG jusqu'au bord droit
        // de la carte 64 tuiles (x=383 -> colonne 51 < 64).
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            width: 128,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            ..WidescreenConfig::default()
        });
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.frame_margin()), (512, 128));
        assert_eq!(ppu.compute_wide_rgb(383, 0), RED);
        assert_eq!(ppu.compute_wide_rgb(300, 0), RED);
        // Marge gauche au-delà du début de carte (sans rebouclage) : backdrop.
        assert_eq!(ppu.compute_wide_rgb(-128, 0), BLUE);

        // Sprites unsafe en marge 96 : fenêtre visible [-96, 352).
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.widescreen_config.width = 96;
        place_sprite(&mut ppu, 0, 330, 0);
        let row = render_sprite_line(&mut ppu);
        assert_eq!(row.len(), 448);
        assert_span(&row, 96 + 330..96 + 338, RED, "sprite marge 96");
        assert_eq!(row[96 + 329], BLUE);
        assert_eq!(row[96 + 338], BLUE);

        // Sprite à cheval sur le bord visible droit (x=350..357) : seuls les
        // pixels 350..351 (dots < 352) sont dessinés, sans débordement.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.widescreen_config.width = 96;
        place_sprite(&mut ppu, 0, 350, 0);
        let row = render_sprite_line(&mut ppu);
        assert_eq!(row.len(), 448);
        assert_eq!(row[446], RED);
        assert_eq!(row[447], RED);

        // Marge max 128 : sprite à x=380..387, seuls 380..383 visibles.
        let mut ppu = sprite_scene(WsMode::All, WsObj::Unsafe);
        ppu.widescreen_config.width = 128;
        place_sprite(&mut ppu, 0, 380, 0);
        let row = render_sprite_line(&mut ppu);
        assert_eq!(row.len(), 512);
        assert_span(&row, 128 + 380..128 + 384, RED, "sprite marge 128");
        assert_eq!(row[128 + 379], BLUE);
    }

    #[test]
    fn wide_policy_crop_auto_hi_res_halves() {
        // Test dédié de l'état CropAuto hi-res : deux états indépendants par
        // demi-pixel (0 = sous-écran/gauche, 1 = écran principal/droite),
        // utilisés par `sample_screens_hires`.
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::CropAuto));
        ppu.begin_frame(224, false);
        let black = Some(LayerPixel {
            r: 0,
            g: 0,
            b: 0,
            layer: 0,
            rank: 0,
            obj_palette: 0,
        });
        let red = Some(LayerPixel {
            r: 31,
            g: 0,
            b: 0,
            layer: 0,
            rank: 0,
            obj_palette: 0,
        });
        ppu.prepare_line(1, 0);
        // Bord gauche (<8) : noir masqué sur chaque demi-pixel ; non noir gardé.
        assert!(ppu.filter_native_bg_sample(0, 2, 1, black).is_none());
        assert!(ppu.filter_native_bg_sample(0, 2, 0, black).is_none());
        assert!(ppu.filter_native_bg_sample(0, 2, 1, red).is_some());
        // Continuité de la suite noire sur half 1 (x=7 -> x=8) ; half 0 n'a
        // pas été affecté par la suite de half 1.
        ppu.prepare_line(1, 0);
        assert!(ppu.filter_native_bg_sample(0, 7, 1, black).is_none());
        assert!(ppu.filter_native_bg_sample(0, 8, 1, black).is_none());
        assert!(ppu.filter_native_bg_sample(0, 8, 0, black).is_some());
        // Hors bord : un rouge réinitialise, le noir suivant est conservé.
        assert!(ppu.filter_native_bg_sample(0, 20, 1, red).is_some());
        assert!(ppu.filter_native_bg_sample(0, 21, 1, black).is_some());
        // Bord droit (>=248) : noir masqué, rouge conservé.
        assert!(ppu.filter_native_bg_sample(0, 250, 1, black).is_none());
        assert!(ppu.filter_native_bg_sample(0, 250, 1, red).is_some());
        // Transparent (None) réinitialise la suite.
        ppu.prepare_line(1, 0);
        assert!(ppu.filter_native_bg_sample(0, 7, 1, black).is_none());
        assert!(ppu.filter_native_bg_sample(0, 8, 1, None).is_none());
        assert!(ppu.filter_native_bg_sample(0, 9, 1, black).is_some());
    }

    // ------------------------------------------------------------------
    // M5-A6 : captures/hashes de référence synthétiques (couche par couche)
    // ------------------------------------------------------------------

    /// Pilote complet d'une trame PPU synthétique (sans CPU), calqué sur
    /// `Bus::process_dot` : prélecture ligne 0 puis, pour chaque ligne
    /// visible `v` (1..=visible), `line_tick(v, 340)` (fetch BG + évaluation
    /// et fetch des sprites), `prepare_line(v, v-1)`, les 256 `render_pixel`
    /// de la ligne, puis `finish_scanline(v)`. Retourne le hash canonique
    /// `Ppu::frame_hash()` calculé avant `send_frame` (comme
    /// `Bus::enter_vblank`, protocole `SFCF` + dimensions + RGB24).
    fn render_frame_reference(ppu: &mut Ppu, visible_lines: usize) -> u64 {
        ppu.begin_frame(visible_lines, false);
        ppu.line_tick(0, 340);
        ppu.finish_scanline(0);
        for v in 1..=visible_lines as u16 {
            let row = (v - 1) as usize;
            ppu.line_tick(v, 340);
            ppu.prepare_line(v, row);
            for x in 0..256 {
                ppu.render_pixel(x, row);
            }
            ppu.finish_scanline(v);
        }
        let hash = ppu.frame_hash();
        ppu.send_frame();
        hash
    }

    /// Scène BG de référence : mode 1, BG1+BG2 4 bpp 64 tuiles (512 px),
    /// tilemap 0x2000/0x2400, CHR 0x0000, scrolls non nuls, 16 tuiles
    /// déterministes, palettes CGRAM pseudo-aléatoires.
    fn ref_bg_scene(wide: bool, width: u16) -> Ppu {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1;
        ppu.bgsc[0] = 0x21; // tilemap 0x2000, double largeur (64 tuiles)
        ppu.bgsc[1] = 0x25; // tilemap 0x2400, double largeur
        ppu.bg_nba = [0, 0, 0, 0]; // CHR 0x0000
        ppu.bg_hofs[0] = 0x0025;
        ppu.bg_vofs[0] = 0x0011;
        ppu.bg_hofs[1] = 0x0137;
        ppu.bg_vofs[1] = 0x0023;
        ppu.tm = 0x03;
        ppu.inidisp = 0x0F;
        for (i, slot) in ppu.cgram.iter_mut().enumerate() {
            *slot = ((i as u16).wrapping_mul(0x3B5) ^ 0x5A3A) & 0x7FFF;
        }
        ppu.cgram[0] = 0x7C00;
        // 16 tuiles 4 bpp : 16 mots par tuile, motifs déterministes.
        for tile in 0..16usize {
            let base = tile * 16;
            for row in 0..8usize {
                ppu.vram[base + row] = ((tile * 131 + row * 37 + 0x25) as u16)
                    | (((tile * 17 + row * 5) as u16 & 0xFF) << 8);
                ppu.vram[base + 8 + row] = ((tile * 53 + row * 71 + 0x5A) as u16)
                    | (((tile * 29 + row * 3) as u16 & 0xFF) << 8);
            }
        }
        // Tilemaps 64 tuiles (2 écrans de 32×32 côte à côte).
        for layer in 0..2usize {
            let base = 0x2000 + layer * 0x400;
            for row in 0..32usize {
                for col in 0..64usize {
                    let tile = ((col + row * 3 + layer * 5) % 16) as u16;
                    let pal = ((col + layer * 2) & 3) as u16;
                    let prio = ((col + row + layer) & 1) as u16;
                    let addr =
                        base + (row & 0x1F) * 32 + (col & 0x1F) + if col >= 32 { 0x400 } else { 0 };
                    ppu.vram[addr] = tile | (pal << 10) | (prio << 13);
                }
            }
        }
        ppu.set_widescreen(wide);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            width,
            bg: [BgWs::On, BgWs::AutoHorVer, BgWs::Off, BgWs::Off],
            ..WidescreenConfig::default()
        });
        ppu
    }

    /// Scène OBJ de référence : 5 sprites 8×8 (palettes/priorités variées),
    /// dont deux à cheval sur les bords natifs et deux entièrement en marge.
    fn ref_obj_scene(wide: bool, width: u16, sprites: WsObj) -> Ppu {
        let mut ppu = sprite_scene(WsMode::All, sprites);
        ppu.widescreen_config.width = width;
        ppu.vram[16] = 0x00FF; // tuile 1 : couleur 1 pleine aussi
        place_sprite(&mut ppu, 0, 252, 0); // 252..259 : déborde à droite
        place_sprite(&mut ppu, 1, 10, 1); // natif gauche, palette 1
        let s1 = 4usize; // entrée OAM du sprite 1
        ppu.oam[s1 + 3] = (1 << 1) | 0x10; // palette 1, priorité 1
        ppu.oam[s1 + 2] = 1; // tuile 1
        place_sprite(&mut ppu, 2, 260, 1); // 260..267 : marge droite seule
        place_sprite(&mut ppu, 3, 508, 0); // -4..3 : chevauche bord gauche
        place_sprite(&mut ppu, 4, 504, 4); // -8..-1 : marge gauche seule
        place_sprite(&mut ppu, 5, 300, 4); // 300..307 : marge droite (W=64)
        if !wide {
            ppu.set_widescreen(false);
        }
        ppu
    }

    /// Scène fenêtres + color math de référence : BG1 + OBJ, fenêtres 1/2,
    /// windowing BG1/OBJ/couleur, color math (halve + add, COLDATA), S2 et
    /// ignore window Outside.
    fn ref_window_scene(wide: bool, width: u16) -> Ppu {
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.tm = 0x11; // BG1 + OBJ
        ppu.tmw = 0x01; // fenêtre active sur BG1 (écran principal)
        ppu.w12sel = 0x02; // BG1 : fenêtre 1 (non inversée)
        ppu.wobjsel = 0x02 | 0x20; // OBJ : fenêtre 1 ; couleur : fenêtre 1
        ppu.wobjlog = 0;
        ppu.wbglog = 0;
        ppu.wh = [100, 150, 200, 250];
        ppu.cgwsel = 2 << 6; // aboveMask = outside (clip à l'intérieur)
        ppu.cgadsub = 0x50 | 0x01; // OBJ (palette >= 4) + BG1, half add
        ppu.coldata = [8, 12, 4];
        ppu.cgram[128 + 1] = 0x001F;
        ppu.cgram[128 + 64 + 1] = 0x03FF;
        place_sprite(&mut ppu, 0, 248, 0); // à cheval sur le bord droit natif
        place_sprite(&mut ppu, 1, 262, 4); // marge droite, palette 4 (color math)
        place_sprite(&mut ppu, 2, 508, 0); // bord gauche natif
        ppu.set_widescreen(wide);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            width,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            sprites: WsObj::Unsafe,
            ignore_window: WsIgnoreWindow::Outside,
            fallback_x: 128,
            stretch_window: true,
            ..WidescreenConfig::default()
        });
        ppu
    }

    /// Scène géométrie/marqueurs de référence : marge 128 (512×224), BG1
    /// 64 tuiles, marqueur Darken alpha 2.
    fn ref_marker_scene(wide: bool, width: u16) -> Ppu {
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen(wide);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            width,
            bg: [BgWs::On, BgWs::Off, BgWs::Off, BgWs::Off],
            marker: WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 2,
            },
            ..WidescreenConfig::default()
        });
        ppu
    }

    /// Scène Mode 7 de référence : matrice identité, texture couleur 1,
    /// fenêtre couleur + clip outside (marges noircies via fallback 128).
    fn ref_mode7_scene(wide: bool, width: u16) -> Ppu {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 7;
        ppu.tm = 0x01;
        ppu.inidisp = 0x0F;
        ppu.m7 = [0x0100, 0, 0, 0x0100];
        ppu.m7sel = 0;
        ppu.m7_h_latch = 0;
        ppu.m7_v_latch = 0;
        ppu.m7x = 0;
        ppu.m7y = 0;
        for w in &mut ppu.vram[0..64] {
            *w = 0x0100;
        }
        for i in 64..0x4000usize {
            ppu.vram[i] = ((i * 37) & 0x00FF) as u16; // tuiles de map variables
        }
        ppu.cgram[0] = 0x7C00;
        ppu.cgram[1] = 0x001F;
        ppu.cgram[2] = 0x03E0;
        ppu.wobjsel = 0x20; // fenêtre couleur 1
        ppu.wh = [64, 192, 0, 0];
        ppu.cgwsel = 2 << 6; // outside : clip à l'intérieur de 64..192
        ppu.set_widescreen(wide);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::Mode7,
            width,
            ignore_window: WsIgnoreWindow::Outside,
            fallback_x: 128,
            ..WidescreenConfig::default()
        });
        ppu
    }

    fn reference_hashes() -> Vec<(&'static str, u64)> {
        let mut out = Vec::new();
        let mut run = |name: &'static str, ppu: &mut Ppu| {
            let h = render_frame_reference(ppu, 224);
            out.push((name, h));
        };
        run("bg_native", &mut ref_bg_scene(false, 64));
        run("bg_wide", &mut ref_bg_scene(true, 64));
        run("obj_native", &mut ref_obj_scene(false, 64, WsObj::Unsafe));
        run("obj_wide_safe", &mut ref_obj_scene(true, 64, WsObj::Safe));
        run(
            "obj_wide_unsafe",
            &mut ref_obj_scene(true, 64, WsObj::Unsafe),
        );
        run("win_native", &mut ref_window_scene(false, 64));
        run("win_wide", &mut ref_window_scene(true, 64));
        run("marker_native", &mut ref_marker_scene(false, 128));
        run("marker_wide", &mut ref_marker_scene(true, 128));
        run("mode7_native", &mut ref_mode7_scene(false, 64));
        run("mode7_wide", &mut ref_mode7_scene(true, 64));
        out
    }

    #[test]
    fn widescreen_reference_hashes_layer_by_layer() {
        let hashes = reference_hashes();
        if std::env::var_os("SFCRECOMP_PRINT_REF_HASHES").is_some() {
            for (name, h) in &hashes {
                eprintln!("REF {name} = 0x{h:016x}");
            }
            return;
        }
        // Hashes de référence déterministes (Ppu::frame_hash, protocole
        // `SFCF` + dimensions + RGB24), capturés sur ce driver synthétique ;
        // toute modification du rendu wide/natif doit être intentionnelle et
        // mise à jour ici + dans docs/TESTING.md (M5-A6).
        let expected: &[(&str, u64)] = &[
            ("bg_native", 0x7798_e9af_9ceb_64d3),
            ("bg_wide", 0x8a97_d17a_05d4_b125),
            ("obj_native", 0x0696_e340_b29f_6c89),
            ("obj_wide_safe", 0x2e79_7432_772e_0616),
            ("obj_wide_unsafe", 0x3285_fb03_5018_5632),
            ("win_native", 0x009e_ff35_9226_fe99),
            ("win_wide", 0xea57_dd77_0b6d_c5b6),
            ("marker_native", 0xfaad_b528_5d20_a519),
            ("marker_wide", 0x71c1_8ba4_3571_920b),
            ("mode7_native", 0x3d78_8746_fadf_4641),
            ("mode7_wide", 0xd2e8_e095_1795_f60e),
        ];
        assert_eq!(hashes.len(), expected.len());
        for ((name, h), (ename, eh)) in hashes.iter().zip(expected) {
            assert_eq!(name, ename);
            assert_eq!(h, eh, "hash de référence {name}");
        }
        // Cohérence : les scènes wide diffèrent des natives (marges rendues),
        // et safe/unsafe diffèrent (sprites entièrement en marge).
        let get = |n: &str| hashes.iter().find(|(k, _)| *k == n).unwrap().1;
        assert_ne!(get("bg_native"), get("bg_wide"));
        assert_ne!(get("obj_native"), get("obj_wide_unsafe"));
        assert_ne!(get("obj_wide_safe"), get("obj_wide_unsafe"));
        assert_ne!(get("win_native"), get("win_wide"));
        assert_ne!(get("marker_native"), get("marker_wide"));
        assert_ne!(get("mode7_native"), get("mode7_wide"));
    }

    #[test]
    fn widescreen_native_43_is_bit_identical_under_hostile_config() {
        // Configuration widescreen agressive : ne doit jamais toucher une
        // trame 4:3 (marge nulle).
        let hostile = WidescreenConfig {
            mode: WsMode::All,
            width: 1609,
            sprites: WsObj::Unsafe,
            stretch_window: true,
            ignore_window: WsIgnoreWindow::All,
            fallback_x: 40,
            overscan: true,
            pixel_aspect: true,
            bg: [BgWs::Disable; 4],
            marker: WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 1,
            },
        };
        let pairs: Vec<(&str, Ppu, Ppu)> = vec![
            ("bg", ref_bg_scene(false, 64), ref_bg_scene(false, 64)),
            (
                "obj",
                ref_obj_scene(false, 64, WsObj::Unsafe),
                ref_obj_scene(false, 64, WsObj::Unsafe),
            ),
            (
                "win",
                ref_window_scene(false, 64),
                ref_window_scene(false, 64),
            ),
            (
                "marker",
                ref_marker_scene(false, 128),
                ref_marker_scene(false, 128),
            ),
            (
                "mode7",
                ref_mode7_scene(false, 64),
                ref_mode7_scene(false, 64),
            ),
        ];
        for (name, mut vanilla, mut hostile_ppu) in pairs {
            hostile_ppu.set_widescreen(false);
            hostile_ppu.set_widescreen_config(hostile.clone());
            let h_vanilla = render_frame_reference(&mut vanilla, 224);
            let h_hostile = render_frame_reference(&mut hostile_ppu, 224);
            assert_eq!(
                h_vanilla, h_hostile,
                "{name}: 4:3 altéré par config hostile"
            );
        }
        // Marge nulle issue de W (W=0 ou ratio trop étroit) : même rendu natif
        // que sans widescreen, bien que l'extension soit demandée.
        let native_bg = render_frame_reference(&mut ref_bg_scene(false, 64), 224);
        for width in [0u16, 250] {
            let mut ppu = ref_bg_scene(true, width);
            ppu.begin_frame(224, false);
            assert_eq!(ppu.frame_margin(), 0, "W={width}");
            let mut ppu = ref_bg_scene(true, width);
            assert_eq!(
                render_frame_reference(&mut ppu, 224),
                native_bg,
                "W={width}"
            );
        }
    }

    fn measure_render_time(wide: bool, width: u16, frames: u32) -> std::time::Duration {
        let mut best = std::time::Duration::from_secs(u64::MAX);
        for _ in 0..2 {
            let mut ppu = ref_bg_scene(wide, width);
            let t0 = std::time::Instant::now();
            for _ in 0..frames {
                let _ = render_frame_reference(&mut ppu, 224);
            }
            let dt = t0.elapsed();
            if dt < best {
                best = dt;
            }
        }
        best
    }

    #[test]
    fn widescreen_perf_budget_synthetic() {
        // Budget de performance informatif (M5-A6) : coût du rendu élargi
        // (BG1+BG2, marges échantillonnées hors pipeline) vs natif sur le
        // driver synthétique de référence. Aucun seuil serré : la CI ne juge
        // que l'ordre de grandeur (garde-fou anti-régression catastrophique).
        let frames = 4u32;
        let native = measure_render_time(false, 48, frames);
        let wide48 = measure_render_time(true, 48, frames);
        let wide128 = measure_render_time(true, 128, frames);
        let ratio48 = wide48.as_secs_f64() / native.as_secs_f64().max(1e-9);
        let ratio128 = wide128.as_secs_f64() / native.as_secs_f64().max(1e-9);
        let pix_native = (256 * 239 * frames) as f64;
        let pix_wide48 = (352 * 224 * frames) as f64;
        let pix_wide128 = (512 * 224 * frames) as f64;
        eprintln!(
            "perf widescreen synthétique : natif {:.1} ms ({:.1} Mpx/s), wide48 {:.1} ms ({:.1} Mpx/s, x{:.2}), wide128 {:.1} ms ({:.1} Mpx/s, x{:.2})",
            native.as_secs_f64() * 1e3,
            pix_native / native.as_secs_f64() / 1e6,
            wide48.as_secs_f64() * 1e3,
            pix_wide48 / wide48.as_secs_f64() / 1e6,
            ratio48,
            wide128.as_secs_f64() * 1e3,
            pix_wide128 / wide128.as_secs_f64() / 1e6,
            ratio128,
        );
        // Garde-fou très lâche : le ratio attendu en debug est ~1,5–3×.
        assert!(ratio48 < 15.0, "wide48 anormalement lent : x{ratio48:.2}");
        assert!(
            ratio128 < 15.0,
            "wide128 anormalement lent : x{ratio128:.2}"
        );
    }

    #[test]
    fn brightness_calibration_matches_mesen() {
        assert_eq!(Ppu::scale_channel(31, 15), 0xFF);
        assert_eq!(Ppu::scale_channel(31, 8), 0x84);
        assert_eq!(Ppu::scale_channel(31, 1), 0x10);
        assert_eq!(Ppu::scale_channel(0, 15), 0);
    }

    #[test]
    fn mosaic_counter_restarts_mid_frame_and_wraps() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.write_reg(0x06, 0xE1); // taille 15, BG1
        assert_eq!(ppu.mosaic_size(), 15);
        assert_eq!(ppu.mosaic_counter, 16);
        ppu.finish_scanline(0);
        assert_eq!(ppu.mosaic_counter, 15);
        for line in 1..=14 {
            ppu.finish_scanline(line);
        }
        assert_eq!(ppu.mosaic_counter, 1);
        ppu.finish_scanline(15);
        assert_eq!(ppu.mosaic_counter, 15);

        // Désactivé : le compteur existant continue de descendre jusqu'à 0.
        ppu.write_reg(0x06, 0x00);
        for line in 16..=30 {
            ppu.finish_scanline(line);
        }
        assert_eq!(ppu.mosaic_counter, 0);
        // Réactivé en cours de trame : le compteur repart à taille + 1.
        ppu.write_reg(0x06, 0xD1); // taille 14
        assert_eq!(ppu.mosaic_counter, 15);
    }

    #[test]
    fn oam_priority_rotation_changes_winner() {
        let mut ppu = Ppu::new(Region::Ntsc);
        // Deux sprites 8x8 superposés en (0,0), tuile 0, palettes 0 et 1.
        ppu.oam[0] = 0;
        ppu.oam[1] = 0;
        ppu.oam[2] = 0;
        ppu.oam[3] = 0x30; // palette 0, prio 3
        ppu.oam[4] = 0;
        ppu.oam[5] = 0;
        ppu.oam[6] = 0;
        ppu.oam[7] = 0x32; // palette 1, prio 3
        // Pixel (0,0) de la tuile = couleur 1 (plan 0 bit 7).
        ppu.vram[0] = 0x0080;
        ppu.cgram[0] = 0;
        ppu.cgram[128 + 1] = 0x001F; // rouge, palette 0 couleur 1
        ppu.cgram[128 + 16 + 1] = 0x03E0; // vert, palette 1 couleur 1
        ppu.obsel = 0;
        ppu.bgmode = 0;
        ppu.tm = 0x10; // OBJ seulement
        ppu.inidisp = 0x0F;
        ppu.begin_frame(224, false);
        ppu.width = 256;
        ppu.height = 239;

        // Sans rotation : sprite 0 (index OAM le plus petit) gagne.
        ppu.oamadd_h = 0;
        ppu.oam_internal = 0;
        let off = ppu.row_offset * 256 * 3;
        ppu.cur_scanline = 0;
        ppu.line_tick(0, 340);
        ppu.finish_scanline(0);
        ppu.prepare_line(1, 0);
        ppu.render_pixel(0, 0);
        assert_eq!(&ppu.fb[off..off + 3], &[0xFF, 0x00, 0x00]);

        // Rotation activée avec adresse OAM interne au sprite 1 : il gagne.
        ppu.oamadd_h = 0x80;
        ppu.oam_internal = 4;
        ppu.line_tick(0, 340);
        ppu.finish_scanline(0);
        ppu.prepare_line(1, 0);
        ppu.render_pixel(0, 0);
        assert_eq!(&ppu.fb[off..off + 3], &[0x00, 0xFF, 0x00]);
    }

    #[test]
    fn mode6_sprite_priority_order_matches_mesen() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 6;
        let bg_lo = ppu.mode_rank(0, 0);
        let bg_hi = ppu.mode_rank(0, 1);
        let s0 = ppu.obj_rank(0);
        let s1 = ppu.obj_rank(1);
        let s2 = ppu.obj_rank(2);
        let s3 = ppu.obj_rank(3);
        // Ordre Mesen : BG1 basse < OBJ0 < OBJ1 < OBJ2 < BG1 haute < OBJ3.
        assert!(bg_lo < s0 && s0 < s1 && s1 < s2 && s2 < bg_hi && bg_hi < s3);
    }

    #[test]
    fn color_math_hi_res_and_subscreen_rules_match_mesen() {
        let mut ppu = Ppu::new(Region::Ntsc);
        // Clip Always + AddSubscreen + halve : pixel remis à zéro mais la
        // division par 2 est conservée (particularité Mesen).
        ppu.cgwsel = 0xC2;
        ppu.cgadsub = 0x41;
        let mut px = [11, 21, 31];
        ppu.apply_color_math_pixel(&mut px, [10, 20, 30], true, false, true);
        assert_eq!(px, [5, 10, 15]);

        // AddSubscreen sans pixel subscreen : couleur fixe et halve désactivé.
        ppu.cgwsel = 0x02;
        ppu.cgadsub = 0x41;
        ppu.coldata = [7, 19, 25];
        let mut px = [10, 10, 10];
        ppu.apply_color_math_pixel(&mut px, [1, 2, 3], true, false, false);
        assert_eq!(px, [17, 29, 31]);

        // Prevent InsideWindow : color math ignoré.
        ppu.cgwsel = 0x22;
        let mut px = [10, 10, 10];
        ppu.apply_color_math_pixel(&mut px, [5, 5, 5], true, true, true);
        assert_eq!(px, [10, 10, 10]);
    }

    #[test]
    fn hires_double_buffer_preserve_and_border_clear() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.setini = 1; // entrelacement -> sortie 512×478
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.height), (512, 478));
        ppu.write_pixel(13, 4, (1, 2, 3));
        ppu.write_pixel(20, 4, (255, 0, 0));
        ppu.write_pixel(470, 4, (0, 255, 0));
        // La trame suivante échange les tampons et recopie la précédente
        // quand elle était entrelacée.
        ppu.begin_frame(224, false);
        let off = (20 * 512 + 4) * 3;
        assert_eq!(&ppu.fb[off..off + 3], &[255, 0, 0]);
        // SendFrame efface les 14 lignes hautes et 16 lignes basses.
        ppu.send_frame();
        for row in [13usize, 470usize] {
            let off = (row * 512 + 4) * 3;
            assert_eq!(&ppu.fb[off..off + 3], &[0, 0, 0]);
        }
        let off = (20 * 512 + 4) * 3;
        assert_eq!(&ppu.fb[off..off + 3], &[255, 0, 0]);
    }

    #[test]
    fn widescreen_geometry_preserves_native_mode() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.height, ppu.row_offset), (256, 239, 7));
        assert_eq!(ppu.frame_margin(), 0);
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.height, ppu.row_offset), (352, 224, 0));
        assert_eq!(ppu.frame_margin(), WIDESCREEN_MARGIN);
        assert_eq!(ppu.frame_rgb().len(), 352 * 224 * 3);
        // Overscan actif : 239 lignes actives conservées.
        ppu.begin_frame(239, true);
        assert_eq!((ppu.width, ppu.height), (352, 239));
        // Hi-res (mode 5) : 2 pixels par dot, lignes actives doublées.
        ppu.setini = 0;
        ppu.bgmode = 5;
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.height, ppu.row_offset), (704, 448, 0));
        // Retour natif : dimensions Mesen inchangées.
        ppu.set_widescreen(false);
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.height, ppu.row_offset), (512, 478, 7));
    }

    #[test]
    fn widescreen_config_mode_gates_the_extension() {
        // Le mode `w` du fichier .bso commande l'extension, indépendamment de
        // la demande géométrique `set_widescreen`.
        let mut ppu = Ppu::new(Region::Ntsc);
        // Défaut Mode 7 : l'extension est active quand demandée.
        assert_eq!(ppu.widescreen_config().mode, WsMode::Mode7);
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), WIDESCREEN_MARGIN);

        // `w0` (off) : 4:3 forcé, même si l'extension est demandée.
        let cfg = WidescreenConfig {
            mode: WsMode::None,
            ..WidescreenConfig::default()
        };
        ppu.set_widescreen_config(cfg);
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), 0);
        // Géométrie native complète (239 lignes, row_offset 7), pas 224.
        assert_eq!((ppu.width, ppu.height), (256, 239));

        // Recommutation en Mode 7 : extension rétablie à la trame suivante.
        ppu.set_widescreen_config(WidescreenConfig::default());
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), WIDESCREEN_MARGIN);

        // Désactivation de la demande géométrique : 4:3 à nouveau.
        ppu.set_widescreen(false);
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), 0);
    }

    #[test]
    fn wide_bg_sampler_matches_native_pipeline() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1; // BG1/BG2 4bpp, BG3 2bpp
        ppu.bgsc[0] = 0x11; // tilemap BG1 à 0x1000, double largeur
        ppu.bg_nba[0] = 0; // CHR à 0x0000
        ppu.bg_hofs[0] = 0x0015;
        ppu.bg_vofs[0] = 0x0007;
        ppu.bg_hofs[1] = 0x00F3;
        ppu.bg_vofs[1] = 0x0011;
        ppu.bgsc[1] = 0x15; // tilemap BG2 à 0x1400, double largeur
        ppu.bg_nba[1] = 1; // CHR à 0x1000
        ppu.tm = 0x03;
        ppu.inidisp = 0x0F;
        ppu.cur_scanline = 5;
        for i in 0..2048usize {
            ppu.vram[i] = (i as u16).wrapping_mul(0x9E37) ^ 0x5A5A;
        }
        // Remplit le pipeline de prélecture exactement comme pendant une ligne.
        ppu.h_offset = 0;
        ppu.v_offset = 0;
        ppu.fetch_bg_start = 0;
        ppu.fetch_bg_end = 0;
        ppu.fetch_bg_to(263);
        for layer in 0..2usize {
            for x in 0..256usize {
                let native = ppu.sample_bg(layer, x as u16, 0);
                let wide = ppu.sample_bg_wide(layer, x as i32, 0);
                match (native, wide) {
                    (None, None) => {}
                    (Some(a), Some(b)) => {
                        assert_eq!(
                            (a.r, a.g, a.b, a.layer, a.rank),
                            (b.r, b.g, b.b, b.layer, b.rank),
                            "layer {layer} x={x}"
                        );
                    }
                    (a, b) => panic!("divergence layer {layer} x={x}: {a:?} vs {b:?}"),
                }
            }
        }
    }

    #[test]
    fn wide_hires_bg_sampler_matches_native_pipeline() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 5; // BG1 4bpp hi-res, BG2 2bpp
        ppu.bgsc[0] = 0x11;
        ppu.bg_nba[0] = 0;
        ppu.bgsc[1] = 0x15;
        ppu.bg_nba[1] = 1;
        ppu.bg_hofs[0] = 0x0017;
        ppu.bg_vofs[0] = 0x0005;
        ppu.bg_hofs[1] = 0x00D5;
        ppu.bg_vofs[1] = 0x0009;
        ppu.tm = 0x03;
        ppu.inidisp = 0x0F;
        ppu.cur_scanline = 4;
        for i in 0..8192usize {
            ppu.vram[i] = (i as u16).wrapping_mul(0x9E37) ^ 0xA55A;
        }
        ppu.h_offset = 0;
        ppu.v_offset = 0;
        ppu.fetch_bg_start = 0;
        ppu.fetch_bg_end = 0;
        ppu.fetch_bg_to(263);
        for layer in 0..2usize {
            for x in 0..256usize {
                let native = ppu.sample_bg_halves(layer, x as u16, 0);
                let wide = ppu.sample_bg_halves_wide(layer, x as i32, 0);
                let cmp = |a: Option<LayerPixel>, b: Option<LayerPixel>| match (a, b) {
                    (None, None) => true,
                    (Some(a), Some(b)) => {
                        (a.r, a.g, a.b, a.layer, a.rank) == (b.r, b.g, b.b, b.layer, b.rank)
                    }
                    _ => false,
                };
                assert!(cmp(native.0, wide.0), "main layer {layer} x={x}");
                assert!(cmp(native.1, wide.1), "sub layer {layer} x={x}");
            }
        }
    }

    #[test]
    fn widescreen_renders_side_backdrop_without_clearing_wide_rows() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.cgram[0] = 0x001F; // backdrop rouge
        ppu.inidisp = 0x0F;
        ppu.tm = 0;
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        ppu.prepare_line(1, 0);
        let px = |p: &Ppu, col: usize| {
            let off = col * 3;
            (p.fb[off], p.fb[off + 1], p.fb[off + 2])
        };
        assert_eq!(px(&ppu, 0), (255, 0, 0));
        assert_eq!(px(&ppu, 351), (255, 0, 0));
        ppu.render_pixel(0, 0);
        assert_eq!(px(&ppu, WIDESCREEN_MARGIN), (255, 0, 0));
        ppu.send_frame();
        assert_eq!(px(&ppu, 0), (255, 0, 0));
    }

    #[test]
    fn wide_bg_sampler_matches_native_double_width_and_large_tiles() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1 | 0x10; // BG1 16x16
        ppu.bgsc[0] = 0x11; // tilemap 0x1000 + double width (64 tuiles)
        ppu.bg_nba[0] = 0;
        ppu.bgsc[1] = 0x15;
        ppu.bg_nba[1] = 1;
        ppu.bg_hofs[0] = 0x00B5;
        ppu.bg_vofs[0] = 0x0023;
        ppu.bg_hofs[1] = 0x00D7;
        ppu.bg_vofs[1] = 0x0019;
        ppu.tm = 0x03;
        ppu.inidisp = 0x0F;
        ppu.cur_scanline = 3;
        for i in 0..8192usize {
            ppu.vram[i] = (i as u16).wrapping_mul(0x9E37) ^ 0x3C3C;
        }
        ppu.h_offset = 0;
        ppu.v_offset = 0;
        ppu.fetch_bg_start = 0;
        ppu.fetch_bg_end = 0;
        ppu.fetch_bg_to(263);
        for layer in 0..2usize {
            for x in 0..256usize {
                let native = ppu.sample_bg(layer, x as u16, 0);
                let wide = ppu.sample_bg_wide(layer, x as i32, 0);
                match (native, wide) {
                    (None, None) => {}
                    (Some(a), Some(b)) => assert_eq!(
                        (a.r, a.g, a.b, a.layer, a.rank),
                        (b.r, b.g, b.b, b.layer, b.rank),
                        "layer {layer} x={x}"
                    ),
                    (a, b) => panic!("divergence layer {layer} x={x}: {a:?} vs {b:?}"),
                }
            }
        }
        // Extrapolation à droite = même tuile que le pipeline natif avec
        // hscroll décalé de 256 px (map 64 tuiles = 512 px).
        let mut shifted = ppu.clone();
        shifted.bg_hofs[0] = ppu.bg_hofs[0].wrapping_add(256);
        shifted.bg_hofs[1] = ppu.bg_hofs[1].wrapping_add(256);
        shifted.h_offset = 0;
        shifted.v_offset = 0;
        shifted.fetch_bg_start = 0;
        shifted.fetch_bg_end = 0;
        shifted.fetch_bg_to(263);
        for layer in 0..2usize {
            for x in 0..48usize {
                let native = shifted.sample_bg(layer, x as u16, 0);
                let wide = ppu.sample_bg_wide(layer, (x + 256) as i32, 0);
                match (native, wide) {
                    // Hors de la tilemap 64 tuiles : pas d'extension (pas de
                    // rebouclage de bord), même si le PPU natif rebouclerait.
                    (_, None) => {}
                    (Some(a), Some(b)) => assert_eq!(
                        (a.r, a.g, a.b, a.layer, a.rank),
                        (b.r, b.g, b.b, b.layer, b.rank),
                        "extrapolation layer {layer} x={}",
                        256 + x
                    ),
                    (None, Some(b)) => panic!(
                        "extension inattendue hors carte layer {layer} x={}: {b:?}",
                        256 + x
                    ),
                }
            }
        }
    }

    #[test]
    fn wide_policy_default_mode7_and_column_bounds() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1;
        ppu.bgsc[0] = 0x10; // 32 tuiles
        ppu.bg_hofs[0] = 0x0020;
        ppu.bg_vofs[0] = 0x0010;
        ppu.tm = 0x01;
        ppu.inidisp = 0x0F;
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        // Défaut Mode 7 : la couche n'est pas étendue hors Mode 7.
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        ppu.bgsc[0] = 0x11; // 64 tuiles : toujours pas d'extension par défaut
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        // Bornes de tilemap (64 tuiles = 512 px, sans rebouclage de bord).
        assert!(ppu.wide_column_in_map(0, 32));
        assert!(!ppu.wide_column_in_map(0, 64));
        ppu.bg_hofs[0] = 0;
        assert!(!ppu.wide_column_in_map(0, -1));
        // Mode 7 : extension autorisée.
        ppu.bgmode = 7;
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        assert!(ppu.wide_column_in_map(0, 999));
    }

    #[test]
    fn wide_policy_all_experimental_and_layer_on() {
        // Défaut Mode 7 : 64 tuiles + scroll non nul -> marges = backdrop.
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        assert!(ppu.sample_bg_wide(0, 260, 0).is_some());

        // w1 (All) + b1 (On) : la couche est étendue dans les marges.
        ppu.set_widescreen_config(all_bg1(BgWs::On));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);

        // b0 (Off) : pas d'extension -> backdrop.
        ppu.set_widescreen_config(all_bg1(BgWs::Off));
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);

        // Tilemap 32 tuiles + b1 : rebouclage façon bsnes-hd (demandé).
        let mut ppu32 = bg_scene(0x10, 0x0020, 0);
        ppu32.set_widescreen(true);
        ppu32.set_widescreen_config(all_bg1(BgWs::On));
        ppu32.begin_frame(224, false);
        assert!(ppu32.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu32.compute_wide_rgb(260, 0), RED);
    }

    #[test]
    fn mode7_mixed_frame_extends_hud_band_and_static_map_wraps() {
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen(true);
        let mut cfg = all_bg1(BgWs::On);
        cfg.mode = WsMode::Mode7;
        ppu.set_widescreen_config(cfg);
        // Trame Mode 7 (ex. F-Zero) : la trame commence en Mode 7 puis une
        // bande HUD/ciel passe en Mode 1 par HDMA.
        ppu.bgmode = 7;
        ppu.begin_frame(224, false);
        assert!(ppu.frame_mode7);
        ppu.bgmode = 1;
        ppu.bg_hofs[0] = 0x0020;
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        // Carte 64 tuiles statique de la bande non-Mode 7 : le rebouclage
        // matériel est autorisé dans une trame Mode 7 mixte.
        ppu.bg_hofs[0] = 0x00FC;
        assert!(ppu.wide_column_in_map(0, 64));
        // Trame de menu non-Mode 7 : en w2, pas d'extension (marges
        // backdrop) une fois la trame précédente sans Mode 7.
        ppu.bgmode = 1;
        ppu.begin_frame(224, false); // trame de transition (1 frame de lag)
        ppu.prepare_line(1, 0);
        ppu.begin_frame(224, false);
        assert!(!ppu.frame_mode7);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        assert!(!ppu.wide_column_in_map(0, 64));
        // Une ligne Mode 7 vue dans la trame arme la trame suivante.
        ppu.bgmode = 7;
        ppu.prepare_line(1, 0);
        ppu.bgmode = 1;
        ppu.begin_frame(224, false);
        assert!(ppu.frame_mode7);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
    }

    #[test]
    fn wide_policy_64_tile_margins_fail_closed_outside_scroll_window() {
        // Carte 64 tuiles (512 px) entièrement en VRAM : les deux marges
        // (gauche -48..-1, droite 256..303) restent dans 0..63 uniquement
        // pour une fenêtre de scroll finie ; hors fenêtre la marge fautive
        // retombe sur le backdrop sans rebouclage (P2/P16).
        let mut ppu = bg_scene(0x11, 0, 0);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::On));
        for &(hs, left, right) in &[
            (0u16, BLUE, RED),
            (47, BLUE, RED),
            (48, RED, RED),
            (207, RED, RED),
            (208, RED, RED),
            (215, RED, BLUE),
            (248, RED, BLUE),
            (511, RED, BLUE),
        ] {
            ppu.bg_hofs[0] = hs;
            ppu.begin_frame(224, false);
            assert_eq!(
                ppu.compute_wide_rgb(-48, 0),
                left,
                "marge gauche hors carte hs={hs}"
            );
            assert_eq!(
                ppu.compute_wide_rgb(303, 0),
                right,
                "marge droite hors carte hs={hs}"
            );
        }
    }

    #[test]
    fn wide_policy_all_auto_hor_rules() {
        // Tuiles 8×8, hscroll = 0, vscroll = 0 : auto coupe l'extension.
        let mut ppu = bg_scene(0x11, 0, 0);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHorVer));
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHor));
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));

        // hscroll non nul : AutoHor et AutoHorVer étendent.
        ppu.bg_hofs[0] = 4;
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHor));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHorVer));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));

        // hscroll nul, vscroll non nul : AutoHorVer étend, AutoHor coupe.
        ppu.bg_hofs[0] = 0;
        ppu.bg_vofs[0] = 4;
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHorVer));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHor));
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));

        // Grandes tuiles 16×16 (bit 4 de BGMODE) : auto ne coupe jamais.
        ppu.bgmode = 1 | 0x10;
        ppu.bg_hofs[0] = 0;
        ppu.bg_vofs[0] = 0;
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHorVer));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        ppu.set_widescreen_config(all_bg1(BgWs::AutoHor));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
    }

    #[test]
    fn wide_policy_line_thresholds_and_disable() {
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen(true);

        // BeforeLine(10) : étendu seulement pour row < 10 (haut).
        ppu.set_widescreen_config(all_bg1(BgWs::BeforeLine(10)));
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 9));
        assert!(!ppu.wide_bg_layer_enabled(0, 10));
        assert_eq!(ppu.compute_wide_rgb(260, 9), RED);
        assert_eq!(ppu.compute_wide_rgb(260, 10), BLUE);

        // AfterLine(10) : étendu seulement pour row >= 10 (bas).
        ppu.set_widescreen_config(all_bg1(BgWs::AfterLine(10)));
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 9));
        assert!(ppu.wide_bg_layer_enabled(0, 10));
        assert_eq!(ppu.compute_wide_rgb(260, 9), BLUE);
        assert_eq!(ppu.compute_wide_rgb(260, 10), RED);

        // Disable : couche masquée partout (natifs + marges).
        ppu.set_widescreen_config(all_bg1(BgWs::Disable));
        ppu.begin_frame(224, false);
        assert!(!ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        prefetch_bg_line(&mut ppu);
        assert_eq!(ppu.compute_standard_rgb(64, 0), BLUE);
    }

    #[test]
    fn wide_policy_off_and_crop_native_rendering() {
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen(true);

        // Off : centre intact, marges = backdrop.
        ppu.set_widescreen_config(all_bg1(BgWs::Off));
        ppu.begin_frame(224, false);
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        prefetch_bg_line(&mut ppu);
        assert_eq!(ppu.compute_standard_rgb(64, 0), RED);

        // Crop : pas d'extension ; 8 px extrêmes du natif masqués.
        ppu.set_widescreen_config(all_bg1(BgWs::Crop));
        ppu.begin_frame(224, false);
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        prefetch_bg_line(&mut ppu);
        for x in [0usize, 7, 248, 255] {
            assert_eq!(ppu.compute_standard_rgb(x, 0), BLUE, "crop x={x}");
        }
        for x in [8usize, 127, 247] {
            assert_eq!(ppu.compute_standard_rgb(x, 0), RED, "crop x={x}");
        }
    }

    #[test]
    fn wide_policy_crop_auto_black_rules() {
        const BLACK: (u8, u8, u8) = (0, 0, 0);
        // col0 = noire, col1 = rouge, col2 = noire, col31 = noire.
        let mut ppu = bg_scene(0x10, 0, 0);
        for col in 0..32usize {
            let tile = if matches!(col, 0 | 2 | 31) { 1 } else { 0 };
            set_map_col(&mut ppu, col, tile);
        }
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::CropAuto));
        ppu.begin_frame(224, false);
        // Pas d'extension dans les marges.
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE);
        prefetch_bg_line(&mut ppu);
        for x in 0..8usize {
            assert_eq!(
                ppu.compute_standard_rgb(x, 0),
                BLUE,
                "noir bord gauche x={x}"
            );
        }
        for x in 8..16usize {
            assert_eq!(ppu.compute_standard_rgb(x, 0), RED, "rouge x={x}");
        }
        for x in 16..24usize {
            // Suite de noirs hors zone de crop : conservée.
            assert_eq!(ppu.compute_standard_rgb(x, 0), BLACK, "noir visible x={x}");
        }
        for x in 24..32usize {
            assert_eq!(ppu.compute_standard_rgb(x, 0), RED, "rouge x={x}");
        }
        for x in 240..248usize {
            assert_eq!(ppu.compute_standard_rgb(x, 0), RED, "rouge droite x={x}");
        }
        for x in 248..256usize {
            assert_eq!(
                ppu.compute_standard_rgb(x, 0),
                BLUE,
                "noir bord droit x={x}"
            );
        }

        // Suite de noirs amorcée dans le crop gauche : masquée jusqu'au
        // premier pixel non noir (col0 et col1 noires, col2 rouge, col3 noire).
        let mut ppu = bg_scene(0x10, 0, 0);
        for col in 0..32usize {
            let tile = match col {
                0 | 1 | 3 => 1,
                _ => 0,
            };
            set_map_col(&mut ppu, col, tile);
        }
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::CropAuto));
        ppu.begin_frame(224, false);
        prefetch_bg_line(&mut ppu);
        for x in 0..16usize {
            assert_eq!(ppu.compute_standard_rgb(x, 0), BLUE, "suite noire x={x}");
        }
        for x in 16..24usize {
            assert_eq!(ppu.compute_standard_rgb(x, 0), RED, "reset x={x}");
        }
        for x in 24..32usize {
            assert_eq!(
                ppu.compute_standard_rgb(x, 0),
                BLACK,
                "nouvelle suite x={x}"
            );
        }

        // Un pixel transparent (tuile 2) réinitialise la suite.
        let mut ppu = bg_scene(0x10, 0, 0);
        for col in 0..32usize {
            let tile = match col {
                0 | 2 => 1,
                1 => 2,
                _ => 0,
            };
            set_map_col(&mut ppu, col, tile);
        }
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::CropAuto));
        ppu.begin_frame(224, false);
        prefetch_bg_line(&mut ppu);
        for x in 0..16usize {
            assert_eq!(
                ppu.compute_standard_rgb(x, 0),
                BLUE,
                "crop/transparent x={x}"
            );
        }
        for x in 16..24usize {
            assert_eq!(
                ppu.compute_standard_rgb(x, 0),
                BLACK,
                "après transparent x={x}"
            );
        }
    }

    #[test]
    fn wide_policy_mode7_always_extended_when_mode_allows() {
        // Scène Mode 7 synthétique : matrice identité, texture = couleur 1.
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 7;
        ppu.tm = 0x01;
        ppu.inidisp = 0x0F;
        ppu.m7 = [0x0100, 0, 0, 0x0100];
        ppu.m7sel = 0;
        ppu.m7_h_latch = 0;
        ppu.m7_v_latch = 0;
        ppu.m7x = 0;
        ppu.m7y = 0;
        for w in &mut ppu.vram[0..64] {
            *w = 0x0100; // entrée de map (tuile 0) + texel ligne 0 non nul
        }
        ppu.cgram[0] = 0x7C00; // backdrop bleu
        ppu.cgram[1] = 0x001F; // couleur 1 : rouge
        ppu.set_widescreen(true);
        ppu.begin_frame(224, false);
        // Mode 7 par défaut : étendu.
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        // Mode All + bg[0] = Disable : le Mode 7 ignore bg[] (toujours étendu).
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            bg: [BgWs::Disable; 4],
            ..WidescreenConfig::default()
        });
        ppu.begin_frame(224, false);
        assert!(ppu.wide_bg_layer_enabled(0, 0));
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
    }

    #[test]
    fn wide_policy_not_applied_in_native_4_3() {
        // Même avec mode All et bg[0] = Disable, une trame 4:3 (marge nulle)
        // reste strictement native : aucune politique n'est appliquée.
        let mut ppu = bg_scene(0x11, 0x0020, 0);
        ppu.set_widescreen_config(WidescreenConfig {
            mode: WsMode::All,
            bg: [BgWs::Disable; 4],
            ..WidescreenConfig::default()
        });
        ppu.set_widescreen(false);
        ppu.begin_frame(224, false);
        assert_eq!(ppu.frame_margin(), 0);
        assert_eq!(ppu.effective_bg_policy(0), None);
        prefetch_bg_line(&mut ppu);
        assert_eq!(ppu.compute_standard_rgb(64, 0), RED);
    }

    #[test]
    fn mid_frame_hires_conversion_expands_drawn_prefix() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.bgmode = 1;
        ppu.begin_frame(224, false);
        assert_eq!((ppu.width, ppu.height), (256, 239));
        ppu.cur_scanline = 3;
        ppu.write_pixel(9, 3, (10, 20, 30));
        ppu.line_drawn = 4;
        ppu.write_reg(0x33, 0x08); // pseudo hi-res en cours de scanline
        assert_eq!((ppu.width, ppu.height), (512, 478));
        for (row, col) in [(18, 6), (18, 7), (19, 6), (19, 7)] {
            let off = (row * 512 + col) * 3;
            assert_eq!(&ppu.fb[off..off + 3], &[10, 20, 30]);
        }
    }

    #[test]
    fn world_tile_provider_not_called_and_bit_identical_at_margin_zero() {
        let mut base = provider_bg_scene(48);
        base.set_widescreen(false);
        base.begin_frame(224, false);
        assert_eq!(base.frame_margin(), 0);
        prefetch_bg_line(&mut base);
        for x in 0..256 {
            base.render_pixel(x, 0);
        }
        let base_hash = base.frame_hash();

        let mut with_provider = provider_bg_scene(48);
        let prov = install_test_provider(&mut with_provider);
        prov.insert(0, 32, 0, 1); // mot valide qui ne doit jamais être lu en 4:3
        with_provider.set_widescreen(false);
        with_provider.begin_frame(224, false);
        assert_eq!(with_provider.frame_margin(), 0);
        prefetch_bg_line(&mut with_provider);
        for x in 0..256 {
            with_provider.render_pixel(x, 0);
        }
        // Même les appels latéraux directs (hors trame wide) n'appellent pas
        // le fournisseur quand frame_margin == 0.
        assert!(with_provider.sample_bg_wide(0, 260, 0).is_none());
        assert_eq!(with_provider.compute_wide_rgb(260, 0), BLUE);
        assert_eq!(prov.calls(), 0, "aucun appel fournisseur en 4:3");
        assert_eq!(with_provider.frame_hash(), base_hash);
    }

    #[test]
    fn world_tile_provider_uses_snes_word_palette_priority_and_flip() {
        let mut ppu = provider_bg_scene(48);
        let prov = install_test_provider(&mut ppu);
        // x=260, hscroll=0 -> tuile monde 32, phase 4 dans la tuile.
        let word = (1u16 << 10) | (1u16 << 13); // tuile 0, palette 1, priorité 1
        prov.insert(0, 32, 0, word);
        let px = ppu.sample_bg_wide(0, 260, 0).expect("tuile fournisseur");
        assert_eq!((px.r, px.g, px.b), (0, 31, 0), "palette 1 -> vert");
        assert_eq!(px.layer, 0);
        assert_eq!(px.rank, ppu.mode_rank(0, 1));
        assert_ne!(px.rank, ppu.mode_rank(0, 0));
        assert_eq!(prov.take_log(), vec![(0, 32, 0)]);

        // x=264, phase 0 : tuile 3 (moitié gauche bits 0..3). Sans miroir,
        // shift=7 -> transparent (backdrop) ; avec HFLIP, shift=0 -> rouge.
        prov.insert(0, 33, 0, 3);
        assert_eq!(ppu.compute_wide_rgb(264, 0), BLUE);
        prov.insert(0, 33, 0, 3 | 0x4000);
        assert_eq!(ppu.compute_wide_rgb(264, 0), RED);
        // VFLIP bit 15 : sur la ligne 0, lit la dernière ligne de la tuile
        // 4 (couleur 2 -> vert) au lieu de la première (couleur 1 -> rouge).
        prov.insert(0, 33, 0, 4);
        assert_eq!(ppu.compute_wide_rgb(264, 0), RED);
        prov.insert(0, 33, 0, 4 | 0x8000);
        assert_eq!(ppu.compute_wide_rgb(264, 0), GREEN);
        // HFLIP + VFLIP combinés restent sans effet sur une tuile pleine.
        prov.insert(0, 33, 0, 4 | 0xC000);
        assert_eq!(ppu.compute_wide_rgb(264, 0), GREEN);
        // Priorité 0 : rang natif distinct de la priorité 1 testée plus haut.
        prov.insert(0, 32, 0, 0);
        let px0 = ppu
            .sample_bg_wide(0, 260, 0)
            .expect("tuile fournisseur priorité 0");
        assert_eq!((px0.r, px0.g, px0.b), (31, 0, 0));
        assert_eq!(px0.rank, ppu.mode_rank(0, 0));
    }

    #[test]
    fn world_tile_provider_ignored_for_unsupported_modes_and_large_tiles() {
        let mut ppu = provider_bg_scene(48);
        let prov = install_test_provider(&mut ppu);
        prov.insert(0, 32, 0, 0);
        // Grandes tuiles 16×16 (bit BG mode) : repli sur le chemin existant,
        // le fournisseur n'est pas consulté pour cette couche.
        ppu.bgmode = 1 | 0x10;
        let _ = ppu.sample_bg_wide(0, 260, 0);
        assert!(prov.take_log().is_empty(), "grandes tuiles ignorées");
        // Modes hors périmètre : 2/4 (offset par tuile), 5/6 (hi-res), 7.
        for mode in [2u8, 4, 5, 6, 7] {
            ppu.bgmode = mode;
            let _ = ppu.sample_bg_wide(0, 260, 0);
            assert!(
                prov.take_log().is_empty(),
                "mode {mode} ne doit pas interroger le fournisseur"
            );
        }
        // Retour mode 1 : le fournisseur est bien consulté.
        ppu.bgmode = 1;
        let _ = ppu.sample_bg_wide(0, 260, 0);
        assert!(!prov.take_log().is_empty());
    }

    #[test]
    fn world_tile_provider_is_transient_across_ppu_reset() {
        let mut ppu = provider_bg_scene(48);
        let prov = install_test_provider(&mut ppu);
        prov.insert(0, 32, 0, 0);
        assert!(ppu.has_world_tile_provider());
        ppu.reset();
        assert!(!ppu.has_world_tile_provider());
        // Sans fournisseur après reset, le comportement historique revient.
        ppu.bgmode = 1;
        ppu.bgsc[0] = 0x11;
        ppu.tm = 0x01;
        ppu.inidisp = 0x0F;
        ppu.cgram[0] = 0x7C00;
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::On));
        ppu.begin_frame(224, false);
        ppu.bg_hofs[0] = 0;
        assert_eq!(ppu.compute_wide_rgb(260, 0), BLUE); // hors carte 64 tuiles
        assert_eq!(prov.calls(), 0);
    }

    #[test]
    fn world_tile_provider_falls_back_or_fills_across_64_tile_seam() {
        let mut ppu = provider_bg_scene(48);
        let prov = install_test_provider(&mut ppu);
        // hscroll=210 : x=301 -> pixel monde 511 (tuile 63, dans la carte),
        // x=302 -> pixel monde 512 (tuile 64, hors carte 64 tuiles).
        ppu.bg_hofs[0] = 210;
        prov.insert(0, 63, 0, 0); // tuile 0 palette 0 -> rouge
        prov.insert(0, 64, 0, 1u16 << 10); // tuile 0 palette 1 -> vert
        assert_eq!(ppu.compute_wide_rgb(301, 0), RED);
        assert_eq!(ppu.compute_wide_rgb(302, 0), GREEN);
        let log = prov.take_log();
        assert!(log.contains(&(0, 63, 0)), "tuile 63 demandée: {log:?}");
        assert!(log.contains(&(0, 64, 0)), "tuile 64 demandée: {log:?}");

        // Tuile 64 absente/fournisseur invalide -> backdrop, jamais l'anneau
        // rebouclé (wide_column_in_map refuse la colonne 64).
        prov.remove(0, 64, 0);
        assert!(ppu.sample_bg_wide(0, 302, 0).is_none());
        assert_eq!(ppu.compute_wide_rgb(302, 0), BLUE);
        assert_eq!(ppu.compute_wide_rgb(303, 0), BLUE);
        // La tuile 63 valide reste servie par le fournisseur (pas de repli
        // global intempestif).
        assert_eq!(ppu.compute_wide_rgb(301, 0), RED);

        // Fournisseur retiré : retour exact au comportement anneau/backdrop.
        ppu.set_world_tile_provider(None);
        assert!(!ppu.has_world_tile_provider());
        assert_eq!(ppu.compute_wide_rgb(301, 0), BLUE); // anneau transparent
        assert_eq!(ppu.compute_wide_rgb(302, 0), BLUE);
    }

    #[test]
    fn world_tile_provider_none_matches_existing_fail_closed_backdrop() {
        // Carte 64 tuiles entièrement rouge en VRAM ; hors fenêtre le PPU
        // retombe sur le backdrop. Un fournisseur qui renvoie None doit
        // reproduire exactement ce repli (anneau dans la carte, backdrop hors
        // carte), sans rebouclage.
        let mut ppu = bg_scene(0x11, 0, 0);
        ppu.set_widescreen(true);
        ppu.set_widescreen_config(all_bg1(BgWs::On));
        let prov = install_test_provider(&mut ppu); // aucune tuile : toujours None
        for &(hs, left, right) in &[
            (0u16, BLUE, RED),
            (48, RED, RED),
            (207, RED, RED),
            (215, RED, BLUE),
            (511, RED, BLUE),
        ] {
            ppu.bg_hofs[0] = hs;
            ppu.begin_frame(224, false);
            assert_eq!(ppu.compute_wide_rgb(-48, 0), left, "gauche hs={hs}");
            assert_eq!(ppu.compute_wide_rgb(303, 0), right, "droite hs={hs}");
        }
        assert!(prov.calls() > 0, "le fournisseur a bien été consulté");
    }

    #[test]
    fn world_tile_provider_tracks_line_scroll_and_hdma_latches() {
        let mut ppu = provider_bg_scene(48);
        let prov = install_test_provider(&mut ppu);
        // Ligne 0 : hscroll=0, vscroll=0, scanline 0 -> (32, 0).
        prov.insert(0, 32, 0, 0); // rouge
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        assert_eq!(prov.take_log(), vec![(0, 32, 0)]);

        // HDMA change BG1HOFS de +8 px sur la ligne suivante -> tuile 33.
        ppu.bg_hofs[0] = 8;
        prov.insert(0, 33, 0, 1u16 << 10); // vert
        assert_eq!(ppu.compute_wide_rgb(260, 0), GREEN);
        assert_eq!(prov.take_log(), vec![(0, 33, 0)]);

        // HDMA change BG1VOFS de +8 px et la ligne courante avance à
        // cur_scanline=16 -> tuile y = (16+8)>>3 = 3.
        ppu.bg_vofs[0] = 8;
        ppu.cur_scanline = 16;
        prov.insert(0, 33, 3, 2u16 << 10); // cyan
        assert_eq!(ppu.compute_wide_rgb(260, 0), (0, 255, 255));
        assert_eq!(prov.take_log(), vec![(0, 33, 3)]);

        // Autre ligne, autre scroll vertical (latch HDMA) : y=(24+8)>>3=4.
        ppu.cur_scanline = 24;
        prov.insert(0, 33, 4, 0); // rouge
        assert_eq!(ppu.compute_wide_rgb(260, 0), RED);
        assert_eq!(prov.take_log(), vec![(0, 33, 4)]);
    }

    #[test]
    fn world_tile_provider_per_line_cost_bounded_and_deterministic() {
        fn run_frame() -> (Vec<u8>, Vec<(usize, i32, i32)>, usize) {
            let mut ppu = provider_bg_scene(48);
            let prov = install_test_provider(&mut ppu);
            for tx in -10..60 {
                for ty in -2..8 {
                    let word = if (tx + ty) & 1 == 0 { 1u16 << 10 } else { 0 };
                    prov.insert(0, tx, ty, word);
                }
            }
            ppu.prepare_line(1, 0);
            let row = &ppu.fb[0..ppu.width * 3];
            let log = prov.take_log();
            let calls = prov.calls();
            (row.to_vec(), log, calls)
        }
        let (row_a, log_a, calls_a) = run_frame();
        let (row_b, log_b, calls_b) = run_frame();
        assert_eq!(row_a, row_b, "rendu de marge déterministe");
        assert_eq!(log_a, log_b, "séquence d'appels déterministe");
        assert_eq!(calls_a, calls_b);
        // Une ligne wide, 1 couche étendue, marge 48 : 96 pixels de marge
        // (gauche + droite), donc au plus 2*marge appels par ligne.
        assert_eq!(calls_a, 2 * WIDESCREEN_MARGIN);
        assert!(calls_a <= 2 * WIDESCREEN_MARGIN);

        // Sans fournisseur (désactivé), aucun appel et comportement inchangé.
        let mut disabled = provider_bg_scene(48);
        disabled.prepare_line(1, 0);
        let baseline_row = disabled.fb[0..disabled.width * 3].to_vec();
        // Les marges sans fournisseur sur cette scène transparente = backdrop.
        assert_eq!(&baseline_row[0..3], &[0, 0, 255]);
    }

    #[test]
    fn world_tile_provider_called_only_in_wide_margins_not_center() {
        let mut ppu = provider_bg_scene(48);
        let prov = install_test_provider(&mut ppu);
        prov.insert(0, 32, 0, 0); // valide mais ne doit pas servir au centre
        // Centre 256 px : pipeline natif (prélecture), aucun appel fournisseur.
        prefetch_bg_line(&mut ppu);
        for x in 0..256 {
            ppu.render_pixel(x, 0);
        }
        assert_eq!(prov.calls(), 0, "centre natif sans appel fournisseur");
        // Marges wide : seuls les 96 dots latéraux consultent le fournisseur.
        ppu.prepare_line(1, 0);
        assert_eq!(prov.calls(), 2 * WIDESCREEN_MARGIN);
        // Couche masquée (TM bit 0 à 0) : plus aucun appel même en marge.
        ppu.tm = 0;
        let before = prov.calls();
        ppu.prepare_line(1, 0);
        assert_eq!(prov.calls(), before);
    }

    #[test]
    fn ppu_cgram_read_shared_latch_and_openbus() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.inidisp = 0x80;
        ppu.write_reg(0x21, 0x05);
        ppu.write_reg(0x22, 0x34);
        ppu.write_reg(0x22, 0x92); // bit7 masqué -> 0x12
        assert_eq!(ppu.cgram[5], 0x1234);
        assert_eq!(ppu.cgadd, 6);
        assert!(!ppu.cgram_byte);

        // Octet bas : 8 bits complets, sans open bus externe ni bit7 PPU2.
        ppu.ppu2_open_bus = 0x80;
        ppu.write_reg(0x21, 0x05);
        assert_eq!(ppu.read_reg(0x213B, 0xFF, false), 0x34);
        assert_eq!(ppu.ppu2_open_bus, 0x34);
        assert!(ppu.cgram_byte);
        assert_eq!(ppu.cgadd, 5);
        // Octet haut : 7 bits + bit7 de l'open bus PPU2.
        assert_eq!(ppu.read_reg(0x213B, 0xAA, false), 0x12);
        assert_eq!(ppu.ppu2_open_bus, 0x12);
        assert!(!ppu.cgram_byte);
        assert_eq!(ppu.cgadd, 6);

        // Le bit7 de l'octet bas alimente le bit7 PPU2 du prochain octet haut.
        ppu.cgram[6] = 0x1280;
        ppu.write_reg(0x21, 0x06);
        assert_eq!(ppu.read_reg(0x213B, 0, false), 0x80);
        assert_eq!(ppu.ppu2_open_bus, 0x80);
        assert_eq!(ppu.read_reg(0x213B, 0, false), 0x92);
        assert_eq!(ppu.ppu2_open_bus, 0x92);
        assert_eq!(ppu.cgadd, 7);

        // Le flip-flop est partagé entre écriture $2122 et lecture $213B :
        // une écriture basse suivie d'une lecture devient une lecture haute.
        ppu.cgram_byte = false;
        ppu.ppu2_open_bus = 0;
        ppu.write_reg(0x21, 0x0A);
        ppu.cgram[0x0A] = 0x0042;
        ppu.write_reg(0x22, 0x11); // bas en attente
        assert_eq!(ppu.cgram_latch, 0x11);
        assert!(ppu.cgram_byte);
        assert_eq!(ppu.read_reg(0x213B, 0, false), 0x00);
        assert_eq!(ppu.cgadd, 0x0B);
        assert!(!ppu.cgram_byte);
        assert_eq!(ppu.cgram[0x0A], 0x0042);

        // Fenêtre d'accès CGRAM : pendant le rendu actif hors HBlank, la
        // lecture utilise l'adresse CGRAM interne du PPU au lieu de CGADD.
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.inidisp = 0x0F;
        ppu.cur_scanline = 10;
        ppu.cur_h_clock = 500;
        ppu.cgadd = 0x22;
        ppu.internal_cgram_address = 0x33;
        ppu.cgram[0x22] = 0x1111;
        ppu.cgram[0x33] = 0x2222;
        assert_eq!(ppu.read_reg(0x213B, 0, false), 0x22);
        ppu.write_reg(0x21, 0x22);
        ppu.cur_h_clock = 20; // < 88 : accès autorisé
        assert_eq!(ppu.read_reg(0x213B, 0, false), 0x11);
    }

    #[test]
    fn ppu_oam_read_ppu1_openbus_and_mirrors() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.inidisp = 0x80;
        ppu.oam[0x12] = 0xA0;
        ppu.oam_internal = 0x12;
        assert_eq!(ppu.read_reg(0x2138, 0x55, false), 0xA0);
        assert_eq!(ppu.oam_internal, 0x13);
        assert_eq!(ppu.ppu1_open_bus, 0xA0);
        // Table haute OAM (adresse >= 0x200) : index masqué sur 5 bits.
        ppu.oam[0x205] = 0xB1;
        ppu.oam_internal = 0x205;
        assert_eq!(ppu.read_reg(0x2138, 0x55, false), 0xB1);
        assert_eq!(ppu.oam_internal, 0x206);
        assert_eq!(ppu.ppu1_open_bus, 0xB1);

        // Miroirs `addr & $210F` des registres en écriture seule : open bus PPU1.
        ppu.oam[0x00] = 0xA0;
        ppu.oam_internal = 0;
        assert_eq!(ppu.read_reg(0x2138, 0x55, false), 0xA0);
        for addr in [
            0x2104u16, 0x2105, 0x2106, 0x2108, 0x2109, 0x210A, 0x2114, 0x2115, 0x2116, 0x2118,
            0x2119, 0x211A, 0x2124, 0x2125, 0x2126, 0x2128, 0x2129, 0x212A, 0x2184, 0x2304, 0x2F04,
        ] {
            assert_eq!(
                ppu.read_reg(addr, 0x55, false),
                0xA0,
                "miroir PPU1 attendu à ${addr:04X}"
            );
        }
        for addr in [
            0x2100u16, 0x2101, 0x2117, 0x211B, 0x212F, 0x2130, 0x2137, 0x2204, 0x2404,
        ] {
            assert_eq!(
                ppu.read_reg(addr, 0x55, false),
                0x55,
                "open bus CPU attendu à ${addr:04X}"
            );
        }

        // STAT77 : version PPU1 = 1, bits 6/7 overflow, bit4 = PPU1 open bus.
        ppu.time_over = false;
        ppu.range_over = true;
        ppu.ppu1_open_bus = 0x00;
        assert_eq!(ppu.read_reg(0x213E, 0xFF, false), 0x41);
        assert_eq!(ppu.ppu1_open_bus, 0x41);
        ppu.time_over = true;
        ppu.range_over = false;
        ppu.ppu1_open_bus = 0x10;
        assert_eq!(ppu.read_reg(0x213E, 0x00, false), 0x91);
        assert_eq!(ppu.read_reg(0x2104, 0x00, false), 0x91);
    }

    #[test]
    fn ppu_counters_stat78_latch_and_openbus() {
        let mut ppu = Ppu::new(Region::Pal);
        ppu.ophct = 0x0183;
        ppu.opvct = 0x02AB;
        ppu.ppu2_open_bus = 0;
        assert_eq!(ppu.read_reg(0x213C, 0x55, false), 0x83);
        assert_eq!(ppu.ppu2_open_bus, 0x83);
        assert_eq!(ppu.read_reg(0x213C, 0x55, false), 0x83);
        assert_eq!(ppu.ppu2_open_bus, 0x83);
        assert_eq!(ppu.read_reg(0x213D, 0x55, false), 0xAB);
        assert_eq!(ppu.ppu2_open_bus, 0xAB);
        // bit0 = bit8 de OPVCT (0), bits7-1 = open bus PPU2 (0xAB & 0xFE).
        assert_eq!(ppu.read_reg(0x213D, 0x55, false), 0xAA);
        assert_eq!(ppu.ppu2_open_bus, 0xAA);

        ppu.field = true;
        ppu.slhv_latch = true;
        ppu.ppu2_open_bus = 0x20;
        let v = ppu.read_reg(0x213F, 0x00, false);
        assert_eq!(v, 0x80 | 0x40 | 0x20 | 0x10 | 0x03);
        assert_eq!(ppu.ppu2_open_bus, v);
        assert!(ppu.slhv_latch, "latch non acquitté sans WRIO.7");
        assert!(!ppu.ophct_toggle && !ppu.opvct_toggle);

        let v2 = ppu.read_reg(0x213F, 0x00, true);
        assert_eq!(v2 & 0x40, 0x40);
        assert!(!ppu.slhv_latch);
        let v3 = ppu.read_reg(0x213F, 0x00, true);
        assert_eq!(v3 & 0x40, 0x00);

        // STAT78 remet les sélecteurs bas/haut à zéro.
        assert_eq!(ppu.read_reg(0x213C, 0, false), 0x83); // bas -> toggle true
        let _ = ppu.read_reg(0x213F, 0, true);
        assert_eq!(ppu.read_reg(0x213C, 0, false), 0x83); // bas à nouveau

        // Le latch H/V ne remet pas le sélecteur à zéro.
        ppu.ophct_toggle = true;
        ppu.latch_counters(0x0123, 0x0045);
        assert!(ppu.ophct_toggle);
        assert_eq!(ppu.ophct, 0x0123);
        assert_eq!(ppu.opvct, 0x0045);
        assert!(ppu.slhv_latch);
    }

    #[test]
    fn ppu_vram_prefetch_before_increment_and_no_prefetch_on_write() {
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.vram[0x100] = 0x1234;
        ppu.vram[0x101] = 0x5678;
        ppu.vram[0x102] = 0x9ABC;
        ppu.vram[0x103] = 0xDEF0;

        // Incrément sur $2139 (VMAIN.7=0), pas de prefetch sur hauts.
        ppu.write_reg(0x15, 0x00);
        ppu.write_reg(0x16, 0x00);
        ppu.write_reg(0x17, 0x01); // VMADD=0x100, buffer=0x1234
        assert_eq!(ppu.vmadd, 0x100);
        assert_eq!(ppu.vram_latch, 0x1234);
        assert_eq!(ppu.read_reg(0x2139, 0, false), 0x34);
        assert_eq!(ppu.vmadd, 0x101);
        assert_eq!(ppu.vram_latch, 0x1234);
        assert_eq!(ppu.read_reg(0x213A, 0, false), 0x12);
        assert_eq!(ppu.vmadd, 0x101);
        // Low suivant : renvoie l'ancien buffer, prefetch de l'adresse
        // courante (0x101) AVANT incrément -> buffer = 0x5678, addr=0x102.
        assert_eq!(ppu.read_reg(0x2139, 0, false), 0x34);
        assert_eq!(ppu.vram_latch, 0x5678);
        assert_eq!(ppu.vmadd, 0x102);
        assert_eq!(ppu.read_reg(0x213A, 0, false), 0x56);

        // Les écritures $2118/19 incrémentent sans toucher au buffer.
        ppu.write_reg(0x16, 0x02);
        ppu.write_reg(0x17, 0x01); // VMADD=0x102, buffer=0x9ABC
        assert_eq!(ppu.vram_latch, 0x9ABC);
        ppu.write_reg(0x18, 0x11); // écrit 0x9A11 à 0x102, addr->0x103
        assert_eq!(ppu.vram[0x102], 0x9A11);
        assert_eq!(ppu.vmadd, 0x103);
        assert_eq!(ppu.vram_latch, 0x9ABC);
        ppu.write_reg(0x19, 0x22); // écrit 0x22 à 0x103 (VMAIN.7=0: pas d'inc)
        assert_eq!(ppu.vram[0x103] >> 8, 0x22);
        assert_eq!(ppu.vmadd, 0x103);
        assert_eq!(ppu.vram_latch, 0x9ABC);

        // Incrément sur $213A (VMAIN.7=1) : prefetch avant incrément sur haut.
        ppu.write_reg(0x15, 0x80);
        ppu.write_reg(0x16, 0x00);
        ppu.write_reg(0x17, 0x01);
        assert_eq!(ppu.vram_latch, 0x1234);
        assert_eq!(ppu.read_reg(0x2139, 0, false), 0x34);
        assert_eq!(ppu.vmadd, 0x100);
        assert_eq!(ppu.read_reg(0x213A, 0, false), 0x12);
        assert_eq!(ppu.vmadd, 0x101);
        assert_eq!(ppu.vram_latch, 0x1234);
        assert_eq!(ppu.read_reg(0x2139, 0, false), 0x34);
        assert_eq!(ppu.vmadd, 0x101);
        assert_eq!(ppu.read_reg(0x213A, 0, false), 0x12);
        assert_eq!(ppu.vmadd, 0x102);
        assert_eq!(ppu.vram_latch, 0x5678);

        // Adresse VRAM sur 15 bits (bit15 masqué) et wrap 0x7FFF -> 0.
        ppu.write_reg(0x15, 0x00);
        ppu.write_reg(0x16, 0xFF);
        ppu.write_reg(0x17, 0x80); // bit7 ignoré -> adresse 0x00FF
        assert_eq!(ppu.vmadd, 0x00FF);
        ppu.write_reg(0x16, 0xFF);
        ppu.write_reg(0x17, 0xFF);
        assert_eq!(ppu.vmadd, 0x7FFF);
        ppu.write_reg(0x18, 0x00); // incrément faible : wrap 0x7FFF -> 0
        assert_eq!(ppu.vmadd, 0x0000);

        // Hors accès VRAM (rendu actif sans forced blank), le prefetch
        // recharge 0 ; l'incrément reste effectué.
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.inidisp = 0x0F;
        ppu.cur_scanline = 100;
        ppu.vblank = false;
        ppu.vram[0x200] = 0xDEAD;
        ppu.write_reg(0x15, 0x00);
        ppu.write_reg(0x16, 0x00);
        ppu.write_reg(0x17, 0x02);
        assert_eq!(ppu.vram_latch, 0);
        assert_eq!(ppu.read_reg(0x2139, 0, false), 0x00);
        assert_eq!(ppu.vmadd, 0x201);
        ppu.cur_scanline = 225; // fenêtre VBlank : prefetch autorisé
        ppu.write_reg(0x16, 0x00);
        ppu.write_reg(0x17, 0x02);
        assert_eq!(ppu.vmadd, 0x200);
        assert_eq!(ppu.vram_latch, 0xDEAD);
    }

    #[test]
    fn ppu_oam_threshold_uses_vblank_start_and_overscan() {
        // $2100 en forced blank ne réinitialise l'adresse OAM que sur la
        // première ligne de VBlank (225 sans overscan, pas 240).
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.inidisp = 0x80;
        ppu.oamadd_l = 0x10;
        ppu.oamadd_h = 0;
        ppu.overscan_frame = false;
        ppu.oam_internal = 0xAA;
        ppu.cur_scanline = 240;
        ppu.write_reg(0x00, 0x80);
        assert_eq!(ppu.oam_internal, 0xAA);
        ppu.cur_scanline = 225;
        ppu.oam_internal = 0xAA;
        ppu.write_reg(0x00, 0x80);
        assert_eq!(ppu.oam_internal, 0x20);

        // En overscan (VBlank à 240), la copie haute table OAMDATA pendant
        // le rendu reste active jusqu'à la ligne 239 incluse.
        let mut ppu = Ppu::new(Region::Ntsc);
        ppu.inidisp = 0x0F;
        ppu.overscan_frame = true;
        ppu.cur_scanline = 230;
        ppu.cur_h_clock = 1100; // > 255*4 : adresse = oam_time_index << 2
        ppu.oam_time_index = 4; // adresse 16 -> copie haute 0x201
        ppu.oam[0x201] = 0;
        ppu.write_reg(0x04, 0x99);
        assert_eq!(ppu.oam[0x201], 0x99);
        assert_eq!(ppu.oam_internal, 1);

        ppu.cur_scanline = 240; // VBlank overscan : plus de copie haute
        ppu.oam_time_index = 4;
        ppu.oam[0x201] = 0;
        ppu.write_reg(0x04, 0x55);
        assert_eq!(ppu.oam[0x201], 0x00);
        assert_eq!(ppu.oam_internal, 2);
    }
}
