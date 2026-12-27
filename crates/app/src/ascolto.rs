//! Ascolto delle varianti: engine proprio o servizio.

use super::*;

impl App {
    /// Uscita vera per l'engine (se il progetto misura il sink di ACT, quella dietro).
    pub(super) fn real_out(&self) -> String {
        let o = &self.m.system.out;
        names::target_of(o).unwrap_or(o).to_string()
    }

    /// Variante che suona ora (None: «senza correzione»).
    pub(super) fn playing_variant(&self) -> Option<String> {
        (!self.bypass).then(|| self.m.playing.clone())
    }

    /// Profilo salvato di una variante.
    pub(super) fn load_profile(&self, id: &str) -> Option<act_dsp::Profile> {
        files::load_profile(&self.var_dir(id).join("profilo.json")).ok()
    }

    /// Copia nel profilo attivo dell'uscita quello della variante attiva (o il bypass). Tutte le
    /// varianti e il bypass sono allo stesso volume percepito sulla media misurata, con i picchi
    /// sotto 0 dB (così l'engine non toglie margini diversi): passare dall'una all'altra non premia
    /// la più forte.
    pub(super) fn apply_active(&mut self) -> Result<(), String> {
        use act_session::listen::{match_levels, shifted};
        let a = self.load_profile(&self.m.playing).ok_or_else(|| {
            tr!(
                "quella variante non è ancora calcolata",
                "that variant has not been calculated yet"
            )
            .to_string()
        })?;
        let others: Vec<act_dsp::Profile> = self
            .m
            .variants
            .iter()
            .filter(|v| v.id != self.m.playing)
            .filter_map(|v| self.load_profile(&v.id))
            .filter(|p| p.outputs == a.outputs)
            .collect();
        let off = bypass_profile(&a, 0.0);
        let mut list = vec![&a, &off];
        list.extend(others.iter());
        let d = match_levels(&list, &self.measured_means());
        let k = usize::from(self.bypass);
        let q = match &d {
            Some(d) => shifted(list[k], d[k]),
            None => list[k].clone(),
        };
        self.ab_levels = d.map(|d| d[..2].to_vec());
        let t = q.to_json();
        let out = if self.engine.is_some() {
            self.engine_target.clone()
        } else {
            self.real_out()
        };
        let dst = paths::active_profile(&out);
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        files::write_atomic(&dst, &t)?;
        let info = serde_json::json!({
            "uscita": out, "progetto": self.project_key(), "variante": self.m.playing,
            "nome": self.variant_label(&self.m.playing), "bypass": self.bypass,
        });
        files::write_atomic(
            &paths::active_info(&out),
            serde_json::to_string_pretty(&info).unwrap_or_default(),
        )?;
        self.out_info = Some(info);
        Ok(())
    }

    /// Con l'engine acceso: riscrive il profilo attivo (variante, bypass o volumi cambiati).
    pub(super) fn reapply(&mut self) {
        if self.listening() {
            if let Err(e) = self.apply_active() {
                self.status = e;
            }
        }
    }

    /// Doppio clic su una variante: diventa quella che suona (l'engine parte se è spento).
    pub(super) fn activate(&mut self, id: &str) {
        if !self.has_profile(id) {
            self.status = tr!(
                "quella variante non ha ancora un profilo: «Calcola»",
                "that variant has no profile yet: «Calculate»"
            )
            .into();
            return;
        }
        self.m.playing = id.to_string();
        self.bypass = false;
        if self.engine.is_some() {
            self.reapply();
            return;
        }
        // servizio acceso: basta scrivere il profilo dell'uscita, lo applica lui
        if self.service.is_some() {
            match self.apply_active() {
                Ok(()) => {
                    self.status = t!(
                        "«{}» in ascolto su «ACT – {}» (servizio)",
                        "«{}» playing on «ACT – {}» (service)",
                        self.variant_label(id),
                        self.real_out()
                    )
                }
                Err(e) => self.status = e,
            }
            return;
        }
        let target = self.real_out();
        if self.devices.iter().any(|x| x.name == names::sink_of(&target)) {
            self.status = t!(
                "su {target} c'è già un engine di ACT avviato da un'altra parte: chiudilo prima di ascoltare da qui",
                "an ACT engine started elsewhere is already running on {target}: close it before playing from here"
            );
            return;
        }
        self.start_engine();
    }

    pub(super) fn start_engine(&mut self) {
        if let Err(e) = self.apply_active() {
            self.status = e;
            return;
        }
        let target = self.real_out();
        let a = vec![
            "--target".into(),
            target.clone(),
            "--channels".into(),
            self.m.system.channels.join(","),
            "--profile".into(),
            paths::active_profile(&target).display().to_string(),
        ];
        match Job::spawn(Testo("engine", "engine"), &a) {
            Ok(j) => {
                self.engine = Some(j);
                self.engine_target = target;
                self.status = tr!("engine di correzione avviato", "correction engine started").into();
            }
            Err(e) => self.status = e,
        }
    }

