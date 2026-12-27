//! Progetti `.actk`, impostazioni, barra in alto e domande all'utente.

use super::*;

impl App {
    /// Nome del progetto per titoli e profili.
    pub(super) fn project_name(&self) -> String {
        self.file
            .as_ref()
            .and_then(|f| f.file_stem())
            .map_or(tr!("senza nome", "untitled").into(), |n| {
                n.to_string_lossy().to_string()
            })
    }

    /// Chiude il progetto aperto (engine compreso) e ne toglie la copia di lavoro.
    pub(super) fn close_project(&mut self) {
        if let Some(mut j) = self.engine.take() {
            j.stop();
        }
        if let Some((mut j, _)) = self.meas.take() {
            j.stop();
        }
        if !self.dir.as_os_str().is_empty() {
            project::remove_work_dir(&self.dir);
        }
        self.dir = PathBuf::new();
    }

    /// Prende come progetto aperto la copia di lavoro `dir`.
    pub(super) fn adopt(&mut self, dir: PathBuf, file: Option<PathBuf>, m: Manifest, dirty: bool) {
        self.dir = dir;
        self.file = file.map(|f| std::path::absolute(&f).unwrap_or(f));
        self.written = m.clone();
        self.m = m;
        self.dirty = dirty;
        self.outcome = None;
        self.outcome_for.clear();
        self.calc_err.clear();
        self.stale = false;
        self.meas_log.clear();
        self.engine_log.clear();
        self.rename = None;
        self.bypass = false;
        self.write_origin();
        self.reload_points();
        self.fill_defaults();
        self.show_variant();
    }

    pub(super) fn write_origin(&self) {
        let t = self.file.as_ref().map_or(String::new(), |f| f.display().to_string());
        let _ = std::fs::write(self.dir.join(ORIGIN), t);
    }

