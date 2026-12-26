//! Prove automatiche dell'interfaccia (`ACT_SHOT*`): schermate e azioni senza clic.

use super::*;

impl App {
    pub(super) fn dev_shot(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.shot.take() else { return };
        s.frames += 1;
        // calcolo e verifica, poi aspetta dispositivi e calcoli
        if s.calc == 1 && self.dev_job.is_none() && self.calc_rx.is_none() {
            if let Some(id) = s.queue.pop() {
                self.select_variant(&id);
                self.start_calc();
                s.calc = 2;
            } else {
                // con ACT_SHOT_EE si mostra la variante importata (l'ultima)
                let show = if std::env::var_os("ACT_SHOT_EE").is_some() {
                    self.m.variants.last()
                } else {
                    self.m.variants.first()
                };
                let id = show.map(|v| v.id.clone()).unwrap_or_default();
                self.select_variant(&id);
                s.calc = 5;
            }
        } else if s.calc == 2 && self.calc_rx.is_none() && self.outcome.is_some() {
            self.start_verify();
            s.calc = 4;
        } else if s.calc == 4 && self.calc_rx.is_none() {
            s.calc = 1;
        } else if s.calc == 5 && self.calc_rx.is_none() {
            s.calc = 3;
        }
        // azione: misura del punto 1, oppure engine e confronto
        let mut acting = false;
        if self.dev_job.is_none() && (s.calc == 0 || s.calc == 3) && self.calc_rx.is_none() {
            match (s.action.as_str(), s.step) {
                ("misura", 0) => {
                    self.start_measure(1, false);
                    s.step = 1;
                    acting = true;
                }
                ("rumore", 0) => {
                    self.start_noise_measure();
                    s.step = 1;
                    acting = true;
                }
                ("rumore", 1) | ("misura", 1) => {
                    acting = self.meas.is_some();
                    if !acting {
                        s.step = 2;
                    }
                }
                ("engine", 0) => {
                    // col servizio acceso: come il doppio clic sulla variante scelta
                    if self.service.is_some() {
                        let id = self.m.current.clone();
                        self.activate(&id);
                    } else {
                        self.start_engine();
                    }
                    s.step = 1;
                    s.frames = 0;
                    acting = true;
                }
                ("engine", 1) => {
                    acting = true;
                    if s.frames > 60 {
                        // ACT_SHOT_AB=b: attiva l'ultima variante; altrimenti bypass
                        if std::env::var("ACT_SHOT_AB").as_deref() == Ok("b") {
                            let id = self.m.variants.last().map(|v| v.id.clone()).unwrap_or_default();
                            self.activate(&id);
                        } else {
                            self.bypass = true;
                            self.reapply();
                        }
                        s.step = 2;
                        s.frames = 0;
                    }
                }
                ("engine", 2) => acting = s.frames < 40,
                _ => {}
            }
            if acting {
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let ready = !acting
            && !self.dsp.loading()
            && self.dev_job.is_none()
            && self.calc_rx.is_none()
            && (s.calc == 0 || s.calc == 3);
        if ready && s.frames > 20 && !s.asked {
            self.sync_manifest(true);
            if let Some(f) = s.save.take() {
                self.set_file(&f);
                self.save();
            }
            eprintln!("varianti calcolate in memoria: {}", self.cache.len());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            s.asked = true;
        }
        let img = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = img {
            let mut data = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
            for p in &img.pixels {
                data.extend([p.r(), p.g(), p.b()]);
            }
            let _ = std::fs::write(&s.path, data);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint();
        self.shot = Some(s);
    }
}
