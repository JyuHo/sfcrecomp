//! Configuration widescreen par ROM : parseur/sérialiseur du format `.bso`.
//!
//! Le format `.bso` (paires lettre/valeur, `%` active/désactive les
//! commentaires) est celui de bsnes-hd :
//! <https://github.com/DerKoun/bsnes-hd>. Les codes numériques ci-dessous sont
//! **vérifiés sur le source** `bsnes/target-libretro/program.cpp`
//! (`applySettingOverrides`) et non sur le README, qui est ambigu voire faux
//! sur certaines clés (en particulier `b/B/c/C` et `s`) :
//!
//! | Clé | Valeurs BSO | Effet | Interprété par |
//! |-----|-------------|-------|----------------|
//! | `w` | `0` = aucune, `1` = toutes scènes, `2` = Mode 7 ⇒ défaut | mode d'extension | A1 (géométrie A2+) |
//! | `s` | `0` = safe (défaut), `1` = unsafe, `2` = clip | sprites dans les marges | A3 |
//! | `W` | `≤ 200` = colonnes par côté (multiple de 8), `> 200` = ratio décimal (ex. `1609` = 16:9) | largeur/ratio, voir [`WidescreenConfig::margin`] | A2 |
//! | `S` | `2` = activé (sinon désactivé) | stretch des fenêtres (`f(x)=2x−128`) en trame élargie | A5 |
//! | `i` | `0` = none, `1` = outside (défaut), `2` = outside&always, `3` = all | ignore window sur les pixels des marges | A5 |
//! | `I` | entier (`> 255` → 128) | x de repli des fenêtres ignorées (défaut 128) | A5 |
//! | `o` | `1` = activé | overscan (affichage 224/216 lignes ; entre aussi dans le calcul de marge des ratios `W > 200`) | A2/affichage |
//! | `p` | `1` = activé | correction d'aspect des pixels (PAR 8:7 ; affichage et calcul de marge des ratios `W > 200`) | A2/affichage |
//! | `b`/`B`/`c`/`C` | voir [`BgWs`] | BG1/2/3/4 | A4 |
//! | `m` | `0` = off, `1..=10` = lignes, `11..=20` = assombrir (alpha `1..=10`) | marqueur de debug des marges | A2 |
//!
//! Codes `b/B/c/C` (file `.bso`) : `0` off, `1` on, `2` auto H+V, `3` auto H,
//! `10` crop, `11` cropAuto, `20` disable (couche entière), `1000+N` = étendu
//! pour y ≥ N, `2000+N` = étendu pour y < N, `≥ 3000` = on (parité bsnes-hd).
//!
//! Les lettres inconnues sont ignorées silencieusement (parité bsnes-hd) mais
//! collectées par [`parse_bso`] à des fins de diagnostic.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::state::{StateReader, StateWriter};

/// Marge horizontale maximale (colonnes par côté) : 128 → 512×224 en basse
/// résolution (8:3, maximum SNES widescreen), 1024×448 en hi-res (×2).
pub const WIDESCREEN_MAX_MARGIN: usize = 128;

/// Mode d'activation de l'extension horizontale (clé `w`).
///
/// Valeurs BSO : `0` = [`WsMode::None`], `1` = [`WsMode::All`],
/// `2` = [`WsMode::Mode7`]. Les autres valeurs sont ramenées à `None`
/// (parité bsnes-hd).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WsMode {
    /// Pas de widescreen : rendu 4:3 natif (256×224).
    None,
    /// Widescreen pour les scènes Mode 7 uniquement (défaut bsnes-hd).
    #[default]
    Mode7,
    /// Widescreen pour toutes les scènes (sous réserve des réglages par
    /// couche M5-A4 ; en M5-A1 l'échantillonnage BG hors Mode 7 reste
    /// désactivé).
    All,
}

/// Rendu des sprites dans les marges (clé `s`).
///
/// Valeurs BSO : `0` = [`WsObj::Safe`], `1` = [`WsObj::Unsafe`],
/// `2` = [`WsObj::Clip`]. Les autres valeurs sont ramenées à `Safe`
/// (parité bsnes-hd ; il n'existe **pas** de clé « none » dans le format BSO,
/// contrairement au menu de l'émulateur).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WsObj {
    /// Un sprite à cheval sur la bordure native 256 px peut déborder dans la
    /// marge ; un sprite entièrement en marge n'est pas rendu.
    #[default]
    Safe,
    /// Tout sprite OAM est rendu, y compris entièrement dans les marges.
    Unsafe,
    /// Les sprites sont coupés aux bords de la zone native.
    Clip,
}

