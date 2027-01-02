//! Page Réglages : catégories à gauche, lignes de réglage à droite.
//!
//! Les lignes, leur dessin et leurs entrées viennent du module `rows`.

use super::home::{Area, BODY, HEADER_H, SMALL, SMALL_STRONG, STRONG, TITLE, hit, hovered, middle};
use super::rows::{Change, Control, Mark, Nav, Row, RowList, pick, slide, step, strings};
use super::*;
use crate::bindings::{self, BUTTON_ORDER, BUTTONS, Bindings, SHORTCUTS, Target};
use crate::theme::{Theme, ThemeMode};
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
    list: RowList<Setting>,
    shortcuts: bool,
    capture: Option<Capture>,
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

    pub(super) fn open_build_page(&mut self) {
        let page = PAGES.iter().position(|(p, ..)| *p == Page::Build);
        self.open_page(page.unwrap_or(0));
    }

    /// Cherche les compilateurs installés, une seule fois.
    pub(super) fn find_compilers(&mut self) {
        self.poll_compiler();
        if self.compilers.is_none() && self.compiler_rx.is_none() {
            self.compiler_job(|| CompilerMsg::Found(detect_compilers()));
        }
    }

    pub(super) fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    pub(super) fn open_page(&mut self, page: usize) {
        self.page = page % PAGES.len();
        self.list = RowList::default();
        self.capture = None;
    }

    pub(super) fn scroll_by(&mut self, rows: isize) {
        self.list.scroll_by(rows);
    }

    fn label_of(&self, command: &str) -> String {
        let found = self.compilers.as_deref().unwrap_or(&[]);
        let known = found.iter().find(|c| c.command == command);
        known.map_or(command.to_string(), |c| c.label.clone())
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

/// Première touche enfoncée depuis le début de l'attente.
fn new_press(held: &mut Vec<u16>, pressed: &[u16]) -> Option<u16> {
    held.retain(|k| pressed.contains(k));
    pressed.iter().copied().find(|k| !held.contains(k))
}

pub(super) fn no_file_dialog(state: &mut LibraryState) {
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

    fn settings_rows(&self, state: &LibraryState) -> Vec<Row<Setting>> {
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
            Page::Build => self.compiler_rows(v),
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

    fn controls_rows(&self, v: &SettingsView) -> Vec<Row<Setting>> {
        let s = &self.settings;
        let names: Vec<String> = PORT_DEVICES.iter().map(|(_, _, n)| n.to_string()).collect();
        let mut rows: Vec<Row<Setting>> = (0..2)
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

    fn files_rows(&self, state: &LibraryState) -> Vec<Row<Setting>> {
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

    /// État du compilateur : couleur, titre et précision.
    pub(super) fn compiler_summary(&self, v: &SettingsView) -> (Mark, String, String) {
        let s = &self.settings;
        let found = v.compilers.as_deref();
        let current = match &s.compiler {
            Some(command) => Some(v.label_of(command)),
            None => found.and_then(|f| f.first()).map(|c| c.label.clone()),
        };
        let busy = v.compiler_rx.is_some();
        match (&v.compiler_check, current) {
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
        }
    }

    fn compiler_rows(&self, v: &SettingsView) -> Vec<Row<Setting>> {
        let s = &self.settings;
        let (mark, title, hint) = self.compiler_summary(v);
        let mut rows = vec![Row::new(
            Setting::CompilerStatus,
            &title,
            &hint,
            Control::Banner(mark, "Essayer"),
        )];
        if !cfg!(target_os = "windows") {
            let value = match &s.compiler {
                Some(command) => v.label_of(command),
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
            Pick::Patch | Pick::WideProfile => {
                self.apply_game_file(state, pick, path);
                return;
            }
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

    /// Position du pointeur et état du bouton gauche, pour les curseurs.
    pub(super) fn pointer(&self, state: &LibraryState) -> Option<(f32, bool)> {
        let (_, _, buttons) = self.read_mouse_absolute();
        state.hover.map(|(x, _)| (x, buttons & 1 != 0))
    }

    /// Entrées de la page.
    pub(super) fn handle_settings_input(&mut self, state: &mut LibraryState, nav: Nav) {
        state.settings.poll_compiler();
        if self.poll_capture(state) {
            return;
        }
        if nav.page != 0 {
            let page = step(state.settings.page, PAGES.len(), nav.page);
            state.settings.open_page(page);
            return;
        }
        let rows = self.settings_rows(state);
        let click = state.take_click();
        if let Some((x, y)) = click {
            if let Some(tab) = Hit::find(&state.hit_tabs, x, y) {
                state.open_tab(tab);
                return;
            }
            if let Some(page) = Hit::find(&state.settings.hit_pages, x, y) {
                state.settings.open_page(page);
                return;
            }
        }
        let pointer = self.pointer(state);
        let changed = state.settings.list.input(&rows, nav, click, pointer);
        if let Some((id, change)) = changed {
            self.apply_setting(state, id, change);
        }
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
        if build {
            v.find_compilers();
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
        state.settings.list.hits.clear();
        state.settings.list.active = state.settings.capture.is_some();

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

        let hover = state.hover;
        let list = &mut state.settings.list;
        list.draw(ui, t, &rows, 0..rows.len(), (x, top, w, bottom), hover);

        let fx = x + w + 32.0;
        if figure > 0.0 && page == Page::Image {
            self.draw_format_preview(ui, t, (fx, top, figure, 0.0));
        } else if figure > 0.0 {
            let button = match state.settings.list.current(&rows) {
                Some(Setting::Binding(i)) => Some(i),
                _ => None,
            };
            draw_pad(ui, t, (fx, top, figure, 0.0), button);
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
        draw_scene(ui, (gx, sy, gw, h), unit);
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

/// Décor d'un jeu imaginaire ; `unit` est la taille d'un pixel du jeu.
pub(super) fn draw_scene(ui: &Ui, a: Area, unit: f32) {
    let (gx, sy, gw, h) = a;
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
    fn a_held_key_is_not_a_new_press() {
        let mut held = vec![40];
        assert_eq!(new_press(&mut held, &[40]), None);
        assert_eq!(new_press(&mut held, &[40, 7]), Some(7));
        assert_eq!(new_press(&mut held, &[]), None);
        assert_eq!(new_press(&mut held, &[40]), Some(40));
    }
}
