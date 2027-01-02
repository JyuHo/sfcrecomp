//! Page Recompilation : tâche en cours, file d'attente et projets compilés.

use super::home::{
    Area, BODY, HEADER_H, SMALL, SMALL_STRONG, STRONG, SUBTITLE, TITLE, draw_button, draw_cover,
    elapsed_label, hit, middle,
};
use super::rows::{Change, Control, Mark, Nav, Row, RowList};
use super::*;
use crate::text::wrap_text;
use crate::theme::Theme;

const STEPS: [(&str, &str); 4] = [
    ("Analyser", "Repère le code du jeu"),
    ("Générer le C", "Écrit les fichiers C11"),
    ("Compiler", "Produit le code natif"),
    ("Assembler", "Réunit la bibliothèque"),
];

/// Nombre de jeux proposés sous la file.
const SUGGESTIONS: usize = 5;

/// Lignes de journal affichées.
pub(super) const LOG_LINES: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Job,
    Log,
    LogLines,
    Project(usize),
    Compiler,
    Queue(usize),
    Suggestion(usize),
    AddAll,
}

/// Projet C présent dans le dossier de configuration.
#[derive(Debug, Clone)]
struct Project {
    title: String,
    blocks: usize,
    built: u64,
    usable: bool,
    /// Jeu de la bibliothèque, s'il y est toujours.
    rom: Option<PathBuf>,
}

/// État de la page Recompilation.
#[derive(Default)]
pub(super) struct BuildView {
    list: RowList<Item>,
    show_log: bool,
    projects: Option<Vec<Project>>,
    projects_rx: Option<Receiver<Vec<Project>>>,
}

impl BuildView {
    pub(super) fn refresh(&mut self) {
        self.projects = None;
        self.projects_rx = None;
    }

    pub(super) fn open(&mut self) {
        self.refresh();
        self.list = RowList::default();
    }

    pub(super) fn scroll_by(&mut self, rows: isize) {
        self.list.scroll_by(rows);
    }
}

/// Date de modification en secondes depuis 1970.
pub(super) fn modified(path: &Path) -> Option<u64> {
    let time = fs::metadata(path).ok()?.modified().ok()?;
    let since = time.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(since.as_secs())
}

fn read_projects(roms: &BTreeMap<PathBuf, (PathBuf, String)>) -> Vec<Project> {
    let base = crate::config_path().and_then(|p| Some(p.parent()?.join("recompiled")));
    let dirs = base.and_then(|base| fs::read_dir(base).ok());
    let mut projects: Vec<Project> = dirs
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let dir = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') {
                return None;
            }
            let summary = read_project_summary(&dir)?;
            let game = roms.get(&dir);
            Some(Project {
                title: game.map_or(summary.title.clone(), |(_, name)| name.clone()),
                blocks: summary.blocks,
                built: modified(&dir.join("manifest.json")).unwrap_or(0),
                usable: project_usable(&dir),
                rom: game.map(|(rom, _)| rom.clone()),
            })
        })
        .collect();
    projects.sort_by_key(|p| std::cmp::Reverse(p.built));
    projects
}

/// Dossier provisoire d'une recompilation, à côté du projet final.
fn work_dir(project: &Path) -> Option<PathBuf> {
    let name = project.file_name()?.to_str()?;
    Some(project.with_file_name(format!(".en-cours-{name}")))
}

/// Met en place un projet terminé. Les fichiers de l'ancien projet absents du
/// nouveau sont gardés, comme lors d'une recompilation sur place.
fn install_project(work: &Path, project: &Path) -> std::io::Result<()> {
    if !project.exists() {
        return fs::rename(work, project);
    }
    for entry in fs::read_dir(work)? {
        let entry = entry?;
        let target = project.join(entry.file_name());
        if target.is_file() {
            fs::remove_file(&target)?;
        }
        fs::rename(entry.path(), target)?;
    }
    fs::remove_dir_all(work)
}