/// Politique d'extension d'une couche BG (clés `b`, `B`, `c`, `C`).
///
/// Valeurs BSO : `0` = [`BgWs::Off`], `1` = [`BgWs::On`],
/// `2` = [`BgWs::AutoHorVer`], `3` = [`BgWs::AutoHor`],
/// `10` = [`BgWs::Crop`], `11` = [`BgWs::CropAuto`], `20` = [`BgWs::Disable`],
/// `1000+N` = [`BgWs::AfterLine`] (y ≥ N), `2000+N` = [`BgWs::BeforeLine`]
/// (y < N), `≥ 3000` = [`BgWs::On`]. Autres valeurs → `Off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BgWs {
    /// Pas d'extension de cette couche (elle reste en 4:3, le fond/marges
    /// voient les autres couches).
    Off,
    /// Extension inconditionnelle.
    On,
    /// `auto(H+V)` bsnes-hd : extension coupée quand la tilemap est en tuiles
    /// 8×8 avec défilement horizontal et vertical nuls (HUD/écrans fixes).
    #[default]
    AutoHorVer,
    /// `auto(H)` bsnes-hd : extension coupée quand la tilemap est en tuiles
    /// 8×8 avec défilement horizontal nul.
    AutoHor,
    /// `crop` : ne pas dessiner les 8 pixels de la couche adjacents aux
    /// marges (couches qui noircissent leurs bords).
    Crop,
    /// `cropAuto` : idem `Crop` mais seuls les pixels noirs sont omis.
    CropAuto,
    /// Couche entièrement désactivée (ex. HUD superposé).
    Disable,
    /// Extension activée uniquement avant la ligne `N` (y < N, haut de
    /// l'écran), soit `2000+N` dans le fichier `.bso`.
    BeforeLine(u16),
    /// Extension activée uniquement à partir de la ligne `N` (y ≥ N, bas de
    /// l'écran), soit `1000+N` dans le fichier `.bso`.
    AfterLine(u16),
}

impl BgWs {
    fn from_bso(n: u32) -> Self {
        if n < 1000 {
            match n {
                1 => Self::On,
                2 => Self::AutoHorVer,
                3 => Self::AutoHor,
                10 => Self::Crop,
                11 => Self::CropAuto,
                20 => Self::Disable,
                _ => Self::Off,
            }
        } else if n < 2000 {
            Self::AfterLine((n - 1000) as u16)
        } else if n < 3000 {
            Self::BeforeLine((n - 2000) as u16)
        } else {
            Self::On
        }
    }

    fn to_bso(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::On => 1,
            Self::AutoHorVer => 2,
            Self::AutoHor => 3,
            Self::Crop => 10,
            Self::CropAuto => 11,
            Self::Disable => 20,
            Self::AfterLine(n) => 1000 + u32::from(n),
            Self::BeforeLine(n) => 2000 + u32::from(n),
        }
    }
}

/// Traitement des fenêtres pendant que le rendu est élargi (clé `i`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WsIgnoreWindow {
    /// Les fenêtres s'appliquent normalement (marges traitées comme le pixel
    /// natif le plus proche).
    None,
    /// Les fenêtres utilisant la logique « outside » sont ignorées dans les
    /// marges (repli sur `fallback_x`). Défaut bsnes-hd.
    #[default]
    Outside,
    /// Idem `Outside`, plus les fenêtres de logique « always ».
    OutsideAlways,
    /// Toutes les fenêtres sont ignorées dans les marges.
    All,
}

/// Kind de marqueur visuel des marges (clé `m`, debug).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WsMarkerKind {
    /// Aucun marqueur (valeur BSO `0`).
    Off,
    /// Lignes pointillées au bord des marges (valeurs BSO `1..=10`).
    Lines,
    /// Marges assombries (valeurs BSO `11..=20`).
    Darken,
}

/// Marqueur visuel des marges (clé `m`) : kind + opacité `1..=10`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WsMarker {
    pub kind: WsMarkerKind,
    pub alpha: u8,
}

impl WsMarker {
    fn from_bso(n: u32) -> Self {
        match n {
            1..=10 => Self {
                kind: WsMarkerKind::Lines,
                alpha: n as u8,
            },
            11..=20 => Self {
                kind: WsMarkerKind::Darken,
                alpha: (n - 10) as u8,
            },
            _ => Self {
                kind: WsMarkerKind::Off,
                alpha: 1,
            },
        }
    }

    fn to_bso(self) -> u32 {
        match self.kind {
            WsMarkerKind::Off => 0,
            WsMarkerKind::Lines => u32::from(self.alpha.clamp(1, 10)),
            WsMarkerKind::Darken => 10 + u32::from(self.alpha.clamp(1, 10)),
        }
    }
}

impl Default for WsMarker {
    fn default() -> Self {
        Self {
            kind: WsMarkerKind::Off,
            alpha: 1,
        }
    }
}

/// Fournisseur optionnel de tuiles monde pour les marges widescreen (C5,
/// option B).
///
/// Le PPU l'interroge **uniquement** dans les marges latérales d'une trame
/// élargie (`frame_margin > 0`) et pour les modes BG à tuiles 8×8 gérés par
/// le pipeline large (`0`, `1`, `3`). Le mot retourné est un mot de tilemap
/// SNES standard : bits 0–9 index de tuile, 10–12 palette, 13 priorité,
/// 14–15 miroirs H/V. `None` (ou fournisseur absent/désactivé) fait retomber
/// le PPU sur son comportement existant : anneau VRAM si la colonne est dans
/// la carte, sinon backdrop (fail-closed, jamais de rebouclage hors carte).
///
/// Les coordonnées sont des coordonnées de tuile monde (entières, non
/// rebouclées) calculées depuis le scroll de la ligne courante (`bg_hofs`/
/// `bg_vofs`, HDMA comprise) et la position virtuelle du pixel. Le trait est
/// `Send + Sync` pour que `Ppu` (et donc `Snes`) conserve ses auto-traits.
pub trait WorldTileProvider: fmt::Debug + Send + Sync {
    fn tile_word(&self, layer: usize, tile_x: i32, tile_y: i32) -> Option<u16>;
}

