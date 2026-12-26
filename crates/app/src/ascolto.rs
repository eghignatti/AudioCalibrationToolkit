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
        let a = self
            .load_profile(&self.m.playing)
            .ok_or_else(|| "quella variante non è ancora calcolata".to_string())?;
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
            self.status = "quella variante non ha ancora un profilo: «Calcola»".into();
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
                    self.status = format!(
                        "«{}» in ascolto su «ACT – {}» (servizio)",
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
            self.status = format!(
                "su {target} c'è già un engine di ACT avviato da un'altra parte: chiudilo prima di ascoltare da qui"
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
        match Job::spawn("engine", &a) {
            Ok(j) => {
                self.engine = Some(j);
                self.engine_target = target;
                self.status = "engine di correzione avviato".into();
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
        self.status = format!("ACT tolto da {out}");
    }

    /// Ascolto (sopra l'elenco delle varianti): stato dell'engine, bypass, ferma.
    pub(super) fn listen_box(&mut self, ui: &mut egui::Ui) {
        let target = self.real_out();
        ui.label(RichText::new("Ascolto").strong());
        self.service_switch(ui);
        if self.easyeffects {
            ui.colored_label(WARN, "⚠ EasyEffects è acceso e si prende i suoni")
                .on_hover_text(
                    "I suoni che passano da EasyEffects non passano da ACT. Chiudilo e togli l'avvio automatico \
                     dalle sue preferenze («Avvia il servizio all'accesso»), oppure disinstallalo.",
                );
        }
        if self.service.is_some() && self.engine.is_none() {
            self.service_box(ui, &target);
            return;
        }
        if self.engine.is_none() {
            ui.label(
                RichText::new(format!(
                    "Doppio clic su una variante per ascoltarla: compare l'uscita «ACT – {target}», da scegliere \
                     nelle impostazioni audio o nel programma che suona."
                ))
                .small()
                .weak(),
            );
            if self.devices.iter().any(|x| x.name == names::sink_of(&target)) {
                ui.colored_label(
                    WARN,
                    format!("su {target} c'è già un engine di ACT avviato da un'altra parte: chiudilo prima"),
                );
            }
            if ui.small_button("Aggiorna dispositivi").clicked() {
                self.refresh_devices();
            }
            return;
        }
        if self.playing_box(ui, "", "Ferma", "ferma l'engine: l'uscita di ACT sparisce") {
            if let Some(j) = &mut self.engine {
                j.stop();
            }
        }
    }

    /// Interruttore del servizio, se c'è chi lo avvia (pacchetto con systemd o Flatpak).
    fn service_switch(&mut self, ui: &mut egui::Ui) {
        self.switch.poll();
        if !self.switch.available() {
            return;
        }
        let mut on = self.switch.enabled();
        let b = egui::Checkbox::new(&mut on, "Correzione sempre accesa");
        if ui
            .add_enabled(!self.switch.busy(), b)
            .on_hover_text("un servizio che parte all'accesso e corregge anche a finestra chiusa")
            .changed()
        {
            // l'engine della finestra lascia l'uscita al servizio
            if let Some(j) = self.engine.as_mut().filter(|_| on) {
                j.stop();
            }
            self.switch.set(on);
        }
        if !self.switch.error.is_empty() {
            ui.colored_label(WARN, format!("⚠ {}", self.switch.error));
        }
    }

    /// Cosa sta suonando: bypass, pulsante per smettere (vero se premuto), variante, volumi.
    pub(super) fn playing_box(&mut self, ui: &mut egui::Ui, how: &str, stop: &str, stop_help: &str) -> bool {
        let mut stopped = false;
        ui.horizontal(|ui| {
            let b = egui::Button::selectable(self.bypass, RichText::new("Bypass").strong().size(15.0));
            if ui
                .add(b)
                .on_hover_text("senza correzione, allo stesso volume percepito delle varianti")
                .clicked()
            {
                self.bypass = !self.bypass;
                self.reapply();
            }
            stopped = ui.button(stop).on_hover_text(stop_help).clicked();
        });
        let what = if self.bypass {
            "bypass: stanza senza correzione".to_string()
        } else {
            format!("in ascolto: {}", self.variant_label(&self.m.playing))
        };
        let out = if self.engine.is_some() {
            self.engine_target.clone()
        } else {
            self.real_out()
        };
        ui.label(RichText::new(format!("{what}, su «ACT – {out}»{how}")).small());
        if let Some(d) = &self.ab_levels {
            ui.label(
                RichText::new(format!(
                    "volume ritoccato di {:+.1} dB: varianti e bypass suonano forti uguali (ponderazione A, media dei \
                     punti), con i picchi sotto 0 dB",
                    d[usize::from(self.bypass)]
                ))
                .small()
                .weak(),
            );
        }
        stopped
    }

    /// Ascolto con il servizio acceso: la GUI scrive solo il profilo dell'uscita.
    pub(super) fn service_box(&mut self, ui: &mut egui::Ui, target: &str) {
        if !self.ours() {
            ui.label(
                RichText::new(format!(
                    "Servizio acceso. Doppio clic su una variante per metterla in ascolto su «ACT – {target}»; \
                     con {target} come uscita predefinita del sistema i suoni passano da soli dalla correzione."
                ))
                .small()
                .weak(),
            );
            if let Some(i) = &self.out_info {
                if paths::active_profile(target).is_file() {
                    ui.label(
                        RichText::new(format!(
                            "Ora su {target} c'è «{}» di un altro progetto ({}).",
                            i["nome"].as_str().unwrap_or("?"),
                            i["progetto"].as_str().unwrap_or("?")
                        ))
                        .small(),
                    );
                }
            }
            return;
        }
        let help = "il servizio smette di correggere questa uscita: i suoni tornano al dispositivo";
        if self.playing_box(ui, " (servizio)", &format!("Togli ACT da {target}"), help) {
            self.release_output();
        }
    }
}
