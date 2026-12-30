//! ACT – interfaccia: un progetto (file `.actk`) per impianto, con le misure, più varianti della
//! correzione con grafici e verifica, ascolto con confronto fra varianti a volume percepito uguale.
//!
//! Misure ed engine di correzione sono processi `act-engine` (figli di questo programma); il
//! calcolo si fa qui, con `act-session` (lo stesso di `act-engine calibrate`).

mod ascolto;
mod correzione;
mod extdsp;
mod jobs;
mod misura;
mod plot;
mod progetto;
mod prove;
mod servizio;
mod stile;
mod store;

use act_core::lingua::{self, Lingua, Testo};
use act_core::target::PRESETS;
use act_core::{PointFile, grid, peq_response, smooth, t, tr};
use act_session::project::{self, ORIGIN};
use act_session::{DEFAULT_RANGE, Outcome, bypass_profile, files, names, paths, pos_of, profile, rms_dev};
use eframe::egui;
use egui::RichText;
use jobs::{Device, Job};
use misura::{channel_picker, running_job};
use plot::{Curve, SERIES, freq_plot, freq_plot_zone};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use stile::{Aiuto, Led};
use store::{AppSettings, Imported, LangChoice, Manifest, VarOpts, Variant};

fn main() -> eframe::Result {
    // la lingua prima di tutto il resto: quella di ACT_LANG, poi quella scelta nella finestra
    let settings = AppSettings::load();
    if std::env::var_os(lingua::ENV).is_some_and(|v| !v.is_empty()) {
        lingua::init();
    } else {
        settings.lang.apply();
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(prove::shot_size().unwrap_or([1280.0, 860.0]))
            .with_min_inner_size([860.0, 540.0])
            .with_title("ACT – Audio Calibration Toolkit")
            .with_app_id(paths::APP_ID),
        ..Default::default()
    };
    eframe::run_native(
        paths::APP_ID,
        opts,
        Box::new(move |cc| {
            stile::applica(&cc.egui_ctx);
            if let Some(t) = prove::shot_theme() {
                cc.egui_ctx.set_theme(t);
            }
            Ok(Box::new(App::new(settings)))
        }),
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Misura,
    Correzione,
    /// DSP esterno del sub (USB).
    Dsp,
}

/// Cosa si sta scegliendo con il selettore di file.
#[derive(Clone, Copy, PartialEq, Debug)]
enum PickKind {
    Open,
    SaveAs,
    Import,
    CalFile,
    Export,
    EePreset,
}

/// Azione che aspetta la risposta a "salvare le modifiche?".
#[derive(Clone, PartialEq, Debug)]
enum Pending {
    New,
    Open,
    OpenFile(PathBuf),
    Import,
    Recover(PathBuf, Option<PathBuf>),
    Quit,
}

/// Cartella della misura col rumore nel progetto (dentro: `p1/punto.json`, `p1/rec.wav`).
const NOISE_DIR: &str = "rumore";

/// Regole della misura (popup dei pulsanti che la fanno partire).
const MEASURE_HELP: Testo = Testo(
    "Le casse suonano forte: parti con il volume basso, poi alzalo finché il segnale sul rumore (S/R) supera 40–50 \
     dB. Durante la misura non far suonare altro e non toccare più il volume: entra nella misura, e ACT avvisa se \
     cambia.",
    "The speakers play loud: start with the volume low, then raise it until the signal-to-noise ratio (SNR) is above \
     40–50 dB. Do not play anything else during the measurement and do not touch the volume again: it is part of the \
     measurement, and ACT warns you if it changes.",
);

const NOISE_HELP: Testo = Testo(
    "Rumore marrone in movimento\nCome Drizza: ogni cassa suona rumore marrone, una alla volta, mentre muovi piano \
     il microfono nella zona d'ascolto, all'altezza delle orecchie (circa mezzo metro intorno alla testa: avanti e \
     indietro, destra e sinistra, un po' su e giù). Il risultato è la media sul percorso. Non dà ritardi, polarità, \
     curva sul suono diretto e verifica nei punti.",
    "Brown noise, moving mic\nLike Drizza: each speaker plays brown noise, one at a time, while you slowly move the \
     microphone around the listening area at ear height (about half a metre around your head: back and forth, left \
     and right, a little up and down). The result is the average along the path. It gives no delays, polarity, \
     direct sound curve or check at the points.",
);

/// Intensità della correzione (id nelle scelte, nome).
const INTENSITIES: [(&str, Testo); 3] = [
    ("soft", Testo("delicata", "gentle")),
    ("normal", Testo("normale", "normal")),
    ("strong", Testo("forte", "strong")),
];

fn intensity_name(id: &str) -> &'static str {
    INTENSITIES.iter().find(|i| i.0 == id).unwrap_or(&INTENSITIES[1]).1.s()
}

