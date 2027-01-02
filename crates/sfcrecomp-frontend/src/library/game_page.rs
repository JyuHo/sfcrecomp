//! Fiche d'un jeu : moteur et fichiers, écran large, triches, sauvegardes et
//! projet C.

use super::build_page::modified;
use super::home::{
    Area, BODY, HEADER_H, SMALL, STRONG, SUBTITLE, TITLE, clean_title, draw_button, draw_cover,
    elapsed_label, hit, hovered, middle,
};
use super::rows::{Change, Control, Mark, Nav, Row, RowList, pick, slide, step, strings};
use super::*;
use crate::Pick;
use crate::theme::Theme;
use sfcrecomp_core::cheats::CheatSet;
use sfcrecomp_core::firmware;
use sfcrecomp_recomp::codegen::fnv1a64;

const TABS: [&str; 5] = [
    "Moteur et fichiers",
    "Écran large",
    "Triches",
    "Sauvegardes",
    "Projet C",
];
const WIDE_TAB: usize = 1;

/// Largeurs proposées directement ; les autres valeurs sont dans les réglages
/// avancés.
const WIDTHS: [(u16, &str); 3] = [(48, "16:9"), (64, "2:1"), (96, "21:9")];
const FILTER_MODES: [FilterMode; 3] = [
    FilterMode::Nearest,
    FilterMode::Linear,
    FilterMode::Scanlines,
];
const OFF: &str = "#off";
const SLOTS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Engine,
    Patch,
    Dsp,
    Port(usize),
    ImageSound,
    Aspect,
    Filter,
    Volume,
    File,
    WideMode,
    WideWidth,
    WideSprites,
    WidePlanes,
    WideAdvanced,
    /// Réglage du profil `.bso`, avec les indices de `bso_row_label`.
    Bso(usize),
    WideFile,
    CheatName,
    CheatCode,
    CheatAdd,
    Cheat(usize),
    Slot(usize),
    Battery,
    Replays,
    ProjectStatus,
    ProjectFiles,
    ProjectVersion,
    Overrides,
    Log,
    DeleteProject,
    Note,
}

/// Projet C utilisé par le jeu, ou qui attend d'être refait.
struct ProjectInfo {
    dir: PathBuf,
    blocks: usize,
    bytes: u64,
    built: u64,
    /// Ce qui empêche de l'utiliser.
    problem: Option<&'static str>,
}

/// Ce que la fiche lit sur le disque.
#[derive(Default)]
struct GameInfo {
    problem: Option<String>,
    chip: Option<Coprocessor>,
    dsp_firmware: bool,
    checksum: bool,
    slots: [Option<u64>; SLOTS],
    battery: Option<(u64, u64)>,
    replays: usize,
    project: Option<ProjectInfo>,
    /// Projets utilisables avec ce jeu, du plus récent au plus ancien.
    versions: Vec<PathBuf>,
    overrides: Option<PathBuf>,
    cheats: String,
}

/// Actions de la manette et du clavier sur la fiche.
pub(super) struct GameKeys {
    pub(super) nav: Nav,
    pub(super) play: bool,
    pub(super) back: bool,
    pub(super) erase: bool,
    pub(super) typed: String,
}

/// État de la fiche ouverte.
pub(super) struct GameView {
    rom: PathBuf,
    name: String,
    seed: u64,
    tab: usize,
    list: RowList<Item>,
    info: Option<GameInfo>,
    wide: WidescreenConfig,
    advanced: bool,
    cheat_name: String,
    cheat_code: String,
    log: Option<Vec<String>>,
    /// Suppression en attente d'une confirmation.
    confirm: Option<Item>,
    hit_tabs: Vec<Hit>,
    hit_play: Option<Hit>,
    hit_back: Option<Hit>,
}

impl GameView {
    /// Relit le disque au prochain affichage.
    pub(super) fn refresh(&mut self) {
        self.info = None;
    }

    pub(super) fn scroll_by(&mut self, rows: isize) {
        self.list.scroll_by(rows);
    }

    fn open_tab(&mut self, tab: usize) {
        self.tab = tab % TABS.len();
        self.list = RowList::default();
        self.confirm = None;
    }

    pub(super) fn show_log(&mut self) {
        self.log = self
            .info
            .as_ref()
            .and_then(|i| i.project.as_ref())
            .map(|p| read_log_lines(&p.dir.join("recompile.log")))
            .map(|lines| lines.unwrap_or_else(|_| vec!["Aucun journal.".to_string()]));
    }

    /// Vrai au second appui sur un bouton qui supprime quelque chose.
    fn confirmed(&mut self, item: Item) -> bool {
        if self.confirm.take() == Some(item) {
            return true;
        }
        self.confirm = Some(item);
        false
    }

    fn delete_label(&self, item: Item, label: &'static str) -> &'static str {
        if self.confirm == Some(item) {
            "Confirmer"
        } else {
            label
        }
    }
}

/// Code du fichier `<jeu>.cheats`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CheatLine {
    line: usize,
    name: String,
    code: String,
    on: bool,
}

/// Codes du fichier. Un code désactivé commence par `#off ` ; le commentaire
/// en fin de ligne donne son nom.
fn cheat_lines(text: &str) -> Vec<CheatLine> {
    let parse = |(line, raw): (usize, &str)| {
        let raw = raw.trim();
        let (on, rest) = match raw.strip_prefix(OFF) {
            Some(rest) => (false, rest.trim_start()),
            None => (true, raw),
        };
        let mut parts = rest.splitn(2, ['#', '%']);
        let code = parts.next()?.trim().to_string();
        let name = parts.next().unwrap_or("").trim().to_string();
        (!code.is_empty()).then_some(CheatLine {
            line,
            name,
            code,
            on,
        })
    };
    text.lines().enumerate().filter_map(parse).collect()
}

