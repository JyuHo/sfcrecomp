//! Coquille de la fenêtre et écran Bibliothèque : en-tête, filtres, grille de
//! jaquettes, fiche du jeu sélectionné et légende des touches.

use super::*;
use crate::text::wrap_text;
use crate::theme::{Rgb, Theme, Tone};

const TITLE: TextStyle = TextStyle::new(28.0, Face::Title);
const SUBTITLE: TextStyle = TextStyle::new(22.0, Face::Title);
const BODY: TextStyle = TextStyle::new(17.0, Face::Regular);
const STRONG: TextStyle = TextStyle::new(17.0, Face::SemiBold);
const SMALL: TextStyle = TextStyle::new(15.0, Face::Regular);
const SMALL_STRONG: TextStyle = TextStyle::new(14.5, Face::SemiBold);

const HEADER_H: f32 = 70.0;
const FOOTER_H: f32 = 52.0;

/// Zone logique (x, y, largeur, hauteur).
type Area = (f32, f32, f32, f32);

fn hit(a: Area, idx: usize) -> Hit {
    Hit::new(a.0, a.1, a.2, a.3, idx)
}

fn hovered(state: &LibraryState, a: Area) -> bool {
    state.hover.is_some_and(|(x, y)| hit(a, 0).contains(x, y))
}

/// Ordonnée du sommet des capitales pour centrer un texte dans une zone.
fn middle(a: Area, style: TextStyle) -> f32 {
    a.1 + (a.3 - style.cap()) * 0.5
}

/// Filtres de la colonne de gauche, dans l'ordre d'affichage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Filter {
    All,
    Recent,
    Favorites,
    Compiled,
    Wide,
    Region(&'static str),
}

pub(super) const FILTERS: [(Filter, &str); 9] = [
    (Filter::All, "Tous les jeux"),
    (Filter::Recent, "Récents"),
    (Filter::Favorites, "Favoris"),
    (Filter::Compiled, "Recompilés"),
    (Filter::Wide, "Écran large"),
    (Filter::Region("USA"), "USA"),
    (Filter::Region("EUROPE"), "Europe"),
    (Filter::Region("JAPON"), "Japon"),
    (Filter::Region("AUTRES"), "Autres"),
];

/// Indice de clic du bouton « Ajouter un dossier ».
pub(super) const ADD_FOLDER: usize = FILTERS.len();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Sort {
    #[default]
    Name,
    Played,
    Size,
}

impl Sort {
    pub(super) fn next(self) -> Self {
        match self {
            Self::Name => Self::Played,
            Self::Played => Self::Size,
            Self::Size => Self::Name,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Name => "Trier : nom",
            Self::Played => "Trier : dernière partie",
            Self::Size => "Trier : taille",
        }
    }
}

/// Titre sans les mentions entre parenthèses ou crochets des noms de fichiers.
pub(super) fn clean_title(name: &str) -> &str {
    let end = name.find([' ', '_']).map_or(name.len(), |_| {
        ["(", "["]
            .iter()
            .filter_map(|c| name.find(c))
            .filter(|&i| i > 0)
            .min()
            .unwrap_or(name.len())
    });
    name[..end].trim_end_matches([' ', '_'])
}

/// Durée écoulée depuis la dernière partie, en clair.
pub(super) fn elapsed_label(seconds: u64) -> String {
    let plural = |n: u64, unit: &str| {
        let s = if n > 1 && !unit.ends_with('s') {
            "s"
        } else {
            ""
        };
        format!("Il y a {n} {unit}{s}")
    };
    match seconds {
        0..=119 => "À l’instant".to_string(),
        120..=3_599 => plural(seconds / 60, "minute"),
        3_600..=86_399 => plural(seconds / 3_600, "heure"),
        86_400..=2_591_999 => plural(seconds / 86_400, "jour"),
        2_592_000..=31_535_999 => plural(seconds / 2_592_000, "mois"),
        _ => plural(seconds / 31_536_000, "an"),
    }
}

/// Fond et motif des jaquettes dessinées par le programme.
const COVERS: [(Rgb, Rgb); 12] = [
    ((122, 43, 61), (233, 163, 91)),
    ((31, 79, 130), (127, 192, 232)),
    ((138, 53, 102), (243, 179, 207)),
    ((32, 52, 92), (224, 121, 63)),
    ((59, 42, 85), (168, 139, 224)),
    ((36, 76, 73), (143, 208, 184)),
    ((74, 58, 28), (216, 176, 76)),
    ((39, 90, 120), (240, 223, 166)),
    ((90, 47, 42), (231, 176, 138)),
    ((35, 82, 58), (156, 207, 126)),
    ((91, 61, 134), (242, 201, 76)),
    ((51, 55, 63), (139, 147, 163)),
];