/// Configuration widescreen d'une ROM (chargée depuis un fichier `.bso`).
///
/// Défauts : `w` = Mode 7, `W` = 48 (352×224 avec le PAR 8:7, cf.
/// SnesLab/bsnes-hd), `s` = safe, `b/B/c/C` = auto H+V, `m` = off,
/// `i` = outside, `I` = 128, `S`/`o`/`p` = off — identiques au comportement
/// actuel du cœur (« Mode 7 uniquement, 4:3 ailleurs »).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WidescreenConfig {
    /// Clé `w` : mode d'activation (défaut [`WsMode::Mode7`]) ; `None` force
    /// le 4:3 même si l'extension est demandée.
    pub mode: WsMode,
    /// Clé `W` : colonnes ajoutées par côté (≤ 200) ou ratio décimal
    /// (> 200, ex. `1609`). Résolue en marge (0..=128, multiple de 8) par
    /// [`WidescreenConfig::margin`] ; défaut 48 (352×224, 16:9 avec le PAR
    /// 8:7 de référence SnesLab/bsnes-hd).
    pub width: u16,
    /// Clé `s` : sprites dans les marges (M5-A3, actif en trame élargie).
    pub sprites: WsObj,
    /// Clé `S` : étirement des coordonnées de fenêtre `f(x)=2x−128`
    /// (`S2` = activé ; M5-A5) : en trame élargie, les bornes de fenêtre
    /// `[L, R]` deviennent `[2L−128, 2R−128]` dans l'espace virtuel
    /// (BG, OBJ et fenêtre couleur), sur toute la largeur.
    pub stretch_window: bool,
    /// Clé `i` : traitement des fenêtres sur les pixels des **marges**
    /// (M5-A5 ; le centre garde ses fenêtres natives) : `None` = fenêtres
    /// normales évaluées au pixel natif le plus proche, `Outside` = effets de
    /// masque CGWSEL `outside` (2) ignorés dans les marges, `OutsideAlways`
    /// = aussi `always` (0), `All` = tous les masques.
    pub ignore_window: WsIgnoreWindow,
    /// Clé `I` : coordonnée x de repli (0..=255) utilisée pour les fenêtres
    /// ignorées dans les marges (défaut 128 = centre).
    pub fallback_x: u8,
    /// Clé `o` : overscan. Sémantique d'**affichage** (branchée plus tard
    /// côté frontend/overlay) : `true` = 224 lignes actives NTSC (pas de
    /// recadrage overscan), `false` = 216 lignes (recadrage 12 lignes, défaut
    /// bsnes-hd). Le PPU expose la valeur via [`WidescreenConfig`] sans
    /// changer le rendu 4:3 ; elle entre aussi dans le calcul de
    /// [`WidescreenConfig::margin`] pour les ratios `W > 200`.
    pub overscan: bool,
    /// Clé `p` : correction d'aspect des pixels (PAR). Sémantique
    /// d'**affichage** : `true` = étirement horizontal 8:7 des pixels SNES
    /// (équivalent PAR ~1,14), `false` = pixels carrés. Le PPU expose la
    /// valeur sans changer le rendu 4:3 ; elle entre aussi dans le calcul de
    /// [`WidescreenConfig::margin`] pour les ratios `W > 200`.
    pub pixel_aspect: bool,
    /// Clés `b`/`B`/`c`/`C` : politique d'extension BG1..4 (M5-A4, mode
    /// `All` sur les modes 0–6 ; Mode 7 toujours étendu).
    pub bg: [BgWs; 4],
    /// Clé `m` : marqueur de debug des marges (M5-A2) : lignes pointillées
    /// aux colonnes adjacentes à la zone native (`Lines`) ou assombrissement
    /// de toute la largeur des marges (`Darken`), avec `alpha` 1..=10
    /// (poids de l'original : `(c·alpha + b)/(alpha+1)`), appliqué après
    /// composition et jamais en 4:3.
    pub marker: WsMarker,
}

impl Default for WidescreenConfig {
    fn default() -> Self {
        Self {
            mode: WsMode::Mode7,
            width: 48,
            sprites: WsObj::Safe,
            stretch_window: false,
            ignore_window: WsIgnoreWindow::Outside,
            fallback_x: 128,
            overscan: false,
            pixel_aspect: false,
            bg: [BgWs::AutoHorVer; 4],
            marker: WsMarker::default(),
        }
    }
}

/// Résultat de [`parse_bso`] : configuration + paires `(lettre, valeur)`
/// inconnues rencontrées (ignorées, comme dans bsnes-hd).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBso {
    pub config: WidescreenConfig,
    pub ignored_keys: Vec<(char, u32)>,
}

