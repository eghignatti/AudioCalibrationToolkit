//! Scheda Correzione: varianti, calcolo, grafici, verifica.

use super::*;

/// Metodi di calcolo dell'EQ (id nelle scelte della variante, nome nella tendina, spiegazione).
const EQ_METHODS: [(&str, Testo, Testo); 3] = [
    (
        "act",
        Testo("ACT", "ACT"),
        Testo(
            "EQ di ACT\nCampane ottimizzate insieme, con più peso dove i punti sono d'accordo e il segnale è pulito; \
             aumento totale limitato.",
            "ACT EQ\nBells optimised together, weighted towards where the points agree and the signal is clean; \
             total boost is limited.",
        ),
    ),
    (
        "roomcurve",
        Testo("come RoomCurve", "like RoomCurve"),
        Testo(
            "EQ come RoomCurve\nIl suo calcolo automatico, per i confronti.",
            "EQ like RoomCurve\nIts automatic calculation, for comparison.",
        ),
    ),
    (
        "drizza",
        Testo("Drizza", "Drizza"),
        Testo(
            "EQ di Drizza (github.com/reaperiani/drizza)\n16 campane fisse da 25 Hz a 18 kHz, correzione dolce verso \
             la media delle bande, quantità regolabile. Niente livelli né ritardi fra le casse.",
            "Drizza EQ (github.com/reaperiani/drizza)\n16 fixed bells from 25 Hz to 18 kHz, a gentle correction \
             towards the average of the bands, adjustable amount. No levels or delays between speakers.",
        ),
    ),
];

const DRIZZA_AMOUNT_HELP: Testo = Testo(
    "Come «Amount» di Drizza\n100 % applica circa il 30 % della correzione calcolata, 150 % la correzione intera \
     (curva non lineare, quella del plugin)",
    "Like «Amount» in Drizza\n100 % applies about 30 % of the calculated correction, 150 % the full correction \
     (non-linear curve, the plugin's own)",
);

/// Spiegazione della curva sul suono diretto.
const DIRECT_HELP: Testo = Testo(
    "Curva obiettivo\n«Piatta» rende piatta la risposta in stanza al posto d'ascolto. «Piatta sul suono diretto»: \
     sotto 200 Hz uguale, sopra 500 Hz rende piatto il suono diretto della cassa (con le primissime riflessioni, \
     finestra di 8 cicli) e lascia alla stanza il suo andamento naturale. Nel grafico compaiono anche il suono \
     diretto stimato, prima e dopo la correzione.",
    "Target curve\n«Flat» makes the in-room response flat at the listening position. «Flat on the direct sound»: the \
     same below 200 Hz, while above 500 Hz it flattens the direct sound of the speaker (with the very first \
     reflections, 8-cycle window) and leaves the room its natural slope. The graph also shows the estimated direct \
     sound, before and after the correction.",
);

const VARIANTS_HELP: Testo = Testo(
    "Le correzioni di questo progetto\nOgni variante ha le sue scelte: si creano con «Calcola». Clic: la mostra. \
     Doppio clic: la mette in ascolto (spia verde). Tasto destro: rinomina.",
    "The corrections in this project\nEach variant has its own settings: «Calculate» creates them. Click: shows it. \
     Double click: plays it (green light). Right click: renames it.",
);

const LOO_HELP: Testo = Testo(
    "Verifica «lascia fuori uno»\nPer ogni punto: la correzione calcolata senza quel punto, e lo scarto dalla curva \
     lì. Dice quanto la correzione regge dove non hai misurato. Qualche secondo, non suona niente.",
    "Leave-one-out check\nFor each point: the correction calculated without that point, and the deviation from the \
     curve there. It tells how well the correction holds where you did not measure. Takes a few seconds, plays \
     nothing.",
);

const BANDS_HELP: Testo = Testo(
    "Campane per canale, al massimo\nIl calcolo si ferma prima se un'altra non serve. Con L e R uguali sopra una \
     frequenza, le campane comuni contano nel totale.",
    "Bells per channel, at most\nThe calculation stops earlier if one more would not help. With L and R linked above \
     a frequency, the shared bells count towards the total.",
);

const LINK_HELP: Testo = Testo(
    "Legame fra le casse\nCampane separate per ogni cassa, uguali per tutte, o uguali solo sopra una frequenza.",
    "Link between speakers\nSeparate bells for each speaker, the same for all, or the same only above a frequency.",
);

const ZONE_HELP: Testo = Testo(
    "Zona da correggere\nSenza spunta («auto») il limite lo trova il calcolo dalle misure; compare nel grafico dopo \
     «Calcola».",
    "Range to correct\nUnticked («auto»), the calculation finds the limit from the measurements; it appears in the \
     graph after «Calculate».",
);

const STALE_HELP: Testo = Testo(
    "Il profilo salvato è stato calcolato con una versione precedente di ACT: i grafici mostrano il calcolo di oggi. \
     «Calcola» per aggiornare il profilo.",
    "The saved profile was calculated with an earlier version of ACT: the graphs show today's calculation. \
     «Calculate» to update the profile.",
);