/// Jaquette : motif géométrique tiré du nom du fichier et titre en bas.
fn draw_cover(ui: &Ui, a: Area, seed: u64, title: &str, style: TextStyle) {
    let (x, y, w, h) = a;
    let (bg, fg) = COVERS[(seed % COVERS.len() as u64) as usize];
    ui.rounded(x, y, w, h, [10.0; 4], bg);

    let line_h = style.size * 1.18;
    let pad = style.size * 0.65;
    let lines = wrap_text(title, style, w - 2.0 * pad, 2);
    let band = lines.len() as f32 * line_h + pad * 1.7;
    let art_h = h - band;

    // Repère de 160 × 72 au-dessus du titre ; `px` s'étire avec la jaquette.
    let s = art_h / 72.0;
    let px = |v: f32| x + v / 160.0 * w;
    let py = |v: f32| y + v * s;
    let cx = x + w * 0.5;
    match (seed >> 8) % 8 {
        0 => ui.polygon(
            &[
                (px(0.0), py(72.0)),
                (px(38.0), py(24.0)),
                (px(62.0), py(52.0)),
                (px(98.0), py(8.0)),
                (px(160.0), py(72.0)),
            ],
            fg,
        ),
        1 => {
            ui.circle(cx, py(32.0), 24.0 * s, fg);
            ui.fill(x, py(60.0), w, 4.0 * s, fg);
            ui.fill(x, py(68.0), w, 4.0 * s, fg);
        }
        2 => {
            ui.fill(x, py(16.0), w, 4.0 * s, fg);
            ui.polygon(
                &[
                    (cx - 9.0 * s, py(16.0)),
                    (cx + 9.0 * s, py(16.0)),
                    (cx + 52.0 * s, py(72.0)),
                    (cx - 52.0 * s, py(72.0)),
                ],
                fg,
            );
        }
        3 => ui.polygon(&star_points(cx, py(40.0), 30.0 * s), fg),
        4 => {
            for (i, top) in [44.0, 24.0, 34.0, 10.0, 28.0].into_iter().enumerate() {
                let bx = cx + (i as f32 - 2.5) * 22.0 * s + 2.0 * s;
                ui.fill(bx, py(top), 18.0 * s, (72.0 - top) * s, fg);
            }
        }
        5 => {
            for (dx, top) in [(-60.0, 10.0), (-18.0, 22.0), (24.0, 10.0)] {
                ui.rounded(cx + dx * s, py(top), 36.0 * s, 36.0 * s, [4.0 * s; 4], fg);
            }
        }
        6 => {
            // Deux arcs qui se rejoignent en pointe, haut et bas.
            let side = |i: usize, dir: f32| {
                let t = i as f32 / 24.0;
                let bulge = (t * std::f32::consts::PI).sin().powf(0.8) * 30.0;
                (cx + dir * bulge * s, py(8.0 + t * 60.0))
            };
            let mut leaf: Vec<(f32, f32)> = (0..=24).map(|i| side(i, 1.0)).collect();
            leaf.extend((1..24).rev().map(|i| side(i, -1.0)));
            ui.polygon(&leaf, fg);
            ui.line(cx, py(20.0), cx, py(64.0), 3.0 * s, bg);
        }
        _ => {
            let mut wave: Vec<(f32, f32)> = (0..=40)
                .map(|i| {
                    let t = i as f32 / 40.0;
                    let v = 36.0 - (t * 4.0 * std::f32::consts::PI).sin() * 14.0;
                    (x + t * w, py(v))
                })
                .collect();
            wave.extend([(x + w, py(72.0)), (x, py(72.0))]);
            ui.polygon(&wave, fg);
        }
    }
    for (i, line) in lines.iter().enumerate() {
        let ty = y + art_h + pad + i as f32 * line_h;
        ui.text(x + pad, ty, line, style, (255, 255, 255));
    }
}

fn draw_tag(ui: &Ui, right: f32, y: f32, text: &str, tone: Tone) {
    let w = text_width(text, SMALL_STRONG) + 16.0;
    let a = (right - w, y, w, 24.0);
    ui.rounded(a.0, a.1, a.2, a.3, [6.0; 4], tone.bg);
    ui.text(
        a.0 + 8.0,
        middle(a, SMALL_STRONG),
        text,
        SMALL_STRONG,
        tone.fg,
    );
}