    pub(super) fn new_project(&mut self) {
        let d = match project::new_work_dir() {
            Ok(d) => d,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        // l'impianto si porta dietro i dispositivi del progetto di prima (comodo per le prove)
        let mut m = Manifest::default();
        if !self.dir.as_os_str().is_empty() {
            let s = &self.m.system;
            m.system.out = s.out.clone();
            m.system.channels = s.channels.clone();
            m.system.input = s.input.clone();
            m.system.in_port = s.in_port.clone();
            m.system.level = s.level;
        }
        if let Err(e) = m.save(&d) {
            self.status = e;
            return;
        }
        self.close_project();
        self.adopt(d, None, m, false);
        self.status = tr!(
            "progetto nuovo: misura i punti, poi «Salva»",
            "new project: measure the points, then «Save»"
        )
        .into();
    }

    pub(super) fn open_file(&mut self, f: &Path) {
        let d = match project::new_work_dir() {
            Ok(d) => d,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let m = project::unpack(f, &d).and_then(|()| Manifest::load(&d));
        match m {
            Ok(m) => {
                self.close_project();
                self.adopt(d, Some(f.to_path_buf()), m, false);
                self.settings.add_recent(f);
                self.save_settings();
                self.status = t!("aperto {}", "opened {}", f.display());
            }
            Err(e) => {
                project::remove_work_dir(&d);
                self.status = e;
            }
        }
    }

    /// Importa nel progetto (nuovo) una cartella di misure di `act-engine measure`.
    pub(super) fn import_folder(&mut self, src: &Path) {
        match project::import_points(src, &self.dir) {
            Ok(ks) => {
                self.dirty = true;
                self.reload_points();
                self.fill_defaults();
                self.status = t!(
                    "importati {} punti da {}: «Salva» per farne un progetto",
                    "imported {} points from {}: «Save» to make a project of them",
                    ks.len(),
                    src.display()
                );
            }
            Err(e) => self.status = e,
        }
    }

    /// Salva nel file del progetto; senza file chiede dove.
    pub(super) fn save(&mut self) -> bool {
        let Some(f) = self.file.clone() else {
            self.pick(PickKind::SaveAs, self.settings.project_dir.clone());
            return false;
        };
        self.sync_manifest(false);
        match project::pack(&self.dir, &f) {
            Ok(()) => {
                self.dirty = false;
                self.settings.add_recent(&f);
                self.save_settings();
                self.write_origin();
                self.status = t!("salvato {}", "saved {}", f.display());
                true
            }
            Err(e) => {
                self.status = t!("non salvato: {e}", "not saved: {e}");
                false
            }
        }
    }

    /// Chiede un'azione che chiude il progetto: prima "salvare le modifiche?" se serve.
    pub(super) fn request(&mut self, p: Pending) {
        if self.dirty && self.shot.is_none() {
            self.pending = Some(p);
        } else {
            self.run_pending(p);
        }
    }

    pub(super) fn run_pending(&mut self, p: Pending) {
        match p {
            Pending::New => self.new_project(),
            Pending::Open => self.pick(PickKind::Open, self.settings.project_dir.clone()),
            Pending::OpenFile(f) => self.open_file(&f),
            Pending::Import => self.pick(PickKind::Import, None),
            Pending::Recover(d, f) => match Manifest::load(&d) {
                Ok(m) => {
                    self.close_project();
                    self.orphans.retain(|(x, _)| *x != d);
                    // la copia recuperata diventa di questo processo
                    let nd = project::new_work_dir().and_then(|n| {
                        let _ = std::fs::remove_dir(&n);
                        std::fs::rename(&d, &n).map_err(|e| format!("{}: {e}", d.display()))?;
                        Ok(n)
                    });
                    match nd {
                        Ok(n) => {
                            self.adopt(n, f, m, true);
                            self.status = tr!("progetto recuperato: salvalo", "project recovered: save it").into();
                        }
                        Err(e) => self.status = e,
                    }
                }
                Err(e) => self.status = e,
            },
            Pending::Quit => {
                self.quit_ok = true;
                self.close_now = true;
            }
        }
    }

    /// Scrive `progetto.json` se è cambiato; `mark`: conta come modifica da salvare.
    pub(super) fn sync_manifest(&mut self, mark: bool) {
        if self.m != self.written && !self.dir.as_os_str().is_empty() {
            if let Err(e) = self.m.save(&self.dir) {
                self.status = e;
            }
            self.written = self.m.clone();
            if mark {
                self.dirty = true;
            }
        }
    }

    /// Salva le impostazioni dell'interfaccia (non negli screenshot di prova).
    pub(super) fn save_settings(&mut self) {
        if self.shot.is_some() {
            return;
        }
        if let Err(e) = self.settings.save() {
            self.status = t!("impostazioni non salvate: {e}", "settings not saved: {e}");
        }
    }

    /// Copia il file di calibrazione nel progetto (`calibrazione/<nome>`).
    pub(super) fn set_cal_file(&mut self, src: &Path) {
        let cd = self.dir.join("calibrazione");
        let _ = std::fs::remove_dir_all(&cd);
        let Some(name) = src.file_name() else { return };
        let r = std::fs::create_dir_all(&cd).and_then(|()| std::fs::copy(src, cd.join(name)));
        match r {
            Ok(_) => {
                self.m.system.cal_file = format!("calibrazione/{}", name.to_string_lossy());
                self.dirty = true;
            }
            Err(e) => self.status = format!("{}: {e}", src.display()),
        }
    }

    pub(super) fn clear_cal_file(&mut self) {
        let _ = std::fs::remove_dir_all(self.dir.join("calibrazione"));
        self.m.system.cal_file.clear();
    }

    /// Apre il selettore di file a partire da `start`.
    pub(super) fn pick(&mut self, kind: PickKind, start: Option<PathBuf>) {
        if self.picking.is_some() {
            return;
        }
        let name = format!("{}.{}", self.project_name(), project::EXT);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut d = rfd::FileDialog::new().set_title(match kind {
                PickKind::Open => tr!("Apri un progetto", "Open a project"),
                PickKind::SaveAs => tr!("Salva il progetto", "Save the project"),
                PickKind::Import => tr!(
                    "Importa una cartella di misure (p1, p2, … di act-engine measure)",
                    "Import a folder of measurements (p1, p2, … from act-engine measure)"
                ),
                PickKind::CalFile => tr!("File di calibrazione del microfono", "Microphone calibration file"),
                PickKind::Export => tr!("Cartella dove esportare i file", "Folder to export the files to"),
                PickKind::EePreset => tr!(
                    "Preset di EasyEffects (equalizzatore)",
                    "EasyEffects preset (equalizer)"
                ),
            });
            if let Some(s) = start.filter(|s| s.is_dir()) {
                d = d.set_directory(s);
            }
            let actk =
                |d: rfd::FileDialog| d.add_filter(tr!("Progetto ACT (.actk)", "ACT project (.actk)"), &[project::EXT]);
            let r = match kind {
                PickKind::Open => actk(d).pick_file(),
                PickKind::SaveAs => actk(d).set_file_name(name).save_file(),
                PickKind::CalFile => d
                    .add_filter(
                        tr!("Calibrazione (txt, cal, frd, csv)", "Calibration (txt, cal, frd, csv)"),
                        &["txt", "cal", "frd", "csv", "TXT", "CAL", "FRD"],
                    )
                    .add_filter(tr!("Tutti i file", "All files"), &["*"])
                    .pick_file(),
                PickKind::Import | PickKind::Export => d.pick_folder(),
                PickKind::EePreset => d
                    .add_filter(
                        tr!("Preset di EasyEffects (.json)", "EasyEffects preset (.json)"),
                        &["json"],
                    )
                    .pick_file(),
            };
            let _ = tx.send(r);
        });
        self.picking = Some((kind, rx));
    }