fn cheat_valid(code: &str) -> bool {
    CheatSet::new().add_spec(code).is_ok()
}

/// Change une ligne sans toucher aux autres ; `None` la retire.
fn edit_line(text: &str, line: usize, edit: impl Fn(&str) -> Option<String>) -> String {
    let lines = text.split_inclusive('\n').enumerate();
    lines
        .filter_map(|(i, raw)| match i == line {
            true => edit(raw),
            false => Some(raw.to_string()),
        })
        .collect()
}

fn toggle_cheat(text: &str, line: usize) -> String {
    edit_line(text, line, |raw| {
        Some(match raw.trim_start().strip_prefix(OFF) {
            Some(rest) => rest.trim_start_matches(' ').to_string(),
            None => format!("{OFF} {raw}"),
        })
    })
}

fn add_cheat(text: &str, name: &str, code: &str) -> String {
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(code);
    if !name.is_empty() {
        out.push_str(&format!(" # {name}"));
    }
    out.push('\n');
    out
}

/// Profil du jeu, ou celui d'un jeu qui n'en a pas encore.
fn load_wide(rom: &Path) -> WidescreenConfig {
    discover_bso(rom)
        .and_then(|p| fs::read_to_string(p).ok())
        .map(|text| parse_bso(&text).config)
        .unwrap_or_else(|| WidescreenConfig {
            // 352 × 224 en pixels 8:7 remplit exactement un écran 16:9.
            overscan: true,
            pixel_aspect: true,
            ..WidescreenConfig::default()
        })
}

fn folder_size(dir: &Path) -> u64 {
    let files = fs::read_dir(dir).into_iter().flatten().flatten();
    let sizes = files.filter_map(|f| f.metadata().ok());
    sizes.filter(|m| m.is_file()).map(|m| m.len()).sum()
}

fn note(text: &str) -> Row<Item> {
    Row {
        id: None,
        ..Row::new(Item::Note, "", "", Control::Lines(vec![text.to_string()]))
    }
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn port_choices() -> Vec<Option<InputDevice>> {
    let devices = PORT_DEVICES.iter().map(|(d, ..)| Some(*d));
    std::iter::once(None).chain(devices).collect()
}

fn port_label(device: Option<InputDevice>) -> &'static str {
    let found = PORT_DEVICES.iter().find(|(d, ..)| Some(*d) == device);
    found.map_or("Comme les réglages généraux", |(_, _, label)| label)
}

impl Frontend {
    /// Ouvre la fiche du jeu choisi dans la bibliothèque.
    pub(super) fn open_sheet(&self, state: &mut LibraryState, tab: usize) {
        let Some(entry) = state.current_entry().cloned() else {
            return;
        };
        let mut view = GameView {
            wide: load_wide(&entry.path),
            rom: entry.path,
            name: entry.name_display,
            seed: entry.seed,
            tab: 0,
            list: RowList::default(),
            info: None,
            advanced: false,
            cheat_name: String::new(),
            cheat_code: String::new(),
            log: None,
            confirm: None,
            hit_tabs: Vec::new(),
            hit_play: None,
            hit_back: None,
        };
        view.open_tab(tab);
        view.info = Some(self.read_game(&view.rom, state));
        state.search_focused = false;
        state.view = LibView::Game;
        state.game = Some(view);
    }

    fn read_game(&self, rom: &Path, state: &LibraryState) -> GameInfo {
        let mut info = GameInfo {
            overrides: sfcrecomp_recomp::discover_override_profile(rom),
            cheats: fs::read_to_string(rom.with_extension("cheats")).unwrap_or_default(),
            ..GameInfo::default()
        };
        let mut identity = None;
        match self.load_cartridge_for_rom(rom, &state.prefs) {
            Ok(cart) => {
                info.problem = cart.unsupported_chip().map(unsupported_message);
                info.checksum = cart.checksum_valid;
                info.chip = Some(cart.coprocessor).filter(|c| *c != Coprocessor::None);
                info.dsp_firmware = firmware::default_dir()
                    .is_some_and(|dir| firmware::find(&dir, cart.coprocessor).is_some());
                let hash = format!("{:016x}", fnv1a64(&cart.rom));
                identity = Some((hash, cart.rom.len() as u64));
            }
            Err(e) => info.problem = Some(format!("Ce jeu ne peut pas être lu : {e}.")),
        }
        if let Some(dir) = crate::game_dir("states", rom) {
            info.slots = std::array::from_fn(|i| modified(&crate::state_slot(&dir, i)));
        }
        let srm = Self::library_sram_path(rom);
        info.battery = fs::metadata(&srm)
            .ok()
            .and_then(|m| Some((m.len(), modified(&srm)?)));
        let replays = crate::game_dir("replays", rom).and_then(|d| fs::read_dir(d).ok());
        info.replays = replays.map_or(0, Iterator::count);

        let matches = |dir: &Path| {
            read_project_summary(dir).is_some_and(|s| Some((s.hash, s.rom_len)) == identity)
        };
        let default = compiled_project_dir(rom);
        let all = default.as_deref().and_then(Path::parent);
        let all = all.and_then(|base| fs::read_dir(base).ok());
        let mut versions: Vec<PathBuf> = all
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|dir| !file_name(dir).starts_with('.'))
            .filter(|dir| project_usable(dir) && matches(dir))
            .collect();
        versions.sort_by_key(|d| std::cmp::Reverse(modified(&d.join("manifest.json"))));
        info.versions = versions;