    /// Rilegge lo stato del servizio e il file .info dell'uscita (al massimo una volta al secondo).
    pub(super) fn refresh_service(&mut self) {
        if self.service_check.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.service_check = Some(std::time::Instant::now());
        let up = paths::service_running();
        let status = std::fs::read_to_string(paths::service_status())
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .filter(|_| up);
        self.easyeffects = match &status {
            Some(v) => v["easyeffects"].as_bool().unwrap_or(false),
            None => self.devices.iter().any(|d| d.name == "easyeffects_sink"),
        };
        self.service = status.map(|v| {
            v["uscite"]
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default()
        });
        self.out_info = std::fs::read_to_string(paths::active_info(&self.real_out()))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok());
    }

    /// Il servizio sta suonando sull'uscita del progetto un profilo di questo progetto.
    pub(super) fn ours(&self) -> bool {
        self.service.is_some()
            && self.engine.is_none()
            && self
                .out_info
                .as_ref()
                .is_some_and(|i| i["progetto"].as_str() == Some(self.project_key().as_str()))
            && paths::active_profile(&self.real_out()).is_file()
    }

    /// C'è un ascolto da tenere aggiornato: l'engine della GUI o il servizio con un profilo nostro.
    pub(super) fn listening(&self) -> bool {
        self.engine.is_some() || self.ours()
    }

    /// Toglie ACT dall'uscita del progetto (servizio): il servizio ferma quell'uscita e i suoni
    /// tornano al dispositivo.
    pub(super) fn release_output(&mut self) {
        let out = self.real_out();
        let _ = std::fs::remove_file(paths::active_profile(&out));
        let _ = std::fs::remove_file(paths::active_info(&out));
        self.out_info = None;
        self.status = t!("ACT tolto da {out}", "ACT removed from {out}");
    }

    /// Ascolto (sopra l'elenco delle varianti): cosa suona, bypass, ferma, servizio.
    pub(super) fn listen_box(&mut self, ui: &mut egui::Ui) {
        let target = self.real_out();
        let idle = self.engine.is_none() && self.service.is_none();
        let help = if self.service.is_some() && self.engine.is_none() {
            t!(
                "Ascolto\nDoppio clic su una variante per metterla in ascolto su «ACT – {target}». Con {target} come \
                 uscita predefinita del sistema i suoni passano da soli dalla correzione.",
                "Playback\nDouble click a variant to play it on «ACT – {target}». With {target} as the system's \
                 default output, sounds go through the correction by themselves."
            )
        } else {
            t!(
                "Ascolto\nDoppio clic su una variante per ascoltarla: compare l'uscita «ACT – {target}», da \
                 scegliere nelle impostazioni audio o nel programma che suona.",
                "Playback\nDouble click a variant to play it: the «ACT – {target}» output appears, to be chosen in \
                 the audio settings or in the program that plays."
            )
        };
        ui.horizontal(|ui| {
            stile::sezione(ui, tr!("Ascolto", "Playback"), &help);
            if idle {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if stile::icona(
                        ui,
                        true,
                        "⟲",
                        tr!(
                            "Aggiorna dispositivi\nControlla di nuovo le uscite collegate",
                            "Refresh devices\nChecks the connected outputs again"
                        ),
                    )
                    .clicked()
                    {
                        self.refresh_devices();
                    }
                });
            }
        });
        if self.easyeffects {
            stile::riga_avviso(
                ui,
                tr!(
                    "EasyEffects è acceso e si prende i suoni",
                    "EasyEffects is running and takes the sounds"
                ),
                tr!(
                    "I suoni che passano da EasyEffects non passano da ACT. Chiudilo e togli l'avvio automatico \
                     dalle sue preferenze («Avvia il servizio all'accesso»), oppure disinstallalo.",
                    "Sounds that go through EasyEffects do not go through ACT. Close it and turn off autostart in \
                     its preferences («Start Service at Login»), or uninstall it."
                ),
            );
        }
        if self.service.is_some() && self.engine.is_none() {
            self.service_box(ui, &target);
        } else if self.engine.is_none() {
            ui.label(RichText::new(tr!("niente in ascolto", "nothing playing")).weak())
                .aiuto(&help);
            if self.devices.iter().any(|x| x.name == names::sink_of(&target)) {
                stile::riga_avviso(
                    ui,
                    &t!(
                        "su {target} c'è già un engine di ACT avviato da un'altra parte: chiudilo prima",
                        "an ACT engine started elsewhere is already running on {target}: close it first"
                    ),
                    "",
                );
            }
        } else if self.playing_box(
            ui,
            "",
            tr!("⏹ Ferma", "⏹ Stop"),
            tr!(
                "Ferma l'ascolto\nL'engine si chiude e l'uscita di ACT sparisce.",
                "Stop playback\nThe engine closes and the ACT output disappears."
            ),
        ) {
            if let Some(j) = &mut self.engine {
                j.stop();
            }
        }
        self.service_switch(ui);
    }

    /// Interruttore del servizio, se c'è chi lo avvia (pacchetto con systemd o Flatpak).
    fn service_switch(&mut self, ui: &mut egui::Ui) {
        self.switch.poll();
        if !self.switch.available() {
            return;
        }
        let mut on = self.switch.enabled();
        let b = egui::Checkbox::new(&mut on, tr!("Correzione sempre accesa", "Always-on correction"));
        if ui
            .add_enabled(!self.switch.busy(), b)
            .aiuto(tr!(
                "Un servizio che parte all'accesso e corregge anche a finestra chiusa",
                "A service that starts at login and corrects even with the window closed"
            ))
            .changed()
        {
            // l'engine della finestra lascia l'uscita al servizio
            if let Some(j) = self.engine.as_mut().filter(|_| on) {
                j.stop();
            }
            self.switch.set(on);
        }
        if !self.switch.error.is_empty() {
            stile::riga_avviso(ui, &self.switch.error, "");
        }
    }

    /// Cosa sta suonando: variante e uscita, bypass, pulsante per smettere (vero se premuto).
    fn playing_box(&mut self, ui: &mut egui::Ui, how: &str, stop: &str, stop_help: &str) -> bool {
        let what = if self.bypass {
            tr!("bypass, senza correzione", "bypass, no correction").to_string()
        } else {
            self.variant_label(&self.m.playing)
        };
        let out = if self.engine.is_some() {
            self.engine_target.clone()
        } else {
            self.real_out()
        };
        ui.horizontal_top(|ui| {
            // spia all'altezza della prima riga del nome
            let m = egui::Margin {
                top: 3,
                ..Default::default()
            };
            egui::Frame::new().inner_margin(m).show(ui, |ui| {
                stile::led(ui, if self.bypass { Led::Pronto } else { Led::Acceso });
            });
            ui.add(egui::Label::new(RichText::new(&what).strong()).wrap());
        });
        ui.horizontal(|ui| {
            // la riga del volume a destra, il resto dello spazio al nome dell'uscita
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(d) = &self.ab_levels {
                    ui.label(stile::tenue(format!("{:+.1} dB", d[usize::from(self.bypass)])))
                        .aiuto(tr!(
                            "Ritocco del volume\nVarianti e bypass suonano forti uguali (ponderazione A, media dei \
                             punti), con i picchi sotto 0 dB: così il confronto non premia la più forte.",
                            "Volume trim\nVariants and bypass play equally loud (A-weighting, average of the \
                             points), with peaks below 0 dB: the comparison does not favour the loudest."
                        ));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Label::new(stile::tenue(t!("su «ACT – {out}»{how}", "on «ACT – {out}»{how}"))).truncate(),
                    );
                });
            });
        });
        let mut stopped = false;
        ui.horizontal(|ui| {
            let b = egui::Button::new("Bypass").selected(self.bypass);
            if ui
                .add(b)
                .aiuto(tr!(
                    "Senza correzione\nLa stanza com'è, allo stesso volume percepito delle varianti.",
                    "No correction\nThe room as it is, at the same perceived volume as the variants."
                ))
                .clicked()
            {
                self.bypass = !self.bypass;
                self.reapply();
            }
            stopped = ui.button(stop).aiuto(stop_help).clicked();
        });
        stopped
    }

    /// Ascolto con il servizio acceso: la GUI scrive solo il profilo dell'uscita.
    fn service_box(&mut self, ui: &mut egui::Ui, target: &str) {
        if !self.ours() {
            let other = self
                .out_info
                .as_ref()
                .filter(|_| paths::active_profile(target).is_file());
            match other {
                Some(i) => {
                    let name = i["nome"].as_str().unwrap_or("?");
                    ui.label(t!("«{name}», di un altro progetto", "«{name}», from another project"))
                        .aiuto(&t!(
                            "Ora su {target} suona «{name}»\nProgetto: {}",
                            "«{name}» is now playing on {target}\nProject: {}",
                            i["progetto"].as_str().unwrap_or("?")
                        ));
                    ui.label(stile::tenue(t!(
                        "su «ACT – {target}» (servizio)",
                        "on «ACT – {target}» (service)"
                    )));
                }
                None => {
                    ui.label(RichText::new(t!("niente in ascolto su {target}", "nothing playing on {target}")).weak());
                }
            }
            return;
        }
        let help = t!(
            "Togli ACT da {target}\nIl servizio smette di correggere questa uscita: i suoni tornano al dispositivo.",
            "Remove ACT from {target}\nThe service stops correcting this output: sounds go back to the device."
        );
        if self.playing_box(
            ui,
            tr!(" (servizio)", " (service)"),
            tr!("⏹ Togli ACT", "⏹ Remove ACT"),
            &help,
        ) {
            self.release_output();
        }
    }
}
