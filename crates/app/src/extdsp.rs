//! Scheda «DSP esterno»: stato del DSP del sub (the t.racks DSP 4x4 Mini / Mini Pro via USB) e
//! livelli in tempo reale. La scheda legge soltanto (le scritture sono in `act-engine dsp`).
//!
//! Il DSP si apre in un thread solo mentre la scheda è visibile e si chiude appena la si lascia,
//! così resta libero per il programma del produttore.

use crate::plot::WARN;
use act_extdsp::proto::{LEVEL_CLIP, level_db};
use act_extdsp::{Levels, State, Xover};
use eframe::egui;
use egui::{Color32, RichText};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Comando che installa la regola udev (accesso al DSP per l'utente della sessione).
const UDEV_CMD: &str = "echo 'SUBSYSTEM==\"hidraw\", ATTRS{idVendor}==\"0168\", ATTRS{idProduct}==\"0821\", TAG+=\"uaccess\"' | sudo tee /etc/udev/rules.d/70-act-dsp-tracks.rules && sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change";

/// Intervallo fra due letture dei livelli (come il programma del produttore).
const POLL: Duration = Duration::from_millis(150);
/// Scala dei misuratori (dB del programma del produttore).
const METER_LO: f64 = -60.0;
const METER_HI: f64 = 12.0;

enum Cmd {
    Reread,
}

enum Msg {
    State(Box<State>),
    Levels(Levels),
    Error(String),
}

struct Worker {
    tx: Sender<Cmd>,
    rx: Receiver<Msg>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        // chiudere il canale ferma il thread, che chiude il DSP
        let (tx, _) = channel();
        self.tx = tx;
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(ctx: egui::Context, rx: Receiver<Cmd>, tx: Sender<Msg>) {
    let mut dev = match act_extdsp::open() {
        Ok(d) => d,
        Err(e) => {
            let _ = tx.send(Msg::Error(e.to_string()));
            ctx.request_repaint();
            return;
        }
    };
    loop {
        match dev.state() {
            Ok(s) => {
                let _ = tx.send(Msg::State(Box::new(s)));
            }
            Err(e) => {
                let _ = tx.send(Msg::Error(e.to_string()));
                ctx.request_repaint();
                return;
            }
        }
        ctx.request_repaint();
        loop {
            match rx.recv_timeout(POLL) {
                Ok(Cmd::Reread) => break,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            match dev.levels() {
                Ok(l) => {
                    if tx.send(Msg::Levels(l)).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Msg::Error(e.to_string()));
                    ctx.request_repaint();
                    return;
                }
            }
            ctx.request_repaint();
        }
    }
}

#[derive(Default)]
pub struct Panel {
    worker: Option<Worker>,
    pub state: Option<State>,
    levels: Option<Levels>,
    /// Picchi trattenuti per i misuratori (dB, istante).
    peaks: [(f64, Option<Instant>); 8],
    error: Option<String>,
    /// Il thread è finito (con errore): si riparte solo con «Riprova».
    stopped: bool,
    show_all: bool,
    last_state: Option<Instant>,
}

impl Panel {
    fn start(&mut self, ctx: &egui::Context) {
        let (tx, rx_cmd) = channel();
        let (tx_msg, rx) = channel();
        let c = ctx.clone();
        let handle = std::thread::Builder::new()
            .name("dsp-esterno".into())
            .spawn(move || run(c, rx_cmd, tx_msg))
            .ok();
        self.worker = Some(Worker { tx, rx, handle });
        self.error = None;
        self.stopped = false;
    }

    /// Da chiamare a ogni fotogramma: apre il DSP se la scheda è visibile, lo chiude se no.
    pub fn tick(&mut self, ctx: &egui::Context, visible: bool) {
        if !visible {
            self.worker = None;
            self.stopped = false;
            return;
        }
        if self.worker.is_none() && !self.stopped {
            self.start(ctx);
        }
        let mut ended = false;
        if let Some(w) = &self.worker {
            while let Ok(m) = w.rx.try_recv() {
                match m {
                    Msg::State(s) => {
                        self.state = Some(*s);
                        self.last_state = Some(Instant::now());
                    }
                    Msg::Levels(l) => self.levels = Some(l),
                    Msg::Error(e) => {
                        self.error = Some(e);
                        self.levels = None;
                        ended = true;
                    }
                }
            }
        }
        if ended {
            self.worker = None;
            self.stopped = true;
        }
    }

    /// Ancora in attesa della prima lettura (per le schermate di prova).
    pub fn loading(&self) -> bool {
        self.worker.is_some() && (self.state.is_none() || self.levels.is_none()) && self.error.is_none()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.heading("DSP esterno del sub");
        ui.label(
            RichText::new(
                "the t.racks DSP 4x4 Mini / Mini Pro collegato via USB. Per ora ACT lo legge soltanto: non cambia niente. \
                 Mentre questa scheda è aperta il DSP è occupato da ACT: per usare il programma del produttore passa a un'altra scheda.",
            )
            .small(),
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if self.stopped {
                if ui.button("Riprova").clicked() {
                    self.stopped = false;
                    self.error = None;
                }
            } else if ui
                .add_enabled(self.worker.is_some(), egui::Button::new("Rileggi"))
                .clicked()
            {
                if let Some(w) = &self.worker {
                    let _ = w.tx.send(Cmd::Reread);
                }
            }
            if self.worker.is_some() && self.state.is_none() {
                ui.spinner();
                ui.label("lettura del DSP…");
            } else if let (Some(t), false) = (self.last_state, self.stopped) {
                ui.label(RichText::new(format!("letto {:.0} s fa", t.elapsed().as_secs_f64())).small());
            }
        });
        if let Some(e) = &self.error {
            ui.colored_label(WARN, format!("⚠ {e}"));
            if e.contains("udev") {
                if act_session::paths::in_flatpak() {
                    ui.label(format!(
                        "In Flatpak serve anche il permesso sui dispositivi, poi riapri ACT: \
                         flatpak override --user --device=all {}",
                        act_session::paths::APP_ID
                    ));
                }
                ui.label("Per dare ad ACT l'accesso al DSP (una volta sola; poi ricollega il DSP):");
                let mut cmd = UDEV_CMD.to_string();
                ui.add(
                    egui::TextEdit::multiline(&mut cmd)
                        .code_editor()
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
            }
        }
        let Some(st) = &self.state else { return };
        let c = &st.config;
        ui.add_space(4.0);
        ui.label(format!(
            "{} · preset attivo {} · nome nella configurazione «{}»",
            st.firmware,
            st.active_name(),
            c.name
        ));
        ui.label(RichText::new(format!("preset utente salvati: {}", st.used_presets().join(", "))).small());
        ui.add_space(8.0);

        // livelli
        ui.label(RichText::new("Livelli").strong()).on_hover_text(
            "dB come nel programma del produttore: 0 ≈ 0 dBu; «Clip» da +11. Le uscite sono dopo filtri, PEQ e guadagno.",
        );
        let lv = self.levels.unwrap_or_default();
        let vals: Vec<u32> = lv.inputs.iter().chain(lv.outputs.iter()).copied().collect();
        egui::Grid::new("dsp_livelli")
            .num_columns(3)
            .spacing([10.0, 3.0])
            .show(ui, |ui| {
                for (k, &v) in vals.iter().enumerate() {
                    let name = if k < 4 {
                        format!("ingresso {}", ["A", "B", "C", "D"][k])
                    } else {
                        format!("uscita {}", k - 3)
                    };
                    ui.label(name);
                    let db = if v == 0 { METER_LO } else { level_db(v).max(METER_LO) };
                    let (pk, t) = &mut self.peaks[k];
                    if t.is_none_or(|t| t.elapsed() > Duration::from_millis(1500)) || db > *pk {
                        *pk = db;
                        *t = Some(Instant::now());
                    }
                    meter(ui, db, *pk, v >= LEVEL_CLIP, k >= 4 && lv.limiting >> (k - 4) & 1 == 1);
                    ui.label(if v == 0 {
                        "—".to_string()
                    } else {
                        format!("{:+.1} dB", level_db(v))
                    });
                    ui.end_row();
                }
            });
        ui.add_space(8.0);

        // uscite
        ui.horizontal(|ui| {
            ui.label(RichText::new("Uscite").strong());
            ui.checkbox(&mut self.show_all, "mostra anche quelle senza ingressi");
        });
        let xo = |x: &Xover| {
            if x.active() {
                format!("{:.1} Hz {}", x.hz(), x.slope.name())
            } else {
                "escluso".into()
            }
        };
        egui::Grid::new("dsp_uscite")
            .striped(true)
            .num_columns(8)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                for h in [
                    "Uscita",
                    "Ingressi",
                    "Guadagno",
                    "Ritardo",
                    "Polarità",
                    "Passa-alto",
                    "Passa-basso",
                    "Compressore",
                ] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (k, o) in c.outputs.iter().enumerate() {
                    if o.sources == 0 && !self.show_all {
                        continue;
                    }
                    let l = ui.label(format!("{} «{}»", k + 1, o.name));
                    if let Some(m) = o.linked_to {
                        l.on_hover_text(format!("collegata all'uscita {}: segue le sue regolazioni", m + 1));
                    }
                    ui.label(o.sources_text());
                    ui.label(format!("{:+.1} dB", o.gain_db()));
                    ui.label(format!("{:.3} ms", o.delay_ms()))
                        .on_hover_text(format!("{} campioni a 48 kHz", o.delay_samples));
                    ui.label(if o.invert { "invertita" } else { "normale" });
                    ui.label(xo(&o.hpf));
                    ui.label(xo(&o.lpf));
                    ui.label(if o.compressor_on() {
                        format!("acceso, soglia {:+.1} dB", o.comp_threshold_db)
                    } else {
                        "spento".into()
                    });
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        for (k, o) in c.outputs.iter().enumerate() {
            if o.sources == 0 && !self.show_all {
                continue;
            }
            let bands: Vec<String> = o
                .peq
                .iter()
                .enumerate()
                .filter(|(_, b)| b.effective())
                .map(|(j, b)| {
                    format!(
                        "{}: {} {:.0} Hz {:+.1} dB Q {:.2}",
                        j + 1,
                        b.kind.map(|t| t.name()).unwrap_or("?"),
                        b.hz(),
                        b.gain_db(),
                        b.q()
                    )
                })
                .collect();
            ui.label(format!(
                "PEQ uscita {}{}: {}",
                k + 1,
                o.linked_to
                    .map(|m| format!(" (= uscita {})", m + 1))
                    .unwrap_or_default(),
                if bands.is_empty() {
                    "nessuna banda attiva".into()
                } else {
                    bands.join(" · ")
                }
            ));
        }
        ui.add_space(8.0);
        ui.label(RichText::new("Ingressi").strong());
        egui::Grid::new("dsp_ingressi")
            .striped(true)
            .num_columns(4)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                for h in ["Ingresso", "Guadagno", "Polarità", "Gate"] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (k, i) in c.inputs.iter().enumerate() {
                    ui.label(format!("{} «{}»", ["A", "B", "C", "D"][k], i.name));
                    ui.label(format!("{:+.1} dB", i.gain_db()));
                    ui.label(if i.invert { "invertita" } else { "normale" });
                    ui.label(if i.gate_threshold_db <= -90.0 {
                        "spento".to_string()
                    } else {
                        format!("soglia {:.1} dB", i.gate_threshold_db)
                    });
                    ui.end_row();
                }
            });
    }
}

/// Barra di livello con picco trattenuto.
fn meter(ui: &mut egui::Ui, db: f64, peak: f64, clip: bool, limiting: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(320.0, 12.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, Color32::from_gray(40));
    let x = |v: f64| rect.left() + rect.width() * (((v - METER_LO) / (METER_HI - METER_LO)).clamp(0.0, 1.0) as f32);
    let col = if clip {
        Color32::from_rgb(0xd0, 0x30, 0x30)
    } else if db > 5.0 {
        Color32::from_rgb(0xd9, 0xb0, 0x00)
    } else {
        Color32::from_rgb(0x30, 0xa0, 0x50)
    };
    if db > METER_LO {
        p.rect_filled(
            egui::Rect::from_min_max(rect.min, egui::pos2(x(db), rect.max.y)),
            2.0,
            col,
        );
    }
    if peak > METER_LO {
        let px = x(peak);
        p.line_segment(
            [egui::pos2(px, rect.top()), egui::pos2(px, rect.bottom())],
            (2.0, Color32::from_gray(220)),
        );
    }
    // 0 dB
    p.line_segment(
        [egui::pos2(x(0.0), rect.top()), egui::pos2(x(0.0), rect.bottom())],
        (1.0, Color32::from_gray(120)),
    );
    if limiting {
        p.text(
            rect.right_center() + egui::vec2(4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "lim",
            egui::FontId::proportional(10.0),
            WARN,
        );
    }
}