fn steps_done(job: &RecompileJob) -> usize {
    match &job.finished {
        Some(Ok(_)) => STEPS.len(),
        _ => usize::from(job.progress.step).min(STEPS.len() - 1),
    }
}

fn seconds(value: f32) -> String {
    if value < 10.0 {
        format!("{value:.1} s").replace('.', ",")
    } else {
        format!("{value:.0} s")
    }
}

impl LibraryState {
    /// Ajoute un jeu à la file ; faux s'il y est déjà.
    fn enqueue(&mut self, rom: &Path, name: &str) -> bool {
        let running = self.recompile_job.as_ref();
        if running.is_some_and(|j| j.is_running() && j.rom == rom) {
            return false;
        }
        queue_recompile_entry(&mut self.recompile_queue, rom, name)
    }

    /// Jeux sans projet C : récents, puis favoris, puis les autres.
    fn suggestions(&self) -> Vec<usize> {
        let rank = |path: &Path| {
            let key = rom_pref_key(path);
            let recent = self.prefs.recent.get(&key).copied().unwrap_or(0);
            (recent, self.prefs.favorites.contains(&key))
        };
        let job = self.recompile_job.as_ref().map(|j| &j.rom);
        let mut games: Vec<usize> = (0..self.entries.len())
            .filter(|&i| !self.flags[i].available)
            .filter(|&i| Some(&self.entries[i].path) != job)
            .filter(|&i| {
                let path = &self.entries[i].path;
                !self.recompile_queue.iter().any(|(rom, _)| rom == path)
            })
            .collect();
        games.sort_by_cached_key(|&i| std::cmp::Reverse(rank(&self.entries[i].path)));
        games.truncate(SUGGESTIONS);
        games
    }
}

impl Frontend {
    /// Bouton Recompiler ou touche R : lance le jeu choisi, ou l'ajoute à la
    /// file si une autre recompilation est en cours.
    pub(super) fn start_recompile_job(&mut self, state: &mut LibraryState) {
        let Some(entry) = state.current_entry() else {
            return;
        };
        let (rom, name) = (entry.path.clone(), entry.name_display.clone());
        let running = state.recompile_job.as_ref().filter(|j| j.is_running());
        match running.map(|j| j.rom == rom) {
            Some(true) => state.open_tab(2),
            Some(false) => {
                let added = state.enqueue(&rom, &name);
                let n = state.recompile_queue.len();
                let title = home::clean_title(&name);
                let msg = match added {
                    true => format!("{title} ajouté à la file ({n} en attente)."),
                    false => format!("{title} est déjà dans la file."),
                };
                state.set_status(msg, false);
            }
            None => {
                if self.start_job(state, rom, name) {
                    state.open_tab(2);
                }
            }
        }
    }