    /// Risultato del selettore di file (None: annullato).
    pub(super) fn picked(&mut self, kind: PickKind, p: Option<PathBuf>) {
        let Some(p) = p else {
            if kind == PickKind::SaveAs {
                self.after_save = None;
            }
            return;
        };
        match kind {
            PickKind::Open => self.open_file(&p),
            PickKind::SaveAs => {
                self.set_file(&p);
                if self.save() {
                    if let Some(a) = self.after_save.take() {
                        self.run_pending(a);
                    }
                }
            }
            PickKind::Import => {
                self.new_project();
                self.import_folder(&p);
            }
            PickKind::CalFile => {
                self.settings.cal_dir = p.parent().map(Path::to_path_buf);
                self.set_cal_file(&p);
                self.save_settings();
            }
            PickKind::EePreset => self.import_ee(&p),
            PickKind::Export => {
                if let Some(o) = &self.outcome {
                    let t = self.m.cur().opts.target.clone();
                    self.status = match act_session::write_export(o, &p, &t) {
                        Ok(n) => t!("{n} file in {}", "{n} files in {}", p.display()),
                        Err(e) => e,
                    };
                }
                self.settings.export_dir = Some(p);
                self.save_settings();
            }
        }
    }

    /// Chi è il progetto per il file .info: il file `.actk`, o la copia di lavoro se non è salvato.
    pub(super) fn project_key(&self) -> String {
        self.file.as_ref().unwrap_or(&self.dir).display().to_string()
    }

    /// Nuovo nome del file del progetto («Salva come»): se il servizio suona un profilo di questo
    /// progetto, il file .info passa al nome nuovo.
    pub(super) fn set_file(&mut self, f: &Path) {
        let old = self.project_key();
        let f = project::with_ext(f);
        self.file = Some(std::path::absolute(&f).unwrap_or(f));
        let out = self.real_out();
        if let Some(mut i) = self.out_info.clone() {
            if i["progetto"].as_str() == Some(old.as_str()) {
                i["progetto"] = self.project_key().into();
                let t = serde_json::to_string_pretty(&i).unwrap_or_default();
                if files::write_atomic(&paths::active_info(&out), &t).is_ok() {
                    self.out_info = Some(i);
                }
            }
        }
    }

