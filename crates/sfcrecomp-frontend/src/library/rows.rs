//! Lignes de réglage communes aux pages Réglages, Recompilation et Jeu.
//!
//! Une page décrit ses lignes avec [`Row`] ; [`RowList`] garde la ligne
//! choisie et le défilement, dessine les lignes et traduit la souris, le
//! clavier et la manette en [`Change`].

use super::home::{Area, BODY, SMALL, SMALL_STRONG, STRONG, SUBTITLE, draw_button, hit, middle};
use super::*;
use crate::theme::{Theme, Tone};

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Control {
    Heading,
    /// Boutons côte à côte, un seul est actif.
    Choice(Vec<String>, usize),
    /// Valeur entre deux flèches, pour les listes longues.
    Cycle(String),
    Toggle(bool),
    /// Valeur, maximum et texte affiché.
    Slider(u32, u32, String),
    /// Texte éventuel, puis boutons d'action.
    Actions(Option<(String, Mark)>, Vec<&'static str>),
    /// Petites cases à bascule.
    Flags(Vec<(String, bool)>),
    /// Cases « clavier » et « manette » d'une touche.
    Cells(Vec<String>),
    /// Encadré coloré avec un bouton.
    Banner(Mark, &'static str),
    /// Champ de saisie : contenu et exemple.
    Field(String, &'static str),
    /// Dernières lignes d'un texte.
    Lines(Vec<String>),
    /// Zone dessinée par la page : hauteur et nombre de cases.
    Custom(f32, usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mark {
    Plain,
    Good,
    Bad,
}

impl Mark {
    pub(super) fn tone(self, t: &Theme) -> Tone {
        match self {
            Self::Plain => Tone {
                fg: t.text,
                bg: t.raised,
            },
            Self::Good => t.good,
            Self::Bad => t.bad,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row<I> {
    pub(super) id: Option<I>,
    pub(super) label: String,
    pub(super) hint: String,
    pub(super) control: Control,
}

impl<I> Row<I> {
    pub(super) fn new(id: I, label: &str, hint: &str, control: Control) -> Self {
        Self {
            id: Some(id),
            label: label.to_string(),
            hint: hint.to_string(),
            control,
        }
    }

    pub(super) fn heading(label: &str) -> Self {
        Self {
            id: None,
            label: label.to_string(),
            hint: String::new(),
            control: Control::Heading,
        }
    }

    pub(super) fn height(&self) -> f32 {
        match self.control {
            Control::Heading => 54.0,
            Control::Cells(_) => 50.0,
            Control::Banner(..) => 88.0,
            Control::Lines(ref lines) => lines.len() as f32 * 21.0 + 40.0,
            Control::Custom(height, _) => height,
            _ => 66.0,
        }
    }

    /// Nombre de cases parcourues par gauche et droite.
    pub(super) fn cells(&self) -> usize {
        match &self.control {
            Control::Actions(_, buttons) => buttons.len(),
            Control::Cells(cells) => cells.len(),
            Control::Flags(flags) => flags.len(),
            Control::Custom(_, cells) => *cells,
            _ => 1,
        }
    }
}

/// Ce que l'utilisateur fait sur une ligne.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Change {
    /// Clic à côté du réglage : la ligne est seulement choisie.
    Select,
    Step(i32),
    Set(usize),
    /// Position sur un curseur, de 0 à 1.
    Slide(f32),
}

pub(super) fn step(value: usize, len: usize, dir: i32) -> usize {
    (value as i32 + dir).rem_euclid(len.max(1) as i32) as usize
}

/// Nouvelle position dans une liste de `len` choix.
pub(super) fn pick(change: Change, current: usize, len: usize) -> usize {
    match change {
        Change::Set(i) => i.min(len.saturating_sub(1)),
        Change::Step(dir) => step(current, len, dir),
        _ => current,
    }
}

/// Nouvelle valeur d'un curseur de 0 à `max`.
pub(super) fn slide(change: Change, current: u32, max: u32, by: u32) -> u32 {
    match change {
        Change::Step(dir) if dir < 0 => current.saturating_sub(by),
        Change::Step(_) => (current + by).min(max),
        Change::Slide(at) => {
            let steps = (at.clamp(0.0, 1.0) * max as f32 / by as f32).round() as u32;
            (steps * by).min(max)
        }
        _ => current,
    }
}

pub(super) fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// Navigation demandée par le clavier ou la manette.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Nav {
    pub(super) vertical: i32,
    pub(super) horizontal: i32,
    pub(super) page: i32,
    pub(super) confirm: bool,
}

/// Lignes affichées par une page, sur une ou deux colonnes.
#[derive(Debug)]
pub(super) struct RowList<I> {
    pub(super) row: usize,
    pub(super) cell: usize,
    /// Première ligne visible de chaque colonne.
    tops: [usize; 2],
    /// Première ligne de la seconde colonne.
    pub(super) split: Option<usize>,
    /// La case choisie attend une touche ou du texte.
    pub(super) active: bool,
    pub(super) hits: Vec<(Area, usize, Change)>,
    drag: Option<(I, Area)>,
}

impl<I> Default for RowList<I> {
    fn default() -> Self {
        Self {
            row: 0,
            cell: 0,
            tops: [0; 2],
            split: None,
            active: false,
            hits: Vec::new(),
            drag: None,
        }
    }
}

impl<I: Copy + PartialEq> RowList<I> {
    pub(super) fn scroll_by(&mut self, rows: isize) {
        // La limite haute est appliquée au dessin, où les lignes sont connues.
        self.row = self.row.saturating_add_signed(rows);
        self.cell = 0;
    }

    /// Garde la sélection sur une ligne qui existe et peut être choisie.
    pub(super) fn settle(&mut self, rows: &[Row<I>]) {
        self.row = self.row.min(rows.len().saturating_sub(1));
        let choosable = |i: usize| rows.get(i).is_some_and(|r| r.id.is_some());
        if !choosable(self.row) {
            let before = (0..self.row).rev().find(|&i| choosable(i));
            let after = (self.row..rows.len()).find(|&i| choosable(i));
            self.row = before.or(after).unwrap_or(0);
        }
    }

    /// Ligne sous la sélection.
    pub(super) fn current(&self, rows: &[Row<I>]) -> Option<I> {
        rows.get(self.row).and_then(|r| r.id)
    }

    fn move_vertical(&mut self, rows: &[Row<I>], dir: i32) {
        let mut row = self.row;
        for _ in 0..rows.len() {
            row = step(row, rows.len(), dir);
            if rows[row].id.is_some() {
                self.row = row;
                break;
            }
        }
        self.cell = 0;
    }

    /// Passe à l'autre colonne, si elle existe ; faux sinon.
    fn change_column(&mut self, rows: &[Row<I>], dir: i32) -> bool {
        let Some(split) = self.split else {
            return false;
        };
        let range = match (self.row < split, dir > 0) {
            (true, true) => split..rows.len(),
            (false, false) => 0..split,
            _ => return false,
        };
        let Some(row) = range.clone().find(|&i| rows[i].id.is_some()) else {
            return false;
        };
        self.row = row;
        self.cell = 0;
        true
    }

    /// Traduit une entrée en changement sur une ligne. `click` est en unités
    /// logiques ; `pointer` donne la position et l'état du bouton de souris.
    pub(super) fn input(
        &mut self,
        rows: &[Row<I>],
        nav: Nav,
        click: Option<(f32, f32)>,
        pointer: Option<(f32, bool)>,
    ) -> Option<(I, Change)> {
        if let Some((id, area)) = self.drag {
            match pointer {
                Some((x, true)) => return Some((id, Change::Slide(fraction(x, area)))),
                _ => self.drag = None,
            }
        }
        self.settle(rows);
        if nav.vertical != 0 {
            self.move_vertical(rows, nav.vertical);
        }
        let row = rows.get(self.row)?;
        if let Some(id) = row.id {
            let cells = row.cells();
            let has_cells = matches!(
                row.control,
                Control::Actions(..) | Control::Flags(_) | Control::Cells(_) | Control::Custom(..)
            );
            let steps = matches!(
                row.control,
                Control::Choice(..) | Control::Cycle(_) | Control::Toggle(_) | Control::Slider(..)
            );
            if nav.horizontal != 0 {
                if steps {
                    return Some((id, Change::Step(nav.horizontal)));
                }
                let cell = self.cell.min(cells.max(1) - 1);
                let edge = if nav.horizontal > 0 {
                    cell + 1 >= cells
                } else {
                    cell == 0
                };
                if !(edge && self.change_column(rows, nav.horizontal)) && has_cells && cells > 0 {
                    self.cell = step(cell, cells, nav.horizontal);
                }
                return None;
            }
            if nav.confirm {
                return match &row.control {
                    _ if has_cells && cells > 0 => {
                        Some((id, Change::Set(self.cell.min(cells - 1))))
                    }
                    Control::Banner(..) | Control::Field(..) => Some((id, Change::Set(0))),
                    Control::Choice(..) | Control::Cycle(_) | Control::Toggle(_) => {
                        Some((id, Change::Step(1)))
                    }
                    _ => None,
                };
            }
        }
        // Les commandes sont enregistrées après leur ligne : la dernière zone
        // qui contient le pointeur est la plus précise.
        let (x, y) = click?;
        let found = self.hits.iter().rev().copied();
        let (area, index, change) = { found }.find(|(a, ..)| hit(*a, 0).contains(x, y))?;
        let id = rows.get(index)?.id?;
        self.row = index;
        self.cell = match change {
            Change::Set(cell) if cell < rows[index].cells() => cell,
            _ => 0,
        };
        let change = match change {
            Change::Slide(_) => {
                self.drag = Some((id, area));
                Change::Slide(fraction(x, area))
            }
            other => other,
        };
        Some((id, change))
    }

    /// Dessine les lignes `range` dans une colonne (x, haut, largeur, bas).
    /// Renvoie les zones à dessiner par la page.
    pub(super) fn draw(
        &mut self,
        ui: &Ui,
        t: &Theme,
        rows: &[Row<I>],
        range: std::ops::Range<usize>,
        area: Area,
        hover: Option<(f32, f32)>,
    ) -> Vec<(usize, Area)> {
        let (x, top, w, bottom) = area;
        self.settle(rows);
        let column = usize::from(self.split.is_some_and(|s| range.start >= s));
        let height =
            |range: std::ops::Range<usize>| -> f32 { rows[range].iter().map(Row::height).sum() };
        let mut first = self.tops[column].clamp(range.start, range.end.max(1) - 1);
        // Tout tient : rien à faire défiler.
        if height(range.clone()) <= bottom - top {
            first = range.start;
        } else if range.contains(&self.row) {
            let heading = self.row > range.start && rows[self.row - 1].id.is_none();
            first = first.min(self.row - usize::from(heading));
            while first < self.row && height(first..self.row + 1) > bottom - top {
                first += 1;
            }
        }
        self.tops[column] = first;

        let mut custom = Vec::new();
        let (mut y, mut shown) = (top, 0);
        for (index, row) in rows.iter().enumerate().take(range.end).skip(first) {
            let a = (x, y, w, row.height());
            if a.1 + a.3 > bottom + 0.5 {
                break;
            }
            if matches!(row.control, Control::Custom(..)) {
                custom.push((index, a));
            }
            draw_row(ui, t, self, hover, a, index, row);
            y += a.3;
            shown += 1;
        }
        if shown < range.len() {
            let track = (x + w + 8.0, top, 5.0, bottom - top);
            let unit = track.3 / range.len() as f32;
            ui.rounded(track.0, track.1, track.2, track.3, [2.5; 4], t.panel);
            let (at, len) = ((first - range.start) as f32 * unit, shown as f32 * unit);
            ui.rounded(track.0, top + at, track.2, len, [2.5; 4], t.muted);
        }
        custom
    }
}

fn fraction(x: f32, area: Area) -> f32 {
    (x - area.0) / area.2.max(1.0)
}

fn draw_row<I>(
    ui: &Ui,
    t: &Theme,
    list: &mut RowList<I>,
    hover: Option<(f32, f32)>,
    a: Area,
    index: usize,
    row: &Row<I>,
) {
    let over = |a: Area| hover.is_some_and(|(x, y)| hit(a, 0).contains(x, y));
    if row.control == Control::Heading {
        let bar = (a.0, a.1 + 12.0, a.2, a.3 - 12.0);
        ui.text(a.0, middle(bar, SUBTITLE), &row.label, SUBTITLE, t.text);
        return;
    }
    let selected = list.row == index;
    let cell = list.cell;
    let pad = 18.0;
    if let Control::Banner(mark, button) = &row.control {
        let tone = mark.tone(t);
        let b = (a.0, a.1, a.2, a.3 - 16.0);
        if selected {
            let out = (b.0 - 3.0, b.1 - 3.0, b.2 + 6.0, b.3 + 6.0);
            ui.rounded(out.0, out.1, out.2, out.3, [15.0; 4], t.accent);
        }
        ui.rounded(b.0, b.1, b.2, b.3, [12.0; 4], tone.bg);
        let bw = text_width(button, STRONG) + 40.0;
        let action = (b.0 + b.2 - bw - 14.0, b.1 + 14.0, bw, b.3 - 28.0);
        let tw = action.0 - b.0 - pad - 16.0;
        ui.text(
            b.0 + pad,
            b.1 + 19.0,
            &fit_text(&row.label, STRONG, tw),
            STRONG,
            tone.fg,
        );
        ui.text(
            b.0 + pad,
            b.1 + 44.0,
            &fit_text(&row.hint, SMALL, tw),
            SMALL,
            tone.fg,
        );
        draw_button(ui, t, action, button, false, over(action));
        list.hits.push((b, index, Change::Select));
        list.hits.push((action, index, Change::Set(0)));
        return;
    }

    if let Control::Custom(..) = row.control {
        return;
    }
    if let Control::Lines(lines) = &row.control {
        let b = (a.0, a.1 + 4.0, a.2, a.3 - 16.0);
        ui.rounded(b.0, b.1, b.2, b.3, [12.0; 4], t.panel);
        for (i, line) in lines.iter().enumerate() {
            let line = fit_text(line, SMALL, a.2 - 2.0 * pad);
            ui.text(
                a.0 + pad,
                b.1 + 14.0 + i as f32 * 21.0,
                &line,
                SMALL,
                t.muted,
            );
        }
        return;
    }

    if selected {
        ui.rounded(a.0, a.1, a.2, a.3, [12.0; 4], t.panel);
        ui.rounded(a.0, a.1 + 12.0, 4.0, a.3 - 24.0, [2.0; 4], t.accent);
    } else {
        ui.fill(a.0, a.1 + a.3 - 1.0, a.2, 1.0, t.raised);
    }
    list.hits.push((a, index, Change::Select));

    let right = a.0 + a.2 - pad;
    let cy = a.1 + a.3 * 0.5;
    let left = match &row.control {
        Control::Choice(options, on) => {
            let widths: Vec<f32> = options
                .iter()
                .map(|o| text_width(o, STRONG) + 28.0)
                .collect();
            let total: f32 = widths.iter().sum::<f32>() + 8.0;
            let box_x = right - total;
            let fill = if selected { t.background } else { t.panel };
            ui.rounded(box_x, cy - 21.0, total, 42.0, [11.0; 4], fill);
            let mut x = box_x + 4.0;
            for (i, (label, w)) in options.iter().zip(widths).enumerate() {
                let b = (x, cy - 17.0, w, 34.0);
                let (style, color) = if i == *on {
                    ui.rounded(b.0, b.1, b.2, b.3, [8.0; 4], t.text);
                    (STRONG, t.background)
                } else if over(b) {
                    (BODY, t.text)
                } else {
                    (BODY, t.muted)
                };
                ui.text_center(x + w * 0.5, middle(b, style), label, style, color);
                list.hits.push((b, index, Change::Set(i)));
                x += w;
            }
            box_x
        }
        Control::Cycle(value) => {
            let value = fit_text(value, BODY, a.2 * 0.45);
            let vw = text_width(&value, BODY).max(90.0);
            let box_x = right - vw - 92.0;
            let b = (box_x, cy - 21.0, vw + 92.0, 42.0);
            ui.rounded_border(b.0, b.1, b.2, b.3, [10.0; 4], 1.0, t.line, t.raised);
            ui.text_center(b.0 + b.2 * 0.5, middle(b, BODY), &value, BODY, t.text);
            icon_chevron_left(ui, b.0 + 20.0, cy, t.muted);
            icon_chevron_right(ui, b.0 + b.2 - 20.0, cy, t.muted);
            let half = b.2 * 0.5;
            let hits = &mut list.hits;
            hits.push(((b.0, b.1, half, b.3), index, Change::Step(-1)));
            hits.push(((b.0 + half, b.1, half, b.3), index, Change::Step(1)));
            box_x
        }
        Control::Toggle(on) => {
            let b = (right - 54.0, cy - 15.0, 54.0, 30.0);
            let (border, fill, knob) = match on {
                true => (t.accent, t.accent, t.on_accent),
                false => (t.muted, t.background, t.muted),
            };
            ui.rounded_border(b.0, b.1, b.2, b.3, [15.0; 4], 2.0, border, fill);
            let kx = if *on { b.0 + 39.0 } else { b.0 + 15.0 };
            ui.circle(kx, cy, 9.0, knob);
            let big = (b.0 - 8.0, a.1, b.2 + 16.0, a.3);
            list.hits.push((big, index, Change::Set(usize::from(!on))));
            let text = if *on { "Oui" } else { "Non" };
            let line = (b.0, a.1, b.2, a.3);
            ui.text_right(b.0 - 14.0, middle(line, BODY), text, BODY, t.muted);
            b.0 - 60.0
        }
        Control::Slider(value, max, text) => {
            let line = (right - 64.0, a.1, 64.0, a.3);
            ui.text_right(right, middle(line, STRONG), text, STRONG, t.text);
            let track = (right - 64.0 - 260.0, cy - 3.0, 244.0, 6.0);
            let at = *value as f32 / (*max).max(1) as f32;
            let empty = if selected { t.line } else { t.raised };
            ui.rounded(track.0, track.1, track.2, track.3, [3.0; 4], empty);
            let fill = track.2 * at;
            ui.rounded(track.0, track.1, fill, track.3, [3.0; 4], t.accent);
            ui.circle(track.0 + fill, cy, 11.0, t.text);
            let grip = (track.0, a.1, track.2, a.3);
            list.hits.push((grip, index, Change::Slide(0.0)));
            track.0 - 12.0
        }
        Control::Actions(note, buttons) => {
            let mut x = right;
            for (i, label) in buttons.iter().enumerate().rev() {
                let w = text_width(label, STRONG) + 32.0;
                x -= w;
                let b = (x, cy - 21.0, w, 42.0);
                if selected && cell.min(buttons.len() - 1) == i {
                    let out = (b.0 - 2.0, b.1 - 2.0, b.2 + 4.0, b.3 + 4.0);
                    ui.rounded(out.0, out.1, out.2, out.3, [12.0; 4], t.accent);
                }
                draw_button(ui, t, b, label, false, over(b));
                list.hits.push((b, index, Change::Set(i)));
                x -= 10.0;
            }
            if let Some((text, mark)) = note {
                let tone = mark.tone(t);
                let w = text_width(text, SMALL_STRONG) + 22.0;
                let b = (x - w, cy - 14.0, w, 28.0);
                ui.rounded(b.0, b.1, b.2, b.3, [7.0; 4], tone.bg);
                let ty = middle(b, SMALL_STRONG);
                ui.text(b.0 + 11.0, ty, text, SMALL_STRONG, tone.fg);
                x = b.0;
            }
            x
        }
        Control::Flags(flags) => {
            let w = 48.0;
            let first = right - flags.len() as f32 * (w + 8.0) + 8.0;
            for (i, (label, on)) in flags.iter().enumerate() {
                let b = (first + i as f32 * (w + 8.0), cy - 20.0, w, 40.0);
                if selected && cell.min(flags.len() - 1) == i {
                    let out = (b.0 - 3.0, b.1 - 3.0, b.2 + 6.0, b.3 + 6.0);
                    ui.rounded(out.0, out.1, out.2, out.3, [13.0; 4], t.accent);
                }
                let (fill, color) = match on {
                    true => (t.text, t.background),
                    false => (t.raised, t.muted),
                };
                ui.rounded(b.0, b.1, b.2, b.3, [10.0; 4], fill);
                ui.text_center(b.0 + w * 0.5, middle(b, STRONG), label, STRONG, color);
                list.hits.push((b, index, Change::Set(i)));
            }
            first
        }
        Control::Cells(cells) => {
            let w = 210.0;
            let first = right - cells.len() as f32 * (w + 10.0) + 10.0;
            for (i, label) in cells.iter().enumerate() {
                let b = (first + i as f32 * (w + 10.0), cy - 19.0, w, 38.0);
                let focus = selected && cell.min(cells.len() - 1) == i;
                let waiting = focus && list.active;
                let border = match () {
                    _ if focus => t.accent,
                    _ if over(b) => t.muted,
                    _ => t.line,
                };
                let thick = if focus { 2.0 } else { 1.0 };
                let fill = if waiting { t.accent } else { t.raised };
                ui.rounded_border(b.0, b.1, b.2, b.3, [9.0; 4], thick, border, fill);
                let (text, color) = match waiting {
                    true => ("Appuyez…".to_string(), t.on_accent),
                    false => (fit_text(label, BODY, w - 20.0), t.text),
                };
                ui.text_center(b.0 + w * 0.5, middle(b, BODY), &text, BODY, color);
                list.hits.push((b, index, Change::Set(i)));
            }
            first
        }
        Control::Field(value, example) => {
            let w = (a.2 * 0.56).min(460.0);
            let b = (right - w, cy - 21.0, w, 42.0);
            let (border, thick) = if selected {
                (t.accent, 2.0)
            } else {
                (t.line, 1.0)
            };
            ui.rounded_border(b.0, b.1, b.2, b.3, [10.0; 4], thick, border, t.background);
            let (text, color) = match value.is_empty() && !(selected && list.active) {
                true => (*example, t.muted),
                false => (value.as_str(), t.text),
            };
            // La fin du texte reste visible pendant la saisie.
            let mut shown = text;
            while text_width(shown, BODY) > w - 36.0 {
                let Some(c) = shown.chars().next() else { break };
                shown = &shown[c.len_utf8()..];
            }
            let ty = middle(b, BODY);
            let tw = ui.text(b.0 + 14.0, ty, shown, BODY, color);
            if selected && list.active {
                ui.fill(b.0 + 16.0 + tw, ty - 3.0, 2.0, BODY.cap() + 6.0, t.text);
            }
            list.hits.push((b, index, Change::Set(0)));
            b.0
        }
        Control::Heading | Control::Banner(..) | Control::Lines(_) | Control::Custom(..) => right,
    };

    let tw = left - a.0 - pad - 16.0;
    let label = fit_text(&row.label, STRONG, tw);
    if row.hint.is_empty() {
        ui.text(a.0 + pad, middle(a, STRONG), &label, STRONG, t.text);
    } else {
        ui.text(a.0 + pad, cy - 17.0, &label, STRONG, t.text);
        let hint = fit_text(&row.hint, SMALL, tw);
        ui.text(a.0 + pad, cy + 7.0, &hint, SMALL, t.muted);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_and_lists_stay_in_range() {
        assert_eq!(slide(Change::Step(-1), 3, 100, 5), 0);
        assert_eq!(slide(Change::Step(1), 98, 100, 5), 100);
        assert_eq!(slide(Change::Slide(-2.0), 50, 100, 5), 0);
        assert_eq!(slide(Change::Slide(0.52), 50, 100, 5), 50);
        assert_eq!(slide(Change::Slide(9.0), 50, 100, 5), 100);
        assert_eq!(slide(Change::Slide(0.5), 0, 16, 1), 8);
        assert_eq!(pick(Change::Step(-1), 0, 4), 3);
        assert_eq!(pick(Change::Step(1), 3, 4), 0);
        assert_eq!(pick(Change::Set(9), 0, 4), 3);
        assert_eq!(pick(Change::Select, 2, 4), 2);
    }

    fn row(id: u8, control: Control) -> Row<u8> {
        Row::new(id, "", "", control)
    }

    #[test]
    fn navigation_skips_headings_and_changes_column() {
        let actions = || Control::Actions(None, vec!["a", "b"]);
        let rows = [
            Row::heading("Titre"),
            row(1, actions()),
            row(2, Control::Toggle(false)),
            Row::heading("Autre colonne"),
            row(3, actions()),
        ];
        let mut list = RowList {
            split: Some(3),
            ..RowList::default()
        };
        let go = |vertical, horizontal| Nav {
            vertical,
            horizontal,
            ..Nav::default()
        };
        assert_eq!(list.input(&rows, go(0, 1), None, None), None);
        assert_eq!((list.row, list.cell), (1, 1));
        // Au bord droit, on passe dans la seconde colonne.
        list.input(&rows, go(0, 1), None, None);
        assert_eq!((list.row, list.cell), (4, 0));
        list.input(&rows, go(0, -1), None, None);
        assert_eq!((list.row, list.cell), (1, 0));
        list.input(&rows, go(1, 0), None, None);
        let change = list.input(&rows, go(0, 1), None, None);
        assert_eq!(change, Some((2, Change::Step(1))));
        list.input(&rows, go(1, 0), None, None);
        assert_eq!(list.row, 4);
        list.input(&rows, go(1, 0), None, None);
        assert_eq!(list.row, 1);
        let confirm = Nav {
            confirm: true,
            ..Nav::default()
        };
        let change = list.input(&rows, confirm, None, None);
        assert_eq!(change, Some((1, Change::Set(0))));
    }
}
