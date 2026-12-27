//! Scheda Misura: dispositivi, punti, rumore in movimento.

use super::*;

/// Disposizione dei punti (schema "scrivania" di RoomCurve): spostamenti dal posto d'ascolto.
const POINT_HINTS: [Testo; 9] = [
    Testo("posto d'ascolto", "listening position"),
    Testo("15 cm a sinistra", "15 cm to the left"),
    Testo("15 cm a destra", "15 cm to the right"),
    Testo("15 cm avanti", "15 cm forward"),
    Testo("15 cm indietro", "15 cm back"),
    Testo("10 cm più in alto", "10 cm higher"),
    Testo("10 cm più in basso", "10 cm lower"),
    Testo("avanti-sinistra, +5 cm", "front left, +5 cm"),
    Testo("avanti-destra, +5 cm", "front right, +5 cm"),
];

/// Spiegazione dei punti (al passaggio del mouse).
const POINTS_HELP: Testo = Testo(
    "Dove mettere il microfono\nPunto 1: il microfono dove stanno le orecchie, alla stessa altezza, puntato verso \
     l'alto (o verso il centro fra le casse se il file di calibrazione è per 0°). Gli altri punti si spostano dal \
     punto 1: sinistra/destra/avanti/indietro di 15 cm, su/giù di 10 cm, poi due diagonali in avanti (15 cm avanti e \
     15 di lato, 5 cm più in alto). «Avanti» = verso le casse. Il punto 1 pesa il doppio nel calcolo.",
    "Where to put the microphone\nPoint 1: the microphone where your ears are, at the same height, pointing up (or \
     at the centre between the speakers if the calibration file is for 0°). The other points are offsets from point \
     1: left/right/forward/back by 15 cm, up/down by 10 cm, then two forward diagonals (15 cm forward and 15 to the \
     side, 5 cm higher). «Forward» = towards the speakers. Point 1 counts double in the calculation.",
);

impl App {
    pub(super) fn reload_points(&mut self) {
        self.points.clear();
        for k in act_session::point_numbers(&self.dir) {
            if let Ok(p) = act_session::load_point(&self.dir, k) {
                self.points.push((k, p));
            }
        }
        self.noise = act_session::load_point(&self.dir.join(NOISE_DIR), 1).ok();
        self.reload_verif();
        // misure cambiate: i calcoli tenuti non valgono più
        self.cache.clear();
        self.start_background();
    }

    /// Ci sono le misure che servono a una variante con queste scelte.
    pub(super) fn has_source(&self, source: &str) -> bool {
        if source == "rumore" {
            self.noise.is_some()
        } else {
            !self.points.is_empty()
        }
    }

    /// Uscita e microfono predefiniti se il progetto non li ha: quelli dei punti già misurati,
    /// altrimenti i predefiniti del sistema. Non conta come modifica da salvare.
    pub(super) fn fill_defaults(&mut self) {
        let s = &mut self.m.system;
        if s.in_port.is_empty() {
            if let Some(d) = self.devices.iter().find(|d| d.name == s.input) {
                s.in_port = d.capture_ports().first().cloned().unwrap_or_default();
            }
        }
        if let Some((_, p)) = self.points.first() {
            if s.out.is_empty() {
                s.out = p.out.clone();
            }
            if s.input.is_empty() {
                s.input = p.input.clone();
                if let Some(d) = self.devices.iter().find(|d| d.name == p.input) {
                    s.in_port = d.capture_ports().first().cloned().unwrap_or_default();
                }
            }
        }
        if s.out.is_empty() {
            let def = self.devices.iter().find(|d| Some(&d.name) == self.def_sink.as_ref());
            if let Some(d) = def.or_else(|| self.devices.iter().find(|d| d.is_sink() && !names::is_act(&d.name))) {
                s.out = d.name.clone();
                s.channels = d.stereo_channels();
            }
        }
        if s.input.is_empty() {
            let def = self.devices.iter().find(|d| Some(&d.name) == self.def_source.as_ref());
            if let Some(d) = def.or_else(|| self.devices.iter().find(|d| d.is_source())) {
                s.input = d.name.clone();
                s.in_port = d.capture_ports().first().cloned().unwrap_or_default();
            }
        }
        self.sync_manifest(false);
    }

