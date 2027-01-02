//! Page Réglages : catégories à gauche, lignes de réglage à droite.
//!
//! Chaque ligne est décrite par [`Row`] ; le dessin, la souris, le clavier et
//! la manette passent tous par les mêmes lignes et par [`Change`].

use super::home::{
    Area, BODY, HEADER_H, SMALL, SMALL_STRONG, STRONG, SUBTITLE, TITLE, draw_button, hit, hovered,
    middle,
};
use super::*;
use crate::bindings::{self, BUTTON_ORDER, BUTTONS, Bindings, SHORTCUTS, Target};
use crate::theme::{Theme, ThemeMode, Tone};
use crate::{OPT_LEVELS, PORT_DEVICES, Pick, REWIND_CHOICES, UI_SIZES};
use sfcrecomp_core::cartridge::Coprocessor;
use sfcrecomp_core::firmware;
use sfcrecomp_recomp::{CompileOptions, CompilerInfo, check_compiler, detect_compilers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Image,
    Sound,
    Controls,
    Files,
    Build,
    General,
}

const PAGES: [(Page, &str, &str); 6] = [
    (Page::Image, "Image", "Image"),
    (Page::Sound, "Son", "Son"),
    (Page::Controls, "Manettes", "Manettes et clavier"),
    (Page::Files, "Jeux et fichiers", "Jeux et fichiers"),
    (Page::Build, "Recompilation", "Recompilation"),
    (Page::General, "Général", "Général"),
];

const CHIPS: [(Coprocessor, &str); 5] = [
    (Coprocessor::Dsp1, "Super Mario Kart, Pilotwings"),
    (Coprocessor::Sa1, "Super Mario RPG, Kirby Super Star"),
    (Coprocessor::Dsp2, "Dungeon Master"),
    (Coprocessor::Dsp3, "SD Gundam GX"),
    (Coprocessor::Dsp4, "Top Gear 3000"),
];

/// Un réglage modifiable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Setting {
    Aspect,
    Filter,
    Shader,
    Resolution,
    WindowSize,
    Fullscreen,
    Vsync,
    ShowFps,
    Sound,
    Volume,
    Delay,
    MuteBackground,
    Port(usize),
    BindingKind,
    Binding(usize),
    Shortcut(usize),
    ResetBindings,
    AddFolder,
    Folder(usize),
    Chip(usize),
    ConfigFolder,
    Dat,
    CompilerStatus,
    Compiler,
    OtherCompiler,
    Optimisation,
    Jobs,
    Theme,
    UiSize,
    Rewind,
}

#[derive(Debug, Clone, PartialEq)]
enum Control {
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
    /// Cases « clavier » et « manette » d'une touche.
    Cells(Vec<String>),
    /// Encadré coloré avec un bouton.
    Banner(Mark, &'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Plain,
    Good,
    Bad,
}

impl Mark {
    fn tone(self, t: &Theme) -> Tone {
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
struct Row {
    id: Option<Setting>,
    label: String,
    hint: String,
    control: Control,
}

impl Row {
    fn new(id: Setting, label: &str, hint: &str, control: Control) -> Self {
        Self {
            id: Some(id),
            label: label.to_string(),
            hint: hint.to_string(),
            control,
        }
    }

    fn heading(label: &str) -> Self {
        Self {
            id: None,
            label: label.to_string(),
            hint: String::new(),
            control: Control::Heading,
        }
    }

    fn height(&self) -> f32 {
        match self.control {
            Control::Heading => 54.0,
            Control::Cells(_) => 50.0,
            Control::Banner(..) => 88.0,
            _ => 66.0,
        }
    }

    /// Nombre de cases parcourues par gauche et droite.
    fn cells(&self) -> usize {
        match &self.control {
            Control::Actions(_, buttons) => buttons.len(),
            Control::Cells(cells) => cells.len(),
            _ => 1,
        }
    }
}

/// Ce que l'utilisateur fait sur une ligne.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Change {
    /// Clic à côté du réglage : la ligne est seulement choisie.
    Select,
    Step(i32),
    Set(usize),
    /// Position sur un curseur, de 0 à 1.
    Slide(f32),
}

/// Attente d'une nouvelle touche ; `held` : touches déjà enfoncées au début.
struct Capture {
    target: Target,
    held: Vec<u16>,
    since: Instant,
}

enum CompilerMsg {
    Found(Vec<CompilerInfo>),
    Checked(Result<String, String>),
}

/// État de la page Réglages.
#[derive(Default)]
pub(super) struct SettingsView {
    page: usize,
    row: usize,
    cell: usize,
    top: usize,
    shortcuts: bool,
    capture: Option<Capture>,
    drag: Option<(Setting, Area)>,
    hits: Vec<(Area, usize, Change)>,
    hit_pages: Vec<Hit>,
    /// Jeux par dossier et puces avec firmware, relus à l'ouverture.
    folder_counts: Option<Vec<usize>>,
    chips: [bool; CHIPS.len()],
    compilers: Option<Vec<CompilerInfo>>,
    compiler_check: Option<Result<String, String>>,
    compiler_rx: Option<Receiver<CompilerMsg>>,
}

impl SettingsView {
    /// Force la relecture des dossiers au prochain affichage.
    pub(super) fn refresh(&mut self) {
        self.folder_counts = None;
    }

    pub(super) fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    pub(super) fn open_page(&mut self, page: usize) {
        self.page = page % PAGES.len();
        self.row = 0;
        self.cell = 0;
        self.top = 0;
        self.capture = None;
        self.drag = None;
    }

    pub(super) fn scroll_by(&mut self, rows: isize) {
        // La limite haute est appliquée au dessin, où les lignes sont connues.
        self.row = self.row.saturating_add_signed(rows);
        self.cell = 0;
    }

    fn compiler_job(&mut self, work: impl FnOnce() -> CompilerMsg + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        self.compiler_rx = Some(rx);
    }