        let chosen = effective_project_dir(rom, &state.prefs).or(default);
        info.project = chosen.and_then(|dir| {
            let summary = read_project_summary(&dir)?;
            let problem = if !project_usable(&dir) {
                Some("Il vient d’une autre version de sfcrecomp, ou il est incomplet.")
            } else if Some((summary.hash, summary.rom_len)) != identity {
                Some("Le jeu ou son patch a changé depuis.")
            } else {
                None
            };
            Some(ProjectInfo {
                blocks: summary.blocks,
                bytes: folder_size(&dir),
                built: modified(&dir.join("manifest.json")).unwrap_or(0),
                problem,
                dir,
            })
        });
        info
    }

    fn game_rows(&self, state: &LibraryState, view: &GameView) -> Vec<Row<Item>> {
        let Some(info) = &view.info else {
            return Vec::new();
        };
        match view.tab {
            0 => self.engine_rows(state, view, info),
            1 => wide_rows(view),
            2 => cheat_rows(view, info),
            3 => save_rows(view, info),
            _ => project_rows(state, view, info),
        }
    }

    fn engine_rows(
        &self,
        state: &LibraryState,
        view: &GameView,
        info: &GameInfo,
    ) -> Vec<Row<Item>> {
        let game = state.prefs.game(&view.rom);
        let ready = info.project.as_ref().is_some_and(|p| p.problem.is_none());
        let compiled = ready && effective_project_dir(&view.rom, &state.prefs).is_some();
        let hint = match ready {
            true => "Le code C est prêt pour ce jeu",
            false => "Recompilez ce jeu pour utiliser son code C",
        };
        let engines = strings(&["Recompilé", "Interpréteur"]);
        let mut rows = vec![Row::new(
            Item::Engine,
            "Moteur",
            hint,
            Control::Choice(engines, usize::from(!compiled)),
        )];

        let patch = state.prefs.patch_for(&view.rom);
        let label = patch.as_deref().map_or("Aucun".to_string(), file_name);
        let buttons = match patch {
            Some(_) => vec!["Changer", "Retirer"],
            None => vec!["Choisir un patch"],
        };
        rows.push(Row::new(
            Item::Patch,
            "Patch",
            "Traduction ou modification, au format IPS ou BPS",
            Control::Actions(Some((fit_text(&label, SMALL, 260.0), Mark::Plain)), buttons),
        ));
        if info.chip == Some(Coprocessor::Dsp1) && info.dsp_firmware {
            rows.push(Row::new(
                Item::Dsp,
                "Puce DSP-1",
                "Les deux donnent le même résultat",
                Control::Choice(
                    strings(&["Intégrée", "Firmware fourni"]),
                    usize::from(!game.builtin_dsp),
                ),
            ));
        }
        for (i, device) in game.ports.iter().enumerate() {
            rows.push(Row::new(
                Item::Port(i),
                &format!("Port {}", i + 1),
                "",
                Control::Cycle(port_label(*device).to_string()),
            ));
        }
        rows.push(Row::new(
            Item::ImageSound,
            "Image et son",
            "",
            Control::Choice(
                strings(&["Réglages généraux", "Propres à ce jeu"]),
                usize::from(game.image.is_some()),
            ),
        ));
        if let Some(image) = game.image {
            let aspects = AspectMode::ALL;
            rows.push(Row::new(
                Item::Aspect,
                "Format d’écran",
                "",
                Control::Choice(
                    aspects.iter().map(|a| a.label().to_string()).collect(),
                    aspects.iter().position(|a| *a == image.aspect).unwrap_or(0),
                ),
            ));
            let filters = FILTER_MODES;
            rows.push(Row::new(
                Item::Filter,
                "Filtre",
                "",
                Control::Choice(
                    filters.iter().map(|f| f.label().to_string()).collect(),
                    filters.iter().position(|f| *f == image.filter).unwrap_or(0),
                ),
            ));
            let volume = image.volume;
            rows.push(Row::new(
                Item::Volume,
                "Volume",
                "",
                Control::Slider(u32::from(volume), 100, format!("{volume} %")),
            ));
        }
        let checksum = match info.checksum {
            true => ("Somme de contrôle valide", Mark::Good),
            false => ("Somme de contrôle invalide", Mark::Bad),
        };
        rows.push(Row::new(
            Item::File,
            "Fichier du jeu",
            &view.rom.display().to_string(),
            Control::Actions(
                Some((checksum.0.to_string(), checksum.1)),
                vec!["Ouvrir le dossier"],
            ),
        ));
        rows
    }

    /// Entrées de la fiche ; renvoie le jeu à lancer.
    pub(super) fn handle_game_input(
        &mut self,
        state: &mut LibraryState,
        keys: GameKeys,
    ) -> Option<Launch> {
        // La fiche sort de l'état le temps de la traiter : ses lignes dépendent
        // aussi des préférences.
        let Some(mut view) = state.game.take() else {
            state.open_tab(0);
            return None;
        };
        let click = state.take_click();
        let (launch, open) = self.game_input(state, &mut view, keys, click);
        if open {
            state.game = Some(view);
        }
        launch
    }

    fn game_input(
        &mut self,
        state: &mut LibraryState,
        view: &mut GameView,
        keys: GameKeys,
        click: Option<(f32, f32)>,
    ) -> (Option<Launch>, bool) {
        if view.info.is_none() {
            view.info = Some(self.read_game(&view.rom, state));
        }
        let mut nav = keys.nav;
        if let Some(field) = view.editing() {
            let text = match field {
                Item::CheatCode => &mut view.cheat_code,
                _ => &mut view.cheat_name,
            };
            // Un # dans le nom couperait la ligne du fichier.
            text.extend(keys.typed.chars().filter(|c| !matches!(c, '#' | '%')));
            if keys.erase {
                text.pop();
            }
            if nav.confirm && field == Item::CheatCode {
                self.add_cheat_code(state, view);
                return (None, true);
            }
            if nav.confirm {
                view.list.row += 1;
                return (None, true);
            }
            if !keys.back && click.is_none() && nav.vertical == 0 && nav.page == 0 {
                return (None, true);
            }
            view.list.active = false;
            if keys.back {
                return (None, true);
            }
        }
        if keys.back {
            state.open_tab(0);
            return (None, false);
        }
        let mut play = keys.play;
        if let Some((x, y)) = click {
            if let Some(tab) = Hit::find(&state.hit_tabs, x, y) {
                state.open_tab(tab);
                return (None, false);
            }
            if view.hit_back.is_some_and(|h| h.contains(x, y)) {
                state.open_tab(0);
                return (None, false);
            }
            if let Some(tab) = Hit::find(&view.hit_tabs, x, y) {
                view.open_tab(tab);
                return (None, true);
            }
            play |= view.hit_play.is_some_and(|h| h.contains(x, y));
        }
        if play {
            return (Some(Launch::from(view.rom.clone())), true);
        }
        if nav.page != 0 {
            view.open_tab(step(view.tab, TABS.len(), nav.page));
            nav = Nav::default();
        }
        let rows = self.game_rows(state, view);
        let pointer = self.pointer(state);
        let before = (view.list.row, view.list.cell);
        let changed = view.list.input(&rows, nav, click, pointer);
        if (view.list.row, view.list.cell) != before {
            view.confirm = None;
        }
        let mut launch = None;
        if let Some((item, change)) = changed.filter(|(_, c)| *c != Change::Select) {
            launch = self.apply_game(state, view, item, change);
        }
        // Certaines actions ouvrent une autre page.
        (launch, state.view == LibView::Game)
    }

    fn apply_game(
        &mut self,
        state: &mut LibraryState,
        view: &mut GameView,
        item: Item,
        change: Change,
    ) -> Option<Launch> {
        let mut game = state.prefs.game(&view.rom);
        let button = match change {
            Change::Set(i) => i,
            _ => 0,
        };
        match item {
            Item::Engine => {
                let compiled = effective_project_dir(&view.rom, &state.prefs).is_some();
                state.select_game(&view.rom);
                state.choose_engine(pick(change, usize::from(!compiled), 2) == 0);
                view.refresh();
            }
            Item::Patch => {
                if button == 1 {
                    game.patch = Some(PathBuf::new());
                    self.game_changed(state, view, game);
                } else if !self.ask_path(Pick::Patch) {
                    super::settings_page::no_file_dialog(state);
                }
            }
            Item::Dsp => {
                game.builtin_dsp = pick(change, usize::from(!game.builtin_dsp), 2) == 0;
                state.prefs.set_game(&view.rom, game);
            }
            Item::Port(port) => {
                let all = port_choices();
                let at = all.iter().position(|d| *d == game.ports[port]);
                game.ports[port] = all[pick(change, at.unwrap_or(0), all.len())];
                state.prefs.set_game(&view.rom, game);
            }
            Item::ImageSound => {
                let own = pick(change, usize::from(game.image.is_some()), 2) == 1;
                game.image = own.then(|| game.image.unwrap_or(self.settings.image_sound()));
                state.prefs.set_game(&view.rom, game);
            }
            Item::Aspect | Item::Filter | Item::Volume => {
                let image = game.image.as_mut()?;
                let aspects = AspectMode::ALL;
                let at = aspects.iter().position(|a| *a == image.aspect);
                let filter = FILTER_MODES.iter().position(|f| *f == image.filter);
                match item {
                    Item::Aspect => {
                        image.aspect = aspects[pick(change, at.unwrap_or(0), aspects.len())];
                    }
                    Item::Filter => {
                        image.filter =
                            FILTER_MODES[pick(change, filter.unwrap_or(0), FILTER_MODES.len())];
                    }
                    _ => image.volume = slide(change, u32::from(image.volume), 100, 5) as u8,
                }
                state.prefs.set_game(&view.rom, game);
            }
            Item::File | Item::Battery => {
                let dir = view.rom.parent().map(Path::to_path_buf);
                self.show_folder(state, dir);
            }
            Item::WideMode => {
                let modes = [WsMode::None, WsMode::Mode7, WsMode::All];
                let at = modes.iter().position(|m| *m == view.wide.mode);
                view.wide.mode = modes[pick(change, at.unwrap_or(0), modes.len())];
                self.save_wide(state, view);
            }
            Item::WideWidth => {
                let at = width_index(view.wide.width).unwrap_or(0);
                view.wide.width = WIDTHS[pick(change, at, WIDTHS.len())].0;
                self.save_wide(state, view);
            }
            Item::WideSprites => {
                let all = [WsObj::Safe, WsObj::Unsafe, WsObj::Clip];
                let at = all.iter().position(|s| *s == view.wide.sprites);
                view.wide.sprites = all[pick(change, at.unwrap_or(0), all.len())];
                self.save_wide(state, view);
            }
            Item::WidePlanes => {
                let plane = view.wide.bg.get_mut(button)?;
                *plane = match plane_on(*plane) {
                    true => BgWs::Off,
                    false => BgWs::AutoHorVer,
                };
                self.save_wide(state, view);
            }
            Item::WideAdvanced => view.advanced = !view.advanced,
            Item::Bso(row) => {
                let dir = match change {
                    Change::Step(dir) => dir,
                    _ => 1,
                };
                bso_adjust_row(&mut view.wide, row, dir);
                self.save_wide(state, view);
            }
            Item::WideFile => {
                if !self.ask_path(Pick::WideProfile) {
                    super::settings_page::no_file_dialog(state);
                }
            }
            Item::CheatName | Item::CheatCode => view.list.active = true,
            Item::CheatAdd => self.add_cheat_code(state, view),
            Item::Cheat(line) => {
                let text = view.info.as_ref()?.cheats.clone();
                if button == 0 {
                    view.confirm = None;
                    save_cheats(state, view, toggle_cheat(&text, line));
                } else if view.confirmed(item) {
                    save_cheats(state, view, edit_line(&text, line, |_| None));
                }
            }
            Item::Slot(slot) => {
                if button == 0 {
                    return Some(Launch {
                        rom: view.rom.clone(),
                        slot: Some(slot),
                    });
                }
                if view.confirmed(item) {
                    let dir = crate::game_dir("states", &view.rom)?;
                    match fs::remove_file(crate::state_slot(&dir, slot)) {
                        Ok(()) => {
                            state.set_status(format!("Emplacement {} vidé.", slot + 1), false)
                        }
                        Err(e) => state.set_status(format!("Suppression impossible : {e}"), true),
                    }
                    view.refresh();
                }
            }
            Item::Replays => self.show_folder(state, crate::game_dir("replays", &view.rom)),
            Item::ProjectStatus => {
                state.select_game(&view.rom);
                self.start_recompile_job(state);
            }
            Item::ProjectFiles => {
                let dir = view.info.as_ref()?.project.as_ref()?.dir.clone();
                self.show_folder(state, Some(dir));
            }
            Item::ProjectVersion => {
                let info = view.info.as_ref()?;
                let current = info.project.as_ref().map(|p| &p.dir);
                let at = info.versions.iter().position(|d| Some(d) == current);
                let next = pick(change, at.unwrap_or(0), info.versions.len());
                let dir = info.versions[next].to_string_lossy().into_owned();
                state.prefs.projects.insert(rom_pref_key(&view.rom), dir);
                state.prefs.save();
                view.log = None;
                view.refresh();
            }
            Item::Overrides => {
                let dir = view.rom.parent().map(Path::to_path_buf);
                self.show_folder(state, dir);
            }
            Item::Log => match view.log {
                Some(_) => view.log = None,
                None => view.show_log(),
            },
            Item::DeleteProject => {
                if view.confirmed(item) {
                    let dir = view.info.as_ref()?.project.as_ref()?.dir.clone();
                    match delete_project(&dir) {
                        Ok(()) => state.set_status("Projet C supprimé.", false),
                        Err(e) => state.set_status(e, true),
                    }
                    state.prefs.projects.remove(&rom_pref_key(&view.rom));
                    state.prefs.save();
                    state.refresh_flags();
                    view.log = None;
                    view.refresh();
                }
            }
            Item::Note => {}
        }
        state.detail_for = None;
        None
    }

    /// Enregistre un changement qui modifie le jeu chargé.
    fn game_changed(&self, state: &mut LibraryState, view: &mut GameView, game: GamePrefs) {
        state.prefs.set_game(&view.rom, game);
        state.detail_for = None;
        view.refresh();
    }

    fn show_folder(&self, state: &mut LibraryState, dir: Option<PathBuf>) {
        let opened = dir.is_some_and(|dir| dir.is_dir() && self.open_folder(&dir));
        if !opened {
            state.set_status("Impossible d’ouvrir ce dossier.", true);
        }
    }

    fn save_wide(&self, state: &mut LibraryState, view: &GameView) {
        if let Err(e) = save_bso(&view.rom, &view.wide) {
            state.set_status(e, true);
        }
        state.detail_for = None;
    }

    fn add_cheat_code(&self, state: &mut LibraryState, view: &mut GameView) {
        let code = view.cheat_code.trim().to_string();
        if let Err(e) = CheatSet::new().add_spec(&code) {
            state.set_status(format!("Ce code n’est pas valide : {e}."), true);
            return;
        }
        let Some(info) = &view.info else { return };
        let text = add_cheat(&info.cheats, view.cheat_name.trim(), &code);
        if save_cheats(state, view, text) {
            view.cheat_name.clear();
            view.cheat_code.clear();
            view.list.active = false;
            state.set_status("Code ajouté et activé.", false);
        }
    }

    /// Patch ou profil choisi dans la fenêtre du système, pour la fiche ouverte.
    pub(super) fn apply_game_file(&mut self, state: &mut LibraryState, pick: Pick, path: PathBuf) {
        let Some(mut view) = state.game.take() else {
            return;
        };
        if pick == Pick::Patch {
            let old = state.prefs.game(&view.rom);
            let mut game = old.clone();
            game.patch = Some(path);
            self.game_changed(state, &mut view, game);
            // Un patch qui ne convient pas est refusé tout de suite.
            if let Err(e) = self.load_cartridge_for_rom(&view.rom, &state.prefs) {
                self.game_changed(state, &mut view, old);
                state.set_status(format!("Patch refusé : {e}"), true);
            }
        } else {
            match fs::read_to_string(&path) {
                Ok(text) => {
                    view.wide = parse_bso(&text).config;
                    self.save_wide(state, &view);
                }
                Err(e) => state.set_status(format!("Profil illisible : {e}"), true),
            }
        }
        state.game = Some(view);
    }

    pub(super) fn draw_game_page(
        &self,
        ui: &Ui,
        t: &Theme,
        state: &mut LibraryState,
        lw: f32,
        foot: f32,
    ) {
        let Some(mut view) = state.game.take() else {
            return;
        };
        if view.info.is_none() {
            view.info = Some(self.read_game(&view.rom, state));
        }
        self.draw_game_side(ui, t, state, &mut view, foot);

        let x = 290.0;
        let room = lw - x - 36.0;
        let figure = match view.tab == WIDE_TAB && room >= 980.0 {
            true => 380.0,
            false => 0.0,
        };
        let w = match figure > 0.0 {
            true => room - figure - 32.0,
            false => room.min(940.0),
        };
        ui.text(x, HEADER_H + 32.0, TABS[view.tab], TITLE, t.text);
        let (mut top, bottom) = (HEADER_H + 76.0, foot - 12.0);
        if let Some(problem) = view.info.as_ref().and_then(|i| i.problem.clone()) {
            ui.rounded(x, top, w, 46.0, [12.0; 4], t.bad.bg);
            let line = (x, top, w, 46.0);
            let text = fit_text(&problem, BODY, w - 36.0);
            ui.text(x + 18.0, middle(line, BODY), &text, BODY, t.bad.fg);
            top += 58.0;
        }
        let rows = self.game_rows(state, &view);
        view.list.hits.clear();
        let hover = state.hover;
        view.list
            .draw(ui, t, &rows, 0..rows.len(), (x, top, w, bottom), hover);
        if figure > 0.0 {
            draw_wide_preview(ui, t, (x + w + 32.0, top, figure, 0.0), &view.wide);
        }
        state.game = Some(view);
    }

    fn draw_game_side(
        &self,
        ui: &Ui,
        t: &Theme,
        state: &LibraryState,
        view: &mut GameView,
        foot: f32,
    ) {
        let (x, w) = (24.0, 236.0);
        let mut y = HEADER_H + 18.0;
        let back = (x - 8.0, y, 150.0, 36.0);
        if hovered(state, back) {
            ui.rounded(back.0, back.1, back.2, back.3, [9.0; 4], t.panel);
        }
        icon_chevron_left(ui, x + 6.0, y + 18.0, t.muted);
        ui.text(x + 20.0, middle(back, BODY), "Bibliothèque", BODY, t.muted);
        view.hit_back = Some(hit(back, 0));
        y += 46.0;
        let title = clean_title(&view.name);
        // La jaquette cède la place aux onglets quand la fenêtre est basse.
        let room = foot - y - 76.0 - TABS.len() as f32 * 46.0 - 20.0;
        if room >= 110.0 {
            let h = room.min(w * 0.75);
            let style = TextStyle::new(21.0, SUBTITLE.face);
            draw_cover(ui, (x, y, w, h), view.seed, title, style);
            y += h + 16.0;
        } else {
            ui.text(x, y + 4.0, &fit_text(title, SUBTITLE, w), SUBTITLE, t.text);
            y += 36.0;
        }
        let playable = view.info.as_ref().is_some_and(|i| i.problem.is_none());
        view.hit_play = None;
        if playable {
            let play = (x, y, w, 56.0);
            draw_button(ui, t, play, "Jouer", true, hovered(state, play));
            view.hit_play = Some(hit(play, 0));
            y += 72.0;
        }
        view.hit_tabs.clear();
        for (i, label) in TABS.iter().enumerate() {
            let a = (x - 8.0, y, w + 8.0, 42.0);
            let on = i == view.tab;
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
            view.hit_tabs.push(hit(a, i));
            y += 46.0;
        }
    }
}

