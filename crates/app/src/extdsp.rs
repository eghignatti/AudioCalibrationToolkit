//! Scheda «DSP esterno»: stato del DSP del sub (the t.racks DSP 4x4 Mini / Mini Pro via USB) e
//! livelli in tempo reale. La scheda legge soltanto (le scritture sono in `act-engine dsp`).
//!
//! Il DSP si apre in un thread solo mentre la scheda è visibile e si chiude appena la si lascia,
//! così resta libero per il programma del produttore.

use crate::stile::{self, Aiuto};
use act_core::lingua::Testo;
use act_core::{t, tr};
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

const ABOUT: Testo = Testo(
    "the t.racks DSP 4x4 Mini / Mini Pro via USB\nPer ora ACT lo legge soltanto: non cambia niente. Mentre questa \
     scheda è aperta il DSP è occupato da ACT: per usare il programma del produttore passa a un'altra scheda.",
    "the t.racks DSP 4x4 Mini / Mini Pro via USB\nFor now ACT only reads it: it changes nothing. While this tab is \
     open the DSP is in use by ACT: to use the manufacturer's program, switch to another tab.",
);

enum Cmd {
    Reread,
}

enum Msg {
    State(Box<State>),
    Levels(Levels),
    /// Testo, e se manca il permesso sul dispositivo.
    Error(String, bool),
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

/// L'errore per la finestra; il permesso si riconosce dal tipo (il testo cambia con la lingua).
fn failure(e: &act_extdsp::Error) -> Msg {
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    let denied = matches!(e, act_extdsp::Error::Io(x) if matches!(x.kind(), PermissionDenied | NotFound));
    Msg::Error(e.to_string(), denied)
}

fn run(ctx: egui::Context, rx: Receiver<Cmd>, tx: Sender<Msg>) {
    let mut dev = match act_extdsp::open() {
        Ok(d) => d,
        Err(e) => {
            let _ = tx.send(failure(&e));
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
                let _ = tx.send(failure(&e));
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
                    let _ = tx.send(failure(&e));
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
    error: Option<(String, bool)>,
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
                    Msg::Error(e, denied) => {
                        self.error = Some((e, denied));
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
        ui.horizontal(|ui| {
            stile::sezione(ui, tr!("DSP esterno del sub", "External subwoofer DSP"), ABOUT.s());
            if self.stopped {
                if ui
                    .button(tr!("Riprova", "Retry"))
                    .aiuto(tr!("Prova di nuovo ad aprire il DSP", "Try to open the DSP again"))
                    .clicked()
                {
                    self.stopped = false;
                    self.error = None;
                }
            } else if stile::icona(
                ui,
                self.worker.is_some(),
                "⟲",
                tr!(
                    "Rileggi\nLegge di nuovo tutta la configurazione del DSP",
                    "Read again\nReads the whole DSP configuration again"
                ),
            )
            .clicked()
            {
                if let Some(w) = &self.worker {
                    let _ = w.tx.send(Cmd::Reread);
                }
            }
            if self.worker.is_some() && self.state.is_none() {
                ui.spinner();
                ui.label(stile::tenue(tr!("lettura del DSP…", "reading the DSP…")));
            } else if let (Some(t), false) = (self.last_state, self.stopped) {
                ui.label(stile::tenue(t!(
                    "letto {:.0} s fa",
                    "read {:.0} s ago",
                    t.elapsed().as_secs_f64()
                )));
            }
        });
        if let Some((e, denied)) = &self.error {
            stile::riga_avviso(ui, e, "");
            if *denied {
                if act_session::paths::in_flatpak() {
                    ui.label(t!(
                        "In Flatpak serve anche il permesso sui dispositivi, poi riapri ACT: flatpak override --user \
                         --device=all {}",
                        "In Flatpak the permission on devices is needed too, then reopen ACT: flatpak override \
                         --user --device=all {}",
                        act_session::paths::APP_ID
                    ));
                }
                ui.label(tr!(
                    "Per dare ad ACT l'accesso al DSP (una volta sola; poi ricollega il DSP):",
                    "To give ACT access to the DSP (only once; then reconnect the DSP):"
                ));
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
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Preset {}", st.active_name()));
            ui.label(stile::tenue(t!(
                "configurazione «{}» · {} · salvati: {}",
                "configuration «{}» · {} · saved: {}",
                c.name,
                st.firmware,
                st.used_presets().join(", ")
            )));
        });
        gap(ui);

        // livelli
        stile::sezione(
            ui,
            tr!("Livelli", "Levels"),
            tr!(
                "Livelli in tempo reale\nIn dB come nel programma del produttore: 0 ≈ 0 dBu, «Clip» da +11. Le \
                 uscite sono dopo filtri, PEQ e guadagno.",
                "Levels in real time\nIn dB as in the manufacturer's program: 0 ≈ 0 dBu, «Clip» from +11. The \
                 outputs are after filters, PEQ and gain."
            ),
        );
        let lv = self.levels.unwrap_or_default();
        let vals: Vec<u32> = lv.inputs.iter().chain(lv.outputs.iter()).copied().collect();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 40.0;
            for (id, group) in [("dsp_livelli_in", 0..4), ("dsp_livelli_out", 4..vals.len())] {
                egui::Grid::new(id).num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                    for k in group {
                        let v = vals[k];
                        let name = if k < 4 {
                            t!("ingresso {}", "input {}", ["A", "B", "C", "D"][k])
                        } else {
                            t!("uscita {}", "output {}", k - 3)
                        };
                        ui.label(RichText::new(name).weak());
                        let db = if v == 0 { METER_LO } else { level_db(v).max(METER_LO) };
                        let (pk, t) = &mut self.peaks[k];
                        if t.is_none_or(|t| t.elapsed() > Duration::from_millis(1500)) || db > *pk {
                            *pk = db;
                            *t = Some(Instant::now());
                        }
                        meter(ui, db, *pk, v >= LEVEL_CLIP, k >= 4 && lv.limiting >> (k - 4) & 1 == 1);
                        // larghezza fissa: i numeri che cambiano non spostano le colonne
                        ui.allocate_ui(egui::vec2(64.0, 18.0), |ui| {
                            ui.set_width(64.0);
                            ui.label(if v == 0 {
                                "–".to_string()
                            } else {
                                format!("{:+.1} dB", level_db(v))
                            });
                        });
                        ui.end_row();
                    }
                });
            }
        });
        gap(ui);

