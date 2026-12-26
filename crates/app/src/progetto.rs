//! Progetti `.actk`, impostazioni, barra in alto e domande all'utente.

use super::*;

impl App {
    /// Nome del progetto per titoli e profili.
    pub(super) fn project_name(&self) -> String {
        self.file
            .as_ref()
            .and_then(|f| f.file_stem())
            .map_or("senza nome".into(), |n| n.to_string_lossy().to_string())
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
        self.stale = None;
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
        self.status = "progetto nuovo: misura i punti, poi «Salva»".into();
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
                self.status = format!("aperto {}", f.display());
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
                self.status = format!(
                    "importati {} punti da {}: «Salva» per farne un progetto",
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
                self.status = format!("salvato {}", f.display());
                true
            }
            Err(e) => {
                self.status = format!("non salvato: {e}");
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
                            self.status = "progetto recuperato: salvalo".into();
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
            self.status = format!("impostazioni non salvate: {e}");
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
                PickKind::Open => "Apri un progetto",
                PickKind::SaveAs => "Salva il progetto",
                PickKind::Import => "Importa una cartella di misure (p1, p2, … di act-engine measure)",
                PickKind::CalFile => "File di calibrazione del microfono",
                PickKind::Export => "Cartella dove esportare i file",
                PickKind::EePreset => "Preset di EasyEffects (equalizzatore)",
            });
            if let Some(s) = start.filter(|s| s.is_dir()) {
                d = d.set_directory(s);
            }
            let actk = |d: rfd::FileDialog| d.add_filter("Progetto ACT (.actk)", &[project::EXT]);
            let r = match kind {
                PickKind::Open => actk(d).pick_file(),
                PickKind::SaveAs => actk(d).set_file_name(name).save_file(),
                PickKind::CalFile => d
                    .add_filter(
                        "Calibrazione (txt, cal, frd, csv)",
                        &["txt", "cal", "frd", "csv", "TXT", "CAL", "FRD"],
                    )
                    .add_filter("Tutti i file", &["*"])
                    .pick_file(),
                PickKind::Import | PickKind::Export => d.pick_folder(),
                PickKind::EePreset => d.add_filter("Preset di EasyEffects (.json)", &["json"]).pick_file(),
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
                        Ok(n) => format!("{n} file in {}", p.display()),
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

    pub(super) fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading("ACT");
            ui.separator();
            ui.add_enabled_ui(!self.busy(), |ui| {
                if ui
                    .button("Nuovo")
                    .on_hover_text("progetto nuovo: un impianto")
                    .clicked()
                {
                    self.request(Pending::New);
                }
                if ui.button("Apri…").clicked() {
                    self.request(Pending::Open);
                }
                let recent = self.settings.recent.clone();
                ui.menu_button("Recenti", |ui| {
                    if recent.is_empty() {
                        ui.label("nessuno");
                    }
                    for f in recent {
                        let name = f.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string());
                        let r = ui
                            .add_enabled(f.is_file(), egui::Button::new(name))
                            .on_hover_text(f.display().to_string());
                        if r.clicked() {
                            ui.close();
                            self.request(Pending::OpenFile(f));
                        }
                    }
                });
                if ui.button("Salva").clicked() {
                    self.save();
                }
                if ui.button("Salva come…").clicked() {
                    self.pick(PickKind::SaveAs, self.settings.project_dir.clone());
                }
                ui.separator();
                if ui
                    .button("Importa misure…")
                    .on_hover_text("progetto nuovo da una cartella di punti misurati con act-engine (p1, p2, …)")
                    .clicked()
                {
                    self.request(Pending::Import);
                }
            });
            ui.separator();
            let name = match &self.file {
                Some(f) => f.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string()),
                None => "progetto senza nome".into(),
            };
            ui.label(RichText::new(name).strong().size(15.0)).on_hover_text(
                self.file
                    .as_ref()
                    .map_or("non ancora salvato".to_string(), |f| f.display().to_string()),
            );
            if self.dirty {
                // pallino disegnato: il carattere ● manca nel font di egui
                let c = WARN;
                let (r, p) = ui.allocate_painter(egui::vec2(10.0, 10.0), egui::Sense::hover());
                p.circle_filled(r.rect.center(), 4.0, c);
                ui.colored_label(c, "modifiche non salvate");
            }
            if self.picking.is_some() {
                ui.spinner();
                ui.label("selettore di file aperto…");
            }
        });
        if let Some((d, f)) = self.orphans.first().cloned() {
            ui.horizontal(|ui| {
                ui.colored_label(
                    WARN,
                    format!(
                        "ACT si è chiuso senza salvare {}: vuoi recuperarlo?",
                        f.as_ref()
                            .and_then(|f| f.file_name())
                            .map_or("un progetto".to_string(), |n| format!("«{}»", n.to_string_lossy()))
                    ),
                );
                if ui.button("Recupera").clicked() {
                    self.request(Pending::Recover(d.clone(), f.clone()));
                }
                if ui.button("Elimina").clicked() {
                    project::remove_work_dir(&d);
                    self.orphans.remove(0);
                }
            });
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.tab, Tab::Misura, RichText::new("1 · Misura").size(16.0));
            ui.selectable_value(
                &mut self.tab,
                Tab::Correzione,
                RichText::new("2 · Correzione").size(16.0),
            );
            ui.selectable_value(&mut self.tab, Tab::Dsp, RichText::new("DSP esterno").size(16.0))
                .on_hover_text("il DSP del sub collegato via USB (the t.racks DSP 4x4 Mini / Mini Pro)");
            if self.service.is_some() && self.engine.is_none() {
                ui.separator();
                let outs = self.service.clone().unwrap_or_default();
                ui.colored_label(
                    Color32::from_rgb(0, 0xb8, 0x94),
                    if outs.is_empty() {
                        "servizio ACT acceso, nessuna uscita".to_string()
                    } else {
                        format!("servizio ACT acceso su {}", outs.join(", "))
                    },
                );
            } else if self.engine.is_some() {
                ui.separator();
                let side = if self.bypass {
                    "bypass (senza correzione)".into()
                } else {
                    self.variant_label(&self.m.playing)
                };
                ui.colored_label(
                    Color32::from_rgb(0, 0xb8, 0x94),
                    format!("engine attivo su {}: {side}", self.engine_target),
                );
            }
        });
    }

    /// Domanda "salvare le modifiche?" prima di un'azione che chiude il progetto.
    pub(super) fn save_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = self.pending.clone() else { return };
        let mut choice = None;
        egui::Modal::new(egui::Id::new("salvare")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Modifiche non salvate");
            ui.label(format!(
                "Il progetto «{}» ha modifiche non salvate. Salvarle?",
                self.project_name()
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Salva").strong()).clicked() {
                    choice = Some(1);
                }
                if ui.button("Non salvare").clicked() {
                    choice = Some(2);
                }
                if ui.button("Annulla").clicked() {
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
