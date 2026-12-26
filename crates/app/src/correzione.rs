//! Scheda Correzione: varianti, calcolo, grafici, verifica.

use super::*;

/// Metodi di calcolo dell'EQ (id nelle scelte della variante, nome nella tendina, spiegazione).
const EQ_METHODS: [(&str, &str, &str); 3] = [
    (
        "act",
        "ACT",
        "autoEQ di ACT: pesi dalla dispersione fra i punti e dal rumore, aumento totale limitato, ottimizzazione congiunta delle campane",
    ),
    ("roomcurve", "come RoomCurve", "l'autoPEQ di RoomCurve, per i confronti"),
    (
        "drizza",
        "Drizza",
        "gemello di Drizza (github.com/reaperiani/drizza, di reaperiani): 16 campane fisse da 25 Hz a 18 kHz, correzione dolce verso la media delle bande, quantità regolabile",
    ),
];

const DRIZZA_AMOUNT_HELP: &str = "come «Amount» di Drizza: 100 % applica circa il 30 % della correzione calcolata, \
150 % la correzione intera (curva non lineare, quella del plugin)";

/// Spiegazione della curva sul suono diretto.
const DIRECT_HELP: &str = "«Piatta» rende piatta la risposta in stanza al posto d'ascolto. «Piatta sul suono diretto»: \
sotto 200 Hz uguale, sopra 500 Hz rende piatto il suono diretto della cassa (con le primissime riflessioni, finestra di \
8 cicli) e lascia alla stanza il suo andamento naturale. Nel grafico compaiono anche il suono diretto stimato, prima e \
dopo la correzione.";