    /// Lance la recompilation de `rom` dans un fil séparé.
    fn start_job(&self, state: &mut LibraryState, rom: PathBuf, name: String) -> bool {
        let cart = match self.load_cartridge_for_rom(&rom, &state.prefs) {
            Ok(c) => c,
            Err(e) => {
                state.set_status(format!("Recompilation impossible : {e}"), true);
                return false;
            }
        };
        let Some(work) = compiled_project_dir(&rom).and_then(|d| work_dir(&d)) else {
            state.set_status("Dossier de configuration introuvable.", true);
            return false;
        };
        let profile = sfcrecomp_recomp::discover_override_profile(&rom);
        let options = self.compile_options();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);
        std::thread::spawn(move || {
            // Reste d'une recompilation interrompue par un arrêt brutal.
            let _ = fs::remove_dir_all(&work);
            let res = sfcrecomp_recomp::recompile_cart_with_overrides_and_progress(
                &cart,
                &work,
                profile.as_deref(),
                &options,
                |p| {
                    let _ = tx.send(RecompileMsg::Progress(p));
                    !cancel_thread.load(Ordering::Relaxed)
                },
            );
            let res = res.map(|report| RecompileOutcome {
                compiler: report.compiler,
            });
            let cancelled = cancel_thread.load(Ordering::Relaxed);
            if cancelled || res.is_err() {
                let _ = fs::remove_dir_all(&work);
            }
            let _ = tx.send(match cancelled {
                true => RecompileMsg::Cancelled,
                false => RecompileMsg::Done(res),
            });
        });
        state.recompile_job = Some(RecompileJob {
            rx,
            cancel,
            started: Instant::now(),
            rom,
            name,
            progress: Default::default(),
            logs: Vec::new(),
            finished: None,
            elapsed: 0.0,
        });
        true
    }

    /// Suit la recompilation en cours ; à la fin, lance le jeu suivant.
    pub(super) fn poll_recompile_job(&self, state: &mut LibraryState) {
        let Some(job) = state.recompile_job.as_mut().filter(|j| j.is_running()) else {
            return;
        };
        job.elapsed = job.started.elapsed().as_secs_f32();
        let mut done = None;
        loop {
            match job.rx.try_recv() {
                Ok(RecompileMsg::Progress(p)) => {
                    if job.logs.last() != Some(&p.detail) {
                        job.logs.push(p.detail.clone());
                    }
                    job.progress = p;
                }
                Ok(RecompileMsg::Done(res)) => done = Some(Some(res)),
                Ok(RecompileMsg::Cancelled) => done = Some(None),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let error = Err("La recompilation s’est arrêtée sans résultat.".to_string());
                    done.get_or_insert(Some(error));
                    break;
                }
            }
        }
        let Some(result) = done else {
            return;
        };
        let title = home::clean_title(&job.name).to_string();
        match result {
            None => {
                state.recompile_job = None;
                state.set_status(format!("Recompilation de {title} annulée."), false);
            }
            Some(result) => {
                let project = compiled_project_dir(&job.rom).unwrap_or_default();
                let result = result.and_then(|out| {
                    let work = work_dir(&project).unwrap_or_default();
                    install_project(&work, &project)
                        .map(|()| out)
                        .map_err(|e| format!("Projet non installé : {e}"))
                });
                match &result {
                    Ok(out) => job.logs.push(format!(
                        "Terminé en {} avec `{}`.",
                        seconds(job.elapsed),
                        out.compiler
                    )),
                    Err(e) => job.logs.extend(e.lines().map(str::to_string)),
                }
                // En cas d'échec, l'ancien projet et son journal restent intacts.
                let written = match (&result, project.parent()) {
                    (Err(_), Some(base)) => {
                        let text = format!("{title}\n{}\n", job.logs.join("\n"));
                        fs::create_dir_all(base)
                            .and_then(|()| fs::write(base.join("derniere-erreur.log"), text))
                    }
                    _ => write_recompile_log(&project, &job.logs).map(|_| ()),
                };
                if let Err(e) = written {
                    job.logs.push(format!("Journal non écrit : {e}"));
                }
                // Le code qui vient d'être compilé est celui qu'on veut essayer.
                let key = rom_pref_key(&job.rom);
                if result.is_ok() && state.prefs.projects.remove(&key).is_some() {
                    state.prefs.save();
                }
                let message = match &result {
                    Ok(_) => (format!("{title} : le code C est prêt."), false),
                    Err(_) => (format!("{title} : la recompilation a échoué."), true),
                };
                job.finished = Some(result);
                state.set_status(message.0, message.1);
            }
        }
        state.refresh_flags();
        state.build.refresh();
        state.detail_for = None;
        while let Some((rom, name)) = state.recompile_queue.pop_front() {
            if self.start_job(state, rom, name) {
                break;
            }
        }
    }

    fn build_rows(&self, state: &LibraryState) -> (Vec<Row<Item>>, usize) {
        let view = &state.build;
        let buttons = job_buttons(state);
        let mut rows = vec![Row::new(
            Item::Job,
            "",
            "",
            Control::Custom(284.0, buttons.len()),
        )];
        if let Some(job) = &state.recompile_job {
            let label = if view.show_log { "Masquer" } else { "Afficher" };
            rows.push(Row::new(
                Item::Log,
                "Journal",
                "",
                Control::Actions(None, vec![label]),
            ));
            if view.show_log {
                let from = job.logs.len().saturating_sub(LOG_LINES);
                let lines = Control::Lines(job.logs[from..].to_vec());
                rows.push(Row {
                    id: None,
                    ..Row::new(Item::LogLines, "", "", lines)
                });
            }
        }
        rows.push(Row::heading("Projets compilés"));
        let note = |text: &str| Row {
            id: None,
            ..Row::new(
                Item::LogLines,
                "",
                "",
                Control::Lines(vec![text.to_string()]),
            )
        };
        let now = epoch_seconds();
        match view.projects.as_deref() {
            None => rows.push(note("Lecture des projets…")),
            Some([]) => rows.push(note("Les jeux recompilés apparaîtront ici.")),
            Some(projects) => rows.extend(projects.iter().enumerate().map(|(i, p)| {
                let hint = format!(
                    "{}, {} blocs",
                    elapsed_label(now.saturating_sub(p.built)),
                    format_count(p.blocks)
                );
                let (state, mark) = match (p.usable, &p.rom) {
                    (false, _) => ("À recompiler", Mark::Bad),
                    (true, None) => ("Jeu introuvable", Mark::Bad),
                    (true, Some(_)) => ("Prêt", Mark::Good),
                };
                let buttons = match &p.rom {
                    Some(_) => vec!["Ouvrir", "Recompiler"],
                    None => vec![],
                };
                let title = home::clean_title(&p.title);
                let control = Control::Actions(Some((state.to_string(), mark)), buttons);
                Row::new(Item::Project(i), title, &hint, control)
            })),
        }

        let split = rows.len();
        let (mark, mut title, mut hint) = self.compiler_summary(&state.settings);
        if let (Mark::Good, Some((_, name))) = (mark, title.split_once(" : ")) {
            title = name.to_string();
            let level = opt_label(self.settings.opt_level).to_lowercase();
            hint = format!("Optimisation {level}");
        }
        rows.push(Row::new(
            Item::Compiler,
            &title,
            &hint,
            Control::Banner(mark, "Modifier"),
        ));
        rows.push(Row::heading("File d’attente"));
        if state.recompile_queue.is_empty() {
            rows.push(note("La file est vide."));
        }
        for (i, (_, name)) in state.recompile_queue.iter().enumerate() {
            rows.push(Row::new(
                Item::Queue(i),
                home::clean_title(name),
                "",
                Control::Actions(None, vec!["Retirer"]),
            ));
        }
        let games = state.suggestions();
        if !games.is_empty() {
            rows.push(Row::heading("Jeux à recompiler"));
            for (i, &game) in games.iter().enumerate() {
                rows.push(Row::new(
                    Item::Suggestion(i),
                    home::clean_title(&state.entries[game].name_display),
                    "",
                    Control::Actions(None, vec!["Ajouter"]),
                ));
            }
            if games.len() > 1 {
                rows.push(Row::new(
                    Item::AddAll,
                    &format!("Ces {} jeux", games.len()),
                    "",
                    Control::Actions(None, vec!["Tout ajouter"]),
                ));
            }
        }
        (rows, split)
    }

    /// Entrées de la page ; renvoie un jeu à lancer.
    pub(super) fn handle_build_input(
        &mut self,
        state: &mut LibraryState,
        nav: Nav,
    ) -> Option<PathBuf> {
        let click = state.take_click();
        if let Some((x, y)) = click {
            if let Some(tab) = Hit::find(&state.hit_tabs, x, y) {
                state.open_tab(tab);
                return None;
            }
        }
        let (rows, split) = self.build_rows(state);
        state.build.list.split = Some(split);
        let pointer = self.pointer(state);
        let (item, change) = state.build.list.input(&rows, nav, click, pointer)?;
        let Change::Set(cell) = change else {
            return None;
        };
        match item {
            Item::Job => match job_buttons(state).get(cell).copied() {
                Some(JobButton::Cancel) => {
                    if let Some(job) = &state.recompile_job {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                }
                Some(JobButton::Play) => {
                    return state.recompile_job.as_ref().map(|j| j.rom.clone());
                }
                Some(JobButton::Build) => match state.recompile_job.as_ref() {
                    Some(job) => {
                        let (rom, name) = (job.rom.clone(), job.name.clone());
                        self.start_job(state, rom, name);
                    }
                    None => self.start_recompile_job(state),
                },
                None => {}
            },
            Item::Log => state.build.show_log = !state.build.show_log,
            Item::LogLines => {}
            Item::Project(i) => {
                let project = state.build.projects.as_ref()?.get(i)?.clone();
                let rom = project.rom?;
                if cell == 0 {
                    state.select_game(&rom);
                    self.open_sheet(state, 4);
                } else {
                    self.add_or_start(state, rom, project.title);
                }
            }
            Item::Compiler => {
                state.open_tab(1);
                state.settings.open_build_page();
            }
            Item::Queue(i) => {
                state.recompile_queue.remove(i);
            }
            Item::Suggestion(_) | Item::AddAll => {
                let games = state.suggestions();
                let range = match item {
                    Item::Suggestion(i) => i..(i + 1).min(games.len()),
                    _ => 0..games.len(),
                };
                for &game in &games[range] {
                    let entry = state.entries[game].clone();
                    self.add_or_start(state, entry.path, entry.name_display);
                }
            }
        }
        None
    }

    /// Lance le jeu si rien ne tourne, sinon l'ajoute à la file.
    fn add_or_start(&mut self, state: &mut LibraryState, rom: PathBuf, name: String) {
        if state.recompile_job.as_ref().is_some_and(|j| j.is_running()) {
            state.enqueue(&rom, &name);
        } else {
            self.start_job(state, rom, name);
        }
    }

    fn prepare_build(&self, state: &mut LibraryState) {
        state.settings.find_compilers();
        let view = &mut state.build;
        if let Some(found) = view.projects_rx.as_ref().map(Receiver::try_recv) {
            match found {
                Ok(projects) => view.projects = Some(projects),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => view.projects = Some(Vec::new()),
            }
            view.projects_rx = None;
        } else if view.projects.is_none() {
            let games = state.entries.iter().filter_map(|e| {
                let game = (e.path.clone(), e.name_display.clone());
                Some((compiled_project_dir(&e.path)?, game))
            });
            let games = games.collect();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(read_projects(&games));
            });
            view.projects_rx = Some(rx);
        }
    }

    pub(super) fn draw_build_page(
        &self,
        ui: &Ui,
        t: &Theme,
        state: &mut LibraryState,
        lw: f32,
        foot: f32,
    ) {
        self.prepare_build(state);
        let (rows, split) = self.build_rows(state);
        let x = 24.0;
        ui.text(x, HEADER_H + 32.0, "Recompilation", TITLE, t.text);
        let (top, bottom) = (HEADER_H + 76.0, foot - 12.0);
        let hover = state.hover;
        state.build.list.hits.clear();
        let wide = lw >= 1100.0;
        let side = if wide { 430.0 } else { 0.0 };
        let w = lw - 2.0 * x - 12.0 - if wide { side + 24.0 } else { 0.0 };
        let list = &mut state.build.list;
        let custom = if wide {
            list.split = Some(split);
            let custom = list.draw(ui, t, &rows, 0..split, (x, top, w, bottom), hover);
            let right = (x + w + 36.0, top, side - 12.0, bottom);
            list.draw(ui, t, &rows, split..rows.len(), right, hover);
            custom
        } else {
            list.split = None;
            list.draw(ui, t, &rows, 0..rows.len(), (x, top, w, bottom), hover)
        };
        for (index, area) in custom {
            self.draw_job(ui, t, state, index, area);
        }
    }

    fn draw_job(&self, ui: &Ui, t: &Theme, state: &mut LibraryState, index: usize, a: Area) {
        let b = (a.0, a.1, a.2, a.3 - 16.0);
        ui.rounded(b.0, b.1, b.2, b.3, [18.0; 4], t.panel);
        let (x, w) = (b.0 + 20.0, b.2 - 40.0);
        let job = state.recompile_job.as_ref();
        let name = match (job, state.current_entry()) {
            (Some(job), _) => Some((job.name.clone(), path_seed(&job.rom))),
            (None, Some(entry)) => Some((entry.name_display.clone(), entry.seed)),
            (None, None) => None,
        };
        let Some((name, seed)) = name else {
            let text = "Ajoutez un dossier de jeux pour commencer.";
            ui.text_center(b.0 + b.2 * 0.5, middle(b, BODY), text, BODY, t.muted);
            return;
        };
        let title = home::clean_title(&name);
        let cover = (x, b.1 + 20.0, 136.0, 102.0);
        draw_cover(ui, cover, seed, title, TextStyle::new(13.0, SUBTITLE.face));

        // Boutons à droite, titre et état dans la place restante.
        let buttons = job_buttons(state);
        let mut right = b.0 + b.2 - 20.0;
        let focus = state.build.list.row == index;
        let cell = state.build.list.cell;
        for (i, button) in buttons.iter().enumerate().rev() {
            let label = button.label(job);
            let primary = i == 0 && *button != JobButton::Cancel;
            let icon = if *button == JobButton::Play {
                30.0
            } else {
                0.0
            };
            let bw = text_width(label, STRONG) + 40.0 + icon;
            right -= bw;
            let area = (right, cover.1 + 24.0, bw, 50.0);
            if focus && cell.min(buttons.len() - 1) == i {
                let ring = if primary { t.text } else { t.accent };
                let out = (area.0 - 3.0, area.1 - 3.0, area.2 + 6.0, area.3 + 6.0);
                ui.rounded(out.0, out.1, out.2, out.3, [13.0; 4], ring);
            }
            let over = state
                .hover
                .is_some_and(|(x, y)| hit(area, 0).contains(x, y));
            if primary && *button != JobButton::Play {
                ui.rounded(area.0, area.1, area.2, area.3, [10.0; 4], t.accent);
                let cx = area.0 + area.2 * 0.5;
                ui.text_center(cx, middle(area, STRONG), label, STRONG, t.on_accent);
            } else {
                draw_button(ui, t, area, label, primary, over);
            }
            state.build.list.hits.push((area, index, Change::Set(i)));
            right -= 12.0;
        }
        let tx = cover.0 + cover.2 + 20.0;
        let tw = right - tx - 8.0;
        ui.text(
            tx,
            cover.1 + 22.0,
            &fit_text(title, SUBTITLE, tw),
            SUBTITLE,
            t.text,
        );
        let job = state.recompile_job.as_ref();
        let (status, color) = match job {
            None => ("Prêt à recompiler".to_string(), t.muted),
            Some(job) => match &job.finished {
                None if job.cancel.load(Ordering::Relaxed) => {
                    ("Annulation en cours…".to_string(), t.muted)
                }
                None => {
                    let (step, _) = STEPS[steps_done(job)];
                    let time = seconds(job.elapsed);
                    let percent = job.progress.percent.min(99);
                    (format!("{step}, {percent} %, {time}"), t.muted)
                }
                Some(Ok(_)) => {
                    let blocks = format_count(job.progress.blocks);
                    let time = seconds(job.elapsed);
                    (
                        format!("Code C prêt en {time}, {blocks} blocs traduits"),
                        t.good.fg,
                    )
                }
                Some(Err(e)) => (e.lines().next().unwrap_or("").to_string(), t.bad.fg),
            },
        };
        for (i, line) in wrap_text(&status, BODY, tw, 2).iter().enumerate() {
            ui.text(tx, cover.1 + 56.0 + i as f32 * 22.0, line, BODY, color);
        }

        let bar = (x, cover.1 + cover.3 + 18.0, w, 10.0);
        ui.rounded(bar.0, bar.1, bar.2, bar.3, [5.0; 4], t.raised);
        let part = job.map_or(0.0, |j| f32::from(j.progress.percent) / 100.0);
        if part > 0.0 {
            let fill = (w * part).max(10.0);
            ui.rounded(bar.0, bar.1, fill, bar.3, [5.0; 4], t.accent);
        }

        let done = job.map_or(0, steps_done);
        let running = job.is_some_and(RecompileJob::is_running);
        let failed = job.is_some_and(|j| matches!(j.finished, Some(Err(_))));
        let sw = (w - 36.0) / 4.0;
        for (i, (name, help)) in STEPS.iter().enumerate() {
            let s = (x + i as f32 * (sw + 12.0), bar.1 + 26.0, sw, 82.0);
            let (fill, ink, label) = match job {
                Some(_) if i < done => (t.good.bg, t.good.fg, "Terminé"),
                Some(_) if i == done && running => (t.accent, t.on_accent, "En cours"),
                Some(_) if i == done && failed => (t.bad.bg, t.bad.fg, "Échec"),
                _ => (t.raised, t.text, "À venir"),
            };
            ui.rounded(s.0, s.1, s.2, s.3, [12.0; 4], fill);
            let fit = |text: &str, style| fit_text(text, style, sw - 24.0);
            ui.text(s.0 + 12.0, s.1 + 14.0, &fit(name, STRONG), STRONG, ink);
            ui.text(s.0 + 12.0, s.1 + 37.0, &fit(help, SMALL), SMALL, ink);
            let label = fit(label, SMALL_STRONG);
            ui.text(s.0 + 12.0, s.1 + 59.0, &label, SMALL_STRONG, ink);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JobButton {
    Play,
    Build,
    Cancel,
}

impl JobButton {
    fn label(self, job: Option<&RecompileJob>) -> &'static str {
        match (self, job.and_then(|j| j.finished.as_ref())) {
            (Self::Play, _) => "Jouer",
            (Self::Cancel, _) => "Annuler",
            (Self::Build, None) => "Recompiler",
            (Self::Build, Some(Ok(_))) => "Recompiler à nouveau",
            (Self::Build, Some(Err(_))) => "Réessayer",
        }
    }
}

fn job_buttons(state: &LibraryState) -> Vec<JobButton> {
    match &state.recompile_job {
        Some(job) => match &job.finished {
            None => vec![JobButton::Cancel],
            Some(Ok(_)) => vec![JobButton::Play, JobButton::Build],
            Some(Err(_)) => vec![JobButton::Build],
        },
        None if state.current_entry().is_some() => vec![JobButton::Build],
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_project_replaces_the_old_one_and_keeps_other_files() {
        let base = std::env::temp_dir().join(format!("sfcrecomp_install_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let project = base.join("jeu-1234");
        let work = work_dir(&project).unwrap();
        assert_eq!(work, base.join(".en-cours-jeu-1234"));
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("manifest.json"), "un").unwrap();
        install_project(&work, &project).unwrap();
        assert!(!work.exists());

        fs::write(project.join("notes.txt"), "à garder").unwrap();
        fs::create_dir_all(&work).unwrap();
        fs::write(work.join("manifest.json"), "deux").unwrap();
        install_project(&work, &project).unwrap();
        let read = |name| fs::read_to_string(project.join(name)).unwrap();
        assert_eq!(read("manifest.json"), "deux");
        assert_eq!(read("notes.txt"), "à garder");
        assert!(!work.exists());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn durations_are_written_in_french() {
        assert_eq!(seconds(1.44), "1,4 s");
        assert_eq!(seconds(72.4), "72 s");
    }
}