/// Bouton : plein (action principale) ou discret.
fn draw_button(ui: &Ui, t: &Theme, a: Area, label: &str, primary: bool, hover: bool) {
    let radii = [10.0; 4];
    if primary {
        let fill = if hover {
            lerp_color(t.accent, (255, 255, 255), 0.18)
        } else {
            t.accent
        };
        ui.rounded(a.0, a.1, a.2, a.3, radii, fill);
    } else {
        let border = if hover { t.muted } else { t.line };
        ui.rounded_border(a.0, a.1, a.2, a.3, radii, 1.0, border, t.raised);
    }
    let style = if a.3 > 52.0 { SUBTITLE } else { STRONG };
    let color = if primary { t.on_accent } else { t.text };
    let icon = if primary { 30.0 } else { 0.0 };
    let w = text_width(&display_text(label), style) + icon;
    let x = a.0 + (a.2 - w) * 0.5;
    if primary {
        icon_play(ui, x + 9.0, a.1 + a.3 * 0.5, 18.0, color);
    }
    ui.text(x + icon, middle(a, style), label, style, color);
}

impl Frontend {
    pub(super) fn draw_library(&self, state: &mut LibraryState) {
        let (ww, wh) = self.ui_window_pixels();
        let k = ui_scale(wh);
        let (lw, lh) = (ww as f32 / k, wh as f32 / k);
        state.ui_k = k;
        let ui = Ui::new(self, k);
        let t = self.settings.theme.colors();
        self.clear_rgb(t.background);

        let foot = lh - FOOTER_H;
        self.draw_header(&ui, t, state, lw);
        state.hit_sidebar.clear();
        state.hit_cards.clear();
        state.hit_play = None;
        state.hit_recompile = None;
        state.hit_sort = None;
        state.hit_search = None;
        state.hit_bso = None;
        state.hit_projects = None;
        state.hit_engine = [None; 2];
        if state.view == LibView::Settings {
            self.draw_settings_page(&ui, t, state, lw, foot);
        } else {
            // La fiche disparaît avant les jeux quand la fenêtre est étroite.
            let side = if lw >= 760.0 { 236.0 } else { 0.0 };
            let detail = if lw >= 1040.0 { 356.0 } else { 0.0 };
            if side > 0.0 {
                self.draw_sidebar(&ui, t, state, side);
            }
            let x = side + 20.0;
            self.draw_grid(&ui, t, state, (x, HEADER_H, lw - detail - x - 20.0, foot));
            if detail > 0.0 {
                let top = HEADER_H + 20.0;
                let area = (lw - detail, top, detail - 20.0, foot - top - 20.0);
                self.draw_details(&ui, t, state, area);
            }
        }
        self.draw_footer(&ui, t, state, lw, foot);

        let modal = state.pipeline_open
            || state.bso_editor.is_some()
            || state.log_viewer.is_some()
            || state.project_picker.is_some();
        if !state.status.is_empty() && !modal {
            self.draw_toast(&ui, t, state, lw, foot);
        }
        if state.pipeline_open {
            self.draw_pipeline_modal(&ui, state);
        }
        if state.bso_editor.is_some() {
            self.draw_bso_editor_modal(&ui, state);
        }
        if state.log_viewer.is_some() {
            self.draw_log_viewer_modal(&ui, state);
        }
        if state.project_picker.is_some() {
            self.draw_project_picker_modal(&ui, state);
        }
    }