impl GameView {
    /// Champ en cours de saisie.
    fn editing(&self) -> Option<Item> {
        let field = match self.list.row {
            0 => Item::CheatName,
            1 => Item::CheatCode,
            _ => return None,
        };
        (self.list.active && self.tab == 2).then_some(field)
    }
}

fn save_cheats(state: &mut LibraryState, view: &mut GameView, text: String) -> bool {
    let path = view.rom.with_extension("cheats");
    if let Err(e) = write_atomic(&path, &text) {
        state.set_status(e, true);
        return false;
    }
    if let Some(info) = &mut view.info {
        info.cheats = text;
    }
    true
}

/// Supprime un projet produit par sfcrecomp, et rien d'autre.
fn delete_project(dir: &Path) -> Result<(), String> {
    let base = crate::config_path().and_then(|p| Some(p.parent()?.join("recompiled")));
    let ours =
        base.is_some_and(|b| dir.parent() == Some(&b)) && read_project_summary(dir).is_some();
    if !ours {
        return Err("Ce projet est hors du dossier de sfcrecomp : il n’est pas supprimé.".into());
    }
    fs::remove_dir_all(dir).map_err(|e| format!("Suppression impossible : {e}"))
}

fn plane_on(policy: BgWs) -> bool {
    !matches!(policy, BgWs::Off | BgWs::Disable)
}

