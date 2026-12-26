//! Scheda Misura: dispositivi, punti, rumore in movimento.

use super::*;

/// Disposizione dei punti (schema "scrivania" di RoomCurve): spostamenti dal posto d'ascolto.
const POINT_HINTS: [&str; 9] = [
    "posto d'ascolto",
    "15 cm a sinistra",
    "15 cm a destra",
    "15 cm avanti",
    "15 cm indietro",
    "10 cm più in alto",
    "10 cm più in basso",
    "avanti-sinistra, +5 cm",
    "avanti-destra, +5 cm",
];

/// Spiegazione dei punti (al passaggio del mouse).
const POINTS_HELP: &str = "Punto 1: il microfono dove stanno le orecchie, alla stessa altezza, puntato verso l'alto \
(o verso il centro fra le casse se il file di calibrazione è per 0°). Gli altri punti si spostano dal punto 1: \
sinistra/destra/avanti/indietro di 15 cm, su/giù di 10 cm, poi due diagonali in avanti (15 cm avanti e 15 di lato, \
5 cm più in alto). «Avanti» = verso le casse. Il punto 1 pesa il doppio nel calcolo.";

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
        match Job::spawn("dispositivi", &["devices".into(), "--json".into()]) {
            Ok(j) => self.dev_job = Some(j),
            Err(e) => self.dev_err = format!("act-engine non trovato o non avviabile: {e}"),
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
        match Job::spawn("misura", &a) {
            Ok(j) => {
                self.meas = Some((j, MeasKind::Points));
                self.status = format!("misura del punto {k} in corso…");
            }
            Err(e) => self.status = e,
        }
    }

    /// Misura col rumore marrone in movimento (`rumore/p1` del progetto).
    pub(super) fn start_noise_measure(&mut self) {
        let save = self.dir.join(NOISE_DIR).join("p1");
        let mut a = self.measure_args(&self.m.system.out.clone(), &save);
        a.extend(["--noise".into(), format!("{}", self.m.system.noise_secs)]);
        match Job::spawn("misura col rumore", &a) {
            Ok(j) => {
                self.meas = Some((j, MeasKind::Noise));
                self.status = "misura col rumore in corso: muovi piano il microfono…".into();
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
        match Job::spawn("verifica", &a) {
            Ok(j) => {
                self.meas = Some((j, MeasKind::Verif(id)));
                self.status = "misura di verifica in corso (attraverso la correzione)…".into();
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn tab_misura(&mut self, ui: &mut egui::Ui) {
        let busy = self.busy();
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.heading("Impianto");
            if !self.dev_err.is_empty() {
                ui.colored_label(Color32::RED, &self.dev_err);
            }
            let mut cal_pick = false;
            let mut cal_clear = false;
            let mut refresh = false;
            ui.add_enabled_ui(!busy, |ui| {
                let s = &mut self.m.system;
                egui::Grid::new("imp").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    ui.label("Uscita (casse)");
                    let sinks: Vec<&Device> = self.devices.iter().filter(|d| d.is_sink()).collect();
                    let cur = sinks
                        .iter()
                        .find(|d| d.name == s.out)
                        .map_or(s.out.clone(), |d| format!("{} ({})", d.description, d.name));
                    egui::ComboBox::from_id_salt("out").selected_text(cur).width(330.0).show_ui(ui, |ui| {
                        for d in &sinks {
                            if ui
                                .selectable_label(d.name == s.out, format!("{} ({})", d.description, d.name))
                                .clicked()
                            {
                                s.out = d.name.clone();
                                s.channels = d.stereo_channels();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Canali");
                    ui.horizontal(|ui| {
                        let avail = self
                            .devices
                            .iter()
                            .find(|d| d.name == s.out)
                            .map(|d| d.playback_channels())
                            .unwrap_or_default();
                        for ch in avail.iter().cloned() {
                            let mut on = s.channels.contains(&ch);
                            if ui.checkbox(&mut on, &ch).changed() {
                                if on {
                                    s.channels.push(ch.clone());
                                } else {
                                    s.channels.retain(|c| *c != ch);
                                }
                                s.channels.sort_by_key(|c| avail.iter().position(|o| o == c).unwrap_or(99));
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Microfono");
                    let srcs: Vec<&Device> = self.devices.iter().filter(|d| d.is_source()).collect();
                    let cur = srcs
                        .iter()
                        .find(|d| d.name == s.input)
                        .map_or(s.input.clone(), |d| format!("{} ({})", d.description, d.name));
                    egui::ComboBox::from_id_salt("in").selected_text(cur).width(330.0).show_ui(ui, |ui| {
                        for d in &srcs {
                            if ui
                                .selectable_label(d.name == s.input, format!("{} ({})", d.description, d.name))
                                .clicked()
                            {
                                s.input = d.name.clone();
                                s.in_port = d.capture_ports().first().cloned().unwrap_or_default();
                            }
                        }
                    });
                    ui.end_row();

                    ui.label("Ingresso del microfono");
                    let ports = self
                        .devices
                        .iter()
                        .find(|d| d.name == s.input)
                        .map(|d| d.capture_ports())
                        .unwrap_or_default();
                    egui::ComboBox::from_id_salt("port").selected_text(s.in_port.clone()).show_ui(ui, |ui| {
                        for p in ports {
                            ui.selectable_value(&mut s.in_port, p.clone(), p);
                        }
                    });
                    ui.end_row();

                    ui.label(if s.kind == "rumore" { "Livello del rumore (picco)" } else { "Livello dello sweep" });
                    ui.add(egui::Slider::new(&mut s.level, -40.0..=-3.0).suffix(" dBFS").step_by(1.0));
                    ui.end_row();

                    ui.label("Calibrazione microfono");
                    ui.horizontal(|ui| {
                        let name = s.cal_file.strip_prefix("calibrazione/").unwrap_or(&s.cal_file);
                        if name.is_empty() {
                            ui.label(RichText::new("nessuna").weak());
                        } else {
                            ui.label(name).on_hover_text("copiata dentro il progetto");
                        }
                        if ui.button("Scegli…").clicked() {
                            cal_pick = true;
                        }
                        if !s.cal_file.is_empty() && ui.button("✕").on_hover_text("senza calibrazione").clicked() {
                            cal_clear = true;
                        }
                    });
                    ui.end_row();

                    if s.kind == "rumore" {
                        ui.label("Rumore per cassa");
                        ui.add(egui::Slider::new(&mut s.noise_secs, 5.0..=60.0).suffix(" s").step_by(1.0))
                            .on_hover_text("tempo per muovere il microfono in tutta la zona d'ascolto");
                        ui.end_row();
                    } else {
                        ui.label("Punti");
                        ui.add(egui::DragValue::new(&mut s.points).range(1..=20));
                        ui.end_row();

                        ui.label("Pausa fra i punti");
                        ui.add(egui::Slider::new(&mut s.pause, 0.0..=60.0).suffix(" s").step_by(1.0))
                            .on_hover_text("per \"misura di seguito\": tempo per spostare il microfono dopo le due note");
                        ui.end_row();
                    }
                });
                if ui.button("Aggiorna dispositivi").clicked() {
                    refresh = true;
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
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Durante la misura non far suonare altro su quell'uscita e non toccare il volume: il volume \
                     dell'uscita entra nella misura (ACT lo registra e avvisa se cambia). Parti basso (−20 dBFS) e \
                     alza il volume delle casse finché il segnale sul rumore supera 40–50 dB.",
                )
                .small(),
            );

            let ui = &mut cols[1];
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Tipo di misura").strong());
                ui.add_enabled_ui(!busy, |ui| {
                    ui.selectable_value(&mut self.m.system.kind, "sweep".into(), "Sweep in più punti (standard)")
                        .on_hover_text("microfono fermo in 5–9 punti, uno sweep per cassa in ogni punto: risposte all'impulso, ritardi, dispersione fra i punti, verifica");
                    ui.selectable_value(&mut self.m.system.kind, "rumore".into(), "Rumore marrone in movimento")
                        .on_hover_text(NOISE_HELP);
                });
            });
            ui.add_space(4.0);
            if self.m.system.kind == "rumore" {
                self.noise_panel(ui, busy);
                log_view(ui, "log_misura", &self.meas_log, 150.0);
                return;
            }
            ui.heading("Punti").on_hover_text(POINTS_HELP);
            ui.label(RichText::new("Passa col mouse sul titolo o sui punti per la disposizione.").small().weak());
            let n = self.m.system.points;
            let mut act: Option<(usize, bool)> = None;
            egui::Grid::new("punti").striped(true).num_columns(4).show(ui, |ui| {
                for k in 1..=n {
                    let p = self.points.iter().find(|(j, _)| *j == k).map(|(_, p)| p);
                    ui.label(RichText::new(format!("{k}")).strong());
                    let hint = if n <= 9 { POINT_HINTS.get(k - 1).copied().unwrap_or("") } else { "" };
                    ui.label(RichText::new(hint).small()).on_hover_text(POINTS_HELP);
                    match p {
                        Some(p) => {
                            snr_label(ui, p, "✔ S/R");
                        }
                        None => {
                            ui.label("—");
                        }
                    }
                    let done = p.is_some();
                    ui.horizontal(|ui| {
                        ui.add_enabled_ui(!busy, |ui| {
                            if ui.button(if done { "Rifai" } else { "Misura" }).clicked() {
                                act = Some((k, false));
                            }
                            if k < n
                                && ui
                                    .small_button("di seguito")
                                    .on_hover_text("misura da questo punto all'ultimo, con la pausa per spostare il microfono")
                                    .clicked()
                            {
                                act = Some((k, true));
                            }
                        });
                    });
                    ui.end_row();
                }
            });
            if let Some((k, all)) = act {
                self.start_measure(k, all);
            }
            if let Some((j, _)) = &mut self.meas {
                ui.horizontal(|ui| running_job(ui, j));
            }
            log_view(ui, "log_misura", &self.meas_log, 150.0);
        });

        ui.separator();
        // grafico delle misure
        if self.m.system.kind == "rumore" {
            self.noise_plot(ui);
            return;
        }
        let chs: Vec<String> = self
            .points
            .first()
            .map(|(_, p)| p.channels.iter().map(|(c, _)| c.clone()).collect())
            .unwrap_or_default();
        if chs.is_empty() {
            return;
        }
        self.plot_ch = self.plot_ch.min(chs.len() - 1);
        ui.horizontal(|ui| {
            ui.label("Risposte misurate (1/6 di ottava):");
            for (i, c) in chs.iter().enumerate() {
                ui.selectable_value(&mut self.plot_ch, i, c);
            }
        });
        let g = grid();
        let mut curves = Vec::new();
        for (i, (k, p)) in self.points.iter().enumerate() {
            if let Some((_, m)) = p.channels.get(self.plot_ch) {
                if m.arrival.is_some() {
                    let c = Curve::new(format!("punto {k}"), SERIES[i % SERIES.len()], g, &smooth(&m.mag, 6.0));
                    curves.push(if *k == 1 { c.width(2.5) } else { c });
                }
            }
        }
        freq_plot(ui, "misure", ui.available_height().max(220.0), &curves, None);
    }

    /// Pannello della misura col rumore (scheda Misura, colonna destra).
    pub(super) fn noise_panel(&mut self, ui: &mut egui::Ui, busy: bool) {
        ui.heading("Rumore marrone in movimento").on_hover_text(NOISE_HELP);
        ui.label(RichText::new(NOISE_HELP).small());
        ui.add_space(4.0);
        let n = self.m.system.channels.len();
        ui.label(format!(
            "Durata: {:.0} s per cassa, {} casse: circa {:.0} s in tutto. Alla fine tre note.",
            self.m.system.noise_secs,
            n,
            n as f64 * (self.m.system.noise_secs + act_core::noise::GAP) + 1.5
        ));
        match &self.noise {
            Some(p) => {
                snr_label(ui, p, "✔ misurato, S/R");
            }
            None => {
                ui.label("non ancora misurato");
            }
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!busy, |ui| {
                let label = if self.noise.is_some() { "Rifai" } else { "Misura" };
                if ui.button(RichText::new(label).strong()).clicked() {
                    self.start_noise_measure();
                }
            });
            if let Some((j, _)) = &mut self.meas {
                running_job(ui, j);
            }
        });
    }

    /// Grafico della misura col rumore: per canale la risposta in movimento, il rumore di fondo
    /// e, se ci sono, la media dei punti con lo sweep (per confronto).
    pub(super) fn noise_plot(&mut self, ui: &mut egui::Ui) {
        let Some(p) = &self.noise else { return };
        let chs: Vec<String> = p.channels.iter().map(|(c, _)| c.clone()).collect();
        if chs.is_empty() {
            return;
        }
        self.plot_ch = self.plot_ch.min(chs.len() - 1);
        ui.horizontal(|ui| {
            ui.label("Risposta col rumore in movimento (1/6 di ottava):");
            for (i, c) in chs.iter().enumerate() {
                ui.selectable_value(&mut self.plot_ch, i, c);
            }
        });
        let g = grid();
        let (name, m) = &p.channels[self.plot_ch];
        let main = smooth(&m.mag, 6.0);
        // scala dalla risposta: il rumore di fondo si vede solo se è nei 70 dB sotto
        let top = main.iter().cloned().fold(f64::MIN, f64::max).max(-150.0);
        let range = ((top / 10.0).ceil() * 10.0 - 70.0, (top / 10.0).ceil() * 10.0 + 10.0);
        let mut curves = vec![Curve::new("rumore in movimento", SERIES[0], g, &main).width(2.5)];
        if !m.noise.is_empty() {
            let nf: Vec<f64> = smooth(&m.noise, 3.0).iter().map(|v| v.max(range.0 - 5.0)).collect();
            curves.push(Curve::new("rumore di fondo", Color32::from_gray(110), g, &nf).width(1.0));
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
                    format!("media dei {} punti con lo sweep", mags.len()),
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
            ui.available_height().max(220.0),
            &curves,
            Some(range),
        );
    }
}

/// Rapporto segnale/rumore di una misura, canale per canale; colorato se è basso.
pub(super) fn snr_label(ui: &mut egui::Ui, p: &PointFile, head: &str) {
    let one = |(c, m): &(String, act_core::ChannelMeas)| match m.arrival {
        None => format!("{c} muto"),
        Some(_) => format!("{c} {:.0} dB", m.snr),
    };
    let txt = format!("{head} {}", p.channels.iter().map(one).collect::<Vec<_>>().join("  "));
    if p.channels.iter().any(|(_, m)| m.arrival.is_none() || m.snr < 30.0) {
        ui.colored_label(WARN, txt)
            .on_hover_text("segnale debole o assente: alza il volume delle casse o controlla i collegamenti");
    } else {
        ui.label(txt);
    }
}

/// Misura in corso: da quanto, e il pulsante per fermarla.
pub(super) fn running_job(ui: &mut egui::Ui, j: &mut Job) {
    ui.spinner();
    ui.label(format!(
        "{} in corso ({:.0} s)",
        j.label,
        j.started.elapsed().as_secs_f64()
    ));
    if ui.button("Ferma").clicked() {
        j.stop();
    }
}
