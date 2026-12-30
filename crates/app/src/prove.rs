//! Prove automatiche dell'interfaccia (`ACT_SHOT*`): schermate e azioni senza clic.

use super::*;

/// `ACT_SHOT_SIZE=LxA`: dimensione della finestra nelle schermate.
pub(super) fn shot_size() -> Option<[f32; 2]> {
    std::env::var_os("ACT_SHOT")?;
    let t = std::env::var("ACT_SHOT_SIZE").ok()?;
    let (w, h) = t.split_once('x')?;
    Some([w.parse().ok()?, h.parse().ok()?])
}

/// `ACT_SHOT_THEME=chiaro|scuro`: tema nelle schermate (senza: quello del sistema).
pub(super) fn shot_theme() -> Option<egui::Theme> {
    std::env::var_os("ACT_SHOT")?;
    match std::env::var("ACT_SHOT_THEME").ok()?.as_str() {
        "chiaro" => Some(egui::Theme::Light),
        "scuro" => Some(egui::Theme::Dark),
        _ => None,
    }
}

/// Mouse finto di `ACT_SHOT_MOUSE`: passi (posizione, azione) eseguiti uno dopo l'altro.
#[derive(Default)]
pub(super) struct Mouse {
    steps: Vec<(egui::Pos2, String)>,
    /// Fotogrammi da quando lo scatto è pronto, meno quelli dei passi finiti.
    frame: u32,
    /// Lo scatto è pronto: i passi possono partire.
    go: bool,
}

/// Fotogrammi per passo: il puntatore arriva, si ferma, agisce, poi c'è tempo per vedere l'effetto.
const STEP_FRAMES: u32 = 40;
/// Fotogrammi in più dopo l'ultimo passo: i popup compaiono con un ritardo.
const HOLD_FRAMES: u32 = 150;

impl Mouse {
    pub(super) fn from_env() -> Mouse {
        let steps = std::env::var("ACT_SHOT_MOUSE")
            .unwrap_or_default()
            .split(';')
            .filter_map(|t| {
                let (pos, act) = t.split_once(':').unwrap_or((t, ""));
                let (x, y) = pos.split_once(',')?;
                Some((egui::pos2(x.parse().ok()?, y.parse().ok()?), act.to_string()))
            })
            .collect();
        Mouse {
            steps,
            ..Default::default()
        }
    }

    pub(super) fn done(&self) -> bool {
        self.steps.is_empty() || self.frame >= self.steps.len() as u32 * STEP_FRAMES + HOLD_FRAMES
    }

    pub(super) fn feed(&mut self, raw: &mut egui::RawInput) {
        // il mouse vero non deve disturbare (né premere qualcosa)
        raw.events.retain(|e| {
            !matches!(
                e,
                egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } | egui::Event::PointerGone
            )
        });
        if !self.go || self.done() {
            return;
        }
        if self.frame >= self.steps.len() as u32 * STEP_FRAMES {
            self.frame += 1;
            return;
        }
        let (pos, act) = self.steps[(self.frame / STEP_FRAMES) as usize].clone();
        if act == "fondo" {
            // rotella fino in fondo alla pagina
            match self.frame % STEP_FRAMES {
                0 => raw.events.push(egui::Event::PointerMoved(pos)),
                10 => raw.events.push(egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -5000.0),
                    modifiers: Default::default(),
                }),
                _ => {}
            }
            self.frame += 1;
            return;
        }
        let button = if act == "destro" {
            egui::PointerButton::Secondary
        } else {
            egui::PointerButton::Primary
        };
        let mut press = |pressed| {
            raw.events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            })
        };
        match self.frame % STEP_FRAMES {
            // «giu» e «su» separati: in mezzo il mouse trascina
            10 if !act.is_empty() && act != "su" => press(true),
            12 if !act.is_empty() && act != "giu" => press(false),
            14 if act == "doppio" => press(true),
            16 if act == "doppio" => press(false),
            0 => raw.events.push(egui::Event::PointerMoved(pos)),
            _ => {}
        }
        self.frame += 1;
    }
}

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
        s.mouse.go |= ready && s.frames > 20;
        if ready && s.frames > 20 && s.mouse.done() && !s.asked {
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