    fn draw_header(&self, ui: &Ui, t: &Theme, state: &mut LibraryState, lw: f32) {
        ui.fill(0.0, HEADER_H - 1.0, lw, 1.0, t.line);
        // Deux carrés qui se recouvrent : le jeu et sa version recompilée.
        ui.rounded(24.0, 27.0, 18.0, 18.0, [4.0; 4], (141, 188, 247));
        ui.rounded(34.0, 20.0, 17.0, 17.0, [4.0; 4], (245, 197, 66));
        ui.fill(34.0, 27.0, 8.0, 10.0, (27, 22, 5));
        let bar = (0.0, 0.0, lw, HEADER_H - 1.0);
        let mut x = 62.0;
        x += ui.text(x, middle(bar, SUBTITLE), "sfcrecomp", SUBTITLE, t.text) + 28.0;

        state.hit_tabs.clear();
        let mut tabs = vec![("Bibliothèque".to_string(), 0), ("Réglages".to_string(), 1)];
        if let Some(job) = &state.recompile_job {
            let percent = if job.is_running() {
                job.progress.percent.min(99)
            } else {
                100
            };
            tabs.push((
                recompile_badge_label(percent, state.recompile_queue.len()),
                2,
            ));
        }
        let current = (state.view == LibView::Settings) as usize;
        for (label, idx) in tabs {
            let style = if idx == current { STRONG } else { BODY };
            let a = (x, 12.0, text_width(&label, style) + 36.0, HEADER_H - 25.0);
            if idx == current {
                ui.rounded(a.0, a.1, a.2, a.3, [10.0; 4], t.raised);
            }
            let color = if idx == current || hovered(state, a) {
                t.text
            } else {
                t.muted
            };
            ui.text(a.0 + 18.0, middle(a, style), &label, style, color);
            state.hit_tabs.push(hit(a, idx));
            x += a.2 + 6.0;
        }

        let pads = self.gamepads.iter().filter(|p| !p.is_null()).count();
        let label = match pads {
            0 => "Clavier".to_string(),
            1 => "Manette connectée".to_string(),
            n => format!("{n} manettes connectées"),
        };
        if lw - 24.0 - text_width(&label, BODY) > x {
            ui.text_right(lw - 24.0, middle(bar, BODY), &label, BODY, t.muted);
        }
    }

    fn draw_sidebar(&self, ui: &Ui, t: &Theme, state: &mut LibraryState, w: f32) {
        let mut y = HEADER_H + 20.0;
        for (i, (filter, label)) in FILTERS.iter().enumerate() {
            let a = (16.0, y, w - 20.0, 44.0);
            let selected = state.filter == i;
            if selected || hovered(state, a) {
                let fill = if selected { t.raised } else { t.panel };
                ui.rounded(a.0, a.1, a.2, a.3, [10.0; 4], fill);
            }
            let (style, color) = if selected {
                (STRONG, t.text)
            } else {
                (BODY, t.muted)
            };
            ui.text(a.0 + 14.0, middle(a, style), label, style, color);
            let count = format_count(state.count(*filter));
            ui.text_right(a.0 + a.2 - 14.0, middle(a, style), &count, style, color);
            state.hit_sidebar.push(hit(a, i));
            y += 48.0;
        }
        let a = (16.0, y + 10.0, w - 20.0, 46.0);
        draw_button(ui, t, a, "Ajouter un dossier", false, hovered(state, a));
        state.hit_sidebar.push(hit(a, ADD_FOLDER));
    }