/// Nome di una variante dalle sue scelte, es. «ACT-piatta-normale-LR separati 30-17k».
fn auto_name(o: &VarOpts) -> String {
    let eq = match o.eq.as_str() {
        "roomcurve" => "RoomCurve",
        "drizza" => "Drizza",
        _ => "ACT",
    };
    let curve = act_session::curve_name(&o.target).to_lowercase();
    let mut parts = vec![eq.to_string(), curve];
    if o.eq == "drizza" {
        parts.push(format!("{:.0}%", o.amount));
        parts.push(
            if o.link == "tutti" {
                tr!("LR uguali", "LR linked")
            } else {
                tr!("LR separati", "LR separate")
            }
            .into(),
        );
    } else {
        parts.push(intensity_name(&o.intensity).into());
        parts.push(t!("{} bande", "{} bands", o.bands));
        parts.push(match o.link.as_str() {
            "separati" => tr!("LR separati", "LR separate").into(),
            "sopra" => t!("LR uguali sopra {}", "LR linked above {}", plot::fmt_hz(o.link_above)),
            _ => tr!("LR uguali", "LR linked").into(),
        });
    }
    if o.source == "rumore" {
        parts.push(tr!("rumore", "noise").into());
    }
    let mut name = parts.join("-");
    if o.eq != "drizza" {
        if o.range_lo.is_none() && o.range_hi.is_none() {
            name += tr!(" zona auto", " auto range");
        } else {
            let z = |v: Option<f64>| v.map_or("auto".to_string(), plot::fmt_hz);
            name += &format!(" {}-{}", z(o.range_lo), z(o.range_hi));
        }
    }
    name
}

/// Cosa sta misurando `act-engine measure`.
#[derive(Clone, PartialEq)]
enum MeasKind {
    Points,
    /// Rumore marrone col microfono in movimento.
    Noise,
    /// Misura di verifica della variante con questo id.
    Verif(String),
}

/// Risultato del calcolo in sottofondo: giro, variante, scelte, correzione.
type BgResult = (u64, String, VarOpts, Result<Outcome, String>);

enum CalcMsg {
    /// Correzione calcolata per la variante `id` con le scelte `opts`; `store`: da salvare come
    /// profilo della variante (altrimenti solo per i grafici, all'apertura).
    Calc {
        r: Box<Result<Outcome, String>>,
        id: String,
        opts: VarOpts,
        store: bool,
    },
    Verify(String, Option<Vec<act_session::VerifyRow>>),
}

struct App {
    tab: Tab,
    /// Scheda del DSP esterno (thread che lo legge solo mentre è visibile).
    dsp: extdsp::Panel,
    settings: AppSettings,
    /// Selettore di file aperto (in un altro thread: il portale XDG blocca chi lo chiama).
    picking: Option<(PickKind, Receiver<Option<PathBuf>>)>,

    /// Copia di lavoro del progetto aperto e file `.actk` (None: mai salvato).
    dir: PathBuf,
    file: Option<PathBuf>,
    m: Manifest,
    /// `progetto.json` come scritto nella copia di lavoro.
    written: Manifest,
    /// Modifiche non ancora salvate nel file `.actk`.
    dirty: bool,
    pending: Option<Pending>,
    /// Dopo «Salva come…» chiesto da una domanda "salvare?": l'azione da fare poi.
    after_save: Option<Pending>,
    close_now: bool,
    quit_ok: bool,
    title: String,
    /// Copie di lavoro rimaste da un'esecuzione interrotta.
    orphans: Vec<(PathBuf, Option<PathBuf>)>,
    rename: Option<String>,
    /// Variante da eliminare, in attesa di conferma.
    confirm_delete: Option<String>,
    status: String,