/// Position parmi [`WIDTHS`] ; les ratios équivalents comptent aussi.
fn width_index(width: u16) -> Option<usize> {
    let label = bso_width_label(width);
    WIDTHS.iter().position(|(_, l)| *l == label)
}

fn wide_rows(view: &GameView) -> Vec<Row<Item>> {
    let cfg = &view.wide;
    let mode = match cfg.mode {
        WsMode::None => 0,
        WsMode::Mode7 => 1,
        WsMode::All => 2,
    };
    let mut rows = vec![Row::new(
        Item::WideMode,
        "Étendre l’image",
        "Mode 7 : scènes en perspective",
        Control::Choice(strings(&["Désactivé", "Mode 7", "Toutes les scènes"]), mode),
    )];
    let widths = WIDTHS.iter().map(|(_, l)| l.to_string()).collect();
    rows.push(match width_index(cfg.width) {
        Some(at) => Row::new(Item::WideWidth, "Largeur", "", Control::Choice(widths, at)),
        None => Row::new(
            Item::Bso(1),
            "Largeur",
            "",
            Control::Cycle(bso_editor_width_label(cfg.width)),
        ),
    });
    let sprites = match cfg.sprites {
        WsObj::Safe => 0,
        WsObj::Unsafe => 1,
        WsObj::Clip => 2,
    };
    rows.push(Row::new(
        Item::WideSprites,
        "Sprites au bord",
        "Prudent masque ceux qui apparaissent trop tôt",
        Control::Choice(strings(&["Prudent", "Libre", "Coupé"]), sprites),
    ));
    let planes = cfg.bg.iter().enumerate();
    rows.push(Row::new(
        Item::WidePlanes,
        "Plans étendus",
        "Désactivez un plan qui a des défauts sur les côtés",
        Control::Flags(
            planes
                .map(|(i, p)| ((i + 1).to_string(), plane_on(*p)))
                .collect(),
        ),
    ));
    rows.push(Row::new(
        Item::Bso(10),
        "Rogner les bords haut et bas",
        "Retire les lignes cachées par les anciens téléviseurs",
        Control::Toggle(!cfg.overscan),
    ));
    rows.push(Row::new(
        Item::Bso(11),
        "Pixels 8:7",
        "Proportions d’un téléviseur d’époque",
        Control::Toggle(cfg.pixel_aspect),
    ));
    rows.push(Row::new(
        Item::WideAdvanced,
        "Réglages avancés",
        "",
        Control::Actions(
            None,
            vec![if view.advanced { "Masquer" } else { "Afficher" }],
        ),
    ));
    if view.advanced {
        rows.extend([1, 3, 4, 5, 6, 7, 8, 9, 12].into_iter().map(|row| {
            let value = Control::Cycle(bso_row_value(cfg, row));
            Row::new(Item::Bso(row), bso_row_label(row), "", value)
        }));
    }
    let file = discover_bso(&view.rom);
    let hint = match &file {
        Some(path) => format!("Enregistré dans {}", file_name(path)),
        None => "Sera enregistré à côté du jeu".to_string(),
    };
    rows.push(Row::new(
        Item::WideFile,
        "Profil de ce jeu",
        &hint,
        Control::Actions(None, vec!["Importer"]),
    ));
    rows
}