    /// `area` : x, haut, largeur, bas.
    fn draw_grid(&self, ui: &Ui, t: &Theme, state: &mut LibraryState, area: Area) {
        let (x, top, w, bottom) = area;
        let bar = (x, top + 20.0, w, 44.0);

        // Tri, puis recherche, puis titre dans la place restante.
        let sort_label = state.sort.label();
        let sort_w = text_width("Trier : dernière partie", SMALL) + 32.0;
        let sort = (x + w - sort_w, bar.1, sort_w, bar.3);
        let sort_hover = hovered(state, sort);
        let border = |hover: bool| if hover { t.muted } else { t.line };
        ui.rounded_border(
            sort.0,
            sort.1,
            sort.2,
            sort.3,
            [10.0; 4],
            1.0,
            border(sort_hover),
            t.panel,
        );
        ui.text_center(
            sort.0 + sort.2 * 0.5,
            middle(sort, SMALL),
            sort_label,
            SMALL,
            t.text,
        );
        state.hit_sort = Some(hit(sort, 0));

        let search_w = (w * 0.36).clamp(180.0, 320.0);
        let search = (sort.0 - 12.0 - search_w, bar.1, search_w, bar.3);
        let edge = if state.search_focused {
            t.accent
        } else {
            border(hovered(state, search))
        };
        let thick = if state.search_focused { 2.0 } else { 1.0 };
        ui.rounded_border(
            search.0, search.1, search.2, search.3, [10.0; 4], thick, edge, t.panel,
        );
        icon_search(ui, search.0 + 20.0, search.1 + 21.0, t.muted);
        let tx = search.0 + 40.0;
        let ty = middle(search, BODY);
        if state.search.is_empty() && !state.search_focused {
            let hint = fit_text("Rechercher un jeu", BODY, search.2 - 52.0);
            ui.text(tx, ty, &hint, BODY, t.muted);
        } else {
            // On garde la fin du texte visible pendant la saisie.
            let mut shown = state.search_display.as_str();
            while text_width(shown, BODY) > search.2 - 56.0 {
                let Some(c) = shown.chars().next() else { break };
                shown = &shown[c.len_utf8()..];
            }
            let tw = ui.text(tx, ty, shown, BODY, t.text);
            if state.search_focused && (state.frames / 30) % 2 == 0 {
                ui.fill(tx + tw + 2.0, ty - 3.0, 2.0, BODY.cap() + 6.0, t.text);
            }
        }
        state.hit_search = Some(hit(search, 0));

        let title = FILTERS[state.filter].1;
        let title = fit_text(title, TITLE, search.0 - x - 16.0);
        ui.text(x, middle(bar, TITLE), &title, TITLE, t.text);

        // Grille virtualisée.
        let (gap_x, gap_y) = (12.0, 12.0);
        let grid_top = bar.1 + bar.3 + 16.0;
        let grid_h = bottom - grid_top - 12.0;
        let cols = (((w + gap_x) / (176.0 + gap_x)) as usize).max(1);
        let card_w = (w - gap_x * (cols as f32 - 1.0)) / cols as f32;
        let cover_w = card_w - 16.0;
        let cover_h = cover_w * 0.75;
        let card_h = cover_h + 52.0;
        let rows = (((grid_h + gap_y) / (card_h + gap_y)) as usize).max(1);
        state.grid_cols = cols;
        state.grid_rows = rows;
        let sel_row = state.selected / cols;
        state.scroll_row = state
            .scroll_row
            .clamp((sel_row + 1).saturating_sub(rows), sel_row);

        let start = state.scroll_row * cols;
        let end = (start + rows * cols).min(state.filtered.len());
        for pos in start..end {
            let (col, row) = ((pos - start) % cols, (pos - start) / cols);
            let a = (
                x + col as f32 * (card_w + gap_x),
                grid_top + row as f32 * (card_h + gap_y),
                card_w,
                card_h,
            );
            let idx = state.filtered[pos];
            let entry = &state.entries[idx];
            let flags = state.flags[idx];
            if pos == state.selected {
                ui.rounded_border(a.0, a.1, a.2, a.3, [16.0; 4], 3.0, t.accent, t.raised);
            } else if hovered(state, a) {
                ui.rounded(a.0, a.1, a.2, a.3, [16.0; 4], t.panel);
            }
            let cover = (a.0 + 8.0, a.1 + 8.0, cover_w, cover_h);
            let title = clean_title(&entry.name_display);
            draw_cover(
                ui,
                cover,
                entry.seed,
                title,
                TextStyle::new(18.0, Face::Title),
            );
            if state.is_favorite(&entry.path) {
                let (sx, sy) = (cover.0 + cover_w - 18.0, cover.1 + 18.0);
                ui.circle(sx, sy, 12.0, t.background);
                ui.polygon(&star_points(sx, sy, 8.0), t.accent);
            }
            let line = (a.0 + 12.0, cover.1 + cover_h + 9.0, a.2 - 24.0, 24.0);
            ui.text(
                line.0,
                middle(line, SMALL),
                region_label(entry.region),
                SMALL,
                t.muted,
            );
            let (label, tone) = if flags.compiled {
                ("Recompilé", t.good)
            } else {
                (
                    "Interprété",
                    Tone {
                        fg: t.muted,
                        bg: t.raised,
                    },
                )
            };
            draw_tag(ui, line.0 + line.2, line.1, label, tone);
            state.hit_cards.push(hit(a, pos));
        }

        if state.filtered.is_empty() {
            let (head, help) = if state.entries.is_empty() {
                (
                    "Aucun jeu pour le moment",
                    "Ajoutez le dossier qui contient vos cartouches .sfc ou .smc.",
                )
            } else {
                (
                    "Aucun jeu ici",
                    "Changez de filtre ou modifiez votre recherche.",
                )
            };
            ui.rounded(x, grid_top, w, 130.0, [14.0; 4], t.panel);
            ui.text_center(x + w * 0.5, grid_top + 42.0, head, SUBTITLE, t.text);
            let help = fit_text(help, BODY, w - 32.0);
            ui.text_center(x + w * 0.5, grid_top + 78.0, &help, BODY, t.muted);
        }

        let total_rows = state.filtered.len().div_ceil(cols);
        if total_rows > rows {
            let track = rows as f32 * (card_h + gap_y) - gap_y;
            let thumb = (rows as f32 / total_rows as f32 * track).max(28.0);
            let pos = state.scroll_row as f32 / (total_rows - rows) as f32;
            ui.rounded(
                x + w + 6.0,
                grid_top + pos.min(1.0) * (track - thumb),
                5.0,
                thumb,
                [2.5; 4],
                t.line,
            );
        }
    }