    devices: Vec<Device>,
    /// Uscita e ingresso predefiniti del sistema.
    def_sink: Option<String>,
    def_source: Option<String>,
    dev_job: Option<Job>,
    dev_err: String,

    meas: Option<(Job, MeasKind)>,
    meas_log: Vec<String>,
    points: Vec<(usize, PointFile)>,
    /// Misura col rumore in movimento (`rumore/p1`), se c'è.
    noise: Option<PointFile>,
    plot_ch: usize,

    calc_rx: Option<Receiver<CalcMsg>>,
    /// Correzioni già calcolate in questa sessione, per variante: scelte, risultato, avviso sul
    /// profilo salvato. Così rivedere una variante è immediato.
    cache: std::collections::HashMap<String, (VarOpts, Outcome, bool)>,
    /// Calcolo in sottofondo delle varianti del progetto (all'apertura), con il suo numero di giro:
    /// i risultati di un giro vecchio (progetto o misure cambiati) si buttano.
    bg_rx: Option<Receiver<BgResult>>,
    bg_gen: u64,
    verifying: bool,
    /// Correzione calcolata della variante `outcome_for` (per i grafici).
    outcome: Option<Outcome>,
    outcome_for: String,
    calc_err: String,
    /// Avviso: il profilo salvato non è quello che dà il calcolo di oggi.
    stale: bool,
    sel_ch: usize,

    engine: Option<Job>,
    engine_log: Vec<String>,
    engine_target: String,
    /// Servizio `act-engine serve` acceso (uscite che gestisce) e da dove viene il profilo attivo
    /// dell'uscita del progetto; riletti ogni secondo.
    service: Option<Vec<String>>,
    out_info: Option<serde_json::Value>,
    /// EasyEffects è acceso (lo dice il servizio).
    easyeffects: bool,
    /// Interruttore del servizio (systemd o portale del Flatpak).
    switch: servizio::Switch,
    service_check: Option<std::time::Instant>,
    /// Bypass: suona la stanza senza correzione, allo stesso volume percepito della variante attiva.
    bypass: bool,
    /// Misura di verifica della variante scelta.
    verif: Option<PointFile>,
    /// Ritocchi di livello (dB) dell'ultima variante messa in ascolto: con e senza correzione.
    ab_levels: Option<Vec<f64>>,
    /// Solo per lo sviluppo (`ACT_SHOT=file.ppm`): screenshot della finestra e uscita.
    shot: Option<Shot>,
}

/// Screenshot automatico per lo sviluppo: `ACT_SHOT=file.ppm`, `ACT_SHOT_TAB=misura|correzione|dsp`,
/// `ACT_SHOT_PROJECT=file.actk` (o cartella di misure da importare), `ACT_SHOT_EE=preset.json` (variante
/// importata da EasyEffects), `ACT_SHOT_CALC=1` (calcolo e
/// verifica prima dello scatto), `ACT_SHOT_DO=misura|rumore|engine`, `ACT_SHOT_SAVE=file.actk` (salva
/// prima dello scatto), `ACT_SHOT_AB=b` (attiva l'ultima variante), `ACT_SHOT_DEL=1` (conferma di
/// eliminazione), `ACT_SHOT_VARIANTS=curva[:eq[:misure]],…`, `ACT_SHOT_SIZE=LxA` (finestra, in punti),
/// `ACT_SHOT_THEME=chiaro|scuro`, `ACT_SHOT_MOUSE=x,y[:clic|doppio|destro|giu|su|fondo];…` (mouse finto prima dello
/// scatto, un passo dopo l'altro, in punti; l'ultimo resta fermo lì: si vedono popup e menu).
struct Shot {
    path: String,
    frames: u32,
    calc: u8,
    asked: bool,
    /// `misura` (misura del punto 1) o `engine` (avvio, poi B = senza correzione).
    action: String,
    step: u32,
    save: Option<PathBuf>,
    /// Varianti da calcolare (e verificare) una dopo l'altra.
    queue: Vec<String>,
    mouse: prove::Mouse,
}