fn cheat_rows(view: &GameView, info: &GameInfo) -> Vec<Row<Item>> {
    let field = |text: &str, example| Control::Field(text.to_string(), example);
    let mut rows = vec![
        Row::new(
            Item::CheatName,
            "Nom",
            "",
            field(&view.cheat_name, "Exemple : vies illimitées"),
        ),
        Row::new(
            Item::CheatCode,
            "Code",
            "Game Genie ou Pro Action Replay",
            field(&view.cheat_code, "XXXX-XXXX ou XXXXXXXX"),
        ),
        Row::new(
            Item::CheatAdd,
            "",
            "",
            Control::Actions(None, vec!["Ajouter le code"]),
        ),
        Row::heading("Codes de ce jeu"),
    ];
    let lines = cheat_lines(&info.cheats);
    if lines.is_empty() {
        rows.push(note("Aucun code pour le moment."));
    }
    rows.extend(lines.iter().map(|c| {
        let item = Item::Cheat(c.line);
        let (state, mark) = match (cheat_valid(&c.code), c.on) {
            (false, _) => ("Code invalide", Mark::Bad),
            (true, true) => ("Activé", Mark::Good),
            (true, false) => ("Désactivé", Mark::Plain),
        };
        let (title, hint) = match c.name.is_empty() {
            true => (&c.code, ""),
            false => (&c.name, c.code.as_str()),
        };
        let buttons = vec![
            if c.on { "Désactiver" } else { "Activer" },
            view.delete_label(item, "Retirer"),
        ];
        let control = Control::Actions(Some((state.to_string(), mark)), buttons);
        Row::new(item, title, hint, control)
    }));
    rows
}