    fn draw_details(&self, ui: &Ui, t: &Theme, state: &mut LibraryState, area: Area) {
        let (x, y, w, h) = area;
        ui.rounded(x, y, w, h, [18.0; 4], t.panel);
        let (ix, iw) = (x + 20.0, w - 40.0);
        let (Some(detail), Some(&idx)) =
            (state.detail.as_ref(), state.filtered.get(state.selected))
        else {
            let a = (x, y, w, h);
            ui.text_center(
                x + w * 0.5,
                middle(a, BODY),
                "Aucun jeu choisi",
                BODY,
                t.muted,
            );
            return;
        };
        let entry = &state.entries[idx];
        let flags = state.flags[idx];

        // La jaquette se réduit quand la fenêtre est basse.
        let cover_h = (iw * 9.0 / 16.0).min((h - 516.0).max(96.0));
        let title = clean_title(&detail.title);
        draw_cover(
            ui,
            (ix, y + 20.0, iw, cover_h),
            detail.seed,
            title,
            TextStyle::new(23.0, Face::Title),
        );
        let mut cy = y + 20.0 + cover_h + 18.0;
        let meta = format!(
            "{}   {}   {}{}",
            region_label(entry.region),
            format_size(entry.size),
            detail.mapping,
            detail
                .chip
                .as_ref()
                .map(|c| format!("   Puce {c}"))
                .unwrap_or_default()
        );
        ui.text(ix, cy, &fit_text(&meta, SMALL, iw), SMALL, t.muted);
        cy += 28.0;

        if let Some(problem) = &detail.problem {
            let lines = wrap_text(problem, BODY, iw - 32.0, 4);
            let bh = lines.len() as f32 * 22.0 + 26.0;
            ui.rounded(ix, cy, iw, bh, [12.0; 4], t.bad.bg);
            for (i, line) in lines.iter().enumerate() {
                ui.text(ix + 16.0, cy + 17.0 + i as f32 * 22.0, line, BODY, t.bad.fg);
            }
            cy += bh + 16.0;
        } else {
            let play = (ix, cy, iw, 56.0);
            draw_button(ui, t, play, "Jouer", true, hovered(state, play));
            state.hit_play = Some(hit(play, 0));
            cy += 56.0 + 18.0;

            // Moteur : le choix « Recompilé » n'existe que si le projet C existe.
            ui.text(ix, cy, "Moteur", STRONG, t.text);
            cy += 24.0;
            ui.rounded(ix, cy, iw, 46.0, [12.0; 4], t.background);
            for (i, label) in ["Recompilé", "Interpréteur"].into_iter().enumerate() {
                let a = (
                    ix + 4.0 + i as f32 * (iw - 4.0) * 0.5,
                    cy + 4.0,
                    (iw - 12.0) * 0.5,
                    38.0,
                );
                let on = flags.compiled == (i == 0);
                if on {
                    ui.rounded(a.0, a.1, a.2, a.3, [8.0; 4], t.text);
                }
                let (style, color) = match on {
                    true => (STRONG, t.background),
                    false => (BODY, t.muted),
                };
                ui.text_center(a.0 + a.2 * 0.5, middle(a, style), label, style, color);
                state.hit_engine[i] = Some(hit(a, i));
            }
            cy += 46.0 + 14.0;
            let note = if flags.compiled {
                "Le code C du jeu est utilisé."
            } else if flags.available {
                "Le jeu est émulé, sans son code C."
            } else {
                "Ce jeu n’a pas encore été recompilé."
            };
            ui.text(ix, cy, &fit_text(note, SMALL, iw), SMALL, t.muted);
            cy += 26.0;
            let recompile = (ix, cy, iw, 44.0);
            let label = if flags.available {
                "Recompiler à nouveau"
            } else {
                "Recompiler ce jeu"
            };
            draw_button(ui, t, recompile, label, false, hovered(state, recompile));
            state.hit_recompile = Some(hit(recompile, 0));
            cy += 44.0 + 16.0;
        }

        // Boutons du bas, puis informations dans la place restante.
        let by = y + h - 20.0 - 44.0;
        let half = (iw - 10.0) * 0.5;
        let wide = (ix, by, half, 44.0);
        let project = (ix + half + 10.0, by, half, 44.0);
        draw_button(ui, t, wide, "Écran large", false, hovered(state, wide));
        draw_button(ui, t, project, "Projets C", false, hovered(state, project));
        state.hit_bso = Some(hit(wide, 0));
        state.hit_projects = Some(hit(project, 0));

        let now = epoch_seconds();
        let played = state
            .prefs
            .recent
            .get(&rom_pref_key(&entry.path))
            .map_or("Jamais".to_string(), |at| {
                elapsed_label(now.saturating_sub(*at))
            });
        let wide_label = if detail.bso {
            detail.bso_summary.as_str()
        } else {
            "Désactivé"
        };
        let mut rows = vec![
            ("Dernière partie", played),
            ("Écran large", wide_label.to_string()),
            ("Patch", detail.patch.clone()),
            ("Somme de contrôle", detail.checksum.clone()),
        ];
        if state.dat.is_some() {
            rows.push(("Base de noms", detail.dat.clone()));
        }
        ui.fill(ix, cy, iw, 1.0, t.line);
        cy += 12.0;
        for (label, value) in rows {
            let a = (ix, cy, iw, 28.0);
            if a.1 + a.3 > by - 6.0 {
                break;
            }
            let lw = ui.text(ix, middle(a, SMALL), label, SMALL, t.muted);
            let value = fit_text(&value, SMALL, iw - lw - 16.0);
            ui.text_right(ix + iw, middle(a, SMALL), &value, SMALL, t.text);
            cy += a.3;
        }
    }