const PREVIEW_HELP: Testo = Testo(
    "Misura e curva obiettivo con le scelte di ora\n«Calcola» aggiunge correzione, risposta prevista e campane. Con \
     la curva sul suono diretto, sopra 500 Hz l'obiettivo vale per il suono diretto, stimato nel calcolo.",
    "Measurement and target curve with the current settings\n«Calculate» adds the correction, the predicted response \
     and the bells. With the direct sound curve, above 500 Hz the target applies to the direct sound, estimated in \
     the calculation.",
);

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
        self.stale = false;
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
                    self.stale = *stale;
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
                self.status = t!("importata la variante «{}»", "variant «{}» imported", self.m.cur().name);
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
        self.status = t!("variante «{}» eliminata", "variant «{}» deleted", old.name);
    }

    /// Correzione calcolata: profilo salvato nella variante (`store`) e grafici.
    pub(super) fn calc_done(&mut self, o: Outcome, id: String, opts: VarOpts, store: bool) {
        let Some(v) = self.m.variant(&id).cloned() else { return };
        let name = format!("{} – {}", self.project_name(), v.name);
        let note = t!(
            "da {} punti, {}",
            "from {} points, {}",
            o.n_points,
            opts.options(o.settings.mic_calibrated).describe()
        );
        let p = profile(&o, &name, &note);
        let vd = self.var_dir(&id);
        let mut stale = false;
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
            stale = matches!((saved, now), (Some(a), Some(b)) if a.config != b.config);
        }
        self.cache.insert(id.clone(), (opts, o.clone(), stale));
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
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);
        stile::sezione(ui, tr!("Varianti", "Variants"), VARIANTS_HELP.s());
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
            ui.label(RichText::new(tr!("nessuna", "none")).weak())
                .aiuto(VARIANTS_HELP.s());
        }
        for v in &shown {
            let sel = v.id == self.m.current;
            // spia: verde = suona ora; cerchio = scelta per l'ascolto ma engine spento o bypass
            let active = v.id == self.m.playing;
            let led = if active && self.listening() && !self.bypass {
                Led::Acceso
            } else if active {
                Led::Pronto
            } else {
                Led::Niente
            };
            if let (Some(n), true) = (&mut self.rename, sel) {
                ui.horizontal(|ui| {
                    stile::led(ui, led);
                    let r = ui.add(egui::TextEdit::singleline(n).desired_width(f32::INFINITY));
                    r.request_focus();
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        renamed = Some(n.trim().to_string());
                    } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                        renamed = Some(String::new());
                    }
                });
                continue;
            }
            // riassunto sotto il nome: verifica, oppure da dove viene
            let info = if let Some(imp) = &v.imported {
                t!("importata da {}", "imported from {}", imp.from)
            } else if let Some(r) = &v.verify {
                let l: Vec<String> = r.iter().map(|x| format!("{} {:.2}", pos_of(x.ch), x.after)).collect();
                t!("verifica {} dB", "check {} dB", l.join(" · "))
            } else {
                String::new()
            };
            let (r, trash) = variant_row(ui, !busy, sel, led, &v.name, &info);
            if trash {
                del = Some(v.id.clone());
            }
            if r.double_clicked() {
                pick = Some(v.id.clone());
                play = Some(v.id.clone());
            } else if r.clicked() {
                pick = Some(v.id.clone());
            }
            r.context_menu(|ui| {
                if ui.button(tr!("Rinomina", "Rename")).clicked() {
                    pick = Some(v.id.clone());
                    self.rename = Some(v.name.clone());
                    ui.close();
                }
                if ui.button(tr!("Metti in ascolto", "Play")).clicked() {
                    pick = Some(v.id.clone());
                    play = Some(v.id.clone());
                    ui.close();
                }
            });
        }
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
        ui.add_space(4.0);
        if ui
            .add_enabled(
                !busy,
                egui::Button::new(tr!("Importa da EasyEffects…", "Import from EasyEffects…")),
            )
            .aiuto(tr!(
                "Nuova variante dall'equalizzatore di un preset di EasyEffects\nDa ascoltare a confronto con le \
                 correzioni di ACT, o da usare senza misure (per esempio per le cuffie).",
                "New variant from the equalizer of an EasyEffects preset\nTo compare by ear with ACT's corrections, \
                 or to use without measurements (for headphones, for example)."
            ))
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
            ui.heading(tr!("Eliminare la variante?", "Delete the variant?"));
            ui.label(t!(
                "«{}»: profilo e verifica si perdono (nel file si perdono quando salvi il progetto).",
                "«{}»: its profile and check are lost (in the file, only once you save the project).",
                v.name
            ));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(stile::pericolo(tr!("Elimina", "Delete"), ui)).clicked() {
                    choice = Some(true);
                }
                if ui.button(tr!("Annulla", "Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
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

    /// Scheda Correzione: a sinistra ascolto e varianti, a destra scelte e grafici.
    pub(super) fn tab_correzione(&mut self, ctx: &egui::Context) {
        let (has_pts, has_noise) = (self.has_source("punti"), self.has_source("rumore"));
        side(ctx, "lato_correzione", 292.0, |ui| self.variants_list(ui));
        page(ctx, |ui| {
            if !has_pts && !has_noise {
                if self.m.cur().imported.is_some() {
                    self.imported_view(ui);
                } else {
                    stile::vuoto(
                        ui,
                        tr!("Nessuna misura", "No measurements"),
                        tr!(
                            "Misura almeno un punto (scheda Misura), oppure importa un preset di EasyEffects",
                            "Measure at least one point (Measure tab), or import an EasyEffects preset"
                        ),
                    );
                }
                return;
            }
            self.options_panel(ui, has_pts, has_noise);
            ui.add_space(2.0);
            ui.separator();
            ui.add_space(2.0);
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
            if shown {
                self.verif_section(ui);
            }
            log_section(
                ui,
                "log_engine",
                tr!("Registro dell'engine", "Engine log"),
                &self.engine_log,
                110.0,
                false,
            );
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
        if o.eq == "drizza" && o.link == "sopra" {
            o.link = "separati".into();
        }
        let help = self.calc_help();
        let running = self.calc_rx.is_some().then_some(self.verifying);
        let mut go = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(14.0, 8.0);
            // tutto in una riga che va a capo: niente gruppi annidati
            if busy {
                ui.disable();
            }
            choices(ui, &mut self.m.cur_mut().opts, has_pts, has_noise, |ui| {
                go = calc_button(ui, busy, &help, running);
            });
        });
        if go {
            self.calc_new();
        }
        if !self.calc_err.is_empty() {
            stile::riga_errore(ui, &self.calc_err);
        }
    }

    /// Popup di «Calcola»: la variante che crea o ricalcola.
    fn calc_help(&self) -> String {
        let o = &self.m.cur().opts;
        let same = self
            .m
            .variants
            .iter()
            .find(|x| x.imported.is_none() && x.calc.as_ref() == Some(o));
        match same {
            Some(x) => t!(
                "Ricalcola «{}»\nQueste scelte hanno già una variante.",
                "Recalculate «{}»\nA variant with these settings already exists.",
                x.name
            ),
            None => t!(
                "Crea la variante «{}»\nCalcola la correzione con queste scelte.",
                "Create the variant «{}»\nCalculates the correction with these settings.",
                self.m.free_name(&auto_name(o))
            ),
        }
    }

    /// Correzione della variante scelta: verifica, esportazione, grafico, tabella, campane.
    pub(super) fn correction_view(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        let has_out = self.outcome.is_some() && self.outcome_for == self.m.current;
        let name = self.m.cur().name.clone();
        title_row(ui, &name, "", |ui| {
            if ui
                .add_enabled(!busy && has_out, egui::Button::new(tr!("Esporta…", "Export…")))
                .aiuto(tr!(
                    "Esporta per altri programmi\nEqualizer APO, REW, CamillaDSP, miniDSP, FIR… nella cartella che \
                     scegli",
                    "Export for other programs\nEqualizer APO, REW, CamillaDSP, miniDSP, FIR… into the folder you \
                     choose"
                ))
                .clicked()
            {
                self.pick(PickKind::Export, self.settings.export_dir.clone());
            }
            let loo = has_out && self.m.cur().opts.source != "rumore";
            if ui
                .add_enabled(!busy && loo, egui::Button::new(tr!("Verifica", "Check")))
                .aiuto_o(
                    LOO_HELP.s(),
                    if loo || busy {
                        LOO_HELP.s()
                    } else {
                        tr!(
                            "Verifica «lascia fuori uno»\nServe la misura con lo sweep in almeno 3 punti (col rumore \
                             in movimento c'è una misura sola).",
                            "Leave-one-out check\nNeeds the sweep measurement at 3 points or more (with moving-mic \
                             noise there is only one measurement)."
                        )
                    },
                )
                .clicked()
            {
                self.start_verify();
            }
        });
        if self.stale {
            stile::riga_avviso(
                ui,
                tr!(
                    "profilo di una versione precedente: «Calcola» per aggiornarlo",
                    "profile from an earlier version: «Calculate» to update it"
                ),
                STALE_HELP.s(),
            );
        }
        if !has_out {
            return;
        }
        let Some(o) = &self.outcome else { return };
        let verify = self.m.cur().verify.clone();
        for n in &o.notes {
            stile::riga_avviso(ui, n, "");
        }
        let (_, head) = act_session::graph(o);
        let src = if self.m.cur().opts.source == "rumore" {
            tr!("rumore in movimento", "moving-mic noise").to_string()
        } else {
            t!("{} punti", "{} points", o.n_points)
        };
        let names: Vec<String> = o.cal.channels.iter().map(|r| o.name_of(r.ch).to_string()).collect();
        self.sel_ch = self.sel_ch.min(names.len().saturating_sub(1));
        ui.horizontal(|ui| {
            channel_picker(ui, &mut self.sel_ch, &names);
            ui.label(stile::tenue(t!(
                "{src} · impianto {} · margine {head:.1} dB",
                "{src} · {} system · headroom {head:.1} dB",
                o.layout.name()
            )))
            .aiuto(tr!(
                "Margine: quanto ACT toglie dal volume generale perché la correzione non saturi",
                "Headroom: how much ACT takes off the overall volume so that the correction does not clip"
            ));
        });
        ui.add_space(2.0);
        let r = &o.cal.channels[self.sel_ch];
        let g = grid();
        let eq: Vec<f64> = peq_response(&r.filters, g, o.fs);
        // tutto relativo all'obiettivo nella banda dei livelli: la curva obiettivo a 0 dB a 1 kHz
        let off = r.target[g.iter().position(|&f| f >= 1000.0).unwrap_or(0)];
        let rel = |v: &[f64]| v.iter().map(|x| x - off).collect::<Vec<f64>>();
        let mut curves = Vec::new();
        if let Some((lo, hi)) = &r.spread {
            // stesso nome: una voce sola nella legenda
            for v in [lo, hi] {
                curves.push(
                    Curve::new(
                        tr!("dispersione fra i punti", "spread between points"),
                        stile::curva_dispersione(ui),
                        g,
                        &rel(v),
                    )
                    .width(1.0),
                );
            }
        }
        curves.extend([
            Curve::new(
                tr!("misura (media dei punti)", "measurement (average of points)"),
                stile::curva_grezza(ui),
                g,
                &rel(&r.meas),
            )
            .width(1.0),
            Curve::new(
                tr!("misura smussata", "smoothed measurement"),
                SERIES[0],
                g,
                &rel(&r.smoothed),
            ),
            Curve::new(
                tr!("obiettivo", "target"),
                stile::curva_obiettivo(ui),
                g,
                &rel(&r.target),
            )
            .dashed(),
            Curve::new(
                tr!("prevista con la correzione", "predicted with correction"),
                SERIES[2],
                g,
                &rel(&r.predicted),
            )
            .width(2.5),
            // più in basso per non coprire le altre curve
            Curve::new(
                tr!("correzione (EQ, −20 dB)", "correction (EQ, −20 dB)"),
                SERIES[1],
                g,
                &eq.iter().map(|e| e - 20.0).collect::<Vec<_>>(),
            ),
        ]);
        if let Some(d) = &r.direct {
            // solo sopra la transizione: sotto la finestra corta non dice nulla
            let from = g.iter().position(|&f| f >= act_core::compute::DIRECT_FROM).unwrap_or(0);
            let with_eq: Vec<f64> = d.iter().zip(&eq).map(|(a, b)| a + b).collect();
            curves.push(
                Curve::new(
                    tr!("suono diretto (stimato)", "direct sound (estimated)"),
                    SERIES[3],
                    &g[from..],
                    &rel(&d[from..]),
                )
                .dashed()
                .width(1.5),
            );
            curves.push(
                Curve::new(
                    tr!("suono diretto con la correzione", "direct sound with correction"),
                    SERIES[3],
                    &g[from..],
                    &rel(&with_eq[from..]),
                )
                .width(2.0),
            );
        }
        // spazio per la tabella e le sezioni richiuse sotto il grafico
        let sections = if self.engine_log.is_empty() { 2.0 } else { 3.0 };
        let below = 26.0 * (names.len() + 1) as f32 + 32.0 * sections + 12.0;
        let h = (ui.available_height() - below).max(300.0);
        freq_plot_zone(ui, "corr", h, &curves, Some((-38.0, 30.0)), Some(r.range));
        ui.add_space(4.0);
        // in una finestra stretta la tabella scorre di lato
        egui::ScrollArea::horizontal().id_salt("riassunto").show(ui, |ui| {
            egui::Grid::new("riassunto")
                .num_columns(8)
                .min_row_height(20.0)
                .spacing([26.0, 4.0])
                .show(ui, |ui| {
                    for (h, help) in [
                        (tr!("Canale", "Channel"), ""),
                        (
                            tr!("Livello", "Level"),
                            tr!("Ritocco del livello di questa cassa", "Level trim for this speaker"),
                        ),
                        (
                            tr!("Ritardo", "Delay"),
                            tr!(
                                "Ritardo aggiunto a questa cassa, e la distanza che compensa",
                                "Delay added to this speaker, and the distance it compensates"
                            ),
                        ),
                        (
                            tr!("Campane", "Bells"),
                            tr!("Quante campane usa la correzione", "How many bells the correction uses"),
                        ),
                        (
                            tr!("Zona", "Range"),
                            tr!(
                                "Dove la correzione agisce: le linee tratteggiate nel grafico",
                                "Where the correction acts: the dashed lines in the graph"
                            ),
                        ),
                        (
                            tr!("Scarto", "Deviation"),
                            tr!(
                                "Scarto dalla curva obiettivo nella zona, prima → dopo la correzione",
                                "Deviation from the target curve within the range, before → after the correction"
                            ),
                        ),
                        (tr!("Verifica", "Check"), LOO_HELP.s()),
                        (
                            tr!("Verifica nei bassi", "Check, bass"),
                            tr!(
                                "Come la verifica, solo da 30 a 200 Hz",
                                "Like the check, only from 30 to 200 Hz"
                            ),
                        ),
                    ] {
                        let l = ui.label(stile::tenue(h));
                        if !help.is_empty() {
                            l.aiuto(help);
                        }
                    }
                    ui.end_row();
                    for r in &o.cal.channels {
                        ui.label(RichText::new(o.name_of(r.ch)).strong());
                        ui.label(format!("{:+.1} dB", r.trim_db));
                        ui.label(format!(
                            "{:.2} ms{}",
                            r.delay_ms,
                            r.dist_cm.map_or(String::new(), |d| format!(" ({d:+.0} cm)"))
                        ));
                        ui.label(format!("{}", r.filters.len()));
                        ui.label(format!("{}–{} Hz", plot::fmt_hz(r.range.0), plot::fmt_hz(r.range.1)));
                        ui.label(format!(
                            "{:.1} → {:.1} dB",
                            rms_dev(&r.smoothed, &r.target, r.range),
                            rms_dev(&r.predicted, &r.target, r.range)
                        ));
                        match verify.as_ref().and_then(|v| v.iter().find(|x| x.ch == r.ch)) {
                            Some(v) => {
                                ui.label(format!("{:.2} → {:.2} dB", v.before, v.after));
                                ui.label(format!("{:.2} → {:.2} dB", v.before_lo, v.after_lo));
                            }
                            None => {
                                for _ in 0..2 {
                                    ui.label(RichText::new("–").weak()).aiuto(tr!(
                                        "Non ancora fatta: pulsante «Verifica»",
                                        "Not done yet: «Check» button"
                                    ));
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
        });
        ui.add_space(4.0);
        let mut fs: Vec<_> = r.filters.iter().collect();
        fs.sort_by(|a, b| a.f.total_cmp(&b.f));
        let rows: Vec<[String; 4]> = fs
            .iter()
            .map(|f| {
                [
                    String::new(),
                    format!("{:.1}", f.f),
                    format!("{:.2}", f.q),
                    format!("{:+.1}", f.g),
                ]
            })
            .collect();
        filters_section(
            ui,
            "campane",
            &t!("Campane di {}", "Bells of {}", names[self.sel_ch]),
            &rows,
        );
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
        let name = self.m.cur().name.clone();
        let spiega = PREVIEW_HELP.s();
        if self.m.cur().calc.is_some() {
            title_row(
                ui,
                tr!("Anteprima, scelte cambiate", "Preview, settings changed"),
                &t!(
                    "{spiega} Scelte cambiate rispetto a «{name}».",
                    "{spiega} Settings differ from «{name}»."
                ),
                |_| {},
            );
        } else {
            title_row(ui, tr!("Anteprima", "Preview"), PREVIEW_HELP.s(), |_| {});
        }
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
        let names: Vec<String> = means.iter().map(|(n, _)| n.clone()).collect();
        ui.horizontal(|ui| {
            channel_picker(ui, &mut self.sel_ch, &names);
            if self.m.system.cal_file.is_empty() && o.eq != "drizza" {
                ui.label(stile::tenue(tr!(
                    "senza calibrazione del microfono: niente aumenti sopra 8 kHz",
                    "no microphone calibration: no boost above 8 kHz"
                )));
            }
        });
        ui.add_space(2.0);
        let (_, m) = &means[self.sel_ch];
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
                tr!("misura (media dei punti)", "measurement (average of points)"),
                stile::curva_grezza(ui),
                g,
                &rel(&smooth(m, 12.0), 0.0),
            )
            .width(1.0),
            Curve::new(
                tr!("misura smussata", "smoothed measurement"),
                SERIES[0],
                g,
                &rel(sm, 0.0),
            ),
            Curve::new(
                tr!("obiettivo", "target"),
                stile::curva_obiettivo(ui),
                g,
                &rel(&tgt, shift),
            )
            .dashed(),
        ];
        let zone = match (o.range_lo, o.range_hi) {
            (None, None) => None,
            (lo, hi) => Some((lo.unwrap_or(20.0), hi.unwrap_or(20000.0))),
        };
        let h = (ui.available_height() - 12.0).max(300.0);
        freq_plot_zone(ui, "anteprima", h, &curves, Some((-38.0, 30.0)), zone);
    }

    /// Scheda Correzione per una variante importata: da dove viene, avvisi, EQ e risposta prevista.
    pub(super) fn imported_view(&mut self, ui: &mut egui::Ui) {
        let v = self.m.cur().clone();
        let Some(imp) = &v.imported else { return };
        let from = t!(
            "Variante importata da {}\n{}. Il profilo è quello del file: qui non si calcola. In ascolto ha lo stesso \
             volume percepito delle correzioni di ACT e del bypass.",
            "Variant imported from {}\n{}. The profile is the one in the file: nothing is calculated here. It plays \
             at the same perceived volume as ACT's corrections and the bypass.",
            imp.from,
            imp.file
        );
        title_row(ui, &v.name, &from, |_| {});
        for w in &imp.warnings {
            stile::riga_avviso(ui, &t!("non riprodotto: {w}", "not reproduced: {w}"), "");
        }
        let Some(p) = self.load_profile(&v.id) else {
            stile::riga_errore(
                ui,
                tr!("manca il profilo della variante", "the variant's profile is missing"),
            );
            return;
        };
        self.sel_ch = self.sel_ch.min(p.outputs.len().saturating_sub(1));
        let means = self.measured_means();
        let name = &p.outputs[self.sel_ch];
        let c = &p.config.channels[self.sel_ch];
        let g = grid();
        let eq: Vec<f64> = peq_response(&c.filters, g, p.config.fs)
            .iter()
            .map(|e| e + c.gain_db)
            .collect();
        let mut dev = None;
        let mut curves = vec![
            Curve::new(
                tr!("correzione (EQ e livello)", "correction (EQ and level)"),
                SERIES[1],
                g,
                &eq,
            )
            .width(1.5),
        ];
        let (before, after);
        if let Some((_, m)) = means.iter().find(|(n, _)| n == name) {
            let norm = |x: Vec<f64>| {
                let m = act_core::smooth::band_mean(&x, 500.0, 2000.0);
                x.iter().map(|v| v - m).collect::<Vec<f64>>()
            };
            let m = smooth(m, 6.0);
            before = norm(m.clone());
            after = norm(m.iter().zip(&eq).map(|(x, e)| x + e).collect());
            let flat = vec![0.0; g.len()];
            dev = Some((
                rms_dev(&before, &flat, (30.0, 16000.0)),
                rms_dev(&after, &flat, (30.0, 16000.0)),
            ));
            curves.insert(
                0,
                Curve::new(
                    tr!(
                        "senza correzione (media dei punti)",
                        "without correction (average of points)"
                    ),
                    stile::curva_grezza(ui),
                    g,
                    &before,
                )
                .width(1.0),
            );
            curves.insert(
                1,
                Curve::new(tr!("prevista", "predicted"), SERIES[2], g, &after).width(2.0),
            );
        }
        let rows: Vec<[String; 4]> = c
            .filters
            .iter()
            .map(|f| {
                [
                    f.kind.roomcurve_name().to_string(),
                    format!("{:.1}", f.f),
                    format!("{:.2}", f.q),
                    format!("{:+.1}", f.g),
                ]
            })
            .collect();
        let title = t!("Filtri di {name}", "Filters of {name}");
        ui.horizontal(|ui| {
            channel_picker(ui, &mut self.sel_ch, &p.outputs);
            if let Some((a, b)) = dev {
                ui.label(stile::tenue(t!(
                    "scarto dalla piatta {a:.1} → {b:.1} dB",
                    "deviation from flat {a:.1} → {b:.1} dB"
                )))
                .aiuto(tr!(
                    "Senza correzione → previsto con questa\nMedia dei punti misurati, 30 Hz–16 kHz, 1/6 di ottava, \
                     a meno del livello.",
                    "Without correction → predicted with this one\nAverage of the measured points, 30 Hz–16 kHz, 1/6 \
                     octave, level aside."
                ));
            }
        });
        ui.add_space(2.0);
        let h = (ui.available_height() - 90.0).max(300.0);
        freq_plot(ui, "importata", h, &curves, Some((-25.0, 20.0)));
        ui.add_space(4.0);
        filters_section(ui, "filtri_importata", &title, &rows);
    }

    /// Verifica con il microfono della variante mostrata: misura attraverso ACT al punto 1 e
    /// confronto con la previsione.
    pub(super) fn verif_section(&mut self, ui: &mut egui::Ui) {
        let r = egui::CollapsingHeader::new(tr!("Verifica con il microfono", "Check with the microphone"))
            .id_salt("verifica_mic")
            .default_open(self.verif.is_some())
            .show(ui, |ui| self.verif_body(ui));
        stile::segui(&r);
    }

    pub(super) fn verif_body(&mut self, ui: &mut egui::Ui) {
        let playing = self.playing_variant().is_some_and(|id| id == self.m.current);
        ui.horizontal(|ui| {
            let can = self.listening() && playing && !self.busy();
            let regole = MEASURE_HELP.s();
            let help = t!(
                "Misura attraverso la correzione, al punto 1\nRimetti il microfono al punto 1: il grafico confronta \
                 la misura con quella prevista. {regole}",
                "Measure through the correction, at point 1\nPut the microphone back at point 1: the graph compares \
                 the measurement with the prediction. {regole}"
            );
            let off = tr!(
                "Misura di verifica al punto 1\nPrima metti in ascolto questa variante (doppio clic, spia verde), \
                 senza bypass.",
                "Check measurement at point 1\nFirst play this variant (double click, green light), without bypass."
            );
            if stile::suona(
                ui,
                can,
                tr!("Misura di verifica", "Check measurement"),
                stile::Peso::Normale,
                &help,
                off,
            )
            .clicked()
            {
                self.start_verif_measure();
            }
            if let Some((j, _)) = &mut self.meas {
                running_job(ui, j);
            }
        });
        let imported = self.m.cur().imported.is_some();
        let has_out = imported || (self.outcome.is_some() && self.outcome_for == self.m.current);
        let (Some(v), true) = (&self.verif, has_out) else {
            if self.verif.is_some() {
                ui.label(tr!("Calcolo dei grafici in corso…", "Calculating the graphs…"));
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
        let names: Vec<String> = chans.iter().map(|c| c.0.clone()).collect();
        self.sel_ch = self.sel_ch.min(names.len().saturating_sub(1));
        let (_, eq, target) = &chans[self.sel_ch];
        let name = &names[self.sel_ch];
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
        ui.horizontal_wrapped(|ui| {
            channel_picker(ui, &mut self.sel_ch, &names);
            ui.label(stile::tenue(t!(
                "scarto {:.1} dB · previsto {:.1} dB · misurato {:.1} dB · misurata − prevista {:.1} dB",
                "deviation {:.1} dB · predicted {:.1} dB · measured {:.1} dB · measured − predicted {:.1} dB",
                rms_dev(&b, &tg, range),
                rms_dev(&pred, &tg, range),
                rms_dev(&meas, &tg, range),
                rms_dev(&meas, &pred, range),
            )))
            .aiuto(tr!(
                "Scarto dalla curva obiettivo\nSenza correzione, previsto con la correzione, misurato. Punto 1, 30 \
                 Hz–16 kHz.",
                "Deviation from the target curve\nWithout correction, predicted with correction, measured. Point 1, \
                 30 Hz–16 kHz."
            ));
        });
        let curves = vec![
            Curve::new(
                tr!("prima (punto 1)", "before (point 1)"),
                stile::curva_grezza(ui),
                g,
                &b,
            )
            .width(1.0),
            Curve::new(tr!("prevista", "predicted"), SERIES[2], g, &pred)
                .dashed()
                .width(2.0),
            Curve::new(
                tr!("misurata con la correzione", "measured with correction"),
                SERIES[0],
                g,
                &meas,
            )
            .width(2.0),
            Curve::new(tr!("obiettivo", "target"), stile::curva_obiettivo(ui), g, &tg)
                .dashed()
                .width(1.0),
        ];
        freq_plot(ui, "verifica", 320.0, &curves, Some((-25.0, 20.0)));
    }
}

/// Larghezza di «Calcola» con il calcolo in corso accanto.
const CALC_W: f32 = 176.0;

/// «Calcola» (vero se premuto); `running`: calcolo in corso, vero se è la verifica.
fn calc_button(ui: &mut egui::Ui, busy: bool, help: &str, running: Option<bool>) -> bool {
    let mut go = false;
    stile::campo(ui, CALC_W, "", "", |ui| {
        let b = stile::principale(tr!("Calcola", "Calculate"), ui);
        go = ui.add_enabled(!busy, b).aiuto(help).clicked();
        if let Some(verifying) = running {
            ui.spinner();
            ui.label(stile::tenue(if verifying {
                tr!("verifica…", "checking…")
            } else {
                tr!("calcolo…", "calculating…")
            }));
        }
    });
    go
}

/// Scelte del calcolo: un comando per scelta, con l'etichetta sopra. L'ultima va a capo insieme a
/// `calc` («Calcola»), che così non resta mai da solo su una riga.
fn choices(ui: &mut egui::Ui, o: &mut VarOpts, has_pts: bool, has_noise: bool, calc: impl FnOnce(&mut egui::Ui)) {
    stile::campo(
        ui,
        134.0,
        tr!("Misure", "Measurements"),
        tr!(
            "Quali misure usare per il calcolo",
            "Which measurements to use for the calculation"
        ),
        |ui| {
            stile::segmenti(
                ui,
                &mut o.source,
                &[
                    (
                        "punti".to_string(),
                        "sweep",
                        tr!("Sweep nei punti", "Sweep at points"),
                        (!has_pts).then_some(tr!(
                            "Nessun punto misurato con lo sweep (scheda Misura)",
                            "No point measured with the sweep (Measure tab)"
                        )),
                    ),
                    (
                        "rumore".to_string(),
                        tr!("rumore", "noise"),
                        NOISE_HELP.s(),
                        (!has_noise).then_some(tr!(
                            "Nessuna misura col rumore in movimento (scheda Misura)",
                            "No moving-mic noise measurement (Measure tab)"
                        )),
                    ),
                ],
            );
        },
    );
    stile::campo(
        ui,
        268.0,
        tr!("Curva obiettivo", "Target curve"),
        DIRECT_HELP.s(),
        |ui| {
            egui::ComboBox::from_id_salt("curva")
                .selected_text(act_session::curve_name(&o.target))
                .width(268.0)
                .truncate()
                .show_ui(ui, |ui| {
                    for p in PRESETS {
                        ui.selectable_value(&mut o.target, p.id.to_string(), p.name.s());
                        if let Some(d) = act_session::DIRECT_CURVES.iter().find(|d| d.2 == p.id) {
                            ui.selectable_value(&mut o.target, d.0.to_string(), d.1.s())
                                .aiuto(DIRECT_HELP.s());
                        }
                    }
                })
                .response
                .aiuto(DIRECT_HELP.s());
        },
    );
    let method = EQ_METHODS.iter().find(|m| m.0 == o.eq);
    let help = method.map_or(tr!("Metodo di calcolo dell'EQ", "How the EQ is calculated"), |m| {
        m.2.s()
    });
    stile::campo(ui, 140.0, "EQ", help, |ui| {
        egui::ComboBox::from_id_salt("eq")
            .selected_text(method.map_or(o.eq.as_str(), |m| m.1.s()))
            .width(140.0)
            .show_ui(ui, |ui| {
                for (id, name, help) in EQ_METHODS {
                    ui.selectable_value(&mut o.eq, id.to_string(), name.s()).aiuto(help.s());
                }
            })
            .response
            .aiuto(help);
    });
    if o.eq == "drizza" {
        stile::campo(ui, 60.0, tr!("Quantità", "Amount"), DRIZZA_AMOUNT_HELP.s(), |ui| {
            ui.add(
                egui::DragValue::new(&mut o.amount)
                    .range(0.0..=150.0)
                    .suffix(" %")
                    .speed(1.0),
            )
            .aiuto(DRIZZA_AMOUNT_HELP.s());
        });
        let items = [
            (
                "separati",
                tr!("un profilo per cassa", "one profile per speaker"),
                tr!(
                    "«Dual Mono» di Drizza: ogni cassa corretta verso la sua media",
                    "Drizza's «Dual Mono»: each speaker corrected towards its own average"
                ),
            ),
            (
                "tutti",
                tr!("un profilo per tutte", "one profile for all"),
                tr!(
                    "«Stereo Linked» di Drizza: stessa correzione, dalle casse misurate insieme",
                    "Drizza's «Stereo Linked»: same correction, from the speakers measured together"
                ),
            ),
        ];
        stile::gruppo(ui, 172.0 + CALC_W, |ui| {
            stile::campo(ui, 172.0, tr!("L e R", "L and R"), LINK_HELP.s(), |ui| {
                link_combo(ui, &mut o.link, &items, 172.0)
            });
            calc(ui);
        });
        return;
    }
    stile::campo(
        ui,
        100.0,
        tr!("Intensità", "Strength"),
        tr!("Quanto la correzione è decisa", "How firm the correction is"),
        |ui| {
            egui::ComboBox::from_id_salt("int")
                .selected_text(intensity_name(&o.intensity))
                .width(100.0)
                .show_ui(ui, |ui| {
                    for (id, name) in INTENSITIES {
                        ui.selectable_value(&mut o.intensity, id.into(), name.s());
                    }
                });
        },
    );
    stile::campo(ui, 46.0, tr!("Bande", "Bands"), BANDS_HELP.s(), |ui| {
        ui.add(egui::DragValue::new(&mut o.bands).range(1..=40).speed(0.1))
            .aiuto(BANDS_HELP.s());
    });
    let items = [
        (
            "separati",
            tr!("separati", "separate"),
            tr!("Ogni cassa ha le sue campane", "Each speaker has its own bells"),
        ),
        (
            "sopra",
            tr!("uguali sopra", "linked above"),
            tr!(
                "Campane comuni sopra questa frequenza, separate sotto (dove conta la stanza)",
                "Shared bells above this frequency, separate below (where the room matters)"
            ),
        ),
        (
            "tutti",
            tr!("tutti uguali", "all linked"),
            tr!(
                "Le stesse campane per tutte le casse",
                "The same bells for all speakers"
            ),
        ),
    ];
    let above = o.link == "sopra";
    stile::campo(
        ui,
        if above { 194.0 } else { 118.0 },
        tr!("L e R", "L and R"),
        LINK_HELP.s(),
        |ui| {
            link_combo(ui, &mut o.link, &items, 118.0);
            if above {
                ui.add(
                    egui::DragValue::new(&mut o.link_above)
                        .range(100.0..=2000.0)
                        .suffix(" Hz")
                        .speed(10.0),
                );
            }
        },
    );
    let w = |v: &Option<f64>| if v.is_some() { 122.0 } else { 74.0 };
    let zone_w = w(&o.range_lo) + w(&o.range_hi);
    stile::gruppo(ui, zone_w + CALC_W, |ui| {
        stile::campo(ui, zone_w, tr!("Zona", "Range"), ZONE_HELP.s(), |ui| {
            zone_end(
                ui,
                tr!("da", "from"),
                &mut o.range_lo,
                DEFAULT_RANGE.0,
                15.0..=500.0,
                1.0,
            );
            ui.add_space(4.0);
            zone_end(
                ui,
                tr!("a", "to"),
                &mut o.range_hi,
                DEFAULT_RANGE.1,
                1000.0..=20000.0,
                50.0,
            );
        });
        calc(ui);
    });
}

/// Un limite della zona: con la spunta a mano, senza lo trova il calcolo.
fn zone_end(
    ui: &mut egui::Ui,
    name: &str,
    v: &mut Option<f64>,
    default: f64,
    range: std::ops::RangeInclusive<f64>,
    speed: f64,
) {
    let mut on = v.is_some();
    if ui.checkbox(&mut on, name).aiuto(ZONE_HELP.s()).changed() {
        *v = on.then_some(default);
    }
    match v {
        Some(v) => {
            ui.add(egui::DragValue::new(v).range(range).suffix(" Hz").speed(speed));
        }
        None => {
            ui.label(RichText::new("auto").weak()).aiuto(ZONE_HELP.s());
        }
    }
}

/// Tendina del legame fra le casse.
fn link_combo(ui: &mut egui::Ui, link: &mut String, items: &[(&str, &str, &str)], w: f32) {
    let cur = items.iter().find(|i| i.0 == link).map_or(link.as_str(), |i| i.1);
    egui::ComboBox::from_id_salt("lr")
        .selected_text(cur)
        .width(w)
        .show_ui(ui, |ui| {
            for (id, name, help) in items {
                ui.selectable_value(link, id.to_string(), *name).aiuto(help);
            }
        })
        .response
        .aiuto(LINK_HELP.s());
}

/// Titolo della vista, anche su più righe, con i pulsanti a destra; `help` vuoto = senza popup.
fn title_row(ui: &mut egui::Ui, title: &str, help: &str, buttons: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Min), |ui| {
        buttons(ui);
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
            // la prima riga all'altezza dei pulsanti
            let m = egui::Margin {
                top: 3,
                ..Default::default()
            };
            egui::Frame::new().inner_margin(m).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    let room = if help.is_empty() { 0.0 } else { 24.0 };
                    let w = ui.available_width() - room;
                    let font = egui::FontId::proportional(16.0);
                    let g = ui
                        .painter()
                        .layout(title.to_string(), font, ui.visuals().strong_text_color(), w);
                    let r = ui.label(g);
                    if !help.is_empty() {
                        r.aiuto(help);
                        stile::info(ui, help);
                    }
                });
            });
        });
    });
}