    pub(super) fn refresh_devices(&mut self) {
        match Job::spawn(Testo("dispositivi", "devices"), &["devices".into(), "--json".into()]) {
            Ok(j) => self.dev_job = Some(j),
            Err(e) => {
                self.dev_err = t!(
                    "act-engine non trovato o non avviabile: {e}",
                    "act-engine not found or cannot be started: {e}"
                )
            }
        }
    }

    pub(super) fn measure_args(&self, out: &str, save: &Path) -> Vec<String> {
        let c = &self.m.system;
        let mut a = vec![
            "measure".into(),
            "--out".into(),
            out.into(),
            "--channels".into(),
            c.channels.join(","),
            "--in".into(),
            c.input.clone(),
            "--level".into(),
            format!("{}", c.level),
            "--save".into(),
            save.display().to_string(),
        ];
        if !c.in_port.is_empty() {
            a.extend(["--in-port".into(), c.in_port.clone()]);
        }
        if !c.cal_file.is_empty() {
            a.extend(["--cal".into(), self.dir.join(&c.cal_file).display().to_string()]);
        }
        a
    }

    pub(super) fn start_measure(&mut self, k: usize, all: bool) {
        let mut a = self.measure_args(&self.m.system.out.clone(), &self.dir);
        a.extend(["--points".into(), self.m.system.points.to_string()]);
        if all {
            a.extend([
                "--start".into(),
                k.to_string(),
                "--pause".into(),
                format!("{}", self.m.system.pause),
            ]);
        } else {
            a.extend(["--only".into(), k.to_string()]);
        }
        match Job::spawn(Testo("misura", "measurement"), &a) {
            Ok(j) => {
                self.meas = Some((j, MeasKind::Points));
                self.status = t!("misura del punto {k} in corso…", "measuring point {k}…");
            }
            Err(e) => self.status = e,
        }
    }