impl App {
    fn new(settings: AppSettings) -> App {
        let shot = std::env::var("ACT_SHOT").ok().map(|path| Shot {
            path,
            frames: 0,
            calc: if std::env::var_os("ACT_SHOT_CALC").is_some() {
                1
            } else {
                0
            },
            asked: false,
            action: std::env::var("ACT_SHOT_DO").unwrap_or_default(),
            step: 0,
            save: std::env::var_os("ACT_SHOT_SAVE").map(PathBuf::from),
            queue: Vec::new(),
            mouse: prove::Mouse::from_env(),
        });
        let mut a = App {
            tab: Tab::Misura,
            settings,
            picking: None,
            dir: PathBuf::new(),
            file: None,
            m: Manifest::default(),
            written: Manifest::default(),
            dirty: false,
            pending: None,
            after_save: None,
            close_now: false,
            quit_ok: false,
            title: String::new(),
            orphans: if shot.is_some() { Vec::new() } else { project::orphans() },
            rename: None,
            confirm_delete: None,
            status: String::new(),
            devices: Vec::new(),
            def_sink: None,
            def_source: None,
            dev_job: None,
            dev_err: String::new(),
            meas: None,
            meas_log: Vec::new(),
            noise: None,
            dsp: extdsp::Panel::default(),
            points: Vec::new(),
            plot_ch: 0,
            calc_rx: None,
            cache: Default::default(),
            bg_rx: None,
            bg_gen: 0,
            verifying: false,
            outcome: None,
            outcome_for: String::new(),
            calc_err: String::new(),
            stale: false,
            sel_ch: 0,
            engine: None,
            engine_log: Vec::new(),
            engine_target: String::new(),
            bypass: false,
            service: None,
            out_info: None,
            easyeffects: false,
            switch: servizio::Switch::new(),
            service_check: None,
            verif: None,
            ab_levels: None,
            shot,
        };
        a.refresh_devices();
        if let Some(p) = std::env::var_os("ACT_SHOT_PROJECT").map(PathBuf::from) {
            if p.is_dir() {
                a.new_project();
                a.import_folder(&p);
            } else {
                a.open_file(&p);
            }
            // ACT_SHOT_VARIANTS=flat,flat-direct,flat:drizza:rumore: una variante per curva[:eq[:misure]] (la prima è quella che c'è)
            if let Ok(list) = std::env::var("ACT_SHOT_VARIANTS") {
                for (i, t) in list.split(',').enumerate() {
                    if i > 0 {
                        a.add_variant();
                        a.rename = None;
                    }
                    // «curva[:eq[:misure]]», misure = punti o rumore
                    let mut parts = t.split(':');
                    let t = parts.next().unwrap_or("flat");
                    let eq = parts.next().unwrap_or("act");
                    let src = parts.next().unwrap_or("punti");
                    let v = a.m.cur_mut();
                    v.opts.target = t.to_string();
                    v.opts.eq = eq.to_string();
                    v.opts.source = src.to_string();
                    v.name = auto_name(&v.opts);
                }
            }
            // ACT_SHOT_EE=preset.json: variante importata da EasyEffects (non si calcola)
            if let Some(f) = std::env::var_os("ACT_SHOT_EE").map(PathBuf::from) {
                a.import_ee(&f);
            }
            // ACT_SHOT_DEL=1: finestra di conferma per eliminare la variante scelta
            if std::env::var_os("ACT_SHOT_DEL").is_some() {
                a.confirm_delete = Some(a.m.current.clone());
            }
            let ids: Vec<String> =
                a.m.variants
                    .iter()
                    .filter(|v| v.imported.is_none())
                    .map(|v| v.id.clone())
                    .collect();
            if let Some(s) = &mut a.shot {
                s.queue = ids.into_iter().rev().collect();
            }
            a.tab = match std::env::var("ACT_SHOT_TAB").as_deref() {
                Ok("correzione") => Tab::Correzione,
                Ok("ascolto") => Tab::Correzione,
                Ok("dsp") => Tab::Dsp,
                _ => Tab::Misura,
            };
            return a;
        }
        match a.settings.recent.first().cloned().filter(|f| f.is_file()) {
            Some(f) => a.open_file(&f),
            None => a.new_project(),
        }
        if a.dir.as_os_str().is_empty() {
            a.new_project();
        }
        a
    }