    fn draw_footer(&self, ui: &Ui, t: &Theme, state: &LibraryState, lw: f32, top: f32) {
        ui.fill(0.0, top, lw, 1.0, t.line);
        let pad = self.gamepads.iter().any(|p| !p.is_null());
        let settings = state.view == LibView::Settings;
        let hints: &[(&str, &str)] = match (pad, settings) {
            (true, false) => &[
                ("A", "Jouer"),
                ("X", "Écran large"),
                ("Y", "Favori"),
                ("L R", "Changer de filtre"),
                ("B", "Quitter"),
            ],
            (true, true) => &[("←→", "Modifier"), ("B", "Retour")],
            (false, false) => &[
                ("Entrée", "Jouer"),
                ("R", "Recompiler"),
                ("E", "Écran large"),
                ("F", "Favori"),
                ("Tab", "Filtre"),
                ("T", "Tri"),
                ("J", "Journal"),
                ("S", "Réglages"),
                ("Échap", "Quitter"),
            ],
            (false, true) => &[("↑↓", "Choisir"), ("←→", "Modifier"), ("Échap", "Retour")],
        };
        let mut x = 24.0;
        for (key, label) in hints {
            let button = match *key {
                "A" => Some(((217, 68, 58), (255, 255, 255))),
                "B" => Some(((245, 197, 66), (27, 22, 5))),
                "X" => Some(((47, 111, 196), (255, 255, 255))),
                "Y" => Some(((31, 122, 74), (255, 255, 255))),
                _ => None,
            }
            .filter(|_| pad);
            let key_w = if button.is_some() {
                28.0
            } else {
                text_width(key, SMALL_STRONG) + 18.0
            };
            let a = (x, top + 12.0, key_w, 28.0);
            let total = key_w + 9.0 + text_width(label, SMALL) + 24.0;
            if x + total > lw {
                break;
            }
            let color = if let Some((bg, fg)) = button {
                ui.circle(a.0 + 14.0, a.1 + 14.0, 14.0, bg);
                fg
            } else {
                ui.rounded_border(a.0, a.1, a.2, a.3, [7.0; 4], 1.0, t.line, t.background);
                t.muted
            };
            ui.text_center(
                a.0 + a.2 * 0.5,
                middle(a, SMALL_STRONG),
                key,
                SMALL_STRONG,
                color,
            );
            ui.text(x + key_w + 9.0, middle(a, SMALL), label, SMALL, t.muted);
            x += total;
        }
    }