    /// Misura col rumore marrone in movimento (`rumore/p1` del progetto).
    pub(super) fn start_noise_measure(&mut self) {
        let save = self.dir.join(NOISE_DIR).join("p1");
        let mut a = self.measure_args(&self.m.system.out.clone(), &save);
        a.extend(["--noise".into(), format!("{}", self.m.system.noise_secs)]);
        match Job::spawn(Testo("misura col rumore", "noise measurement"), &a) {
            Ok(j) => {
                self.meas = Some((j, MeasKind::Noise));
                self.status = tr!(
                    "misura col rumore in corso: muovi piano il microfono…",
                    "noise measurement running: move the microphone slowly…"
                )
                .into();
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn start_verif_measure(&mut self) {
        let Some(id) = self.playing_variant() else { return };
        let out = names::sink_of(&self.real_out());
        let vd = self.var_dir(&id).join("verifica");
        let _ = std::fs::remove_dir_all(&vd);
        let a = self.measure_args(&out, &vd);
        match Job::spawn(Testo("verifica", "check"), &a) {
            Ok(j) => {
                self.meas = Some((j, MeasKind::Verif(id)));
                self.status = tr!(
                    "misura di verifica in corso (attraverso la correzione)…",
                    "check measurement running (through the correction)…"
                )
                .into();
            }
            Err(e) => self.status = e,
        }
    }

    /// Scheda Misura: a sinistra impianto e punti, a destra le risposte misurate.
    pub(super) fn tab_misura(&mut self, ctx: &egui::Context) {
        side(ctx, "lato_misura", 414.0, |ui| {
            let busy = self.busy();
            self.system_form(ui, busy);
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            if self.m.system.kind == "rumore" {
                self.noise_panel(ui, busy);
            } else {
                self.points_panel(ui, busy);
            }
            if let Some((j, _)) = &mut self.meas {
                ui.horizontal(|ui| running_job(ui, j));
            }
            log_section(ui, "log_misura", tr!("Registro", "Log"), &self.meas_log, 150.0, true);
        });
        page(ctx, |ui| {
            if self.m.system.kind == "rumore" {
                if self.noise.is_none() {
                    stile::vuoto(
                        ui,
                        tr!("Ancora nessuna misura", "No measurement yet"),
                        tr!(
                            "Premi «Misura» e muovi piano il microfono",
                            "Press «Measure» and move the microphone slowly"
                        ),
                    );
                }
                self.noise_plot(ui);
            } else {
                self.points_plot(ui);
            }
        });
    }

    /// Impianto: tipo di misura, dispositivi, livello, calibrazione.
    fn system_form(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.add_enabled_ui(!busy, |ui| {
            stile::segmenti(
                ui,
                &mut self.m.system.kind,
                &[
                    (
                        "sweep".to_string(),
                        tr!("Sweep nei punti", "Sweep at points"),
                        tr!(
                            "Sweep in più punti (standard)\nMicrofono fermo in 5–9 punti, uno sweep per cassa in \
                             ogni punto: dà risposte all'impulso, ritardi, dispersione fra i punti e verifica.",
                            "Sweep at several points (standard)\nMicrophone still at 5–9 points, one sweep per \
                             speaker at each point: gives impulse responses, delays, spread between points and the \
                             check."
                        ),
                        None,
                    ),
                    (
                        "rumore".to_string(),
                        tr!("Rumore in movimento", "Moving-mic noise"),
                        NOISE_HELP.s(),
                        None,
                    ),
                ],
            );
        });
        ui.add_space(4.0);
        let (mut cal_pick, mut cal_clear, mut refresh) = (false, false, false);
        ui.horizontal(|ui| {
            stile::sezione(ui, tr!("Impianto", "System"), "");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                refresh = stile::icona(
                    ui,
                    !busy,
                    "⟲",
                    tr!(
                        "Aggiorna dispositivi\nRilegge uscite e microfoni collegati",
                        "Refresh devices\nReads the connected outputs and microphones again"
                    ),
                )
                .clicked();
            });
        });
        if !self.dev_err.is_empty() {
            stile::riga_errore(ui, &self.dev_err);
        }
        ui.add_enabled_ui(!busy, |ui| {
            let s = &mut self.m.system;
            let sinks: Vec<&Device> = self.devices.iter().filter(|d| d.is_sink()).collect();
            stile::riga(
                ui,
                tr!("Uscita", "Output"),
                tr!(
                    "Il dispositivo delle casse, non quello di ACT",
                    "The speakers' device, not the ACT one"
                ),
                |ui| {
                    if let Some(d) = device_combo(ui, "out", &sinks, &s.out) {
                        s.out = d.name.clone();
                        s.channels = d.stereo_channels();
                    }
                },
            );
            stile::riga(
                ui,
                tr!("Canali", "Channels"),
                tr!(
                    "Le casse da misurare: FL e FR per un 2.0",
                    "The speakers to measure: FL and FR for a 2.0"
                ),
                |ui| {
                    let avail = self
                        .devices
                        .iter()
                        .find(|d| d.name == s.out)
                        .map(|d| d.playback_channels())
                        .unwrap_or_default();
                    if avail.is_empty() {
                        ui.label(RichText::new(s.channels.join("  ")).weak()).aiuto(tr!(
                            "L'uscita del progetto non è collegata: canali dell'ultima volta",
                            "The project's output is not connected: channels from last time"
                        ));
                    }
                    ui.horizontal_wrapped(|ui| {
                        for ch in avail.iter().cloned() {
                            let mut on = s.channels.contains(&ch);
                            if ui.checkbox(&mut on, &ch).changed() {
                                if on {
                                    s.channels.push(ch.clone());
                                } else {
                                    s.channels.retain(|c| *c != ch);
                                }
                                s.channels
                                    .sort_by_key(|c| avail.iter().position(|o| o == c).unwrap_or(99));
                            }
                        }
                    });
                },
            );
            let srcs: Vec<&Device> = self.devices.iter().filter(|d| d.is_source()).collect();
            stile::riga(ui, tr!("Microfono", "Microphone"), "", |ui| {
                if let Some(d) = device_combo(ui, "in", &srcs, &s.input) {
                    s.input = d.name.clone();
                    s.in_port = d.capture_ports().first().cloned().unwrap_or_default();
                }
            });
            stile::riga(
                ui,
                tr!("Ingresso", "Input"),
                tr!(
                    "L'ingresso della scheda dov'è collegato il microfono",
                    "The interface input the microphone is connected to"
                ),
                |ui| {
                    let ports = self
                        .devices
                        .iter()
                        .find(|d| d.name == s.input)
                        .map(|d| d.capture_ports())
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("port")
                        .selected_text(s.in_port.clone())
                        .width(150.0)
                        .show_ui(ui, |ui| {
                            for p in ports {
                                ui.selectable_value(&mut s.in_port, p.clone(), p);
                            }
                        });
                },
            );
            stile::riga(
                ui,
                tr!("Calibrazione", "Calibration"),
                tr!(
                    "File di calibrazione del microfono (facoltativo)\nSenza, ACT non aumenta sopra 8 kHz e corregge \
                     al massimo fino a 16 kHz. Il file viene copiato nel progetto.",
                    "Microphone calibration file (optional)\nWithout it, ACT does not boost above 8 kHz and corrects \
                     up to 16 kHz at most. The file is copied into the project."
                ),
                |ui| {
                    let name = s.cal_file.strip_prefix("calibrazione/").unwrap_or(&s.cal_file);
                    cal_pick = ui
                        .button(tr!("Scegli…", "Choose…"))
                        .aiuto(tr!("Scegli il file di calibrazione", "Choose the calibration file"))
                        .clicked();
                    if name.is_empty() {
                        ui.label(RichText::new(tr!("nessuna", "none")).weak());
                    } else {
                        cal_clear = stile::icona(ui, true, "×", tr!("Togli la calibrazione", "Remove the calibration"))
                            .clicked();
                        ui.add(egui::Label::new(name).truncate());
                    }
                },
            );
            let (name, help) = if s.kind == "rumore" {
                (
                    tr!("Livello (picco)", "Level (peak)"),
                    tr!("Livello di picco del rumore", "Peak level of the noise"),
                )
            } else {
                (
                    tr!("Livello", "Level"),
                    tr!("Livello dello sweep", "Level of the sweep"),
                )
            };
            let help = t!(
                "{help}\nParti da −20 dBFS e alza il volume delle casse finché il segnale sul rumore (S/R) supera \
                 40–50 dB. Poi non toccare più il volume.",
                "{help}\nStart at −20 dBFS and raise the speaker volume until the signal-to-noise ratio (SNR) is \
                 above 40–50 dB. Then leave the volume alone."
            );
            stile::riga(ui, name, &help, |ui| {
                ui.add(
                    egui::Slider::new(&mut s.level, -40.0..=-3.0)
                        .suffix(" dBFS")
                        .step_by(1.0),
                )
                .aiuto(&help);
            });
            if s.kind == "rumore" {
                let help = tr!(
                    "Rumore per cassa\nIl tempo per muovere il microfono in tutta la zona d'ascolto",
                    "Noise per speaker\nThe time to move the microphone around the whole listening area"
                );
                stile::riga(ui, tr!("Durata", "Duration"), help, |ui| {
                    ui.add(
                        egui::Slider::new(&mut s.noise_secs, 5.0..=60.0)
                            .suffix(" s")
                            .step_by(1.0),
                    )
                    .aiuto(help);
                });
            } else {
                stile::riga(ui, tr!("Punti", "Points"), POINTS_HELP.s(), |ui| {
                    ui.add(egui::DragValue::new(&mut s.points).range(1..=20)).aiuto(tr!(
                        "Quanti punti misurare: meglio 5–9",
                        "How many points to measure: 5–9 is best"
                    ));
                });
                let help = tr!(
                    "Pausa fra i punti\nNella misura di seguito: il tempo per spostare il microfono dopo le due note",
                    "Pause between points\nWhen measuring in sequence: the time to move the microphone after the two \
                     notes"
                );
                stile::riga(ui, tr!("Pausa", "Pause"), help, |ui| {
                    ui.add(egui::Slider::new(&mut s.pause, 0.0..=60.0).suffix(" s").step_by(1.0))
                        .aiuto(help);
                });
            }
        });
        if refresh {
            self.refresh_devices();
        }
        if cal_pick {
            self.pick(PickKind::CalFile, self.settings.cal_dir.clone());
        }
        if cal_clear {
            self.clear_cal_file();
        }
    }

    /// Elenco dei punti: dove mettere il microfono, segnale sul rumore, misura.
    fn points_panel(&mut self, ui: &mut egui::Ui, busy: bool) {
        stile::sezione(ui, tr!("Punti", "Points"), POINTS_HELP.s());
        let n = self.m.system.points;
        // il prossimo da misurare è in evidenza
        let next = (1..=n).find(|k| !self.points.iter().any(|(j, _)| j == k));
        let regole = MEASURE_HELP.s();
        let mut act: Option<(usize, bool)> = None;
        let mut next_w = 0.0;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for k in 1..=n {
                let p = self.points.iter().find(|(j, _)| *j == k).map(|(_, p)| p);
                ui.horizontal(|ui| {
                    let hint = if n <= 9 {
                        POINT_HINTS.get(k - 1).map_or("", |t| t.s())
                    } else {
                        ""
                    };
                    cell(ui, 14.0, RichText::new(format!("{k}")).strong());
                    cell(ui, 116.0, RichText::new(hint).small().weak()).aiuto(POINTS_HELP.s());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if k < n {
                            let help = tr!(
                                "Misura di seguito\nDa questo punto all'ultimo, uno dopo l'altro: due note = sposta \
                                 il microfono, tre note = finito.",
                                "Measure in sequence\nFrom this point to the last, one after the other: two notes = \
                                 move the microphone, three notes = done."
                            );
                            let help = format!("{help} {regole}");
                            let r = stile::suona(ui, !busy, "»", stile::Peso::Leggero, &help, &help);
                            if r.clicked() {
                                act = Some((k, true));
                            }
                            next_w = r.rect.width();
                        } else {
                            // allineamento con le righe sopra
                            ui.add_space(next_w + ui.spacing().item_spacing.x);
                        }
                        let (text, look) = if next == Some(k) {
                            (tr!("Misura", "Measure"), stile::Peso::Principale)
                        } else if p.is_some() {
                            (tr!("Rifai", "Redo"), stile::Peso::Leggero)
                        } else {
                            (tr!("Misura", "Measure"), stile::Peso::Leggero)
                        };
                        let help = t!("Misura il punto {k}\n{regole}", "Measure point {k}\n{regole}");
                        if stile::suona(ui, !busy, text, look, &help, &help).clicked() {
                            act = Some((k, false));
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| match p {
                            Some(p) => snr_label(ui, p),
                            None => {
                                ui.label(stile::tenue("–"));
                            }
                        });
                    });
                });
            }
        });
        if let Some((k, all)) = act {
            self.start_measure(k, all);
        }
    }

    /// Grafico dei punti misurati.
    fn points_plot(&mut self, ui: &mut egui::Ui) {
        let chs: Vec<String> = self
            .points
            .first()
            .map(|(_, p)| p.channels.iter().map(|(c, _)| c.clone()).collect())
            .unwrap_or_default();
        if chs.is_empty() {
            stile::vuoto(
                ui,
                tr!("Ancora nessuna misura", "No measurement yet"),
                tr!(
                    "Metti il microfono al posto d'ascolto e misura il punto 1",
                    "Put the microphone at the listening position and measure point 1"
                ),
            );
            return;
        }
        plot_head(
            ui,
            tr!("Risposte misurate", "Measured responses"),
            &chs,
            &mut self.plot_ch,
        );
        let g = grid();
        let mut curves = Vec::new();
        for (i, (k, p)) in self.points.iter().enumerate() {
            if let Some((_, m)) = p.channels.get(self.plot_ch) {
                if m.arrival.is_some() {
                    let c = Curve::new(
                        t!("punto {k}", "point {k}"),
                        SERIES[i % SERIES.len()],
                        g,
                        &smooth(&m.mag, 6.0),
                    );
                    curves.push(if *k == 1 { c.width(2.5) } else { c });
                }
            }
        }
        freq_plot(ui, "misure", ui.available_height().max(260.0), &curves, None);
    }

    /// Misura col rumore in movimento: durata, esito, avvio.
    fn noise_panel(&mut self, ui: &mut egui::Ui, busy: bool) {
        let regole = MEASURE_HELP.s();
        stile::sezione(ui, tr!("Rumore in movimento", "Moving-mic noise"), NOISE_HELP.s());
        let n = self.m.system.channels.len();
        ui.horizontal(|ui| {
            let (label, look) = if self.noise.is_some() {
                (tr!("Rifai", "Redo"), stile::Peso::Normale)
            } else {
                (tr!("Misura", "Measure"), stile::Peso::Principale)
            };
            let help = t!(
                "Parte il rumore, una cassa alla volta\nMuovi piano il microfono finché suona; alla fine tre note. \
                 {regole}",
                "The noise starts, one speaker at a time\nMove the microphone slowly as long as it plays; three \
                 notes at the end. {regole}"
            );
            if stile::suona(ui, !busy, label, look, &help, &help).clicked() {
                self.start_noise_measure();
            }
            match &self.noise {
                Some(p) => snr_label(ui, p),
                None => {
                    ui.label(RichText::new(tr!("non ancora misurato", "not measured yet")).weak());
                }
            }
        });
        ui.label(stile::tenue(t!(
            "{:.0} s per cassa, {n} casse: circa {:.0} s",
            "{:.0} s per speaker, {n} speakers: about {:.0} s",
            self.m.system.noise_secs,
            n as f64 * (self.m.system.noise_secs + act_core::noise::GAP) + 1.5
        )));
    }

    /// Grafico della misura col rumore: per canale la risposta in movimento, il rumore di fondo
    /// e, se ci sono, la media dei punti con lo sweep (per confronto).
    pub(super) fn noise_plot(&mut self, ui: &mut egui::Ui) {
        let Some(p) = &self.noise else { return };
        let chs: Vec<String> = p.channels.iter().map(|(c, _)| c.clone()).collect();
        if chs.is_empty() {
            return;
        }
        plot_head(
            ui,
            tr!("Risposta col rumore in movimento", "Response with moving-mic noise"),
            &chs,
            &mut self.plot_ch,
        );
        let g = grid();
        let (name, m) = &p.channels[self.plot_ch];
        let main = smooth(&m.mag, 6.0);
        // scala dalla risposta: il rumore di fondo si vede solo se è nei 70 dB sotto
        let top = main.iter().cloned().fold(f64::MIN, f64::max).max(-150.0);
        let range = ((top / 10.0).ceil() * 10.0 - 70.0, (top / 10.0).ceil() * 10.0 + 10.0);
        let mut curves =
            vec![Curve::new(tr!("rumore in movimento", "moving-mic noise"), SERIES[0], g, &main).width(2.5)];
        if !m.noise.is_empty() {
            let nf: Vec<f64> = smooth(&m.noise, 3.0).iter().map(|v| v.max(range.0 - 5.0)).collect();
            curves.push(
                Curve::new(
                    tr!("rumore di fondo", "background noise"),
                    stile::curva_grezza(ui),
                    g,
                    &nf,
                )
                .width(1.0),
            );
        }
        // media in potenza dei punti con lo sweep, se ci sono
        let mags: Vec<&Vec<f64>> = self
            .points
            .iter()
            .filter_map(|(_, q)| q.channels.iter().find(|(c, _)| c == name).map(|(_, x)| x))
            .filter(|x| x.arrival.is_some())
            .map(|x| &x.mag)
            .collect();
        if !mags.is_empty() {
            let avg: Vec<f64> = (0..g.len())
                .map(|k| {
                    let s: f64 = mags.iter().map(|v| 10f64.powf(v[k] / 10.0)).sum();
                    10.0 * (s / mags.len() as f64).log10()
                })
                .collect();
            curves.push(
                Curve::new(
                    t!(
                        "media dei {} punti con lo sweep",
                        "average of the {} sweep points",
                        mags.len()
                    ),
                    SERIES[2],
                    g,
                    &smooth(&avg, 6.0),
                )
                .dashed()
                .width(1.5),
            );
        }
        freq_plot(
            ui,
            "misura-rumore",
            ui.available_height().max(260.0),
            &curves,
            Some(range),
        );
    }
}