    /// Cartella di una variante nella copia di lavoro.
    fn var_dir(&self, id: &str) -> PathBuf {
        self.dir.join("varianti").join(id)
    }

    /// Ha un profilo calcolato?
    fn has_profile(&self, id: &str) -> bool {
        self.var_dir(id).join("profilo.json").is_file()
    }

    fn poll(&mut self) {
        if let Some((kind, rx)) = &self.picking {
            match rx.try_recv() {
                Ok(r) => {
                    let kind = *kind;
                    self.picking = None;
                    self.picked(kind, r);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.picking = None;
                    self.status = tr!("selettore di file non disponibile", "file picker not available").into();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(j) = &mut self.dev_job {
            if let Some(ok) = j.done() {
                if ok {
                    match jobs::parse_devices(&j.stdout()) {
                        Ok(d) => {
                            (self.def_sink, self.def_source) = (d.sink, d.source);
                            self.devices = d.list;
                            self.dev_err.clear();
                        }
                        Err(e) => self.dev_err = e,
                    }
                } else {
                    self.dev_err = j.lines().join("\n");
                }
                self.dev_job = None;
                self.fill_defaults();
            }
        }
        if let Some((j, kind)) = &mut self.meas {
            self.meas_log = j.lines();
            if let Some(ok) = j.done() {
                let kind = kind.clone();
                self.status = if ok {
                    tr!("misura finita", "measurement finished").into()
                } else {
                    tr!(
                        "misura non riuscita: vedi il registro",
                        "measurement failed: see the log"
                    )
                    .into()
                };
                self.meas = None;
                self.dirty = true;
                if let MeasKind::Verif(id) = kind {
                    // il confronto si vede sulla variante misurata
                    self.select_variant(&id);
                }
                self.reload_points();
            }
        }
        if let Some(j) = &mut self.engine {
            self.engine_log = j.lines();
            if j.done().is_some() {
                self.status = tr!("engine di correzione chiuso", "correction engine closed").into();
                self.engine = None;
            }
        }
        if let Some(rx) = &self.bg_rx {
            match rx.try_recv() {
                Ok((round, id, opts, r)) => {
                    if round == self.bg_gen {
                        if let Ok(o) = r {
                            // la variante scelta ha già il suo calcolo (o lo sta facendo): solo in memoria
                            if self.outcome_for != id {
                                self.calc_done(o, id, opts, false);
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.bg_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.calc_rx {
            if let Ok(m) = rx.try_recv() {
                self.calc_rx = None;
                match m {
                    CalcMsg::Calc { r, id, opts, store } => match *r {
                        Ok(o) => self.calc_done(o, id, opts, store),
                        Err(e) => self.calc_err = e,
                    },
                    CalcMsg::Verify(id, v) => {
                        self.verifying = false;
                        if let Some(x) = self.m.variants.iter_mut().find(|x| x.id == id) {
                            x.verify = v;
                        }
                    }
                }
            }
        }
    }

    fn busy(&self) -> bool {
        self.meas.is_some() || self.calc_rx.is_some() || self.picking.is_some()
    }
}

/// Riga del registro da mettere in evidenza.
fn is_warning(l: &str) -> bool {
    // l'engine scrive nella lingua che aveva la finestra quando è partito
    let l = l.to_lowercase();
    ["attenzione", "non riuscit", "errore", "warning", "failed", "error"]
        .iter()
        .any(|w| l.contains(w))
}

fn log_view(ui: &mut egui::Ui, id: &str, lines: &[String], h: f32) {
    if lines.is_empty() {
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(h)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for l in lines.iter().rev().take(300).rev() {
                let c = if is_warning(l) {
                    stile::avviso(ui)
                } else {
                    ui.visuals().weak_text_color()
                };
                // tagliata a destra: il testo intero compare al passaggio del mouse
                ui.add(
                    egui::Label::new(RichText::new(l).monospace().size(11.0).color(c))
                        .wrap_mode(egui::TextWrapMode::Truncate),
                );
            }
        });
}

/// Registro richiudibile; l'ultimo avviso resta visibile anche da chiuso.
fn log_section(ui: &mut egui::Ui, id: &str, title: &str, lines: &[String], h: f32, open: bool) {
    if lines.is_empty() {
        return;
    }
    let r = egui::CollapsingHeader::new(title)
        .id_salt(id)
        .default_open(open)
        .show(ui, |ui| log_view(ui, id, lines, h));
    stile::segui(&r);
    if r.fully_closed() {
        if let Some(l) = lines.iter().rev().find(|l| is_warning(l)) {
            stile::riga_avviso(ui, l, "");
        }
    }
}

/// Colonna a sinistra di una scheda (scorre da sola se non ci sta).
fn side(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::SidePanel::left(egui::Id::new(id))
        .resizable(false)
        .exact_width(width)
        .frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin {
            left: 14,
            right: 6,
            top: 12,
            bottom: 12,
        }))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("colonna")
                .auto_shrink(false)
                .show(ui, |ui| column(ui, add));
        });
}

/// Contenuto che lascia libero, a destra, il posto della barra di scorrimento.
fn column(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.set_max_width(ui.available_width() - 8.0);
    add(ui);
}

/// Parte principale di una scheda.
fn page(ctx: &egui::Context, add: impl FnOnce(&mut egui::Ui)) {
    egui::CentralPanel::default()
        .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin {
            left: 16,
            right: 8,
            top: 12,
            bottom: 12,
        }))
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("pagina")
                .auto_shrink(false)
                .show(ui, |ui| column(ui, add));
        });
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(s) = &mut self.shot {
            s.mouse.feed(raw);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.refresh_service();
        // lo stato del servizio cambia anche senza input: si ridisegna almeno ogni secondo
        ctx.request_repaint_after(Duration::from_secs(1));
        self.dsp.tick(ctx, self.tab == Tab::Dsp);
        // chiusura della finestra con modifiche non salvate: prima la domanda
        if ctx.input(|i| i.viewport().close_requested()) && self.dirty && !self.quit_ok && self.shot.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }
        let bar = |m: egui::Margin| egui::Frame::side_top_panel(&ctx.style()).inner_margin(m);
        egui::TopBottomPanel::top("top")
            .frame(bar(egui::Margin::symmetric(12, 7)))
            .show(ctx, |ui| self.top_bar(ui));
        egui::TopBottomPanel::bottom("stato")
            .frame(bar(egui::Margin::symmetric(14, 4)))
            .show(ctx, |ui| {
                ui.add(egui::Label::new(stile::tenue(&self.status)).truncate());
            });
        match self.tab {
            Tab::Misura => self.tab_misura(ctx),
            Tab::Correzione => self.tab_correzione(ctx),
            Tab::Dsp => page(ctx, |ui| self.dsp.ui(ui)),
        }
        self.save_dialog(ctx);
        self.delete_dialog(ctx);
        self.sync_manifest(true);
        let title = format!(
            "{}{} – ACT – Audio Calibration Toolkit",
            if self.dirty { "● " } else { "" },
            self.project_name()
        );
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        if self.close_now {
            self.close_now = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.dev_shot(ctx);
        if self.meas.is_some()
            || self.engine.is_some()
            || self.dev_job.is_some()
            || self.calc_rx.is_some()
            || self.picking.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }
}

impl Drop for App {
    /// Alla chiusura: ferma i processi figli e toglie la copia di lavoro (il progetto vero è il
    /// file `.actk`; se il programma si chiude male la copia resta e si può recuperare).
    fn drop(&mut self) {
        self.close_project();
    }
}

#[cfg(test)]
mod tests {
    use super::is_warning;

    #[test]
    fn avvisi_del_motore_nelle_due_lingue() {
        for l in [
            "attenzione: volume cambiato",
            "misura non riuscita",
            "warning: volume changed",
            "measurement failed",
            "Error: no reply",
        ] {
            assert!(is_warning(l), "{l}");
        }
        assert!(!is_warning("engine started on test_out"));
    }
}