/// Filtri in una sezione richiusa, su più colonne: tipo (se c'è), Hz, Q, dB.
fn filters_section(ui: &mut egui::Ui, id: &str, title: &str, rows: &[[String; 4]]) {
    const PER_COLUMN: usize = 8;
    let r = egui::CollapsingHeader::new(format!("{title} ({})", rows.len()))
        .id_salt(id)
        .show(ui, |ui| {
            egui::ScrollArea::horizontal().id_salt((id, "scorre")).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 34.0;
                    for (k, chunk) in rows.chunks(PER_COLUMN).enumerate() {
                        let kind = rows.iter().any(|r| !r[0].is_empty());
                        egui::Grid::new((id, k))
                            .spacing([16.0, 2.0])
                            .min_row_height(18.0)
                            .show(ui, |ui| {
                                for h in [tr!("Tipo", "Type"), "Hz", "Q", "dB"].iter().skip(usize::from(!kind)) {
                                    ui.label(stile::tenue(*h));
                                }
                                ui.end_row();
                                for r in chunk {
                                    for t in r.iter().skip(usize::from(!kind)) {
                                        ui.label(t);
                                    }
                                    ui.end_row();
                                }
                            });
                    }
                });
            });
        });
    stile::segui(&r);
}

/// Riga di una variante: spia, nome (anche su più righe), riassunto, cestino. Restituisce la
/// risposta della riga e se si è premuto il cestino.
fn variant_row(ui: &mut egui::Ui, on: bool, sel: bool, led: Led, name: &str, info: &str) -> (egui::Response, bool) {
    const LEFT: f32 = 26.0;
    const RIGHT: f32 = 32.0;
    let w = ui.available_width();
    let color = if sel {
        ui.visuals().strong_text_color()
    } else {
        ui.visuals().text_color()
    };
    let text_w = w - LEFT - RIGHT;
    let galley = ui
        .painter()
        .layout(name.to_string(), egui::FontId::proportional(13.5), color, text_w);
    let sub = (!info.is_empty()).then(|| {
        let c = ui.visuals().weak_text_color();
        ui.painter()
            .layout(info.to_string(), egui::FontId::proportional(12.0), c, text_w)
    });
    let sub_h = sub.as_ref().map_or(0.0, |s| s.size().y + 1.0);
    let h = galley.size().y + sub_h + 12.0;
    let mut trash = false;
    let r = ui
        .add_enabled_ui(on, |ui| {
            let (rect, r) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::click());
            let v = ui.visuals();
            let fill = if sel {
                v.selection.bg_fill
            } else if r.hovered() || r.has_focus() {
                v.widgets.inactive.bg_fill
            } else {
                egui::Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, 6.0, fill);
            stile::disegna_led(ui, rect.left_top() + egui::vec2(13.0, 15.0), led);
            let at = rect.left_top() + egui::vec2(LEFT, 6.0);
            let name_h = galley.size().y;
            ui.painter().galley(at, galley, color);
            if let Some(s) = sub {
                ui.painter().galley(at + egui::vec2(0.0, name_h + 1.0), s, color);
            }
            // il cestino sta sopra la riga: il suo clic non la sceglie
            let c = egui::Rect::from_center_size(
                egui::pos2(rect.right() - RIGHT / 2.0, rect.center().y),
                egui::vec2(26.0, 26.0),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(c));
            trash = stile::icona(
                &mut child,
                on,
                "🗑",
                tr!(
                    "Elimina la variante\nChiede conferma",
                    "Delete the variant\nAsks for confirmation"
                ),
            )
            .clicked();
            r
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, on, sel, name));
    let state = match led {
        Led::Acceso => tr!("In ascolto. ", "Playing. "),
        Led::Pronto => tr!(
            "Scelta per l'ascolto, ora non suona. ",
            "Selected for playback, silent now. "
        ),
        Led::Niente => "",
    };
    let r = r.aiuto(&t!(
        "{name}\n{state}Clic: la mostra. Doppio clic: la mette in ascolto. Tasto destro: rinomina.",
        "{name}\n{state}Click: shows it. Double click: plays it. Right click: renames it."
    ));
    (r, trash)
}