impl WidescreenConfig {
    /// Marge horizontale par côté (0..=128, multiple de 8) résolue depuis la
    /// clé `W`, selon la formule bsnes-hd `HdToolkit::determineWsExt` :
    ///
    /// - `W ≤ 200` : `W` colonnes par côté, ramenées au multiple de 8
    ///   inférieur (`+0,5` avant troncature si `o` ou `p` est actif, comme
    ///   bsnes-hd) ;
    /// - `W > 200` : ratio décimal `WWWH` (`w = W / 100`, `h = W % 100`, ex.
    ///   `1609` = 16:9, `201` = 2:1, `2109` = 21:9). Largeur =
    ///   `hauteur × w / h`, avec hauteur de référence 216 (`o` off) ou 224
    ///   (`o` on), corrigée du PAR 8:7 (`× 7/8`) si `p` on ; marge =
    ///   `(largeur − 256) / 2`, arrondie au multiple de 8. Un ratio dont la
    ///   largeur ≤ 256 (ex. `403` = 4:3 avec `o`+`p`) donne 0.
    ///
    /// Le résultat est borné à [`WIDESCREEN_MAX_MARGIN`] (512×224 max).
    /// `W = 0` ou un ratio invalide (`h = 0`) donnent 0 (rendu natif).
    pub fn margin(&self) -> usize {
        let ws = u32::from(self.width);
        let mut val: f64;
        if ws > 200 {
            let w = f64::from(ws / 100);
            let h = f64::from(ws % 100);
            if h == 0.0 {
                return 0;
            }
            val = if self.overscan { 224.0 } else { 216.0 };
            val *= w;
            val /= h;
            if self.pixel_aspect {
                val *= 7.0;
                val /= 8.0;
            }
            if val <= 256.0 {
                return 0;
            }
            val -= 256.0;
            val /= 2.0;
        } else {
            val = f64::from(ws);
        }
        val /= 8.0;
        if self.overscan || self.pixel_aspect {
            val += 0.5;
        }
        let count = val as usize; // troncature comme `(int)val` de bsnes-hd
        (count * 8).min(WIDESCREEN_MAX_MARGIN)
    }

    /// Sérialise la configuration au format `.bso` canonique
    /// (`w s W S i I o p b B c C m`). `parse(serialize(cfg)) == cfg`.
    pub fn to_bso_string(&self) -> String {
        let mut out = String::new();
        let mut push = |key: char, value: u32| {
            out.push(key);
            out.push_str(&value.to_string());
        };
        push('w', self.mode.to_bso());
        push('s', self.sprites.to_bso());
        push('W', u32::from(self.width));
        push('S', if self.stretch_window { 2 } else { 0 });
        push('i', self.ignore_window.to_bso());
        push('I', u32::from(self.fallback_x));
        push('o', u32::from(self.overscan));
        push('p', u32::from(self.pixel_aspect));
        push('b', self.bg[0].to_bso());
        push('B', self.bg[1].to_bso());
        push('c', self.bg[2].to_bso());
        push('C', self.bg[3].to_bso());
        push('m', self.marker.to_bso());
        out
    }
}

impl WidescreenConfig {
    /// Sérialise la configuration dans un save state (M5-D) : discriminants
    /// stables pour toutes les énumérations, ordre fixe.
    pub(crate) fn write_state(&self, w: &mut StateWriter) {
        w.u8(match self.mode {
            WsMode::None => 0,
            WsMode::Mode7 => 1,
            WsMode::All => 2,
        });
        w.u16(self.width);
        w.u8(match self.sprites {
            WsObj::Safe => 0,
            WsObj::Unsafe => 1,
            WsObj::Clip => 2,
        });
        w.bool(self.stretch_window);
        w.u8(match self.ignore_window {
            WsIgnoreWindow::None => 0,
            WsIgnoreWindow::Outside => 1,
            WsIgnoreWindow::OutsideAlways => 2,
            WsIgnoreWindow::All => 3,
        });
        w.u8(self.fallback_x);
        w.bool(self.overscan);
        w.bool(self.pixel_aspect);
        for policy in self.bg {
            match policy {
                BgWs::Off => w.u8(0),
                BgWs::On => w.u8(1),
                BgWs::AutoHorVer => w.u8(2),
                BgWs::AutoHor => w.u8(3),
                BgWs::Crop => w.u8(4),
                BgWs::CropAuto => w.u8(5),
                BgWs::Disable => w.u8(6),
                BgWs::BeforeLine(n) => {
                    w.u8(7);
                    w.u16(n);
                }
                BgWs::AfterLine(n) => {
                    w.u8(8);
                    w.u16(n);
                }
            }
        }
        w.u8(match self.marker.kind {
            WsMarkerKind::Off => 0,
            WsMarkerKind::Lines => 1,
            WsMarkerKind::Darken => 2,
        });
        w.u8(self.marker.alpha);
    }