/// Titolo di un grafico delle misure e scelta del canale.
fn plot_head(ui: &mut egui::Ui, title: &str, chs: &[String], sel: &mut usize) {
    *sel = (*sel).min(chs.len() - 1);
    ui.horizontal(|ui| {
        stile::sezione(ui, title, "");
        channel_picker(ui, sel, chs);
        ui.label(stile::tenue(tr!("1/6 di ottava", "1/6 octave")));
    });
    ui.add_space(4.0);
}

/// Testo in una cella di larghezza fissa, tagliato se non ci sta.
fn cell(ui: &mut egui::Ui, w: f32, t: RichText) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(w, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(w);
            ui.add(egui::Label::new(t).truncate())
        },
    )
    .inner
}

/// Tendina dei dispositivi: la descrizione, e il nome di sistema nel popup (o accanto, se due
/// dispositivi hanno la stessa descrizione). Restituisce quello scelto.
fn device_combo<'a>(ui: &mut egui::Ui, id: &str, list: &[&'a Device], cur: &str) -> Option<&'a Device> {
    let text = |d: &Device| {
        if list.iter().filter(|x| x.description == d.description).count() > 1 {
            format!("{} ({})", d.description, d.name)
        } else {
            d.description.clone()
        }
    };
    let shown = list.iter().find(|d| d.name == cur).map_or(cur.to_string(), |d| text(d));
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(ui.available_width())
        .truncate()
        .show_ui(ui, |ui| {
            for d in list {
                if ui.selectable_label(d.name == cur, text(d)).aiuto(&d.name).clicked() {
                    picked = Some(*d);
                }
            }
        });
    if !cur.is_empty() {
        r.response.aiuto(cur);
    }
    picked
}