    fn poll_compiler(&mut self) {
        let Some(msg) = self.compiler_rx.as_ref().map(Receiver::try_recv) else {
            return;
        };
        match msg {
            Ok(CompilerMsg::Found(found)) => self.compilers = Some(found),
            Ok(CompilerMsg::Checked(result)) => self.compiler_check = Some(result),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {}
        }
        self.compiler_rx = None;
    }
}

fn max_jobs() -> u32 {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(64) as u32)
}

fn step(value: usize, len: usize, dir: i32) -> usize {
    (value as i32 + dir).rem_euclid(len.max(1) as i32) as usize
}

/// Nouvelle position dans une liste de `len` choix.
fn pick(change: Change, current: usize, len: usize) -> usize {
    match change {
        Change::Set(i) => i.min(len.saturating_sub(1)),
        Change::Step(dir) => step(current, len, dir),
        _ => current,
    }
}

/// Nouvelle valeur d'un curseur de 0 à `max`.
fn slide(change: Change, current: u32, max: u32, by: u32) -> u32 {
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

/// Première touche enfoncée depuis le début de l'attente.
fn new_press(held: &mut Vec<u16>, pressed: &[u16]) -> Option<u16> {
    held.retain(|k| pressed.contains(k));
    pressed.iter().copied().find(|k| !held.contains(k))
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn no_file_dialog(state: &mut LibraryState) {
    state.set_status(
        "Le choix de fichier du système n’est pas disponible ici.",
        true,
    );
}

impl Frontend {
    pub(super) fn compile_options(&self) -> CompileOptions {
        CompileOptions {
            compiler: self.settings.compiler.clone(),
            opt_level: self.settings.opt_level,
            jobs: Some(usize::from(self.settings.jobs)).filter(|n| *n > 0),
        }
    }

    fn settings_rows(&self, state: &LibraryState) -> Vec<Row> {
        let s = &self.settings;
        let v = &state.settings;
        match PAGES[v.page].0 {
            Page::Image => {
                let sizes: Vec<String> = crate::RES_PRESETS
                    .iter()
                    .map(|(w, h, _)| format!("{w} × {h}"))
                    .collect();
                let shader = self
                    .overlay_shader_choices()
                    .into_iter()
                    .find(|(_, p)| p.as_ref().map(|(path, _)| path) == self.shader_preset.as_ref())
                    .map_or("Aucun".to_string(), |(label, _)| label);
                let aspects = crate::AspectMode::ALL;
                let filters = [
                    crate::FilterMode::Nearest,
                    crate::FilterMode::Linear,
                    crate::FilterMode::Scanlines,
                ];
                vec![
                    Row::new(
                        Setting::Aspect,
                        "Format d’écran",
                        "Étend l’image sur les côtés si le jeu le permet",
                        Control::Choice(
                            aspects.iter().map(|a| a.label().to_string()).collect(),
                            aspects.iter().position(|a| *a == s.aspect).unwrap_or(0),
                        ),
                    ),
                    Row::new(
                        Setting::Filter,
                        "Filtre",
                        "",
                        Control::Choice(
                            filters.iter().map(|f| f.label().to_string()).collect(),
                            filters.iter().position(|f| *f == s.filter).unwrap_or(0),
                        ),
                    ),
                    Row::new(
                        Setting::Shader,
                        "Shader",
                        "Fichiers .glslp du dossier shaders",
                        Control::Cycle(shader),
                    ),
                    Row::new(
                        Setting::Resolution,
                        "Résolution de rendu",
                        "",
                        Control::Choice(strings(&["720p", "1080p", "1440p", "4K"]), s.internal_res),
                    ),
                    Row::new(
                        Setting::WindowSize,
                        "Taille de la fenêtre",
                        "",
                        Control::Cycle(sizes[s.window_preset.min(sizes.len() - 1)].clone()),
                    ),
                    Row::new(
                        Setting::Fullscreen,
                        "Plein écran",
                        &format!(
                            "{} pendant le jeu",
                            self.shortcut_name(bindings::Shortcut::Fullscreen)
                        ),
                        Control::Toggle(s.fullscreen),
                    ),
                    Row::new(
                        Setting::Vsync,
                        "Synchronisation verticale",
                        "Évite les déchirures de l’image",
                        Control::Toggle(s.vsync),
                    ),
                    Row::new(
                        Setting::ShowFps,
                        "Afficher les images par seconde",
                        "",
                        Control::Toggle(s.show_ips),
                    ),
                ]
            }
            Page::Sound => vec![
                Row::new(
                    Setting::Sound,
                    "Activer le son",
                    "",
                    Control::Toggle(s.audio_enabled),
                ),
                Row::new(
                    Setting::Volume,
                    "Volume",
                    "",
                    Control::Slider(u32::from(s.volume), 100, format!("{} %", s.volume)),
                ),
                Row::new(
                    Setting::Delay,
                    "Délai du son",
                    "Court réagit plus vite, long évite les craquements",
                    Control::Choice(
                        strings(&["Court", "Normal", "Long"]),
                        usize::from(s.audio_delay),
                    ),
                ),
                Row::new(
                    Setting::MuteBackground,
                    "Couper le son en arrière-plan",
                    "Quand une autre fenêtre est active",
                    Control::Toggle(s.mute_background),
                ),
            ],
            Page::Controls => self.controls_rows(v),
            Page::Files => self.files_rows(state),
            Page::Build => self.build_rows(v),
            Page::General => vec![
                Row::new(
                    Setting::Theme,
                    "Thème",
                    "",
                    Control::Choice(
                        strings(&["Sombre", "Clair"]),
                        usize::from(s.theme == ThemeMode::Light),
                    ),
                ),
                Row::new(
                    Setting::UiSize,
                    "Taille de l’interface",
                    "",
                    Control::Choice(
                        UI_SIZES.iter().map(|n| format!("{n} %")).collect(),
                        UI_SIZES.iter().position(|n| *n == s.ui_size).unwrap_or(0),
                    ),
                ),
                Row::new(
                    Setting::Rewind,
                    "Durée du rembobinage",
                    &format!(
                        "Maintenir {} pendant le jeu",
                        self.shortcut_name(bindings::Shortcut::Rewind)
                    ),
                    Control::Choice(
                        strings(&["Aucun", "10 s", "30 s"]),
                        REWIND_CHOICES
                            .iter()
                            .position(|n| *n == s.rewind_seconds)
                            .unwrap_or(1),
                    ),
                ),
                Row::new(
                    Setting::ConfigFolder,
                    concat!("sfcrecomp ", env!("CARGO_PKG_VERSION")),
                    "Logiciel libre sous licence MIT",
                    Control::Actions(None, vec!["Ouvrir le dossier de configuration"]),
                ),
            ],
        }
    }

    fn controls_rows(&self, v: &SettingsView) -> Vec<Row> {
        let s = &self.settings;
        let names: Vec<String> = PORT_DEVICES.iter().map(|(_, _, n)| n.to_string()).collect();
        let mut rows: Vec<Row> = (0..2)
            .map(|port| {
                Row::new(
                    Setting::Port(port),
                    &format!("Port {}", port + 1),
                    "",
                    Control::Choice(
                        names.clone(),
                        PORT_DEVICES
                            .iter()
                            .position(|(d, ..)| *d == s.ports[port])
                            .unwrap_or(0),
                    ),
                )
            })
            .collect();
        rows.push(Row::new(
            Setting::BindingKind,
            "Touches",
            "Validez une case, puis appuyez",
            Control::Choice(
                strings(&["Boutons du jeu", "Raccourcis"]),
                usize::from(v.shortcuts),
            ),
        ));
        let joined = |pair: [u16; 2], name: &dyn Fn(u16) -> String| match pair {
            [bindings::NONE, _] => "Non défini".to_string(),
            [first, bindings::NONE] => name(first),
            [first, second] => format!("{} ou {}", name(first), name(second)),
        };
        if v.shortcuts {
            rows.extend(SHORTCUTS.iter().enumerate().map(|(i, (_, _, label, _))| {
                let key = self.key_name(s.bindings.shortcuts[i]);
                Row::new(Setting::Shortcut(i), label, "", Control::Cells(vec![key]))
            }));
        } else {
            rows.extend(BUTTON_ORDER.iter().map(|&i| {
                let cells = vec![
                    joined(s.bindings.keys[i], &|c| self.key_name(c)),
                    joined(s.bindings.pads[i], &bindings::pad_label),
                ];
                Row::new(Setting::Binding(i), BUTTONS[i], "", Control::Cells(cells))
            }));
        }
        rows.push(Row::new(
            Setting::ResetBindings,
            "Touches par défaut",
            "Boutons du jeu et raccourcis",
            Control::Actions(None, vec!["Rétablir"]),
        ));
        rows
    }

    fn files_rows(&self, state: &LibraryState) -> Vec<Row> {
        let v = &state.settings;
        let mut rows = vec![Row::new(
            Setting::AddFolder,
            "Dossiers de jeux",
            "Fichiers .sfc et .smc, sous-dossiers compris",
            Control::Actions(None, vec!["Ajouter un dossier"]),
        )];
        for (i, dir) in state.prefs.dirs.iter().enumerate() {
            let count = v.folder_counts.as_ref().and_then(|c| c.get(i)).copied();
            let hint = match count.unwrap_or(0) {
                _ if !dir.is_dir() => "Dossier introuvable".to_string(),
                0 => "Aucun jeu".to_string(),
                1 => "1 jeu".to_string(),
                n => format!("{} jeux", format_count(n)),
            };
            rows.push(Row::new(
                Setting::Folder(i),
                &dir.display().to_string(),
                &hint,
                Control::Actions(None, vec!["Actualiser", "Retirer"]),
            ));
        }
        rows.push(Row::heading("Puces des cartouches"));
        for (i, (chip, games)) in CHIPS.iter().enumerate() {
            let needed = !matches!(chip, Coprocessor::Dsp1 | Coprocessor::Sa1);
            let (text, mark) = match (v.chips[i], needed) {
                (true, _) => ("Fichier en place", Mark::Good),
                (false, true) => ("Fichier manquant", Mark::Bad),
                (false, false) => ("Aucun fichier nécessaire", Mark::Good),
            };
            let buttons = match (needed, v.chips[i]) {
                (true, false) => vec!["Choisir le fichier"],
                (true, true) => vec!["Remplacer"],
                _ => vec![],
            };
            rows.push(Row::new(
                Setting::Chip(i),
                chip.label(),
                games,
                Control::Actions(Some((text.to_string(), mark)), buttons),
            ));
        }
        rows.push(Row::heading("Emplacements"));
        let config = crate::config_path()
            .and_then(|p| p.parent().map(|d| d.display().to_string()))
            .unwrap_or_else(|| "Dossier introuvable".to_string());
        rows.push(Row::new(
            Setting::ConfigFolder,
            "États, projets C et réglages",
            &config,
            Control::Actions(None, vec!["Ouvrir"]),
        ));
        let dat = match &self.settings.dat {
            Some(path) => path.display().to_string(),
            None => "Fichier DAT No-Intro ou Redump, pour identifier les jeux".to_string(),
        };
        let buttons = match &self.settings.dat {
            Some(_) => vec!["Changer", "Retirer"],
            None => vec!["Choisir un fichier"],
        };
        let note = state
            .dat
            .is_none()
            .then(|| state.dat_note.clone())
            .filter(|_| self.settings.dat.is_some())
            .map(|note| (note, Mark::Bad));
        rows.push(Row::new(
            Setting::Dat,
            "Base de noms",
            &dat,
            Control::Actions(note, buttons),
        ));
        rows
    }

    fn build_rows(&self, v: &SettingsView) -> Vec<Row> {
        let s = &self.settings;
        let found = v.compilers.as_deref();
        let label_of = |command: &str| {
            let known = found
                .unwrap_or(&[])
                .iter()
                .find(|c| c.command == command)
                .map(|c| c.label.clone());
            known.unwrap_or_else(|| command.to_string())
        };
        let current = match &s.compiler {
            Some(command) => Some(label_of(command)),
            None => found.and_then(|f| f.first()).map(|c| c.label.clone()),
        };
        let busy = v.compiler_rx.is_some();
        let (mark, title, hint) = match (&v.compiler_check, current) {
            _ if busy && found.is_some() => (
                Mark::Plain,
                "Essai en cours…".to_string(),
                "Compilation d’une petite bibliothèque".to_string(),
            ),
            _ if found.is_none() => (
                Mark::Plain,
                "Recherche d’un compilateur…".to_string(),
                String::new(),
            ),
            (Some(Err(e)), _) => (
                Mark::Bad,
                "L’essai a échoué".to_string(),
                e.lines().next().unwrap_or("").to_string(),
            ),
            (_, None) => (
                Mark::Bad,
                "Aucun compilateur C trouvé".to_string(),
                if cfg!(target_os = "windows") {
                    "Installez les outils de génération C++ de Visual Studio."
                } else {
                    "Installez GCC ou Clang avec le gestionnaire de paquets du système."
                }
                .to_string(),
            ),
            (Some(Ok(_)), Some(name)) => (
                Mark::Good,
                format!("Compilateur prêt : {name}"),
                "L’essai a réussi.".to_string(),
            ),
            (None, Some(name)) => (
                Mark::Good,
                format!("Compilateur trouvé : {name}"),
                "Un essai compile une petite bibliothèque.".to_string(),
            ),
        };
        let mut rows = vec![Row::new(
            Setting::CompilerStatus,
            &title,
            &hint,
            Control::Banner(mark, "Essayer"),
        )];
        if !cfg!(target_os = "windows") {
            let value = match &s.compiler {
                Some(command) => label_of(command),
                None => "Automatique".to_string(),
            };
            rows.push(Row::new(
                Setting::Compiler,
                "Compilateur C",
                "Détectés sur cet ordinateur",
                Control::Cycle(value),
            ));
            rows.push(Row::new(
                Setting::OtherCompiler,
                "Autre compilateur",
                "GCC, Clang ou un programme compatible",
                Control::Actions(None, vec!["Choisir un programme"]),
            ));
        }
        rows.push(Row::new(
            Setting::Optimisation,
            "Optimisation",
            "Une optimisation forte rend la compilation plus longue",
            Control::Choice(
                OPT_LEVELS.iter().map(|(_, _, n)| n.to_string()).collect(),
                OPT_LEVELS
                    .iter()
                    .position(|(l, ..)| *l == s.opt_level)
                    .unwrap_or(1),
            ),
        ));
        if !cfg!(target_os = "windows") {
            let max = max_jobs();
            let value = match s.jobs {
                0 => "Auto".to_string(),
                n => n.to_string(),
            };
            rows.push(Row::new(
                Setting::Jobs,
                "Compilations en parallèle",
                &format!("Sur {max} cœurs logiques"),
                Control::Slider(u32::from(s.jobs).min(max), max, value),
            ));
        }
        rows
    }

    fn apply_setting(&mut self, state: &mut LibraryState, id: Setting, change: Change) {
        if change == Change::Select {
            return;
        }
        let on = |current: bool| match change {
            Change::Set(v) => v != 0,
            _ => !current,
        };
        let s = &mut self.settings;
        match id {
            Setting::Aspect => {
                let all = crate::AspectMode::ALL;
                let at = all.iter().position(|a| *a == s.aspect).unwrap_or(0);
                s.aspect = all[pick(change, at, all.len())];
            }
            Setting::Filter => {
                let all = [
                    crate::FilterMode::Nearest,
                    crate::FilterMode::Linear,
                    crate::FilterMode::Scanlines,
                ];
                let at = all.iter().position(|f| *f == s.filter).unwrap_or(0);
                s.filter = all[pick(change, at, all.len())];
            }
            Setting::Shader => {
                if let Change::Step(dir) = change {
                    self.overlay_adjust_shader(dir);
                }
            }
            Setting::Resolution => {
                s.internal_res = pick(change, s.internal_res, crate::RES_PRESETS.len());
            }
            Setting::WindowSize => {
                s.window_preset = pick(change, s.window_preset, crate::RES_PRESETS.len());
                if !s.fullscreen {
                    self.apply_window_size();
                }
            }
            Setting::Fullscreen => self.toggle_fullscreen(),
            Setting::Vsync => {
                s.vsync = on(s.vsync);
                self.apply_vsync();
            }
            Setting::ShowFps => s.show_ips = on(s.show_ips),
            Setting::Sound => s.audio_enabled = on(s.audio_enabled),
            Setting::Volume => s.volume = slide(change, u32::from(s.volume), 100, 5) as u8,
            Setting::Delay => s.audio_delay = pick(change, usize::from(s.audio_delay), 3) as u8,
            Setting::MuteBackground => s.mute_background = on(s.mute_background),
            Setting::Port(port) => {
                let at = PORT_DEVICES.iter().position(|(d, ..)| *d == s.ports[port]);
                let next = pick(change, at.unwrap_or(0), PORT_DEVICES.len());
                s.ports[port] = PORT_DEVICES[next].0;
                self.port_devices = s.ports;
            }
            Setting::BindingKind => {
                let v = &mut state.settings;
                v.shortcuts = pick(change, usize::from(v.shortcuts), 2) == 1;
            }
            Setting::Binding(i) => {
                let target = match change {
                    Change::Set(1) => Target::Pad(i),
                    _ => Target::Key(i),
                };
                self.start_capture(state, target);
            }
            Setting::Shortcut(i) => self.start_capture(state, Target::Shortcut(i)),
            Setting::ResetBindings => {
                s.bindings = Bindings::default();
                state.set_status("Touches par défaut rétablies.", false);
            }
            Setting::AddFolder => {
                if !self.ask_path(Pick::GameFolder) {
                    no_file_dialog(state);
                }
            }
            Setting::Folder(i) if i < state.prefs.dirs.len() => {
                if change == Change::Set(1) {
                    state.prefs.dirs.remove(i);
                    state.prefs.save();
                    state.set_status(
                        "Dossier retiré de la bibliothèque. Les fichiers restent en place.",
                        false,
                    );
                }
                state.rescan();
                if change != Change::Set(1) {
                    let n = format_count(state.entries.len());
                    state.set_status(format!("Dossiers relus, {n} jeux au total."), false);
                }
            }
            Setting::Folder(_) => {}
            Setting::Chip(i) => {
                if !self.ask_path(Pick::Firmware(CHIPS[i].0)) {
                    no_file_dialog(state);
                }
            }
            Setting::ConfigFolder => {
                let dir = crate::config_path().and_then(|p| p.parent().map(Path::to_path_buf));
                let opened = dir.is_some_and(|dir| {
                    let _ = fs::create_dir_all(&dir);
                    self.open_folder(&dir)
                });
                if !opened {
                    state.set_status("Impossible d’ouvrir ce dossier.", true);
                }
            }
            Setting::Dat => {
                if change == Change::Set(1) {
                    s.dat = None;
                    state.reload_dat(None);
                } else if !self.ask_path(Pick::Dat) {
                    no_file_dialog(state);
                }
            }
            Setting::CompilerStatus => self.check_compiler_now(state),
            Setting::Compiler => {
                let mut commands = vec![None];
                let found = state.settings.compilers.iter().flatten();
                commands.extend(found.map(|c| Some(c.command.clone())));
                if !commands.contains(&s.compiler) {
                    commands.push(s.compiler.clone());
                }
                let at = commands.iter().position(|c| *c == s.compiler);
                s.compiler = commands[pick(change, at.unwrap_or(0), commands.len())].clone();
                state.settings.compiler_check = None;
            }
            Setting::OtherCompiler => {
                if !self.ask_path(Pick::Compiler) {
                    no_file_dialog(state);
                }
            }
            Setting::Optimisation => {
                let at = OPT_LEVELS.iter().position(|(l, ..)| *l == s.opt_level);
                s.opt_level = OPT_LEVELS[pick(change, at.unwrap_or(1), OPT_LEVELS.len())].0;
            }
            Setting::Jobs => s.jobs = slide(change, u32::from(s.jobs), max_jobs(), 1) as u8,
            Setting::Theme => {
                s.theme = match pick(change, usize::from(s.theme == ThemeMode::Light), 2) {
                    0 => ThemeMode::Dark,
                    _ => ThemeMode::Light,
                };
            }
            Setting::UiSize => {
                let at = UI_SIZES.iter().position(|n| *n == s.ui_size);
                s.ui_size = UI_SIZES[pick(change, at.unwrap_or(0), UI_SIZES.len())];
            }
            Setting::Rewind => {
                let at = REWIND_CHOICES.iter().position(|n| *n == s.rewind_seconds);
                let next = pick(change, at.unwrap_or(1), REWIND_CHOICES.len());
                s.rewind_seconds = REWIND_CHOICES[next];
            }
        }
        self.settings.save();
    }

    fn check_compiler_now(&self, state: &mut LibraryState) {
        if state.settings.compiler_rx.is_some() {
            return;
        }
        let options = self.compile_options();
        state.settings.compiler_check = None;
        // Une nouvelle recherche couvre le cas d'un compilateur installé depuis.
        if state.settings.compilers.as_ref().is_some_and(Vec::is_empty) {
            state.settings.compilers = None;
            return;
        }
        state
            .settings
            .compiler_job(move || CompilerMsg::Checked(check_compiler(&options)));
    }

    /// Traite un fichier ou un dossier choisi dans la fenêtre du système.
    pub(super) fn apply_chosen(&mut self, state: &mut LibraryState, pick: Pick, path: PathBuf) {
        match pick {
            Pick::GameFolder => state.add_folder(path),
            Pick::Dat => {
                state.reload_dat(Some(&path));
                let found = state.dat.is_some();
                self.settings.dat = Some(path);
                match found {
                    true => state.set_status("Base de noms chargée.", false),
                    false => state.set_status("Ce fichier DAT est illisible.", true),
                }
            }
            Pick::Compiler => {
                self.settings.compiler = Some(path.display().to_string());
                self.check_compiler_now(state);
            }
            Pick::Firmware(chip) => {
                let Some(dir) = firmware::default_dir() else {
                    state.set_status("Dossier de configuration introuvable.", true);
                    return;
                };
                match firmware::install(&path, &dir, chip) {
                    Ok(_) => state.set_status(format!("Fichier {chip} installé."), false),
                    Err(e) => state.set_status(e, true),
                }
            }
        }
        state.settings.refresh();
        self.settings.save();
    }

    fn start_capture(&mut self, state: &mut LibraryState, target: Target) {
        let pad = matches!(target, Target::Pad(_));
        if pad && self.gamepads.iter().all(|p| p.is_null()) {
            state.set_status("Branchez une manette pour changer ses boutons.", true);
            return;
        }
        let held = if pad {
            self.pressed_pad_codes()
        } else {
            self.pressed_keys()
        };
        state.settings.capture = Some(Capture {
            target,
            held,
            since: Instant::now(),
        });
    }

    /// Avance l'attente d'une touche ; vrai tant qu'elle occupe la page.
    fn poll_capture(&mut self, state: &mut LibraryState) -> bool {
        let Some(capture) = state.settings.capture.as_mut() else {
            return false;
        };
        let pad = matches!(capture.target, Target::Pad(_));
        let target = capture.target;
        let pressed = if pad {
            self.pressed_pad_codes()
        } else {
            self.pressed_keys()
        };
        let chosen = new_press(&mut capture.held, &pressed);
        let expired = capture.since.elapsed() > Duration::from_secs(10);
        let escape = self.key_down(SC_ESCAPE);
        let clicked = state.pending_click.take().is_some();
        if escape || expired || clicked {
            state.settings.capture = None;
        } else if let Some(code) = chosen {
            state.settings.capture = None;
            if let Some(other) = self.settings.bindings.assign(target, code) {
                let name = if pad {
                    bindings::pad_label(code)
                } else {
                    self.key_name(code)
                };
                state.set_status(format!("{name} ne sert plus à « {other} »."), false);
            }
            self.settings.save();
        }
        true
    }

    /// Entrées de la page ; `next_page` vaut −1, 0 ou 1.
    pub(super) fn handle_settings_input(&mut self, state: &mut LibraryState, nav: Nav) {
        state.settings.poll_compiler();
        if self.poll_capture(state) {
            return;
        }
        if let Some((id, area)) = state.settings.drag {
            let (_, _, buttons) = self.read_mouse_absolute();
            match state.hover {
                Some((x, _)) if buttons & 1 != 0 => {
                    let at = (x - area.0) / area.2.max(1.0);
                    self.apply_setting(state, id, Change::Slide(at));
                }
                _ => state.settings.drag = None,
            }
        }
        if nav.page != 0 {
            let page = step(state.settings.page, PAGES.len(), nav.page);
            state.settings.open_page(page);
            return;
        }
        let rows = self.settings_rows(state);
        let selectable = |i: usize| rows.get(i).is_some_and(|r| r.id.is_some());
        let v = &mut state.settings;
        if nav.vertical != 0 {
            let mut row = v.row;
            for _ in 0..rows.len() {
                row = step(row, rows.len(), nav.vertical);
                if selectable(row) {
                    break;
                }
            }
            v.row = row;
            v.cell = 0;
        }
        let Some(row) = rows.get(v.row) else {
            return;
        };
        if let Some(id) = row.id {
            let cells = row.cells();
            let has_cells = matches!(row.control, Control::Actions(..) | Control::Cells(_));
            if nav.horizontal != 0 && has_cells {
                v.cell = step(v.cell.min(cells.max(1) - 1), cells, nav.horizontal);
            } else if nav.horizontal != 0 && !matches!(row.control, Control::Banner(..)) {
                self.apply_setting(state, id, Change::Step(nav.horizontal));
                return;
            }
            if nav.confirm {
                if has_cells && cells > 0 {
                    let cell = state.settings.cell.min(cells - 1);
                    self.apply_setting(state, id, Change::Set(cell));
                } else if !matches!(row.control, Control::Slider(..) | Control::Actions(..)) {
                    self.apply_setting(state, id, Change::Step(1));
                }
                return;
            }
        }
        let Some((mx, my)) = state.pending_click.take() else {
            return;
        };
        let k = state.ui_k.max(0.1);
        let (x, y) = (mx / k, my / k);
        if let Some(tab) = Hit::find(&state.hit_tabs, x, y) {
            state.open_tab(tab);
            return;
        }
        if let Some(page) = Hit::find(&state.settings.hit_pages, x, y) {
            state.settings.open_page(page);
            return;
        }
        // Les commandes sont enregistrées après leur ligne : la dernière zone
        // qui contient le pointeur est la plus précise.
        let found = state.settings.hits.iter().rev();
        let found = found.copied().find(|(a, ..)| hit(*a, 0).contains(x, y));
        let Some((area, index, change)) = found else {
            return;
        };
        let Some(id) = rows.get(index).and_then(|r| r.id) else {
            return;
        };
        state.settings.row = index;
        state.settings.cell = match change {
            Change::Set(cell) if cell < rows[index].cells() => cell,
            _ => 0,
        };
        let change = match change {
            Change::Slide(_) => {
                state.settings.drag = Some((id, area));
                Change::Slide((x - area.0) / area.2.max(1.0))
            }
            other => other,
        };
        self.apply_setting(state, id, change);
    }

    /// Données lues sur le disque ou lancées à l'ouverture d'une catégorie.
    fn prepare_settings(&self, state: &mut LibraryState) {
        if state.settings.folder_counts.is_none() {
            let count = |dir: &PathBuf| {
                let games = state.entries.iter();
                games.filter(|e| e.path.starts_with(dir)).count()
            };
            let counts = state.prefs.dirs.iter().map(count).collect();
            let dir = firmware::default_dir();
            state.settings.chips = CHIPS.map(|(chip, _)| {
                dir.as_deref()
                    .is_some_and(|dir| firmware::find(dir, chip).is_some())
            });
            state.settings.folder_counts = Some(counts);
        }
        let v = &mut state.settings;
        let build = PAGES[v.page].0 == Page::Build;
        if build && v.compilers.is_none() && v.compiler_rx.is_none() {
            v.compiler_job(|| CompilerMsg::Found(detect_compilers()));
        }
    }

    pub(super) fn draw_settings_page(
        &self,
        ui: &Ui,
        t: &Theme,
        state: &mut LibraryState,
        lw: f32,
        foot: f32,
    ) {
        self.prepare_settings(state);
        let rows = self.settings_rows(state);
        let (page, _, title) = PAGES[state.settings.page];
        state.settings.hit_pages.clear();
        state.settings.hits.clear();

        let side = 236.0;
        let mut y = HEADER_H + 20.0;
        for (i, (_, label, _)) in PAGES.iter().enumerate() {
            let a = (16.0, y, side - 20.0, 44.0);
            let on = i == state.settings.page;
            if on || hovered(state, a) {
                let fill = if on { t.raised } else { t.panel };
                ui.rounded(a.0, a.1, a.2, a.3, [10.0; 4], fill);
            }
            let (style, color) = if on {
                (STRONG, t.text)
            } else {
                (BODY, t.muted)
            };
            ui.text(a.0 + 14.0, middle(a, style), label, style, color);
            state.settings.hit_pages.push(hit(a, i));
            y += 48.0;
        }

        let x = side + 20.0;
        let room = lw - x - 24.0;
        // Dessin à droite quand la fenêtre est assez large.
        let figure = match page {
            Page::Image if room >= 940.0 => 340.0,
            Page::Controls if room >= 940.0 && !state.settings.shortcuts => 380.0,
            _ => 0.0,
        };
        let w = if figure > 0.0 {
            (room - figure - 32.0).min(820.0)
        } else {
            room.min(900.0)
        };
        ui.text(x, HEADER_H + 32.0, title, TITLE, t.text);
        let top = HEADER_H + 76.0;
        let bottom = foot - 12.0;

        // Ligne choisie et défilement par lignes entières.
        let v = &mut state.settings;
        v.row = v.row.min(rows.len().saturating_sub(1));
        while v.row > 0 && rows[v.row].id.is_none() {
            v.row -= 1;
        }
        let heading = v.row > 0 && rows[v.row - 1].id.is_none();
        v.top = v.top.min(v.row - usize::from(heading));
        let height = |range: std::ops::RangeInclusive<usize>| -> f32 {
            rows[range].iter().map(Row::height).sum()
        };
        while v.top < v.row && height(v.top..=v.row) > bottom - top {
            v.top += 1;
        }
        let first = v.top;

        let mut y = top;
        let mut shown = 0;
        for (i, row) in rows.iter().enumerate().skip(first) {
            let a = (x, y, w, row.height());
            if a.1 + a.3 > bottom {
                break;
            }
            self.draw_setting_row(ui, t, state, a, i, row);
            y += a.3;
            shown += 1;
        }
        if shown < rows.len() {
            let track = (x + w + 8.0, top, 5.0, bottom - top);
            let unit = track.3 / rows.len() as f32;
            ui.rounded(track.0, track.1, track.2, track.3, [2.5; 4], t.panel);
            let (at, len) = (first as f32 * unit, shown as f32 * unit);
            ui.rounded(track.0, top + at, track.2, len, [2.5; 4], t.muted);
        }

        let fx = x + w + 32.0;
        if figure > 0.0 && page == Page::Image {
            self.draw_format_preview(ui, t, (fx, top, figure, 0.0));
        } else if figure > 0.0 {
            let button = match rows[state.settings.row].id {
                Some(Setting::Binding(i)) => Some(i),
                _ => None,
            };
            draw_pad(ui, t, (fx, top, figure, 0.0), button);
        }
    }

    fn draw_setting_row(
        &self,
        ui: &Ui,
        t: &Theme,
        state: &mut LibraryState,
        a: Area,
        index: usize,
        row: &Row,
    ) {
        if row.control == Control::Heading {
            let bar = (a.0, a.1 + 12.0, a.2, a.3 - 12.0);
            ui.text(a.0, middle(bar, SUBTITLE), &row.label, SUBTITLE, t.text);
            return;
        }
        let selected = state.settings.row == index;
        let cell = state.settings.cell;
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
            draw_button(ui, t, action, button, false, hovered(state, action));
            state.settings.hits.push((b, index, Change::Select));
            state.settings.hits.push((action, index, Change::Set(0)));
            return;
        }

        if selected {
            ui.rounded(a.0, a.1, a.2, a.3, [12.0; 4], t.panel);
            ui.rounded(a.0, a.1 + 12.0, 4.0, a.3 - 24.0, [2.0; 4], t.accent);
        } else {
            ui.fill(a.0, a.1 + a.3 - 1.0, a.2, 1.0, t.raised);
        }
        state.settings.hits.push((a, index, Change::Select));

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
                    } else if hovered(state, b) {
                        (BODY, t.text)
                    } else {
                        (BODY, t.muted)
                    };
                    ui.text_center(x + w * 0.5, middle(b, style), label, style, color);
                    state.settings.hits.push((b, index, Change::Set(i)));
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
                let hits = &mut state.settings.hits;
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
                state
                    .settings
                    .hits
                    .push((big, index, Change::Set(usize::from(!on))));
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
                state.settings.hits.push((grip, index, Change::Slide(0.0)));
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
                    draw_button(ui, t, b, label, false, hovered(state, b));
                    state.settings.hits.push((b, index, Change::Set(i)));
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
            Control::Cells(cells) => {
                let w = 210.0;
                let first = right - cells.len() as f32 * (w + 10.0) + 10.0;
                for (i, label) in cells.iter().enumerate() {
                    let b = (first + i as f32 * (w + 10.0), cy - 19.0, w, 38.0);
                    let focus = selected && cell.min(cells.len() - 1) == i;
                    let waiting = focus && state.settings.capture.is_some();
                    let border = match () {
                        _ if focus => t.accent,
                        _ if hovered(state, b) => t.muted,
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
                    state.settings.hits.push((b, index, Change::Set(i)));
                }
                first
            }
            Control::Heading | Control::Banner(..) => right,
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

    /// Aperçu du format d'écran et du filtre dans une image 16:9.
    fn draw_format_preview(&self, ui: &Ui, t: &Theme, a: Area) {
        let (x, y, w, _) = a;
        let inner = w - 32.0;
        let h = inner * 9.0 / 16.0;
        ui.rounded(x, y, w, h + 88.0, [16.0; 4], t.panel);
        let (sx, sy) = (x + 16.0, y + 16.0);
        ui.fill(sx, sy, inner, h, (0, 0, 0));
        let aspect = self.settings.aspect;
        let (part, text) = match aspect {
            crate::AspectMode::Widescreen16x9 => (1.0, "Image étendue sur les côtés"),
            crate::AspectMode::Classic4x3 => (0.75, "Image d’origine en 4:3"),
            crate::AspectMode::Native => (0.643, "Pixels carrés, sans étirement"),
        };
        let gw = inner * part;
        let gx = sx + (inner - gw) * 0.5;
        // Le décor ne s'étire pas : le format large en montre davantage.
        let unit = if aspect == crate::AspectMode::Native {
            inner * 0.643 / 256.0
        } else {
            inner * 0.75 / 256.0
        };
        let cx = gx + gw * 0.5;
        ui.fill(gx, sy, gw, h, (84, 150, 214));
        ui.circle(
            cx + 70.0 * unit,
            sy + h * 0.24,
            15.0 * unit,
            (250, 222, 130),
        );
        let ground = sy + h * 0.78;
        for (at, half, top, color) in [
            (-62.0, 60.0, 0.34, (58, 122, 92)),
            (40.0, 78.0, 0.48, (76, 146, 104)),
            (-118.0, 44.0, 0.52, (76, 146, 104)),
            (132.0, 40.0, 0.4, (58, 122, 92)),
        ] {
            let peak = cx + at * unit;
            let (l, r) = (peak - half * unit, peak + half * unit);
            let (l, r) = (l.max(gx), r.min(gx + gw));
            if l < peak && peak < r {
                ui.polygon(&[(l, ground), (peak, sy + h * top), (r, ground)], color);
            }
        }
        ui.fill(gx, ground, gw, sy + h - ground, (146, 92, 58));
        ui.fill(gx, ground, gw, 5.0, (104, 178, 92));
        ui.rounded(
            cx - 8.0 * unit,
            ground - 22.0 * unit,
            16.0 * unit,
            22.0 * unit,
            [3.0; 4],
            (214, 76, 64),
        );
        if self.settings.filter == crate::FilterMode::Scanlines {
            let mut line = sy;
            while line < sy + h {
                ui.fill_alpha(gx, line, gw, 2.0, (0, 0, 0), 90);
                line += 4.0;
            }
        }
        ui.text(sx, sy + h + 18.0, text, STRONG, t.text);
        let filter = format!("Filtre : {}", self.settings.filter.label().to_lowercase());
        ui.text(sx, sy + h + 42.0, &filter, SMALL, t.muted);
    }
}

/// Navigation demandée par le clavier ou la manette.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Nav {
    pub(super) vertical: i32,
    pub(super) horizontal: i32,
    pub(super) page: i32,
    pub(super) confirm: bool,
}

/// Manette dessinée ; `button` est mis en valeur.
fn draw_pad(ui: &Ui, t: &Theme, a: Area, button: Option<usize>) {
    let (x, y, w, _) = a;
    let k = (w - 32.0) / 420.0;
    let h = 210.0 * k + 76.0;
    ui.rounded(x, y, w, h, [16.0; 4], t.panel);
    let at = |px: f32, py: f32| (x + 16.0 + px * k, y + 16.0 + py * k);
    let colors = |i: usize| match button == Some(i) {
        true => (t.accent, t.on_accent),
        false => (t.raised, t.text),
    };
    let shape = |i: Option<usize>, px: f32, py: f32, pw: f32, ph: f32, r: f32| {
        let (sx, sy) = at(px, py);
        let fill = i.map_or(t.background, |i| colors(i).0);
        ui.rounded_border(sx, sy, pw * k, ph * k, [r * k; 4], 1.5, t.line, fill);
    };
    let text = |i: usize, px: f32, py: f32| {
        let (sx, sy) = at(px, py);
        let line = (sx, sy - 10.0, 0.0, 20.0);
        let ty = middle(line, SMALL_STRONG);
        ui.text_center(sx, ty, BUTTONS[i], SMALL_STRONG, colors(i).1);
    };
    shape(Some(10), 40.0, 4.0, 110.0, 40.0, 14.0);
    shape(Some(11), 270.0, 4.0, 110.0, 40.0, 14.0);
    shape(None, 2.0, 24.0, 416.0, 178.0, 86.0);
    text(10, 95.0, 14.0);
    text(11, 325.0, 14.0);
    shape(Some(4), 82.0, 66.0, 32.0, 32.0, 5.0);
    shape(Some(5), 82.0, 130.0, 32.0, 32.0, 5.0);
    shape(Some(6), 50.0, 98.0, 32.0, 32.0, 5.0);
    shape(Some(7), 114.0, 98.0, 32.0, 32.0, 5.0);
    shape(Some(2), 168.0, 124.0, 38.0, 14.0, 7.0);
    shape(Some(3), 216.0, 124.0, 38.0, 14.0, 7.0);
    for (i, px, py) in [
        (9, 324.0, 72.0),
        (0, 324.0, 156.0),
        (1, 282.0, 114.0),
        (8, 366.0, 114.0),
    ] {
        shape(Some(i), px - 20.0, py - 20.0, 40.0, 40.0, 20.0);
        text(i, px, py);
    }
    let caption = match button {
        Some(i) => format!("Bouton {}", BUTTONS[i]),
        None => "Manette Super Nintendo".to_string(),
    };
    ui.text_center(x + w * 0.5, y + h - 34.0, &caption, STRONG, t.text);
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

    #[test]
    fn a_held_key_is_not_a_new_press() {
        let mut held = vec![40];
        assert_eq!(new_press(&mut held, &[40]), None);
        assert_eq!(new_press(&mut held, &[40, 7]), Some(7));
        assert_eq!(new_press(&mut held, &[]), None);
        assert_eq!(new_press(&mut held, &[40]), Some(40));
    }
}