    /// Relit une configuration widescreen depuis un save state, en validant
    /// tous les discriminants et bornes.
    pub(crate) fn read_state(r: &mut StateReader) -> Result<Self, String> {
        let mode = match r.u8()? {
            0 => WsMode::None,
            1 => WsMode::Mode7,
            2 => WsMode::All,
            v => return Err(format!("état invalide : WsMode inconnu ({v})")),
        };
        let width = r.u16()?;
        let sprites = match r.u8()? {
            0 => WsObj::Safe,
            1 => WsObj::Unsafe,
            2 => WsObj::Clip,
            v => return Err(format!("état invalide : WsObj inconnu ({v})")),
        };
        let stretch_window = r.bool()?;
        let ignore_window = match r.u8()? {
            0 => WsIgnoreWindow::None,
            1 => WsIgnoreWindow::Outside,
            2 => WsIgnoreWindow::OutsideAlways,
            3 => WsIgnoreWindow::All,
            v => return Err(format!("état invalide : WsIgnoreWindow inconnu ({v})")),
        };
        let fallback_x = r.u8()?;
        let overscan = r.bool()?;
        let pixel_aspect = r.bool()?;
        let mut bg = [BgWs::Off; 4];
        for slot in &mut bg {
            *slot = match r.u8()? {
                0 => BgWs::Off,
                1 => BgWs::On,
                2 => BgWs::AutoHorVer,
                3 => BgWs::AutoHor,
                4 => BgWs::Crop,
                5 => BgWs::CropAuto,
                6 => BgWs::Disable,
                7 => BgWs::BeforeLine(r.u16()?),
                8 => BgWs::AfterLine(r.u16()?),
                v => return Err(format!("état invalide : BgWs inconnu ({v})")),
            };
        }
        let marker_kind = match r.u8()? {
            0 => WsMarkerKind::Off,
            1 => WsMarkerKind::Lines,
            2 => WsMarkerKind::Darken,
            v => return Err(format!("état invalide : WsMarkerKind inconnu ({v})")),
        };
        let alpha = r.u8()?;
        if !(1..=10).contains(&alpha) {
            return Err(format!("état invalide : alpha de marqueur {alpha}"));
        }
        Ok(Self {
            mode,
            width,
            sprites,
            stretch_window,
            ignore_window,
            fallback_x,
            overscan,
            pixel_aspect,
            bg,
            marker: WsMarker {
                kind: marker_kind,
                alpha,
            },
        })
    }
}

impl WsMode {
    fn from_bso(n: u32) -> Self {
        match n {
            1 => Self::All,
            2 => Self::Mode7,
            _ => Self::None,
        }
    }

    fn to_bso(self) -> u32 {
        match self {
            Self::None => 0,
            Self::All => 1,
            Self::Mode7 => 2,
        }
    }

    /// Libellé court pour les messages/statistiques.
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "off",
            Self::Mode7 => "Mode 7",
            Self::All => "toutes scènes",
        }
    }
}

impl WsObj {
    fn from_bso(n: u32) -> Self {
        match n {
            1 => Self::Unsafe,
            2 => Self::Clip,
            _ => Self::Safe,
        }
    }

    fn to_bso(self) -> u32 {
        match self {
            Self::Safe => 0,
            Self::Unsafe => 1,
            Self::Clip => 2,
        }
    }
}

impl WsIgnoreWindow {
    fn from_bso(n: u32) -> Self {
        match n {
            0 => Self::None,
            1 => Self::Outside,
            2 => Self::OutsideAlways,
            3 => Self::All,
            _ => Self::None,
        }
    }

    fn to_bso(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Outside => 1,
            Self::OutsideAlways => 2,
            Self::All => 3,
        }
    }
}

fn apply_key(config: &mut WidescreenConfig, ignored: &mut Vec<(char, u32)>, key: char, n: u32) {
    match key {
        'p' => config.pixel_aspect = n == 1,
        'o' => config.overscan = n == 1,
        'w' => config.mode = WsMode::from_bso(n),
        'W' => config.width = n.min(u16::MAX as u32) as u16,
        's' => config.sprites = WsObj::from_bso(n),
        'S' => config.stretch_window = n == 2,
        'i' => config.ignore_window = WsIgnoreWindow::from_bso(n),
        'I' => config.fallback_x = if n > 255 { 128 } else { n as u8 },
        'b' => config.bg[0] = BgWs::from_bso(n),
        'B' => config.bg[1] = BgWs::from_bso(n),
        'c' => config.bg[2] = BgWs::from_bso(n),
        'C' => config.bg[3] = BgWs::from_bso(n),
        'm' => config.marker = WsMarker::from_bso(n),
        _ => ignored.push((key, n)),
    }
}

/// Analyse un fichier `.bso` (mêmes règles que bsnes-hd : paires
/// lettre+nombre, `%` bascule les commentaires, lettres inconnues ignorées,
/// une lettre sans nombre est sans effet, un nombre sans lettre est ignoré).
///
/// Exemple (Super Mario World non élargi, désactiver à la fin)
///
/// ```
/// use sfcrecomp_core::widescreen::{parse_bso, WsMode, WsObj};
/// let parsed = parse_bso("w1s1W48S2i0o1p1b1B1c1");
/// assert_eq!(parsed.ignored_keys, vec![]);
/// assert_eq!(parsed.config.mode, WsMode::All);
/// assert_eq!(parsed.config.sprites, WsObj::Unsafe);
/// assert_eq!(parsed.config.width, 48);
/// ```
pub fn parse_bso(text: &str) -> ParsedBso {
    let mut config = WidescreenConfig::default();
    let mut ignored = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut key: Option<char> = None;
    let mut num: u32 = 0;
    let mut enabled = true;
    while i < bytes.len() {
        let v = bytes[i];
        i += 1;
        if v == b'%' {
            enabled = !enabled;
        }
        if !enabled {
            continue;
        }
        if v.is_ascii_alphabetic() {
            key = Some(char::from(v));
        } else if key.is_some() && v.is_ascii_digit() {
            num = num.saturating_mul(10).saturating_add(u32::from(v - b'0'));
            if i == bytes.len() || !bytes[i].is_ascii_digit() {
                if let Some(key) = key.take() {
                    apply_key(&mut config, &mut ignored, key, num);
                }
                num = 0;
            }
        }
    }
    ParsedBso {
        config,
        ignored_keys: ignored,
    }
}