    fn draw_toast(&self, ui: &Ui, t: &Theme, state: &LibraryState, lw: f32, foot: f32) {
        let text = fit_text(&state.status, BODY, lw - 96.0);
        let w = text_width(&text, BODY) + 40.0;
        let a = ((lw - w) * 0.5, foot - 62.0, w, 46.0);
        let (bg, fg) = if state.status_error {
            (t.bad.bg, t.bad.fg)
        } else {
            (t.text, t.background)
        };
        ui.rounded(a.0, a.1, a.2, a.3, [12.0; 4], bg);
        ui.text(a.0 + 20.0, middle(a, BODY), &text, BODY, fg);
    }

    fn draw_settings_page(&self, ui: &Ui, t: &Theme, state: &mut LibraryState, lw: f32, foot: f32) {
        let (_, _, resolution) = super::super::RES_PRESETS[self.settings.internal_res];
        let (ww, wh) = super::super::preset_dims(self.settings.window_preset);
        let yes = |v: bool| if v { "Oui" } else { "Non" }.to_string();
        let shader = self
            .overlay_shader_choices()
            .into_iter()
            .find(|(_, p)| p.as_ref().map(|(path, _)| path) == self.shader_preset.as_ref())
            .map_or("Aucun".to_string(), |(label, _)| label);
        let rows = [
            ("Résolution de rendu", resolution.to_string()),
            ("Filtre", self.settings.filter.label().to_string()),
            ("Format d’écran", self.settings.aspect.label().to_string()),
            ("Taille de la fenêtre", format!("{ww} × {wh}")),
            ("Plein écran", yes(self.settings.fullscreen)),
            (
                "Afficher les images par seconde",
                yes(self.settings.show_ips),
            ),
            ("Shader", shader),
            (
                "Thème",
                match self.settings.theme {
                    crate::theme::ThemeMode::Dark => "Sombre",
                    crate::theme::ThemeMode::Light => "Clair",
                }
                .to_string(),
            ),
        ];
        let w = (lw - 48.0).min(900.0);
        let x = (lw - w) * 0.5;
        let mut y = HEADER_H + 28.0;
        ui.text(x, y, "Réglages", TITLE, t.text);
        y += 44.0;
        let row_h = ((foot - y - 16.0) / rows.len() as f32).clamp(40.0, 64.0);
        state.hit_settings_rows.clear();
        for (i, (label, value)) in rows.iter().enumerate() {
            let a = (x, y, w, row_h);
            let selected = state.settings_selected == i;
            if selected {
                ui.rounded(a.0, a.1, a.2, a.3, [12.0; 4], t.raised);
                ui.rounded(a.0, a.1 + 10.0, 4.0, a.3 - 20.0, [2.0; 4], t.accent);
            } else {
                ui.fill(a.0, a.1 + a.3 - 1.0, a.2, 1.0, t.raised);
            }
            ui.text(a.0 + 20.0, middle(a, STRONG), label, STRONG, t.text);
            let cy = a.1 + a.3 * 0.5;
            let right = a.0 + a.2 - 24.0;
            icon_chevron_right(ui, right, cy, t.muted);
            let vw = text_width(&display_text(value), BODY);
            ui.text_right(right - 18.0, middle(a, BODY), value, BODY, t.text);
            icon_chevron_left(ui, right - 36.0 - vw, cy, t.muted);
            state.hit_settings_rows.push(hit(a, i));
            y += row_h;
        }
    }
}

fn region_label(region: &str) -> &'static str {
    match region {
        "USA" => "USA",
        "EUROPE" => "Europe",
        "JAPON" => "Japon",
        _ => "Autre",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_lose_their_file_tags() {
        assert_eq!(clean_title("Pixel Rallye (U) [!]"), "Pixel Rallye");
        assert_eq!(clean_title("Île_au_trésor_(E)"), "Île_au_trésor");
        assert_eq!(clean_title("Mini Golf 92"), "Mini Golf 92");
        assert_eq!(clean_title("(Sans titre)"), "(Sans titre)");
    }

    #[test]
    fn elapsed_time_is_written_in_french() {
        let label = |s| elapsed_label(s);
        assert_eq!(label(30), "À l’instant");
        assert_eq!(label(180), "Il y a 3 minutes");
        assert_eq!(label(3_700), "Il y a 1 heure");
        assert_eq!(label(86_400 * 5), "Il y a 5 jours");
        assert_eq!(label(2_592_000 * 2), "Il y a 2 mois");
        assert_eq!(label(31_536_000 * 2), "Il y a 2 ans");
    }
}