fn save_rows(view: &GameView, info: &GameInfo) -> Vec<Row<Item>> {
    let now = epoch_seconds();
    let ago = |at: u64| elapsed_label(now.saturating_sub(at));
    let mut rows: Vec<Row<Item>> = (0..SLOTS)
        .map(|i| {
            let item = Item::Slot(i);
            let title = format!("Emplacement {}", i + 1);
            match info.slots[i] {
                Some(at) => {
                    let buttons = vec!["Reprendre ici", view.delete_label(item, "Vider")];
                    Row::new(item, &title, &ago(at), Control::Actions(None, buttons))
                }
                None => Row {
                    id: None,
                    ..Row::new(
                        item,
                        &title,
                        "",
                        Control::Actions(Some(("Vide".to_string(), Mark::Plain)), vec![]),
                    )
                },
            }
        })
        .collect();
    let battery = match info.battery {
        Some((size, at)) => {
            let name = file_name(&view.rom.with_extension("srm"));
            format!("{name}, {}, {}", format_size(size), ago(at).to_lowercase())
        }
        None => "Aucune pour le moment".to_string(),
    };
    rows.push(Row::heading("Autres fichiers"));
    rows.push(Row::new(
        Item::Battery,
        "Sauvegarde de la cartouche",
        &battery,
        Control::Actions(None, vec!["Ouvrir le dossier"]),
    ));
    let (replays, buttons) = match info.replays {
        0 => ("Aucun enregistrement".to_string(), vec![]),
        1 => ("1 enregistrement".to_string(), vec!["Ouvrir le dossier"]),
        n => (format!("{n} enregistrements"), vec!["Ouvrir le dossier"]),
    };
    rows.push(Row::new(
        Item::Replays,
        "Replays",
        &replays,
        Control::Actions(None, buttons),
    ));
    rows
}