/// Chemins candidats du fichier `.bso` associé à une ROM :
/// `<rom>.bso` (extension remplacée) puis `<rom fichier>.bso` (suffixé),
/// à l'image de la découverte de bsnes-hd.
pub fn bso_candidates(rom: &Path) -> [PathBuf; 2] {
    let mut appended = rom.as_os_str().to_owned();
    appended.push(".bso");
    [rom.with_extension("bso"), PathBuf::from(appended)]
}

/// Découvre le fichier `.bso` d'une ROM s'il existe (dossier de la ROM).
pub fn discover_bso(rom: &Path) -> Option<PathBuf> {
    bso_candidates(rom).into_iter().find(|p| p.is_file())
}

/// Lit et analyse un fichier `.bso` ; les clés inconnues sont ignorées
/// silencieusement (parité bsnes-hd).
pub fn read_bso(path: &Path) -> Result<WidescreenConfig, String> {
    let text =
        std::fs::read_to_string(path).map_err(|e| format!("lecture {}: {e}", path.display()))?;
    Ok(parse_bso(&text).config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn defaults_match_bsnes_hd_mode7_profile() {
        let cfg = WidescreenConfig::default();
        assert_eq!(cfg.mode, WsMode::Mode7);
        assert_eq!(cfg.width, 48); // 352×224 avec PAR 8:7 (SnesLab)
        assert_eq!(cfg.sprites, WsObj::Safe);
        assert!(!cfg.stretch_window);
        assert_eq!(cfg.ignore_window, WsIgnoreWindow::Outside);
        assert_eq!(cfg.fallback_x, 128);
        assert!(!cfg.overscan);
        assert!(!cfg.pixel_aspect);
        assert_eq!(cfg.bg, [BgWs::AutoHorVer; 4]);
        assert_eq!(
            cfg.marker,
            WsMarker {
                kind: WsMarkerKind::Off,
                alpha: 1
            }
        );
    }

    #[test]
    fn parses_smw_bso_reference_string() {
        // Chaîne de référence du projet wide-snes (SMW widescreen).
        let parsed = parse_bso("w1s1W48S2i0o1p1b1B1c1");
        assert!(parsed.ignored_keys.is_empty());
        let cfg = parsed.config;
        assert_eq!(cfg.mode, WsMode::All);
        assert_eq!(cfg.sprites, WsObj::Unsafe);
        assert_eq!(cfg.width, 48);
        assert!(cfg.stretch_window);
        assert_eq!(cfg.ignore_window, WsIgnoreWindow::None);
        assert!(cfg.overscan);
        assert!(cfg.pixel_aspect);
        assert_eq!(cfg.bg, [BgWs::On, BgWs::On, BgWs::On, BgWs::AutoHorVer]);
        assert_eq!(cfg.marker.kind, WsMarkerKind::Off);
    }

    #[test]
    fn parses_secret_of_mana_bso_with_comments_and_spacing() {
        let text = "\
%       SECRET OF MANA        %
  % ! needs the widescreen bps ! %
w :    1    % widescreen on %
W : 1609    % 16:9 %
s :    1    % sprites in widescreen areas %
b :    3    % BG1 auto horizontal %
B :    3    % BG2 auto horizontal %
c :    3    % BG3 auto horizontal (HUD stays 4:3) %
C :    3    % BG4 auto horizontal %
m :    0    % no ws markers %
";
        let parsed = parse_bso(text);
        let cfg = parsed.config;
        assert_eq!(cfg.mode, WsMode::All);
        assert_eq!(cfg.width, 1609);
        assert_eq!(cfg.sprites, WsObj::Unsafe);
        // 3 = auto horizontal dans le format .bso.
        assert_eq!(cfg.bg, [BgWs::AutoHor; 4]);
        assert_eq!(cfg.marker.kind, WsMarkerKind::Off);
    }

    #[test]
    fn parses_hyperzone_bso_line_threshold() {
        let parsed = parse_bso("B : 2100    s :    1    m :    0");
        let cfg = parsed.config;
        // 2100 = étendu pour y < 100 (haut de l'écran, ciel d'HyperZone).
        assert_eq!(cfg.bg[1], BgWs::BeforeLine(100));
        assert_eq!(cfg.sprites, WsObj::Unsafe);
    }

    #[test]
    fn parses_super_mario_world_gamefix_bso() {
        // Fichier `pack/gamefixes/Super Mario World.bso` de bsnes-hd.
        let text = "\
  %  Super Mario World  %  
w :    1    % permanent widescreen %
s :    1    % sprites in widescreen areas %
i :    0    % disable ignore window %
m :    0    % no ws markers %
";
        let cfg = parse_bso(text).config;
        assert_eq!(cfg.mode, WsMode::All);
        assert_eq!(cfg.sprites, WsObj::Unsafe);
        assert_eq!(cfg.ignore_window, WsIgnoreWindow::None);
        assert_eq!(cfg.marker.kind, WsMarkerKind::Off);
    }

    #[test]
    fn maps_bg_policy_codes() {
        let bg = |s: &str| parse_bso(s).config.bg[0];
        assert_eq!(bg("b0"), BgWs::Off);
        assert_eq!(bg("b1"), BgWs::On);
        assert_eq!(bg("b2"), BgWs::AutoHorVer);
        assert_eq!(bg("b3"), BgWs::AutoHor);
        assert_eq!(bg("b10"), BgWs::Crop);
        assert_eq!(bg("b11"), BgWs::CropAuto);
        assert_eq!(bg("b20"), BgWs::Disable);
        assert_eq!(bg("b1100"), BgWs::AfterLine(100)); // y >= 100
        assert_eq!(bg("b2100"), BgWs::BeforeLine(100)); // y < 100
        assert_eq!(bg("b3000"), BgWs::On); // parité bsnes-hd
        assert_eq!(bg("b7"), BgWs::Off); // valeur sans signification
    }

    #[test]
    fn maps_clamped_typed_keys() {
        let cfg = |s: &str| parse_bso(s).config;
        // s : 0 safe, 1 unsafe, 2 clip, autre -> safe.
        assert_eq!(cfg("s0").sprites, WsObj::Safe);
        assert_eq!(cfg("s1").sprites, WsObj::Unsafe);
        assert_eq!(cfg("s2").sprites, WsObj::Clip);
        assert_eq!(cfg("s9").sprites, WsObj::Safe);
        // w : 0 none, 1 all, 2 mode7, autre -> none.
        assert_eq!(cfg("w0").mode, WsMode::None);
        assert_eq!(cfg("w1").mode, WsMode::All);
        assert_eq!(cfg("w2").mode, WsMode::Mode7);
        assert_eq!(cfg("w9").mode, WsMode::None);
        // i : 0..=3, autre -> none ; I : >255 -> 128.
        assert_eq!(cfg("i3").ignore_window, WsIgnoreWindow::All);
        assert_eq!(cfg("i9").ignore_window, WsIgnoreWindow::None);
        assert_eq!(cfg("I40").fallback_x, 40);
        assert_eq!(cfg("I300").fallback_x, 128);
        // S : 2 -> activé uniquement.
        assert!(cfg("S2").stretch_window);
        assert!(!cfg("S0").stretch_window);
        assert!(!cfg("S1").stretch_window);
        // o / p : 1 -> activé.
        assert!(cfg("o1").overscan);
        assert!(cfg("p1").pixel_aspect);
        // m : 0 off, 1..=10 lignes, 11..=20 assombrir, hors bornes -> off.
        assert_eq!(
            cfg("m5").marker,
            WsMarker {
                kind: WsMarkerKind::Lines,
                alpha: 5
            }
        );
        assert_eq!(
            cfg("m15").marker,
            WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 5
            }
        );
        assert_eq!(cfg("m25").marker.kind, WsMarkerKind::Off);
    }

    #[test]
    fn percent_toggles_comment_blocks() {
        let cfg = parse_bso("w1% ceci contient w2 et s1 %s2").config;
        assert_eq!(cfg.mode, WsMode::All); // le w2 du commentaire est ignoré
        assert_eq!(cfg.sprites, WsObj::Clip);
    }

    #[test]
    fn unknown_letters_are_ignored_and_collected() {
        let parsed = parse_bso("w1Q5s2x3");
        assert_eq!(parsed.config.mode, WsMode::All);
        assert_eq!(parsed.config.sprites, WsObj::Clip);
        assert_eq!(parsed.ignored_keys, vec![('Q', 5), ('x', 3)]);
    }

    #[test]
    fn digits_without_letter_and_letters_without_digits_are_ignored() {
        // Nombre sans lettre ignoré ; lettre finale sans nombre sans effet.
        let cfg = parse_bso("5w1s").config;
        assert_eq!(cfg.mode, WsMode::All);
        assert_eq!(cfg.sprites, WsObj::Safe);
    }

    #[test]
    fn multi_digit_values_and_newlines() {
        let cfg = parse_bso("w\n1\r\nW1609\n").config;
        assert_eq!(cfg.mode, WsMode::All);
        assert_eq!(cfg.width, 1609);
    }

    #[test]
    fn serialize_uses_canonical_order() {
        assert_eq!(
            WidescreenConfig::default().to_bso_string(),
            "w2s0W48S0i1I128o0p0b2B2c2C2m0"
        );
    }

    #[test]
    fn round_trip_default() {
        let cfg = WidescreenConfig::default();
        assert_eq!(parse_bso(&cfg.to_bso_string()).config, cfg);
    }

    #[test]
    fn round_trip_full() {
        let cfg = WidescreenConfig {
            mode: WsMode::All,
            width: 1609,
            sprites: WsObj::Clip,
            stretch_window: true,
            ignore_window: WsIgnoreWindow::All,
            fallback_x: 40,
            overscan: true,
            pixel_aspect: true,
            bg: [
                BgWs::Crop,
                BgWs::Disable,
                BgWs::BeforeLine(4),
                BgWs::AfterLine(200),
            ],
            marker: WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 9,
            },
        };
        assert_eq!(parse_bso(&cfg.to_bso_string()).config, cfg);
    }

    #[test]
    fn margin_from_bso_width_and_ratios() {
        let with = |width: u16| WidescreenConfig {
            width,
            ..WidescreenConfig::default()
        };
        // W ≤ 200 : colonnes par côté, multiple de 8 inférieur, borné à 128.
        assert_eq!(with(0).margin(), 0);
        assert_eq!(with(7).margin(), 0);
        assert_eq!(with(8).margin(), 8);
        assert_eq!(with(47).margin(), 40);
        assert_eq!(with(48).margin(), 48);
        assert_eq!(with(64).margin(), 64);
        assert_eq!(with(96).margin(), 96);
        assert_eq!(with(128).margin(), 128);
        assert_eq!(with(129).margin(), 128);
        assert_eq!(with(200).margin(), 128); // borné à 512×224

        // W > 200 : ratio décimal, défauts p=off o=off (hauteur 216).
        assert_eq!(with(1609).margin(), 64); // 16:9
        assert_eq!(with(201).margin(), 88); // 2:1
        assert_eq!(with(2109).margin(), 120); // 21:9 (124 -> tronqué à 120)
        assert_eq!(with(403).margin(), 16); // 4:3
        // Ratios invalides ou trop étroits -> marge 0 (rendu natif).
        assert_eq!(with(250).margin(), 0); // 2:50
        assert_eq!(with(300).margin(), 0); // h = 0
        assert_eq!(with(1600).margin(), 0); // h = 0
        assert_eq!(with(9999).margin(), 0); // 99:99 = 1 -> 216 ≤ 256

        // p (PAR 8:7) et o (overscan 224) modifient le calcul comme bsnes-hd.
        let with_po = |width: u16, pixel_aspect: bool, overscan: bool| WidescreenConfig {
            width,
            pixel_aspect,
            overscan,
            ..WidescreenConfig::default()
        };
        assert_eq!(with_po(1609, true, true).margin(), 48); // 352×224 (défaut)
        assert_eq!(with_po(201, true, true).margin(), 72);
        assert_eq!(with_po(2109, true, true).margin(), 104);
        assert_eq!(with_po(403, true, true).margin(), 0); // 4:3 + PAR -> 256 px
        assert_eq!(with_po(1609, false, true).margin(), 72);
        assert_eq!(with_po(1609, true, false).margin(), 40);
        assert_eq!(with_po(1609, false, false).margin(), 64);
        // W ≤ 200 : +0,5 avant troncature si o ou p actif (arrondi supérieur).
        assert_eq!(with_po(52, false, false).margin(), 48);
        assert_eq!(with_po(52, false, true).margin(), 56);
        assert_eq!(with_po(52, true, false).margin(), 56);
    }

    #[test]
    fn par_overscan_and_width_round_trip() {
        let parsed = parse_bso("W1609p1o1m15");
        let cfg = parsed.config;
        assert_eq!(cfg.width, 1609);
        assert!(cfg.pixel_aspect);
        assert!(cfg.overscan);
        assert_eq!(cfg.margin(), 48);
        assert_eq!(
            cfg.marker,
            WsMarker {
                kind: WsMarkerKind::Darken,
                alpha: 5
            }
        );
        // Ordre canonique : ... o p ... m.
        let text = cfg.to_bso_string();
        assert!(text.contains("W1609S0i1I128o1p1"));
        assert_eq!(parse_bso(&text).config, cfg);
    }

    #[test]
    fn candidate_paths_replace_then_append_extension() {
        let rom = Path::new("roms").join("Chrono Trigger (USA) (Traduit en FR v2.00).sfc");
        let cands = bso_candidates(&rom);
        assert_eq!(
            cands[0],
            Path::new("roms").join("Chrono Trigger (USA) (Traduit en FR v2.00).bso")
        );
        assert_eq!(
            cands[1],
            Path::new("roms").join("Chrono Trigger (USA) (Traduit en FR v2.00).sfc.bso")
        );
    }

    #[test]
    fn discovery_and_read_round_trip_from_file() {
        let mut dir = std::env::temp_dir();
        dir.push(format!("sfcrecomp-bso-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let rom = dir.join("game.sfc");
        std::fs::write(&rom, b"dummy").expect("rom");
        let bso = dir.join("game.bso");
        let mut f = std::fs::File::create(&bso).expect("bso");
        writeln!(f, "% fixture %").expect("write");
        writeln!(f, "w1s2W64").expect("write");
        drop(f);

        let found = discover_bso(&rom).expect("découverte");
        assert_eq!(found, bso);
        let cfg = read_bso(&found).expect("lecture");
        assert_eq!(cfg.mode, WsMode::All);
        assert_eq!(cfg.sprites, WsObj::Clip);
        assert_eq!(cfg.width, 64);

        std::fs::remove_file(&bso).ok();
        std::fs::remove_file(&rom).ok();
        std::fs::remove_dir(&dir).ok();
        assert_eq!(discover_bso(&rom), None);
    }
}