/// Scelta del canale da mostrare in un grafico.
pub(super) fn channel_picker(ui: &mut egui::Ui, sel: &mut usize, names: &[String]) {
    let items: Vec<stile::Voce<usize>> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (i, n.as_str(), "", None))
        .collect();
    stile::segmenti(ui, sel, &items);
}

/// Rapporto segnale/rumore di una misura, canale per canale; colorato se è basso.
fn snr_label(ui: &mut egui::Ui, p: &PointFile) {
    let one = |(c, m): &(String, act_core::ChannelMeas)| match m.arrival {
        None => t!("{c} muto", "{c} silent"),
        Some(_) => format!("{c} {:.0}", m.snr),
    };
    let all = p.channels.iter().map(one).collect::<Vec<_>>();
    let mute = p.channels.iter().any(|(_, m)| m.arrival.is_none());
    let low = p.channels.iter().any(|(_, m)| m.snr < 30.0);
    // se qualcosa non va si scrivono solo i canali da guardare; con tanti canali buoni il peggiore
    let bad: Vec<String> = p
        .channels
        .iter()
        .filter(|(_, m)| m.arrival.is_none() || m.snr < 30.0)
        .map(one)
        .collect();
    let short = if !bad.is_empty() {
        bad.join("  ")
    } else if all.len() <= 2 {
        all.join("  ")
    } else {
        p.channels
            .iter()
            .min_by(|(_, a), (_, b)| a.snr.total_cmp(&b.snr))
            .map(one)
            .unwrap_or_default()
    };
    let list = format!("{} dB", all.join("  "));
    if mute || low {
        let head = if mute {
            tr!("Nessun segnale", "No signal")
        } else {
            tr!("Segnale debole", "Weak signal")
        };
        ui.add(egui::Label::new(RichText::new(format!("⚠ {short}")).small().color(stile::avviso(ui))).truncate())
            .aiuto(&t!(
                "{head}\nSegnale sul rumore: {list}. Alza il volume delle casse o controlla i collegamenti.",
                "{head}\nSignal-to-noise ratio: {list}. Raise the speaker volume or check the connections."
            ));
    } else {
        ui.add(egui::Label::new(RichText::new(format!("{short} dB")).small()).truncate())
            .aiuto(&t!(
                "Segnale sul rumore (S/R)\n{list}. Sopra 40–50 dB va bene.",
                "Signal-to-noise ratio (SNR)\n{list}. Above 40–50 dB is fine."
            ));
    }
}

/// Misura in corso: da quanto, e il pulsante per fermarla.
pub(super) fn running_job(ui: &mut egui::Ui, j: &mut Job) {
    ui.spinner();
    ui.label(t!(
        "{} in corso ({:.0} s)",
        "{} running ({:.0} s)",
        j.label.s(),
        j.started.elapsed().as_secs_f64()
    ));
    if ui
        .button(tr!("⏹ Ferma", "⏹ Stop"))
        .aiuto(tr!("Interrompe la misura", "Stops the measurement"))
        .clicked()
    {
        j.stop();
    }
}