fn project_rows(state: &LibraryState, view: &GameView, info: &GameInfo) -> Vec<Row<Item>> {
    let now = epoch_seconds();
    let ago = |at: u64| elapsed_label(now.saturating_sub(at));
    let forced = state.prefs.projects.get(&rom_pref_key(&view.rom));
    let forced = forced.is_some_and(String::is_empty);
    let status = |mark, title: &str, hint: &str| {
        Row::new(
            Item::ProjectStatus,
            title,
            hint,
            Control::Banner(mark, "Recompiler"),
        )
    };
    let Some(project) = &info.project else {
        return vec![
            status(
                Mark::Plain,
                "Ce jeu n’a pas encore été recompilé",
                "sfcrecomp écrit son code en C, puis le compile pour cet ordinateur.",
            ),
            overrides_row(info),
        ];
    };
    let mut rows = vec![match project.problem {
        Some(problem) => status(Mark::Bad, "Projet C à recompiler", problem),
        None if forced => status(
            Mark::Plain,
            "Code C prêt, mais l’interpréteur est choisi",
            "Le moteur se change dans « Moteur et fichiers ».",
        ),
        None => status(Mark::Good, "Code C prêt", &ago(project.built)),
    }];
    rows.push(Row::new(
        Item::ProjectFiles,
        "Code généré",
        &format!(
            "{} blocs en C11, {}",
            format_count(project.blocks),
            format_size(project.bytes)
        ),
        Control::Actions(None, vec!["Ouvrir le dossier"]),
    ));
    if info.versions.len() > 1 {
        let name = file_name(&project.dir);
        rows.push(Row::new(
            Item::ProjectVersion,
            "Version utilisée",
            &format!("{} projets conviennent à ce jeu", info.versions.len()),
            Control::Cycle(name),
        ));
    }
    rows.push(overrides_row(info));
    let label = if view.log.is_some() {
        "Masquer"
    } else {
        "Afficher"
    };
    rows.push(Row::new(
        Item::Log,
        "Journal de recompilation",
        "",
        Control::Actions(None, vec![label]),
    ));
    if let Some(log) = &view.log {
        let from = log.len().saturating_sub(build_page::LOG_LINES);
        rows.push(Row {
            id: None,
            ..Row::new(Item::Note, "", "", Control::Lines(log[from..].to_vec()))
        });
    }
    rows.push(Row::new(
        Item::DeleteProject,
        "Supprimer le projet C",
        "Le jeu et ses sauvegardes sont conservés",
        Control::Actions(
            None,
            vec![view.delete_label(Item::DeleteProject, "Supprimer")],
        ),
    ));
    rows
}

fn overrides_row(info: &GameInfo) -> Row<Item> {
    let (hint, buttons) = match &info.overrides {
        Some(path) => (
            format!("{}, appliqué à la recompilation", file_name(path)),
            vec!["Ouvrir le dossier"],
        ),
        None => (
            "Fichier .overrides.json à placer à côté du jeu".to_string(),
            vec![],
        ),
    };
    let note = info.overrides.is_none();
    let note = note.then(|| ("Aucun".to_string(), Mark::Plain));
    Row::new(
        Item::Overrides,
        "Profil de modifications",
        &hint,
        Control::Actions(note, buttons),
    )
}

/// Aperçu de la largeur d'image dans un écran 21:9.
fn draw_wide_preview(ui: &Ui, t: &Theme, a: Area, cfg: &WidescreenConfig) {
    let (x, y, w, _) = a;
    let inner = w - 32.0;
    let h = inner * 9.0 / 21.0;
    ui.rounded(x, y, w, h + 88.0, [16.0; 4], t.panel);
    let (sx, sy) = (x + 16.0, y + 16.0);
    ui.fill(sx, sy, inner, h, (0, 0, 0));
    let on = cfg.mode != WsMode::None;
    let margin = if on { cfg.margin() as f32 } else { 0.0 };
    let lines = if cfg.overscan { 224.0 } else { 216.0 };
    let pixel = if cfg.pixel_aspect { 8.0 / 7.0 } else { 1.0 };
    let unit = (h / lines * pixel).min(inner / (256.0 + 2.0 * margin));
    let gw = (256.0 + 2.0 * margin) * unit;
    let gx = sx + (inner - gw) * 0.5;
    super::settings_page::draw_scene(ui, (gx, sy, gw, h), unit);
    if on {
        for edge in [margin, margin + 256.0] {
            let ex = gx + edge * unit;
            for i in 0..10 {
                ui.fill(ex - 1.0, sy + i as f32 * h / 10.0, 2.0, h / 20.0, t.accent);
            }
        }
    }
    let (title, hint) = match on {
        true => (
            format!("Image {}", bso_width_label(cfg.width)),
            "Traits jaunes : bords d’origine",
        ),
        false => ("Image d’origine".to_string(), "256 pixels de large"),
    };
    ui.text(sx, sy + h + 18.0, &title, STRONG, t.text);
    ui.text(sx, sy + h + 42.0, hint, SMALL, t.muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cheat_file_keeps_its_other_lines() {
        let text = "# Mes codes\n7E000042 # vies\n\n#off DD32-6DAD # saut\r\npas un code\n";
        let lines = cheat_lines(text);
        let seen: Vec<_> = lines
            .iter()
            .map(|c| (c.line, c.name.as_str(), c.code.as_str(), c.on))
            .collect();
        assert_eq!(
            seen,
            [
                (1, "vies", "7E000042", true),
                (3, "saut", "DD32-6DAD", false),
                (4, "", "pas un code", true),
            ]
        );
        assert!(cheat_valid("7E000042") && !cheat_valid("pas un code"));

        let off = toggle_cheat(text, 1);
        assert_eq!(off, text.replace("7E000042", "#off 7E000042"));
        assert_eq!(toggle_cheat(&off, 1), text);
        assert_eq!(toggle_cheat(text, 3), text.replace("#off ", ""));
        let removed = edit_line(text, 4, |_| None);
        assert_eq!(removed, text.replace("pas un code\n", ""));
        assert_eq!(
            add_cheat("7E000042", "", "7E000143"),
            "7E000042\n7E000143\n"
        );
        // Le jeu ignore bien les codes désactivés.
        let set = CheatSet::from_text(&off.replace("pas un code", "")).unwrap();
        assert!(set.is_empty());
    }

    #[test]
    fn known_widths_have_a_button() {
        assert_eq!(width_index(48), Some(0));
        assert_eq!(width_index(1609), Some(0));
        assert_eq!(width_index(201), Some(1));
        assert_eq!(width_index(128), None);
    }

    #[test]
    fn only_our_projects_can_be_deleted() {
        let dir = std::env::temp_dir().join(format!("sfcrecomp_delete_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), "{}").unwrap();
        assert!(delete_project(&dir).is_err());
        assert!(dir.is_dir());
        fs::remove_dir_all(&dir).unwrap();
    }
}