impl App {
    /// Calcola in sottofondo, una dopo l'altra, le varianti calcolate del progetto (tranne quella
    /// scelta, che si calcola subito), così sceglierle dopo è immediato.
    pub(super) fn start_background(&mut self) {
        self.bg_gen += 1;
        let round = self.bg_gen;
        let mic = !self.m.system.cal_file.is_empty();
        let jobs: Vec<(String, VarOpts)> = self
            .m
            .variants
            .iter()
            .filter(|v| v.imported.is_none() && v.id != self.m.current && self.has_profile(&v.id))
            .filter_map(|v| v.calc.clone().map(|c| (v.id.clone(), c)))
            .collect();
        if jobs.is_empty() {
            self.bg_rx = None;
            return;
        }
        let dir = self.dir.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let (mut pts, mut noise) = (None, None);
            for (id, opts) in jobs {
                let slot = if opts.source == "rumore" { &mut noise } else { &mut pts };
                if slot.is_none() {
                    let d = if opts.source == "rumore" {
                        dir.join(NOISE_DIR)
                    } else {
                        dir.clone()
                    };
                    *slot = Some(act_session::load_points(&d));
                }
                let r = match slot.as_ref().unwrap() {
                    Ok(p) => act_session::calibrate(p, &opts.options(mic)),
                    Err(e) => Err(e.clone()),
                };
                if tx.send((round, id, opts, r)).is_err() {
                    return;
                }
            }
        });
        self.bg_rx = Some(rx);
    }

    pub(super) fn reload_verif(&mut self) {
        let v = self.var_dir(&self.m.current).join("verifica").join("punto.json");
        self.verif = files::load_point_file(&v).ok();
    }

    /// Mostra la variante scelta: grafici ricalcolati (se ha un profilo) e verifica.
    pub(super) fn show_variant(&mut self) {
        self.outcome = None;
        self.outcome_for.clear();
        self.stale = None;
        self.calc_err.clear();
        self.reload_verif();
        let id = self.m.current.clone();
        if self.m.cur().imported.is_some() {
            return;
        }
        if let Some(opts) = self.m.cur().calc.clone() {
            if let Some((o, out, stale)) = self.cache.get(&id) {
                if *o == opts {
                    self.outcome = Some(out.clone());
                    self.outcome_for = id;
                    self.stale = stale.clone();
                    return;
                }
            }
            if self.has_profile(&id) {
                self.start_calc_with(id, opts, false);
            }
        }
    }

    pub(super) fn select_variant(&mut self, id: &str) {
        if self.m.current != id && self.m.variant(id).is_some() {
            self.m.current = id.to_string();
            self.rename = None;
            self.show_variant();
        }
    }

    /// Nuova variante con le scelte di quella attuale.
    pub(super) fn add_variant(&mut self) {
        let cur = self.m.cur().clone();
        let id = self.m.new_id();
        let name = self.m.free_name(&cur.name);
        self.m.variants.push(Variant {
            id: id.clone(),
            name,
            opts: cur.opts,
            calc: None,
            verify: None,
            imported: None,
        });
        self.select_variant(&id);
        self.rename = Some(self.m.cur().name.clone());
    }

    /// «Calcola»: con le scelte della variante scelta. Se una variante calcolata ha già le stesse scelte si
    /// ricalcola quella; se quella scelta non è ancora calcolata (progetto nuovo) diventa lei la
    /// variante; altrimenti se ne crea una nuova, chiamata con le scelte, e quella scelta torna alle sue.
    pub(super) fn calc_new(&mut self) {
        let opts = self.m.cur().opts.clone();
        let cur = self.m.current.clone();
        if let Some(c) = self.m.cur().calc.clone() {
            // la variante scelta resta com'era calcolata
            self.m.cur_mut().opts = c;
        }
        let same = self
            .m
            .variants
            .iter()
            .find(|v| v.imported.is_none() && v.calc.as_ref() == Some(&opts))
            .map(|v| v.id.clone());
        let id = if let Some(id) = same {
            id
        } else if self.m.cur().calc.is_none() && self.m.cur().imported.is_none() {
            let name = auto_name(&opts);
            let name = if self.m.cur().name == name {
                name
            } else {
                self.m.free_name(&name)
            };
            let v = self.m.cur_mut();
            v.name = name;
            v.opts = opts;
            cur
        } else {
            let id = self.m.new_id();
            let name = self.m.free_name(&auto_name(&opts));
            self.m.variants.push(Variant {
                id: id.clone(),
                name,
                opts,
                calc: None,
                verify: None,
                imported: None,
            });
            id
        };
        self.select_variant(&id);
        self.start_calc();
    }

    /// Nuova variante dall'equalizzatore di un preset di EasyEffects.
    pub(super) fn import_ee(&mut self, f: &Path) {
        let r = files::read_text(f).and_then(|t| {
            let stem = f
                .file_stem()
                .map_or("preset".into(), |s| s.to_string_lossy().to_string());
            let (p, w) = act_session::listen::ee_profile(&t, &stem, &self.m.system.channels, 48000.0)
                .map_err(|e| format!("{}: {e}", f.display()))?;
            let id = self.m.new_id();
            let vd = self.var_dir(&id);
            std::fs::create_dir_all(&vd).map_err(|e| format!("{}: {e}", vd.display()))?;
            files::write_atomic(&vd.join("profilo.json"), p.to_json())?;
            let name = self.m.free_name(&p.name);
            self.m.variants.push(Variant {
                id: id.clone(),
                name,
                opts: self.m.cur().opts.clone(),
                calc: None,
                verify: None,
                imported: Some(Imported {
                    from: "EasyEffects".into(),
                    file: f.display().to_string(),
                    warnings: w,
                }),
            });
            Ok(id)
        });
        match r {
            Ok(id) => {
                self.select_variant(&id);
                self.status = format!("importata la variante «{}»", self.m.cur().name);
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn delete_variant(&mut self, id: &str) {
        let Some(old) = self.m.variant(id).cloned() else { return };
        let _ = std::fs::remove_dir_all(self.var_dir(id));
        self.cache.remove(id);
        self.m.variants.retain(|v| v.id != id);
        if self.m.variants.is_empty() {
            // resta una variante da calcolare con le stesse scelte (non compare nell'elenco)
            let opts = old.calc.clone().unwrap_or(old.opts.clone());
            self.m.variants.push(Variant {
                id: self.m.new_id(),
                name: auto_name(&opts),
                opts,
                calc: None,
                verify: None,
                imported: None,
            });
        }
        let first = self.m.variants[0].id.clone();
        if self.m.playing == id {
            self.m.playing = first.clone();
        }
        if self.m.current == id {
            self.m.current = String::new();
            self.outcome = None;
            self.select_variant(&first);
        }
        self.reapply();
        self.status = format!("variante «{}» eliminata", old.name);
    }

    /// Correzione calcolata: profilo salvato nella variante (`store`) e grafici.
    pub(super) fn calc_done(&mut self, o: Outcome, id: String, opts: VarOpts, store: bool) {
        let Some(v) = self.m.variant(&id).cloned() else { return };
        let name = format!("{} – {}", self.project_name(), v.name);
        let note = format!(
            "da {} punti, {}",
            o.n_points,
            opts.options(o.settings.mic_calibrated).describe()
        );
        let p = profile(&o, &name, &note);
        let vd = self.var_dir(&id);
        let mut stale = None;
        if store {
            let r = std::fs::create_dir_all(&vd)
                .map_err(|e| format!("{}: {e}", vd.display()))
                .and_then(|()| files::write_atomic(&vd.join("profilo.json"), p.to_json()));
            if let Err(e) = r {
                self.calc_err = e;
                return;
            }
            if let Some(x) = self.m.variants.iter_mut().find(|x| x.id == id) {
                x.calc = Some(opts.clone());
                x.verify = None;
            }
            // con l'engine acceso si riallinea subito: la variante attiva può essere questa, e i
            // volumi di tutte le varianti si allineano fra loro
            self.reapply();
        } else {
            // all'apertura: il profilo salvato è quello che dà il calcolo di oggi?
            let saved = self.load_profile(&id);
            let now = act_dsp::Profile::from_json(&p.to_json()).ok();
            stale = match (saved, now) {
                (Some(a), Some(b)) if a.config != b.config => Some(
                    "il profilo salvato è stato calcolato con una versione precedente di ACT: i grafici mostrano il \
                     calcolo di oggi. «Calcola» per aggiornare il profilo."
                        .into(),
                ),
                _ => None,
            };
        }
        self.cache.insert(id.clone(), (opts, o.clone(), stale.clone()));
        if id == self.m.current {
            self.outcome = Some(o);
            self.outcome_for = id;
            self.stale = stale;
            self.calc_err.clear();
        }
    }

    /// Media misurata per uscita (punti con lo sweep, altrimenti il rumore): serve ad allineare i volumi.
    pub(super) fn measured_means(&self) -> Vec<(String, Vec<f64>)> {
        if !self.points.is_empty() {
            act_session::listen::mean_by_output(&self.points)
        } else if let Some(n) = &self.noise {
            act_session::listen::mean_by_output(&[(1, n.clone())])
        } else {
            Vec::new()
        }
    }

    pub(super) fn start_calc(&mut self) {
        let (id, opts) = (self.m.current.clone(), self.m.cur().opts.clone());
        self.start_calc_with(id, opts, true);
    }

    pub(super) fn start_calc_with(&mut self, id: String, opts: VarOpts, store: bool) {
        let d = if opts.source == "rumore" {
            self.dir.join(NOISE_DIR)
        } else {
            self.dir.clone()
        };
        let o = opts.options(!self.m.system.cal_file.is_empty());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = act_session::load_points(&d).and_then(|p| act_session::calibrate(&p, &o));
            let _ = tx.send(CalcMsg::Calc {
                r: Box::new(r),
                id,
                opts,
                store,
            });
        });
        self.calc_rx = Some(rx);
        self.verifying = false;
        self.calc_err.clear();
    }

    pub(super) fn start_verify(&mut self) {
        let Some(o) = self.outcome.clone() else { return };
        let id = self.outcome_for.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(CalcMsg::Verify(id, act_session::verify(&o)));
        });
        self.calc_rx = Some(rx);
        self.verifying = true;
    }

    /// Nome di una variante.
    pub(super) fn variant_label(&self, id: &str) -> String {
        self.m.variant(id).map_or(id.to_string(), |v| v.name.clone())
    }

    /// Elenco delle varianti (scheda Correzione): clic per vederla, doppio clic per metterla in
    /// ascolto, tasto destro per rinominarla, cestino per eliminarla (con conferma).
    pub(super) fn variants_list(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        self.listen_box(ui);
        ui.separator();
        ui.label(RichText::new("Varianti").strong()).on_hover_text(
            "ogni variante è una correzione con le sue scelte. Clic: la mostra; doppio clic: la mette in ascolto \
             (led verde); tasto destro: rinomina",
        );
        let mut pick: Option<String> = None;
        let mut play: Option<String> = None;
        let mut del: Option<String> = None;
        let mut renamed: Option<String> = None;
        let shown: Vec<Variant> = self
            .m
            .variants
            .iter()
            .filter(|v| v.calc.is_some() || v.imported.is_some())
            .cloned()
            .collect();
        if shown.is_empty() {
            ui.label(RichText::new("nessuna: scegli in alto e premi «Calcola»").weak());
        }
        egui::ScrollArea::vertical()
            .id_salt("varianti")
            .max_height(560.0)
            .show(ui, |ui| {
                for v in &shown {
                    let sel = v.id == self.m.current;
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            if ui
                                .small_button("🗑")
                                .on_hover_text("elimina questa variante (chiede conferma)")
                                .clicked()
                            {
                                del = Some(v.id.clone());
                            }
                        });
                        // led: verde = suona ora; spento = attiva ma engine spento o bypass
                        let active = v.id == self.m.playing;
                        let on = active && self.listening() && !self.bypass;
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                        if on {
                            ui.painter()
                                .circle_filled(rect.center(), 5.0, Color32::from_rgb(0x2e, 0xd0, 0x4a));
                        } else if active {
                            ui.painter().circle_stroke(
                                rect.center(),
                                4.5,
                                egui::Stroke::new(1.0_f32, Color32::from_gray(140)),
                            );
                        }
                        match (&mut self.rename, sel) {
                            (Some(n), true) => {
                                let r = ui.add(egui::TextEdit::singleline(n).desired_width(210.0));
                                r.request_focus();
                                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    renamed = Some(n.trim().to_string());
                                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                    renamed = Some(String::new());
                                }
                            }
                            _ => {
                                let mut t = RichText::new(&v.name);
                                if v.imported.is_some() {
                                    t = t.italics();
                                }
                                let r = ui.add_enabled(!busy, egui::Button::selectable(sel, t).wrap());
                                let r = r.on_hover_text(if v.imported.is_some() {
                                    "importata. Clic: mostra; doppio clic: in ascolto; tasto destro: rinomina"
                                } else {
                                    "clic: mostra; doppio clic: in ascolto; tasto destro: rinomina"
                                });
                                if r.double_clicked() {
                                    pick = Some(v.id.clone());
                                    play = Some(v.id.clone());
                                } else if r.clicked() {
                                    pick = Some(v.id.clone());
                                }
                                r.context_menu(|ui| {
                                    if ui.button("Rinomina").clicked() {
                                        pick = Some(v.id.clone());
                                        self.rename = Some(v.name.clone());
                                        ui.close();
                                    }
                                    if ui.button("Metti in ascolto").clicked() {
                                        pick = Some(v.id.clone());
                                        play = Some(v.id.clone());
                                        ui.close();
                                    }
                                });
                            }
                        }
                    });
                    // riassunto sotto il nome: verifica, oppure da dove viene
                    let info = if let Some(imp) = &v.imported {
                        format!("importata da {}", imp.from)
                    } else if let Some(r) = &v.verify {
                        let l: Vec<String> = r.iter().map(|x| format!("{} {:.2}", pos_of(x.ch), x.after)).collect();
                        format!("verifica: {} dB", l.join(", "))
                    } else {
                        String::new()
                    };
                    if !info.is_empty() {
                        ui.indent(&v.id, |ui| ui.label(RichText::new(info).small().weak()));
                    }
                }
            });
        if let Some(n) = renamed {
            if !n.is_empty() {
                self.m.cur_mut().name = n;
            }
            self.rename = None;
        }
        if let Some(id) = pick {
            let keep = self.rename.take();
            self.select_variant(&id);
            self.rename = keep;
        }
        if let Some(id) = play {
            self.activate(&id);
        }
        if del.is_some() {
            self.confirm_delete = del;
        }
        ui.add_space(6.0);
        if ui
            .add_enabled(!busy, egui::Button::new("Importa da EasyEffects…"))
            .on_hover_text("nuova variante con l'equalizzatore di un preset di EasyEffects, da ascoltare a confronto con le correzioni di ACT")
            .clicked()
        {
            self.pick(PickKind::EePreset, paths::easyeffects_presets());
        }
    }

    /// Conferma prima di eliminare una variante.
    pub(super) fn delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(id) = self.confirm_delete.clone() else { return };
        let Some(v) = self.m.variant(&id).cloned() else {
            self.confirm_delete = None;
            return;
        };
        let mut choice = None;
        egui::Modal::new(egui::Id::new("elimina_variante")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading("Eliminare la variante?");
            ui.label(format!(
                "«{}»: profilo e verifica si perdono (nel file si perdono quando salvi il progetto).",
                v.name
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Elimina").strong()).clicked() {
                    choice = Some(true);
                }
                if ui.button("Annulla").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    choice = Some(false);
                }
            });
        });
        match choice {
            Some(true) => {
                self.confirm_delete = None;
                self.delete_variant(&id);
            }
            Some(false) => self.confirm_delete = None,
            None => {}
        }
    }

    pub(super) fn tab_correzione(&mut self, ui: &mut egui::Ui) {
        let (has_pts, has_noise) = (self.has_source("punti"), self.has_source("rumore"));
        if !has_pts && !has_noise {
            ui.label(format!(
                "Nessuna misura: per calcolare una correzione misura prima (almeno un punto con lo sweep, meglio 5–9, \
                 oppure il rumore in movimento). Senza misure puoi importare un preset di EasyEffects, per esempio per \
                 le cuffie, e metterlo in ascolto sull'uscita del progetto: {} (si sceglie nella scheda Misura).",
                self.real_out()
            ));
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(270.0);
                    self.variants_list(ui);
                });
                ui.separator();
                ui.vertical(|ui| {
                    if self.m.cur().imported.is_some() {
                        self.imported_view(ui);
                    }
                });
            });
            return;
        }
        self.options_panel(ui, has_pts, has_noise);
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(270.0);
                self.variants_list(ui);
            });
            ui.separator();
            ui.vertical(|ui| {
                egui::ScrollArea::vertical().id_salt("vista").show(ui, |ui| {
                    let v = self.m.cur();
                    let shown = if v.imported.is_some() {
                        self.imported_view(ui);
                        true
                    } else if v.calc.as_ref() == Some(&v.opts) {
                        self.correction_view(ui);
                        true
                    } else {
                        self.preview_view(ui);
                        false
                    };
                    if !self.engine_log.is_empty() {
                        ui.label(RichText::new("Engine").strong());
                        log_view(ui, "log_engine", &self.engine_log, 110.0);
                    }
                    if shown {
                        ui.separator();
                        self.verif_section(ui);
                    }
                });
            });
        });
    }

    /// Scelte del calcolo e «Calcola», che crea la variante (nome dalle scelte).
    pub(super) fn options_panel(&mut self, ui: &mut egui::Ui, has_pts: bool, has_noise: bool) {
        let busy = self.busy();
        let o = &mut self.m.cur_mut().opts;
        // misure che ci sono
        if o.source == "rumore" && !has_noise {
            o.source = "punti".into();
        } else if o.source != "rumore" && !has_pts {
            o.source = "rumore".into();
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.label("Misure");
                ui.add_enabled_ui(has_pts, |ui| {
                    ui.selectable_value(&mut o.source, "punti".into(), "sweep nei punti")
                        .on_disabled_hover_text("nessun punto misurato con lo sweep");
                });
                ui.add_enabled_ui(has_noise, |ui| {
                    ui.selectable_value(&mut o.source, "rumore".into(), "rumore in movimento")
                        .on_hover_text(NOISE_HELP)
                        .on_disabled_hover_text("nessuna misura col rumore (scheda Misura)");
                });
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                ui.label("Curva obiettivo");
                let cur = act_session::curve_name(&o.target);
                egui::ComboBox::from_id_salt("curva")
                    .selected_text(cur)
                    .width(220.0)
                    .show_ui(ui, |ui| {
                        for p in PRESETS {
                            ui.selectable_value(&mut o.target, p.id.to_string(), p.name);
                            if let Some(d) = act_session::DIRECT_CURVES.iter().find(|d| d.2 == p.id) {
                                ui.selectable_value(&mut o.target, d.0.to_string(), d.1)
                                    .on_hover_text(DIRECT_HELP);
                            }
                        }
                    })
                    .response
                    .on_hover_text(DIRECT_HELP);
                ui.label("EQ");
                let cur = EQ_METHODS.iter().find(|m| m.0 == o.eq).map_or(o.eq.as_str(), |m| m.1);
                egui::ComboBox::from_id_salt("eq")
                    .selected_text(cur)
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for (id, name, help) in EQ_METHODS {
                            ui.selectable_value(&mut o.eq, id.to_string(), name).on_hover_text(help);
                        }
                    });
                if o.eq == "drizza" {
                    if o.link == "sopra" {
                        o.link = "separati".into();
                    }
                    ui.label("Quantità");
                    ui.add(
                        egui::DragValue::new(&mut o.amount)
                            .range(0.0..=150.0)
                            .suffix(" %")
                            .speed(1.0),
                    )
                    .on_hover_text(DRIZZA_AMOUNT_HELP);
                    ui.label("L e R");
                    ui.selectable_value(&mut o.link, "separati".into(), "un profilo per cassa")
                        .on_hover_text("«Dual Mono» di Drizza: ogni cassa corretta verso la sua media");
                    ui.selectable_value(&mut o.link, "tutti".into(), "un profilo per tutte")
                        .on_hover_text("«Stereo Linked» di Drizza: stessa correzione, dalle casse misurate insieme");
                } else {
                    ui.label("Intensità");
                    egui::ComboBox::from_id_salt("int")
                        .selected_text(intensity_name(&o.intensity))
                        .show_ui(ui, |ui| {
                            for (id, name) in INTENSITIES {
                                ui.selectable_value(&mut o.intensity, id.into(), name);
                            }
                        });
                    ui.label("Bande");
                    ui.add(egui::DragValue::new(&mut o.bands).range(1..=40).speed(0.1))
                        .on_hover_text(
                            "campane per canale, al massimo: il calcolo si ferma prima se un'altra non serve. \
                             Con L e R uguali sopra una frequenza, le campane comuni contano nel totale.",
                        );
                    ui.label("L e R");
                    ui.selectable_value(&mut o.link, "separati".into(), "separati");
                    ui.selectable_value(&mut o.link, "sopra".into(), "uguali sopra");
                    if o.link == "sopra" {
                        ui.add(
                            egui::DragValue::new(&mut o.link_above)
                                .range(100.0..=2000.0)
                                .suffix(" Hz")
                                .speed(10.0),
                        );
                    }
                    ui.selectable_value(&mut o.link, "tutti".into(), "tutti uguali");
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            if o.eq == "drizza" {
                ui.label(
                    RichText::new(
                        "Drizza: 16 bande fisse da 25 Hz a 18 kHz, verso la media delle bande; niente livelli né ritardi fra le casse",
                    )
                    .small()
                    .weak(),
                );
                return;
            }
            ui.add_enabled_ui(!busy, |ui| {
                let mut lo = o.range_lo.is_some();
                if ui.checkbox(&mut lo, "zona da").changed() {
                    o.range_lo = lo.then_some(DEFAULT_RANGE.0);
                }
                if let Some(v) = &mut o.range_lo {
                    ui.add(egui::DragValue::new(v).range(15.0..=500.0).suffix(" Hz"));
                }
                let mut hi = o.range_hi.is_some();
                if ui.checkbox(&mut hi, "zona fino a").changed() {
                    o.range_hi = hi.then_some(DEFAULT_RANGE.1);
                }
                if let Some(v) = &mut o.range_hi {
                    ui.add(
                        egui::DragValue::new(v)
                            .range(1000.0..=20000.0)
                            .suffix(" Hz")
                            .speed(50.0),
                    );
                }
                ui.label(RichText::new("(senza spunta: trovata dalle misure)").small().weak());
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                if ui
                    .button(RichText::new("Calcola").strong())
                    .on_hover_text(
                        "calcola la correzione con queste scelte in una nuova variante, chiamata con le scelte \
                         (se c'è già una variante con le stesse scelte, ricalcola quella)",
                    )
                    .clicked()
                {
                    self.calc_new();
                }
            });
            if self.calc_rx.is_some() {
                ui.spinner();
                ui.label(if self.verifying { "verifica…" } else { "calcolo…" });
            } else {
                let v = self.m.cur();
                let o = &v.opts;
                let same = self
                    .m
                    .variants
                    .iter()
                    .find(|x| x.imported.is_none() && x.calc.as_ref() == Some(o));
                let t = match same {
                    Some(x) => format!("ricalcola «{}»", x.name),
                    None => format!("crea la variante «{}»", self.m.free_name(&auto_name(o))),
                };
                ui.label(RichText::new(t).weak());
            }
        });
        if !self.calc_err.is_empty() {
            ui.colored_label(Color32::RED, &self.calc_err);
        }
    }

    /// Correzione della variante scelta: verifica, esportazione, tabella, grafico, campane.
    pub(super) fn correction_view(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        let has_out = self.outcome.is_some() && self.outcome_for == self.m.current;
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(&self.m.cur().name).strong().size(15.0));
            ui.add_enabled_ui(!busy, |ui| {
                let loo = has_out && self.m.cur().opts.source != "rumore";
                if ui
                    .add_enabled(loo, egui::Button::new("Verifica (lascia fuori uno)"))
                    .on_disabled_hover_text("serve la misura con lo sweep in almeno 3 punti (col rumore in movimento c'è una misura sola)")
                    .on_hover_text("per ogni punto: correzione calcolata senza quel punto, scarto dalla curva in quel punto. Dice quanto la correzione regge dove non hai misurato. Qualche secondo.")
                    .clicked()
                {
                    self.start_verify();
                }
                if ui
                    .add_enabled(has_out, egui::Button::new("Esporta file…"))
                    .on_hover_text("Equalizer APO, REW, CamillaDSP, miniDSP, FIR… nella cartella che scegli")
                    .clicked()
                {
                    self.pick(PickKind::Export, self.settings.export_dir.clone());
                }
            });
        });
        if let Some(s) = &self.stale {
            ui.colored_label(WARN, s);
        }
        if !has_out {
            return;
        }
        let Some(o) = &self.outcome else { return };
        let verify = self.m.cur().verify.clone();
        for n in &o.notes {
            ui.colored_label(WARN, format!("⚠ {n}"));
        }
        let (_, head) = act_session::graph(o);
        ui.separator();
        egui::Grid::new("riassunto")
            .striped(true)
            .num_columns(8)
            .show(ui, |ui| {
                for h in [
                    "Canale",
                    "Livello",
                    "Ritardo",
                    "Campane",
                    "Zona",
                    "Scarto dalla curva\nprima / dopo",
                    "Verifica (lascia fuori uno)\nprima / dopo",
                    "di cui bassi 30–200 Hz\nprima / dopo",
                ] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for r in &o.cal.channels {
                    ui.label(o.name_of(r.ch));
                    ui.label(format!("{:+.1} dB", r.trim_db));
                    ui.label(format!(
                        "{:.2} ms{}",
                        r.delay_ms,
                        r.dist_cm.map_or(String::new(), |d| format!(" ({d:+.0} cm)"))
                    ));
                    ui.label(format!("{}", r.filters.len()));
                    ui.label(format!("{}–{} Hz", plot::fmt_hz(r.range.0), plot::fmt_hz(r.range.1)));
                    ui.label(format!(
                        "{:.1} / {:.1} dB",
                        rms_dev(&r.smoothed, &r.target, r.range),
                        rms_dev(&r.predicted, &r.target, r.range)
                    ));
                    match verify.as_ref().and_then(|v| v.iter().find(|x| x.ch == r.ch)) {
                        Some(v) => {
                            ui.label(format!("{:.2} / {:.2} dB", v.before, v.after));
                            ui.label(format!("{:.2} / {:.2} dB", v.before_lo, v.after_lo));
                        }
                        None => {
                            ui.label("—");
                            ui.label("—");
                        }
                    }
                    ui.end_row();
                }
            });
        let src = if self.m.cur().opts.source == "rumore" {
            "misura col rumore in movimento".to_string()
        } else {
            format!("{} punti", o.n_points)
        };
        ui.label(format!(
            "{src}, impianto {}, margine contro la saturazione {head:.1} dB (tolto dal volume generale)",
            o.layout.name()
        ));
        ui.separator();
        let names: Vec<&str> = o.cal.channels.iter().map(|r| o.name_of(r.ch)).collect();
        self.sel_ch = self.sel_ch.min(names.len().saturating_sub(1));
        ui.horizontal(|ui| {
            for (i, n) in names.iter().enumerate() {
                ui.selectable_value(&mut self.sel_ch, i, RichText::new(*n).size(15.0));
            }
        });
        let r = &o.cal.channels[self.sel_ch];
        let g = grid();
        let eq: Vec<f64> = peq_response(&r.filters, g, o.fs);
        // tutto relativo all'obiettivo nella banda dei livelli: la curva obiettivo a 0 dB a 1 kHz
        let off = r.target[g.iter().position(|&f| f >= 1000.0).unwrap_or(0)];
        let rel = |v: &[f64]| v.iter().map(|x| x - off).collect::<Vec<f64>>();
        let mut curves = vec![
            Curve::new("misura (media dei punti)", Color32::from_gray(150), g, &rel(&r.meas)).width(1.0),
            Curve::new("misura smussata", SERIES[0], g, &rel(&r.smoothed)),
            Curve::new("obiettivo", Color32::from_gray(200), g, &rel(&r.target)).dashed(),
            Curve::new("prevista con la correzione", SERIES[2], g, &rel(&r.predicted)).width(2.5),
            Curve::new(
                "correzione (EQ)",
                SERIES[1],
                g,
                &eq.iter().map(|e| e - 20.0).collect::<Vec<_>>(),
            ),
        ];
        if let Some(d) = &r.direct {
            // solo sopra la transizione: sotto la finestra corta non dice nulla
            let from = g.iter().position(|&f| f >= act_core::compute::DIRECT_FROM).unwrap_or(0);
            let with_eq: Vec<f64> = d.iter().zip(&eq).map(|(a, b)| a + b).collect();
            curves.push(
                Curve::new("suono diretto (stimato)", SERIES[3], &g[from..], &rel(&d[from..]))
                    .dashed()
                    .width(1.5),
            );
            curves.push(
                Curve::new(
                    "suono diretto con la correzione",
                    SERIES[3],
                    &g[from..],
                    &rel(&with_eq[from..]),
                )
                .width(2.0),
            );
        }
        if let Some((lo, hi)) = &r.spread {
            curves.push(
                Curve::new("dispersione fra i punti (min)", Color32::from_gray(110), g, &rel(lo))
                    .dashed()
                    .width(1.0),
            );
            curves.push(
                Curve::new("dispersione fra i punti (max)", Color32::from_gray(110), g, &rel(hi))
                    .dashed()
                    .width(1.0),
            );
        }
        let sel = names[self.sel_ch];
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 230.0).max(400.0));
                freq_plot_zone(ui, "corr", 460.0, &curves, Some((-38.0, 30.0)), Some(r.range));
                ui.label(
                    RichText::new("La correzione (EQ) è disegnata 20 dB più in basso per non coprire le altre curve.")
                        .small()
                        .weak(),
                );
            });
            ui.vertical(|ui| {
                ui.label(RichText::new(format!("Campane di {sel}")).strong());
                egui::ScrollArea::vertical()
                    .id_salt("campane")
                    .max_height(420.0)
                    .show(ui, |ui| {
                        egui::Grid::new("campane").striped(true).num_columns(3).show(ui, |ui| {
                            ui.label("Hz");
                            ui.label("Q");
                            ui.label("dB");
                            ui.end_row();
                            let mut fs: Vec<_> = r.filters.iter().collect();
                            fs.sort_by(|a, b| a.f.total_cmp(&b.f));
                            for f in fs {
                                ui.label(format!("{:.1}", f.f));
                                ui.label(format!("{:.2}", f.q));
                                ui.label(format!("{:+.1}", f.g));
                                ui.end_row();
                            }
                        });
                    });
            });
        });
    }

    /// Media misurata per uscita delle misure scelte (sweep nei punti o rumore).
    pub(super) fn means_of(&self, source: &str) -> Vec<(String, Vec<f64>)> {
        if source == "rumore" {
            match &self.noise {
                Some(n) => act_session::listen::mean_by_output(&[(1, n.clone())]),
                None => Vec::new(),
            }
        } else {
            act_session::listen::mean_by_output(&self.points)
        }
    }

    /// Prima del calcolo (o con scelte cambiate): misura e curva obiettivo con le scelte di ora, e i
    /// limiti della zona. Si aggiorna mentre si cambiano le scelte.
    pub(super) fn preview_view(&mut self, ui: &mut egui::Ui) {
        let o = self.m.cur().opts.clone();
        let means = self.means_of(&o.source);
        if means.is_empty() {
            return;
        }
        let what = if self.m.cur().calc.is_some() {
            format!("Scelte cambiate rispetto a «{}»", self.m.cur().name)
        } else {
            "Anteprima".to_string()
        };
        ui.label(RichText::new(what).strong().size(15.0));
        ui.label(
            RichText::new(
                "Misura e curva obiettivo con queste scelte; «Calcola» aggiunge correzione, risposta prevista e campane.",
            )
            .small(),
        );
        let g = grid();
        let direct = act_session::DIRECT_CURVES.iter().find(|d| d.0 == o.target);
        let smoothed: Vec<Vec<f64>> = means.iter().map(|(_, m)| act_core::autoeq::smooth_eq(m)).collect();
        let tgt = if o.target == "auto" {
            let rows: Vec<&[f64]> = smoothed.iter().map(|v| &v[..]).collect();
            act_core::target::auto_target(&rows)
        } else {
            act_core::target::Target::preset(direct.map_or(o.target.as_str(), |d| d.2))
        }
        .on_grid();
        self.sel_ch = self.sel_ch.min(means.len() - 1);
        ui.horizontal(|ui| {
            for (i, (n, _)) in means.iter().enumerate() {
                ui.selectable_value(&mut self.sel_ch, i, RichText::new(n).size(15.0));
            }
        });
        let (name, m) = &means[self.sel_ch];
        let sm = &smoothed[self.sel_ch];
        // obiettivo al livello della misura (300–2000 Hz, come il calcolo), tutto riferito
        // all'obiettivo a 1 kHz
        let band = |x: &[f64]| act_core::smooth::band_mean(x, 300.0, 2000.0);
        let k = g.iter().position(|&f| f >= 1000.0).unwrap_or(0);
        let shift = band(sm) - band(&tgt);
        let off = tgt[k] + shift;
        let rel = |v: &[f64], d: f64| v.iter().map(|x| x + d - off).collect::<Vec<f64>>();
        let curves = vec![
            Curve::new(
                "misura (media dei punti)",
                Color32::from_gray(150),
                g,
                &rel(&smooth(m, 12.0), 0.0),
            )
            .width(1.0),
            Curve::new("misura smussata", SERIES[0], g, &rel(sm, 0.0)),
            Curve::new("obiettivo", Color32::from_gray(200), g, &rel(&tgt, shift)).dashed(),
        ];
        let zone = match (o.range_lo, o.range_hi) {
            (None, None) => None,
            (lo, hi) => Some((lo.unwrap_or(20.0), hi.unwrap_or(20000.0))),
        };
        freq_plot_zone(ui, "anteprima", 460.0, &curves, Some((-38.0, 30.0)), zone);
        let mut notes = Vec::new();
        if o.range_lo.is_none() || o.range_hi.is_none() {
            notes.push(
                "zona senza limite a mano da un lato: lo trova il calcolo (le linee compaiono dopo «Calcola»)"
                    .to_string(),
            );
        }
        if direct.is_some() {
            notes.push(
                "sul suono diretto: sopra 500 Hz l'obiettivo vale per il suono diretto, stimato nel calcolo".into(),
            );
        }
        if self.m.system.cal_file.is_empty() && o.eq != "drizza" {
            notes.push("senza calibrazione del microfono niente aumenti sopra 8 kHz".into());
        }
        for n in notes {
            ui.label(RichText::new(format!("{name}: {n}")).small().weak());
        }
    }

    /// Scheda Correzione per una variante importata: da dove viene, avvisi, EQ e risposta prevista.
    pub(super) fn imported_view(&mut self, ui: &mut egui::Ui) {
        let v = self.m.cur().clone();
        let Some(imp) = &v.imported else { return };
        ui.label(format!("Variante importata da {}: {}", imp.from, imp.file));
        ui.label(
            RichText::new(
                "Il profilo è quello del file e qui non si calcola. Doppio clic nell'elenco per ascoltarla, allo stesso \
                 volume percepito delle correzioni di ACT e del bypass.",
            )
            .small(),
        );
        for w in &imp.warnings {
            ui.colored_label(WARN, format!("non riprodotto: {w}"));
        }
        let Some(p) = self.load_profile(&v.id) else {
            ui.colored_label(Color32::from_rgb(0xd0, 0x30, 0x30), "manca il profilo della variante");
            return;
        };
        self.sel_ch = self.sel_ch.min(p.outputs.len().saturating_sub(1));
        ui.horizontal(|ui| {
            ui.label("Canale");
            for (i, n) in p.outputs.iter().enumerate() {
                ui.selectable_value(&mut self.sel_ch, i, n);
            }
        });
        let name = &p.outputs[self.sel_ch];
        let c = &p.config.channels[self.sel_ch];
        let g = grid();
        let eq: Vec<f64> = peq_response(&c.filters, g, p.config.fs)
            .iter()
            .map(|e| e + c.gain_db)
            .collect();
        let means = self.measured_means();
        let mut curves = vec![Curve::new("correzione (EQ e livello)", SERIES[1], g, &eq).width(1.5)];
        let (before, after);
        if let Some((_, m)) = means.iter().find(|(n, _)| n == name) {
            let norm = |x: Vec<f64>| {
                let m = act_core::smooth::band_mean(&x, 500.0, 2000.0);
                x.iter().map(|v| v - m).collect::<Vec<f64>>()
            };
            let m = smooth(m, 6.0);
            before = norm(m.clone());
            after = norm(m.iter().zip(&eq).map(|(x, e)| x + e).collect());
            ui.label(format!(
                "{name}, media dei punti misurati, 30 Hz–16 kHz: scarto dalla piatta {:.1} dB senza correzione, {:.1} dB \
                 previsto con questa (1/6 di ottava, a meno del livello)",
                rms_dev(&before, &vec![0.0; g.len()], (30.0, 16000.0)),
                rms_dev(&after, &vec![0.0; g.len()], (30.0, 16000.0)),
            ));
            curves.insert(
                0,
                Curve::new(
                    "senza correzione (media dei punti)",
                    Color32::from_gray(150),
                    g,
                    &before,
                )
                .width(1.0),
            );
            curves.insert(1, Curve::new("prevista", SERIES[2], g, &after).width(2.0));
        }
        freq_plot(ui, "importata", 320.0, &curves, Some((-25.0, 20.0)));
        egui::CollapsingHeader::new(format!("Filtri di {name} ({})", c.filters.len()))
            .id_salt("filtri_importata")
            .show(ui, |ui| {
                egui::Grid::new("filtri_imp").striped(true).show(ui, |ui| {
                    ui.strong("tipo");
                    ui.strong("Hz");
                    ui.strong("Q");
                    ui.strong("dB");
                    ui.end_row();
                    for f in &c.filters {
                        ui.label(f.kind.roomcurve_name());
                        ui.label(format!("{:.1}", f.f));
                        ui.label(format!("{:.2}", f.q));
                        ui.label(format!("{:+.1}", f.g));
                        ui.end_row();
                    }
                });
            });
    }

    /// Verifica con il microfono della variante mostrata: misura attraverso ACT al punto 1 e
    /// confronto con la previsione.
    pub(super) fn verif_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("Verifica con il microfono").strong())
            .id_salt("verifica_mic")
            .default_open(self.verif.is_some())
            .show(ui, |ui| self.verif_body(ui));
    }

    pub(super) fn verif_body(&mut self, ui: &mut egui::Ui) {
        let playing = self.playing_variant().is_some_and(|id| id == self.m.current);
        ui.label(
            RichText::new(
                "Con questa variante in ascolto (doppio clic, led verde, bypass spento) rimetti il microfono al punto 1 e \
                 misura attraverso ACT: il grafico confronta la misura con quella prevista.",
            )
            .small(),
        );
        ui.horizontal(|ui| {
            let can = self.listening() && playing && !self.busy();
            if ui
                .add_enabled(can, egui::Button::new("Misura di verifica (punto 1)"))
                .on_disabled_hover_text("prima metti in ascolto questa variante (doppio clic), senza bypass")
                .clicked()
            {
                self.start_verif_measure();
            }
            if let Some((j, _)) = &mut self.meas {
                ui.spinner();
                ui.label(format!("{} ({:.0} s)", j.label, j.started.elapsed().as_secs_f64()));
                if ui.button("Ferma").clicked() {
                    j.stop();
                }
            }
        });
        let imported = self.m.cur().imported.is_some();
        let has_out = imported || (self.outcome.is_some() && self.outcome_for == self.m.current);
        let (Some(v), true) = (&self.verif, has_out) else {
            if self.verif.is_some() {
                ui.label("Calcolo dei grafici in corso…");
            }
            log_view(ui, "log_verifica", &self.meas_log, 100.0);
            return;
        };
        let Some((_, p1)) = self.points.iter().find(|(k, _)| *k == 1) else {
            return;
        };
        let g = grid();
        // per canale: nome, EQ e curva obiettivo (le varianti importate non ne hanno: piatta)
        let chans: Vec<(String, Vec<f64>, Vec<f64>)> = if imported {
            let Some(p) = self.load_profile(&self.m.current) else {
                return;
            };
            p.outputs
                .iter()
                .zip(&p.config.channels)
                .map(|(n, c)| (n.clone(), peq_response(&c.filters, g, p.config.fs), vec![0.0; g.len()]))
                .collect()
        } else {
            let Some(o) = &self.outcome else { return };
            o.cal
                .channels
                .iter()
                .map(|r| {
                    (
                        pos_of(r.ch).to_string(),
                        peq_response(&r.filters, g, o.fs),
                        r.target.clone(),
                    )
                })
                .collect()
        };
        let names: Vec<&str> = chans.iter().map(|c| c.0.as_str()).collect();
        self.sel_ch = self.sel_ch.min(names.len().saturating_sub(1));
        ui.horizontal(|ui| {
            ui.label(format!("Verifica di «{}»:", self.m.cur().name));
            for (i, n) in names.iter().enumerate() {
                ui.selectable_value(&mut self.sel_ch, i, *n);
            }
        });
        let (_, eq, target) = &chans[self.sel_ch];
        let name = names[self.sel_ch];
        let (Some((_, before)), Some((_, after))) = (
            p1.channels.iter().find(|(c, _)| c == name),
            v.channels.iter().find(|(c, _)| c == name),
        ) else {
            return;
        };
        let norm = |x: Vec<f64>| {
            let m = act_core::smooth::band_mean(&x, 500.0, 2000.0);
            x.iter().map(|v| v - m).collect::<Vec<f64>>()
        };
        let b = norm(smooth(&before.mag, 6.0));
        let pred = norm(b.iter().zip(eq).map(|(x, e)| x + e).collect());
        let meas = norm(smooth(&after.mag, 6.0));
        let tg = norm(target.clone());
        let range = (30.0, 16000.0);
        ui.label(format!(
            "{name}, punto 1, 30 Hz–16 kHz: scarto dalla curva senza correzione {:.1} dB, previsto {:.1} dB, misurato {:.1} dB; \
             misurata − prevista {:.1} dB",
            rms_dev(&b, &tg, range),
            rms_dev(&pred, &tg, range),
            rms_dev(&meas, &tg, range),
            rms_dev(&meas, &pred, range),
        ));
        let curves = vec![
            Curve::new("prima (punto 1)", Color32::from_gray(150), g, &b).width(1.0),
            Curve::new("prevista", SERIES[2], g, &pred).dashed().width(2.0),
            Curve::new("misurata con la correzione", SERIES[0], g, &meas).width(2.0),
            Curve::new("obiettivo", Color32::from_gray(200), g, &tg)
                .dashed()
                .width(1.0),
        ];
        freq_plot(ui, "verifica", 320.0, &curves, Some((-25.0, 20.0)));
    }
}