    /// Barra in alto: progetto, schede, cosa sta suonando.
    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!self.busy(), |ui| {
                self.project_menu(ui);
                let where_to = match &self.file {
                    Some(f) => t!("in {}", "to {}", f.display()),
                    None => tr!("chiede dove", "asks where").into(),
                };
                let (b, help) = if self.dirty {
                    (
                        stile::principale(tr!("Salva", "Save"), ui),
                        t!("Salva le modifiche\n{where_to}", "Save the changes\n{where_to}"),
                    )
                } else {
                    (
                        egui::Button::new(tr!("Salva", "Save")),
                        t!("Salva il progetto\n{where_to}", "Save the project\n{where_to}"),
                    )
                };
                if ui.add(b).aiuto(&help).clicked() {
                    self.save();
                }
            });
            if self.picking.is_some() {
                ui.spinner();
                ui.label(stile::tenue(tr!("selettore di file aperto…", "file picker open…")));
            }
            ui.separator();
            for (tab, name, help) in [
                (
                    Tab::Misura,
                    tr!("Misura", "Measure"),
                    tr!("Impianto, microfono e misure", "System, microphone and measurements"),
                ),
                (
                    Tab::Correzione,
                    tr!("Correzione", "Correction"),
                    tr!("Calcolo, varianti e ascolto", "Calculation, variants and playback"),
                ),
                (
                    Tab::Dsp,
                    tr!("DSP esterno", "External DSP"),
                    tr!(
                        "Il DSP del sub collegato via USB (the t.racks DSP 4x4 Mini / Mini Pro). Con la scheda \
                         aperta il DSP è occupato da ACT.",
                        "The subwoofer DSP connected via USB (the t.racks DSP 4x4 Mini / Mini Pro). While this tab \
                         is open the DSP is in use by ACT."
                    ),
                ),
            ] {
                if stile::scheda(ui, self.tab == tab, name).aiuto(help).clicked() {
                    self.tab = tab;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.lang_menu(ui);
                self.live_status(ui)
            });
        });
        self.orphan_bar(ui);
        ui.add_space(1.0);
    }

    /// Menu del progetto: il suo nome, e tutto quello che riguarda i file.
    fn project_menu(&mut self, ui: &mut egui::Ui) {
        let name = match &self.file {
            Some(_) => self.project_name(),
            None => tr!("progetto senza nome", "untitled project").into(),
        };
        // i nomi lunghi non devono spingere via le schede
        let w = if narrow(ui) { 120.0 } else { 200.0 };
        let short = stile::accorcia(ui, &name, egui::TextStyle::Button, w);
        let help = t!(
            "Progetto «{name}»{}\n{}",
            "Project «{name}»{}\n{}",
            if self.dirty {
                tr!(", modifiche non salvate", ", unsaved changes")
            } else {
                ""
            },
            self.file
                .as_ref()
                .map_or(tr!("non ancora salvato", "not saved yet").to_string(), |f| f
                    .display()
                    .to_string())
        );
        let r = ui.menu_button(RichText::new(format!("{short}  ⏷")).strong(), |ui| {
            ui.set_min_width(180.0);
            if ui
                .button(tr!("Nuovo", "New"))
                .aiuto(tr!(
                    "Progetto nuovo: un file per impianto",
                    "New project: one file per system"
                ))
                .clicked()
            {
                self.request(Pending::New);
            }
            if ui.button(tr!("Apri…", "Open…")).clicked() {
                self.request(Pending::Open);
            }
            let recent = self.settings.recent.clone();
            ui.menu_button(tr!("Recenti", "Recent"), |ui| {
                if recent.is_empty() {
                    ui.label(tr!("nessuno", "none"));
                }
                for f in recent {
                    let name = f.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string());
                    let r = ui.add_enabled(f.is_file(), egui::Button::new(name)).aiuto_o(
                        &f.display().to_string(),
                        &t!("Non c'è più\n{}", "No longer there\n{}", f.display()),
                    );
                    if r.clicked() {
                        ui.close();
                        self.request(Pending::OpenFile(f));
                    }
                }
            });
            ui.separator();
            if ui.button(tr!("Salva come…", "Save as…")).clicked() {
                self.pick(PickKind::SaveAs, self.settings.project_dir.clone());
            }
            ui.separator();
            if ui
                .button(tr!("Importa misure…", "Import measurements…"))
                .aiuto(tr!(
                    "Progetto nuovo da una cartella di punti misurati con act-engine (p1, p2, …)",
                    "New project from a folder of points measured with act-engine (p1, p2, …)"
                ))
                .clicked()
            {
                self.request(Pending::Import);
            }
        });
        if !egui::Popup::is_any_open(ui.ctx()) {
            r.response.aiuto(&help);
        }
    }

    /// In fondo alla barra: lingua della finestra e dei processi che avvia.
    fn lang_menu(&mut self, ui: &mut egui::Ui) {
        let now = lingua::get();
        let shown = match (now, narrow(ui)) {
            (Lingua::It, true) => "IT",
            (Lingua::En, true) => "EN",
            (Lingua::It, false) => "Italiano",
            (Lingua::En, false) => "English",
        };
        let auto = tr!("Automatica (sistema)", "Automatic (system)");
        let mut pick = self.settings.lang;
        let r = egui::ComboBox::from_id_salt("lingua")
            .selected_text(RichText::new(shown).small())
            .width(if narrow(ui) { 46.0 } else { 78.0 })
            .show_ui(ui, |ui| {
                ui.set_min_width(150.0);
                for (l, name) in [
                    (LangChoice::Auto, auto),
                    (LangChoice::Fixed(Lingua::It), "Italiano"),
                    (LangChoice::Fixed(Lingua::En), "English"),
                ] {
                    ui.selectable_value(&mut pick, l, name);
                }
            });
        if r.inner.is_none() {
            let help = tr!(
                "Lingua\nCambia subito. In automatico è l'italiano se il sistema è in italiano, altrimenti l'inglese.",
                "Language\nChanges at once. Automatic means Italian if the system is in Italian, English otherwise."
            );
            r.response.aiuto(help);
        }
        if pick != self.settings.lang {
            self.set_lang(pick);
        }
    }

    pub(super) fn set_lang(&mut self, l: LangChoice) {
        self.settings.lang = l;
        l.apply();
        self.status.clear();
        self.save_settings();
        // gli avvisi del calcolo sono testi già scritti: si rifà il calcolo per averli nella lingua
        // nuova (mai sopra un calcolo in corso)
        let notes = self.outcome.iter().chain(self.cache.values().map(|c| &c.1));
        if self.calc_rx.is_none() && notes.into_iter().any(|o| !o.notes.is_empty()) {
            self.cache.clear();
            self.start_background();
            self.show_variant();
        }
    }

    /// A destra nella barra: cosa sta suonando e dove.
    fn live_status(&mut self, ui: &mut egui::Ui) {
        let (led, text, help) = if self.service.is_some() && self.engine.is_none() {
            let outs = self.service.clone().unwrap_or_default();
            let text = if outs.is_empty() {
                tr!("servizio acceso, nessuna uscita", "service on, no outputs").to_string()
            } else {
                t!("servizio su {}", "service on {}", outs.join(", "))
            };
            (
                if outs.is_empty() { Led::Pronto } else { Led::Acceso },
                text,
                tr!(
                    "Servizio di ACT acceso\nCorregge queste uscite anche a finestra chiusa.",
                    "ACT service running\nIt corrects these outputs even with the window closed."
                ),
            )
        } else if self.engine.is_some() {
            let side = if self.bypass {
                tr!("bypass, senza correzione", "bypass, no correction").into()
            } else {
                self.variant_label(&self.m.playing)
            };
            (
                if self.bypass { Led::Pronto } else { Led::Acceso },
                format!("{} · {side}", self.engine_target),
                tr!(
                    "Correzione accesa dalla finestra\nSi ferma chiudendo ACT.",
                    "Correction started from this window\nIt stops when you close ACT."
                ),
            )
        } else {
            return;
        };
        let help = format!("{help}\n{text}");
        // posto per la spia; se per il testo ne resta poco c'è solo lei
        let w = ui.available_width() - 24.0;
        if w < 70.0 {
            stile::led(ui, led).aiuto(&help);
            return;
        }
        let short = stile::accorcia(ui, &text, egui::TextStyle::Small, w);
        ui.label(RichText::new(short).small()).aiuto(&help);
        stile::led(ui, led);
    }

    /// Progetto rimasto da una chiusura improvvisa.
    fn orphan_bar(&mut self, ui: &mut egui::Ui) {
        let Some((d, f)) = self.orphans.first().cloned() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(
                stile::avviso(ui),
                t!(
                    "⚠ ACT si è chiuso senza salvare {}: vuoi recuperarlo?",
                    "⚠ ACT closed without saving {}: do you want to recover it?",
                    f.as_ref().and_then(|f| f.file_name()).map_or(
                        tr!("un progetto", "a project").to_string(),
                        |n| format!("«{}»", n.to_string_lossy())
                    )
                ),
            );
            if ui
                .button(tr!("Recupera", "Recover"))
                .aiuto(tr!(
                    "Apre la copia non salvata; poi va salvata",
                    "Opens the unsaved copy; then save it"
                ))
                .clicked()
            {
                self.request(Pending::Recover(d.clone(), f.clone()));
            }
            if ui
                .button(tr!("Elimina", "Delete"))
                .aiuto(tr!(
                    "Butta la copia: le modifiche non salvate si perdono",
                    "Discards the copy: the unsaved changes are lost"
                ))
                .clicked()
            {
                project::remove_work_dir(&d);
                self.orphans.remove(0);
            }
        });
    }

    /// Domanda "salvare le modifiche?" prima di un'azione che chiude il progetto.
    pub(super) fn save_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = self.pending.clone() else { return };
        let mut choice = None;
        egui::Modal::new(egui::Id::new("salvare")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tr!("Modifiche non salvate", "Unsaved changes"));
            ui.label(t!(
                "Il progetto «{}» ha modifiche non salvate. Salvarle?",
                "The project «{}» has unsaved changes. Save them?",
                self.project_name()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(stile::principale(tr!("Salva", "Save"), ui)).clicked() {
                    choice = Some(1);
                }
                if ui.button(tr!("Non salvare", "Don't save")).clicked() {
                    choice = Some(2);
                }
                if ui.button(tr!("Annulla", "Cancel")).clicked() {
                    choice = Some(0);
                }
            });
        });
        match choice {
            Some(1) => {
                self.pending = None;
                if self.file.is_some() {
                    if self.save() {
                        self.run_pending(p);
                    }
                } else {
                    self.after_save = Some(p);
                    self.save();
                }
            }
            Some(2) => {
                self.pending = None;
                self.run_pending(p);
            }
            Some(_) => self.pending = None,
            None => {}
        }
    }
}

/// Finestra stretta: la barra in alto usa le forme brevi.
fn narrow(ui: &egui::Ui) -> bool {
    ui.ctx().screen_rect().width() < 1100.0
}