        // uscite
        ui.horizontal(|ui| {
            stile::sezione(ui, tr!("Uscite", "Outputs"), "");
            ui.checkbox(&mut self.show_all, tr!("anche senza ingressi", "also without inputs"))
                .aiuto(tr!(
                    "Mostra anche le uscite a cui non arriva nessun ingresso",
                    "Also show the outputs that no input reaches"
                ));
        });
        let xo = |x: &Xover| {
            if x.active() {
                format!("{:.1} Hz {}", x.hz(), x.slope.name())
            } else {
                tr!("escluso", "off").into()
            }
        };
        egui::ScrollArea::horizontal().id_salt("dsp_uscite").show(ui, |ui| {
            egui::Grid::new("dsp_uscite")
                .num_columns(8)
                .min_row_height(20.0)
                .spacing([24.0, 4.0])
                .show(ui, |ui| {
                    for h in [
                        tr!("Uscita", "Output"),
                        tr!("Ingressi", "Inputs"),
                        tr!("Guadagno", "Gain"),
                        tr!("Ritardo", "Delay"),
                        tr!("Polarità", "Polarity"),
                        tr!("Passa-alto", "High-pass"),
                        tr!("Passa-basso", "Low-pass"),
                        tr!("Compressore", "Compressor"),
                    ] {
                        ui.label(stile::tenue(h));
                    }
                    ui.end_row();
                    for (k, o) in c.outputs.iter().enumerate() {
                        if o.sources == 0 && !self.show_all {
                            continue;
                        }
                        let l = ui.label(format!("{} «{}»", k + 1, o.name));
                        if let Some(m) = o.linked_to {
                            l.aiuto(&t!(
                                "Collegata all'uscita {}: segue le sue regolazioni",
                                "Linked to output {}: follows its settings",
                                m + 1
                            ));
                        }
                        ui.label(o.sources_text());
                        ui.label(format!("{:+.1} dB", o.gain_db()));
                        ui.label(format!("{:.3} ms", o.delay_ms())).aiuto(&t!(
                            "{} campioni a 48 kHz",
                            "{} samples at 48 kHz",
                            o.delay_samples
                        ));
                        ui.label(if o.invert {
                            tr!("invertita", "inverted")
                        } else {
                            tr!("normale", "normal")
                        });
                        ui.label(xo(&o.hpf));
                        ui.label(xo(&o.lpf));
                        ui.label(if o.compressor_on() {
                            t!(
                                "acceso, soglia {:+.1} dB",
                                "on, threshold {:+.1} dB",
                                o.comp_threshold_db
                            )
                        } else {
                            tr!("spento", "off").into()
                        });
                        ui.end_row();
                    }
                });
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
            ui.label(t!(
                "PEQ uscita {}{}: {}",
                "PEQ output {}{}: {}",
                k + 1,
                o.linked_to
                    .map(|m| t!(" (= uscita {})", " (= output {})", m + 1))
                    .unwrap_or_default(),
                if bands.is_empty() {
                    tr!("nessuna banda attiva", "no active band").into()
                } else {
                    bands.join(" · ")
                }
            ));
        }
        gap(ui);
        stile::sezione(ui, tr!("Ingressi", "Inputs"), "");
        egui::Grid::new("dsp_ingressi")
            .num_columns(4)
            .min_row_height(20.0)
            .spacing([24.0, 4.0])
            .show(ui, |ui| {
                for h in [
                    tr!("Ingresso", "Input"),
                    tr!("Guadagno", "Gain"),
                    tr!("Polarità", "Polarity"),
                    "Gate",
                ] {
                    ui.label(stile::tenue(h));
                }
                ui.end_row();
                for (k, i) in c.inputs.iter().enumerate() {
                    ui.label(format!("{} «{}»", ["A", "B", "C", "D"][k], i.name));
                    ui.label(format!("{:+.1} dB", i.gain_db()));
                    ui.label(if i.invert {
                        tr!("invertita", "inverted")
                    } else {
                        tr!("normale", "normal")
                    });
                    ui.label(if i.gate_threshold_db <= -90.0 {
                        tr!("spento", "off").to_string()
                    } else {
                        t!("soglia {:.1} dB", "threshold {:.1} dB", i.gate_threshold_db)
                    });
                    ui.end_row();
                }
            });
    }
}

/// Stacco fra due sezioni.
fn gap(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);
}

/// Barra di livello con picco trattenuto.
fn meter(ui: &mut egui::Ui, db: f64, peak: f64, clip: bool, limiting: bool) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(230.0, 10.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, stile::incavo(ui));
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
            (2.0, ui.visuals().strong_text_color()),
        );
    }
    // 0 dB
    p.line_segment(
        [egui::pos2(x(0.0), rect.top()), egui::pos2(x(0.0), rect.bottom())],
        (1.0, ui.visuals().weak_text_color()),
    );
    if limiting {
        p.text(
            rect.right_center() + egui::vec2(4.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "lim",
            egui::FontId::proportional(10.0),
            stile::avviso(ui),
        );
    }
}
