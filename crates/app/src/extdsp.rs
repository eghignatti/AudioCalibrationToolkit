//! Scheda «DSP esterno»: comando del DSP del sub (the t.racks DSP 4x4 Mini / Mini Pro via USB).
//!
//! Il DSP si apre in un thread solo mentre la scheda è visibile e si chiude appena la si lascia,
//! così resta libero per il programma del produttore. La finestra modifica una copia della
//! configurazione (`want`) e la manda al thread, che scrive solo le differenze e, quando le modifiche si
//! fermano, rilegge e controlla. Prima della prima modifica lo stato si salva in un file.

mod canali;

use crate::stile::{self, Aiuto};
use act_core::lingua::Testo;
use act_core::{t, tr};
use act_extdsp::{Config, Device, Levels, Link, State};
use eframe::egui;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Comando che installa la regola udev (accesso al DSP per l'utente della sessione).
const UDEV_CMD: &str = "echo 'SUBSYSTEM==\"hidraw\", ATTRS{idVendor}==\"0168\", ATTRS{idProduct}==\"0821\", TAG+=\"uaccess\"' | sudo tee /etc/udev/rules.d/70-act-dsp-tracks.rules && sudo udevadm control --reload-rules && sudo udevadm trigger --subsystem-match=hidraw --action=change";

/// Intervallo fra due letture dei livelli (come il programma del produttore).
const POLL: Duration = Duration::from_millis(150);
/// Quiete dopo l'ultima modifica prima di rileggere e controllare.
const SETTLE: Duration = Duration::from_millis(400);
/// Modifiche più vicine di così sono un passo solo di «Annulla» (un cursore trascinato).
const ONE_STEP: Duration = Duration::from_millis(700);
const MAX_UNDO: usize = 100;
/// Copie automatiche che si tengono.
const MAX_COPIES: usize = 20;

const ABOUT: Testo = Testo(
    "the t.racks DSP 4x4 Mini / Mini Pro via USB\nLe modifiche si sentono subito, ma restano nel DSP solo se le salvi \
     in un preset. Mentre questa scheda è aperta il DSP è occupato da ACT: per usare il programma del produttore passa \
     a un'altra scheda.",
    "the t.racks DSP 4x4 Mini / Mini Pro via USB\nYou hear the changes at once, but they stay in the DSP only if you \
     save them to a preset. While this tab is open the DSP is in use by ACT: to use the manufacturer's program, switch \
     to another tab.",
);

enum Cmd {
    Reread,
    /// Porta il DSP a questa configurazione (col numero della modifica).
    Set(u64, Box<Config>),
    Load(u8),
    Store(u8, String),
}

#[derive(Clone, Copy, PartialEq)]
enum Why {
    Read,
    Loaded,
    Stored,
}

enum Msg {
    /// Stato riletto, e l'ultima modifica che comprende.
    State(u64, Why, Box<State>),
    /// Configurazione riletta dopo la modifica; il testo c'è se qualcosa non è andato.
    Checked(u64, Box<Config>, Option<String>),
    /// Un'operazione rifiutata: il DSP è rimasto com'era.
    Refused(String),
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
        // chiudere il canale ferma il thread (dopo i comandi già in coda), che chiude il DSP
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

/// Il thread del DSP.
fn run(ctx: egui::Context, rx: Receiver<Cmd>, tx: Sender<Msg>, gen0: u64) {
    let end = act_extdsp::open().and_then(|mut d| serve(&ctx, &mut d, &rx, &tx, gen0));
    if let Err(e) = end {
        let _ = tx.send(failure(&e));
        ctx.request_repaint();
    }
}

fn serve<L: Link>(
    ctx: &egui::Context,
    d: &mut Device<L>,
    rx: &Receiver<Cmd>,
    tx: &Sender<Msg>,
    mut done: u64,
) -> Result<(), act_extdsp::Error> {
    let send = |m: Msg| {
        let _ = tx.send(m);
        ctx.request_repaint();
    };
    let st = d.state()?;
    // ciò che il DSP ha ora, per quanto se ne sa
    let mut cur = st.config.clone();
    send(Msg::State(done, Why::Read, Box::new(st)));
    let mut check: Option<Instant> = None;
    let mut last_levels = Instant::now();
    let mut queue: VecDeque<Cmd> = VecDeque::new();
    loop {
        if queue.is_empty() {
            match rx.recv_timeout(POLL.saturating_sub(last_levels.elapsed())) {
                Ok(c) => queue.push_back(c),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        queue.extend(rx.try_iter());
        match queue.pop_front() {
            // di più modifiche in fila conta l'ultima
            Some(Cmd::Set(..)) if matches!(queue.front(), Some(Cmd::Set(..))) => continue,
            Some(Cmd::Set(n, want)) => {
                done = n;
                match d.apply(&cur, &want) {
                    Ok(()) => {
                        cur = *want;
                        check = Some(Instant::now());
                    }
                    Err(e) => {
                        // si riparte da ciò che il DSP ha davvero
                        let (real, _) = d.config()?;
                        cur = real;
                        check = None;
                        send(Msg::Checked(done, Box::new(cur.clone()), Some(e.to_string())));
                    }
                }
            }
            Some(c) => {
                let (r, why) = match &c {
                    Cmd::Load(n) => (d.load_preset(*n), Why::Loaded),
                    Cmd::Store(n, name) => (d.store_preset(*n, name, true), Why::Stored),
                    _ => (Ok(()), Why::Read),
                };
                if let Err(e) = r {
                    send(Msg::Refused(e.to_string()));
                }
                let st = d.state()?;
                cur = st.config.clone();
                check = None;
                send(Msg::State(done, why, Box::new(st)));
            }
            None => {}
        }
        if check.is_some_and(|t| t.elapsed() >= SETTLE) {
            check = None;
            let (real, err) = match d.verify(&cur) {
                Ok(c) => (c, None),
                Err(e) => {
                    let (real, _) = d.config()?;
                    (real, Some(e.to_string()))
                }
            };
            cur = real;
            send(Msg::Checked(done, Box::new(cur.clone()), err));
        }
        if last_levels.elapsed() >= POLL {
            last_levels = Instant::now();
            send(Msg::Levels(d.levels()?));
        }
    }
}

/// Domanda aperta nella scheda.
pub enum Ask {
    /// Collegare `other` a `ch`.
    Link {
        ch: usize,
        other: usize,
    },
    /// Caricare un preset con modifiche non salvate.
    Load(u8),
    Store {
        slot: u8,
        name: String,
    },
}

pub struct Panel {
    worker: Option<Worker>,
    pub state: Option<State>,
    /// Configurazione mostrata: quella chiesta al DSP.
    want: Option<Config>,
    /// Com'era all'apertura (o dopo aver caricato un preset).
    initial: Option<Config>,
    undo: Vec<Config>,
    last_edit: Option<Instant>,
    /// Numero dell'ultima modifica, e dell'ultima controllata nel DSP.
    edits: u64,
    checked: u64,
    /// Com'era all'ultima apertura o all'ultimo preset caricato o salvato.
    saved: Option<Config>,
    /// Modifiche non salvate in un preset.
    dirty: bool,
    /// Copia automatica già fatta per questa apertura.
    copied: bool,
    /// In attesa di una lettura completa: niente modifiche.
    busy: bool,
    note: Option<String>,
    ask: Option<Ask>,
    picking: Option<(bool, Receiver<Option<PathBuf>>)>,
    /// Copia su file da fare appena arriva la prossima lettura.
    to_save: Option<PathBuf>,
    levels: Option<Levels>,
    meters: [canali::Meter; 8],
    /// Canale mostrato sotto (0–3 ingressi, 4–7 uscite) e banda PEQ scelta.
    sel: usize,
    band: usize,
    error: Option<(String, bool)>,
    /// Il thread è finito (con errore): si riparte solo con «Riprova».
    stopped: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Panel {
            worker: None,
            state: None,
            want: None,
            initial: None,
            undo: Vec::new(),
            last_edit: None,
            edits: 0,
            checked: 0,
            saved: None,
            dirty: false,
            copied: false,
            busy: false,
            note: None,
            ask: None,
            picking: None,
            to_save: None,
            levels: None,
            meters: Default::default(),
            sel: 4,
            band: 0,
            error: None,
            stopped: false,
        }
    }
}

/// Cartella delle copie automatiche.
fn copies_dir() -> PathBuf {
    act_session::paths::config_dir().join("dsp")
}

/// Salva lo stato prima delle modifiche, e toglie le copie più vecchie.
fn save_copy(st: &State) -> Result<(), String> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let dir = copies_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    save_state(st, &dir.join(format!("prima-{secs}.json")))?;
    let mut old: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("prima-")))
        .collect();
    old.sort();
    for p in old.iter().rev().skip(MAX_COPIES) {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

fn save_state(st: &State, file: &Path) -> Result<(), String> {
    let txt = serde_json::to_string_pretty(&st.to_json()).map_err(|e| e.to_string())?;
    act_session::files::write_atomic(file, txt + "\n")
}

fn read_state(file: &Path) -> Result<State, String> {
    let bad = |e: String| format!("{}: {e}", file.display());
    let txt = std::fs::read_to_string(file).map_err(|e| bad(e.to_string()))?;
    let v = serde_json::from_str(&txt).map_err(|e| bad(e.to_string()))?;
    State::from_json(&v).map_err(bad)
}

impl Panel {
    fn start(&mut self, ctx: &egui::Context) {
        let (tx, rx_cmd) = channel();
        let (tx_msg, rx) = channel();
        let (c, n) = (ctx.clone(), self.edits);
        let handle = std::thread::Builder::new()
            .name("dsp-esterno".into())
            .spawn(move || run(c, rx_cmd, tx_msg, n))
            .ok();
        self.worker = Some(Worker { tx, rx, handle });
        self.error = None;
        self.stopped = false;
        self.busy = true;
    }

    fn send(&self, c: Cmd) {
        if let Some(w) = &self.worker {
            let _ = w.tx.send(c);
        }
    }

    /// Da chiamare a ogni fotogramma: apre il DSP se la scheda è visibile, lo chiude se no.
    pub fn tick(&mut self, ctx: &egui::Context, visible: bool) {
        if !visible {
            self.worker = None;
            self.stopped = false;
            self.ask = None;
            return;
        }
        if self.worker.is_none() && !self.stopped {
            self.start(ctx);
        }
        let msgs: Vec<Msg> = self.worker.iter().flat_map(|w| w.rx.try_iter()).collect();
        for m in msgs {
            self.receive(m);
        }
        self.picked();
    }

    fn receive(&mut self, m: Msg) {
        match m {
            Msg::State(n, why, s) => {
                self.busy = false;
                if n == self.edits {
                    let c = &s.config;
                    // il nome della configurazione cambia salvandola: non è una regolazione
                    for x in [&mut self.want, &mut self.initial, &mut self.saved]
                        .into_iter()
                        .flatten()
                        .chain(&mut self.undo)
                    {
                        x.name.clone_from(&c.name);
                    }
                    // stessa configurazione di prima: «Annulla» vale ancora
                    if why == Why::Loaded || self.want.as_ref() != Some(c) {
                        self.want = Some(c.clone());
                        self.initial = Some(c.clone());
                        self.saved = Some(c.clone());
                        self.undo.clear();
                        self.copied = false;
                        self.dirty = false;
                    }
                    if why == Why::Stored && self.note.is_none() {
                        self.saved = Some(c.clone());
                        self.dirty = false;
                    }
                    self.checked = n;
                }
                if let Some(f) = self.to_save.take() {
                    self.note = save_state(&s, &f).err();
                }
                self.state = Some(*s);
            }
            Msg::Checked(n, c, err) => {
                if n == self.edits {
                    self.checked = n;
                    self.want = Some(*c);
                }
                if err.is_some() {
                    self.note = err;
                }
            }
            Msg::Refused(e) => self.note = Some(e),
            Msg::Levels(l) => self.levels = Some(l),
            Msg::Error(e, denied) => {
                self.error = Some((e, denied));
                self.levels = None;
                self.worker = None;
                self.stopped = true;
                self.busy = false;
                self.ask = None;
            }
        }
    }

    /// Nuova configurazione da mandare al DSP.
    fn commit(&mut self, mut new: Config, step: bool) {
        let Some(old) = self.want.clone() else { return };
        new.sync_links();
        if new == old {
            return;
        }
        if !self.copied {
            // lo stato riletto all'apertura è quello di prima delle modifiche
            if let Some(Err(e)) = self.state.as_ref().map(save_copy) {
                self.note = Some(t!("copia di sicurezza non salvata: {e}", "safety copy not saved: {e}"));
            }
            self.copied = true;
        }
        if step || self.last_edit.is_none_or(|t| t.elapsed() > ONE_STEP) {
            self.undo.push(old);
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        }
        self.last_edit = Some(Instant::now());
        self.push(new);
    }

    fn push(&mut self, new: Config) {
        self.edits += 1;
        self.dirty = self.saved.as_ref() != Some(&new);
        self.send(Cmd::Set(self.edits, Box::new(new.clone())));
        self.want = Some(new);
    }

    /// Ancora in attesa della prima lettura o di un controllo (per le schermate di prova).
    pub fn loading(&self) -> bool {
        self.worker.is_some()
            && (self.want.is_none() || self.levels.is_none() || self.checked != self.edits)
            && self.error.is_none()
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            stile::sezione(ui, tr!("DSP esterno", "External DSP"), ABOUT.s());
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
                self.worker.is_some() && !self.busy,
                "⟲",
                tr!(
                    "Rileggi\nLegge di nuovo tutta la configurazione del DSP",
                    "Read again\nReads the whole DSP configuration again"
                ),
            )
            .clicked()
            {
                self.busy = true;
                self.send(Cmd::Reread);
            }
            if self.busy {
                ui.spinner();
                ui.label(stile::tenue(if self.state.is_none() {
                    tr!("lettura del DSP…", "reading the DSP…")
                } else {
                    tr!("il DSP lavora…", "the DSP is working…")
                }));
            } else if self.want.is_some() && !self.stopped {
                let (text, help) = if self.checked != self.edits {
                    (tr!("scrivo…", "writing…"), "")
                } else if self.dirty {
                    (
                        tr!("modifiche non salvate in un preset", "changes not saved to a preset"),
                        tr!(
                            "Il DSP le ha già e suona così, ma caricando un preset si perdono",
                            "The DSP already has them and plays this way, but loading a preset loses them"
                        ),
                    )
                } else {
                    ("", "")
                };
                let r = ui.label(stile::tenue(text));
                if !help.is_empty() {
                    r.aiuto(help);
                }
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
        if let Some(n) = self.note.clone() {
            ui.horizontal(|ui| {
                if ui.button("OK").clicked() {
                    self.note = None;
                }
                stile::riga_errore(ui, &n);
            });
        }
        let live = self.worker.is_some() && !self.busy && !self.stopped;
        ui.add_enabled_ui(live, |ui| self.toolbar(ui));
        // dopo la barra: «Annulla» cambia la configurazione da mostrare
        let Some(mut c) = self.want.clone() else { return };
        ui.add_space(6.0);
        let lv = self.levels.unwrap_or_default();
        let levels: [u32; 8] = std::array::from_fn(|k| if k < 4 { lv.inputs[k] } else { lv.outputs[k - 4] });
        ui.add_enabled_ui(live, |ui| {
            canali::strips(ui, &mut c, &mut self.sel, &levels, lv.limiting, &mut self.meters);
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(4.0);
            // ogni canale ha i suoi comandi: niente valori a metà passando da uno all'altro
            ui.push_id(("dsp_canale", self.sel), |ui| {
                canali::detail(ui, &mut c, self.sel, &mut self.band, &mut self.ask);
            });
        });
        if live && self.want.as_ref() != Some(&c) {
            self.commit(c, false);
        }
        self.dialog(ui.ctx());
    }

    /// Preset, annulla, copie su file.
    fn toolbar(&mut self, ui: &mut egui::Ui) {
        let Some(st) = &self.state else { return };
        let (active, used) = (st.active_preset, st.used_presets());
        let text = st.active_name();
        let about = t!(
            "Preset del DSP\nSceglierne uno lo carica, e il suono cambia subito. Configurazione attiva: «{}», {}.",
            "Presets of the DSP\nChoosing one loads it, and the sound changes at once. Active configuration: «{}», {}.",
            st.config.name,
            st.firmware
        );
        let mut load = None;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("dsp_preset")
                .width(210.0)
                .selected_text(text)
                .show_ui(ui, |ui| {
                    for n in &used {
                        let slot: u8 = n[1..3].parse().unwrap_or(0);
                        if ui.selectable_label(slot == active, n).clicked() {
                            load = Some(slot);
                        }
                    }
                })
                .response
                .aiuto(&about);
            if ui
                .button(tr!("Salva nel DSP…", "Save to the DSP…"))
                .aiuto(tr!(
                    "Salva la configurazione attiva in un preset del DSP",
                    "Saves the active configuration to a preset of the DSP"
                ))
                .clicked()
            {
                let slot = if active == 0 { self.free_slot() } else { active };
                self.ask = Some(Ask::Store {
                    slot,
                    name: self.slot_name(slot),
                });
            }
            ui.separator();
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new(tr!("Annulla", "Undo")))
                .aiuto(tr!("Toglie l'ultima modifica", "Takes back the last change"))
                .clicked()
            {
                if let Some(c) = self.undo.pop() {
                    self.last_edit = None;
                    self.push(c);
                }
            }
            let changed = self.initial.is_some() && self.initial != self.want;
            if ui
                .add_enabled(changed, egui::Button::new(tr!("Com'era all'inizio", "As it was")))
                .aiuto(tr!(
                    "Rimette tutto com'era all'apertura della scheda (o dopo l'ultimo preset caricato)",
                    "Puts everything back as it was when the tab was opened (or after the last preset loaded)"
                ))
                .clicked()
            {
                if let Some(c) = self.initial.clone() {
                    self.commit(c, true);
                }
            }
            ui.separator();
            let free = self.picking.is_none();
            if ui
                .add_enabled(free, egui::Button::new(tr!("Copia su file…", "Copy to file…")))
                .aiuto(tr!(
                    "Salva tutta la configurazione del DSP in un file",
                    "Saves the whole configuration of the DSP to a file"
                ))
                .clicked()
            {
                self.pick(true);
            }
            if ui
                .add_enabled(free, egui::Button::new(tr!("Da file…", "From file…")))
                .aiuto(tr!(
                    "Riprende la configurazione da un file\nACT ne salva una copia da solo prima della prima modifica: \
                     sono i file «prima-…».",
                    "Takes the configuration from a file\nACT saves a copy by itself before the first change: they are \
                     the «prima-…» files."
                ))
                .clicked()
            {
                self.pick(false);
            }
        });
        if let Some(n) = load {
            if self.dirty {
                self.ask = Some(Ask::Load(n));
            } else {
                self.load(n);
            }
        }
    }

    fn load(&mut self, slot: u8) {
        self.busy = true;
        self.note = None;
        self.send(Cmd::Load(slot));
    }

    fn slot_empty(&self, slot: u8) -> bool {
        self.state
            .as_ref()
            .and_then(|s| s.preset_names.get(slot as usize - 1))
            .is_none_or(|n| n == "Default Preset")
    }

    fn free_slot(&self) -> u8 {
        (1..=30).find(|&n| self.slot_empty(n)).unwrap_or(1)
    }

    fn slot_name(&self, slot: u8) -> String {
        match &self.state {
            Some(s) if !self.slot_empty(slot) => s.preset_names[slot as usize - 1].clone(),
            _ => "ACT".into(),
        }
    }

    fn pick(&mut self, save: bool) {
        let (tx, rx) = channel();
        let dir = copies_dir();
        std::thread::spawn(move || {
            let mut d = rfd::FileDialog::new()
                .set_title(if save {
                    tr!("Copia della configurazione del DSP", "Copy of the DSP configuration")
                } else {
                    tr!("Configurazione del DSP da riprendere", "DSP configuration to take back")
                })
                .add_filter(tr!("Stato del DSP (.json)", "DSP state (.json)"), &["json"]);
            if save {
                d = d.set_file_name("dsp.json");
            } else if dir.is_dir() {
                d = d.set_directory(&dir);
            }
            let _ = tx.send(if save { d.save_file() } else { d.pick_file() });
        });
        self.picking = Some((save, rx));
    }

    fn picked(&mut self) {
        let Some((save, rx)) = &self.picking else { return };
        let (save, file) = match rx.try_recv() {
            Ok(f) => (*save, f),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => (*save, None),
        };
        self.picking = None;
        let Some(file) = file else { return };
        if save {
            self.save_when_checked(&file);
            return;
        }
        match read_state(&file) {
            Ok(s) if self.worker.is_some() && !self.busy => {
                let mut c = s.config;
                if let Some(w) = &self.want {
                    c.name = w.name.clone();
                }
                self.commit(c, true);
            }
            Ok(_) => self.note = Some(tr!("il DSP non è pronto: riprova", "the DSP is not ready: try again").into()),
            Err(e) => self.note = Some(e),
        }
    }

    /// La copia contiene l'immagine del DSP, quindi serve una lettura fatta dopo l'ultima modifica.
    fn save_when_checked(&mut self, file: &Path) {
        let r = match (&self.state, &self.want) {
            (Some(s), Some(w)) => {
                if s.config == *w {
                    save_state(s, file)
                } else {
                    self.to_save = Some(file.to_path_buf());
                    self.busy = true;
                    self.send(Cmd::Reread);
                    return;
                }
            }
            _ => return,
        };
        if let Err(e) = r {
            self.note = Some(e);
        }
    }

    fn dialog(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.ask.take() else { return };
        // None = resta aperta, Some(false) = annullata
        let mut choice = None;
        let mut ask = ask;
        let used: Vec<String> = (1..=30)
            .map(|n| {
                if self.slot_empty(n) {
                    t!("U{n:02} (vuoto)", "U{n:02} (empty)")
                } else {
                    format!("U{n:02} {}", self.slot_name(n))
                }
            })
            .collect();
        egui::Modal::new(egui::Id::new("dsp_domanda")).show(ctx, |ui| {
            ui.set_width(380.0);
            let (go, danger) = match &mut ask {
                Ask::Link { ch, other } => {
                    let (a, b) = (canali::short(*ch), canali::short(*other));
                    ui.heading(t!("Collegare {b} a {a}?", "Link {b} to {a}?"));
                    ui.label(t!(
                        "{b} prende le regolazioni di {a}, guadagno compreso, e da ora cambiano insieme. Nome e ingressi sommati restano i suoi.",
                        "{b} takes the settings of {a}, gain included, and from now on they change together. It keeps its own name and summed inputs."
                    ));
                    (tr!("Collega", "Link"), false)
                }
                Ask::Load(n) => {
                    ui.heading(t!("Caricare U{n:02}?", "Load U{n:02}?"));
                    ui.label(tr!(
                        "Le modifiche non salvate in un preset si perdono.",
                        "The changes not saved to a preset are lost."
                    ));
                    (tr!("Carica", "Load"), true)
                }
                Ask::Store { slot, name } => {
                    ui.heading(tr!("Salva nel DSP", "Save to the DSP"));
                    let before = *slot;
                    stile::riga(ui, "Preset", "", |ui| {
                        egui::ComboBox::from_id_salt("dsp_salva_in")
                            .width(210.0)
                            .selected_text(&used[*slot as usize - 1])
                            .show_ui(ui, |ui| {
                                for (k, n) in used.iter().enumerate() {
                                    ui.selectable_value(slot, k as u8 + 1, n);
                                }
                            });
                    });
                    if *slot != before {
                        *name = self.slot_name(*slot);
                    }
                    stile::riga(
                        ui,
                        tr!("Nome", "Name"),
                        tr!(
                            "Al massimo 14 caratteri senza accenti",
                            "At most 14 characters, no accents"
                        ),
                        |ui| {
                            ui.add(egui::TextEdit::singleline(name).char_limit(14).desired_width(200.0));
                            name.retain(|x| (' '..='~').contains(&x));
                        },
                    );
                    let over = !self.slot_empty(*slot);
                    if over {
                        stile::riga_avviso(
                            ui,
                            &t!(
                                "Sostituisce il contenuto di «{}»",
                                "Replaces the contents of «{}»",
                                used[*slot as usize - 1]
                            ),
                            "",
                        );
                    }
                    (
                        if over {
                            tr!("Sostituisci", "Replace")
                        } else {
                            tr!("Salva", "Save")
                        },
                        over,
                    )
                }
            };
            // un preset senza nome, o chiamato come quelli vuoti, non si ritroverebbe
            let ok =
                !matches!(&ask, Ask::Store { name, .. } if name.trim().is_empty() || name.trim() == "Default Preset");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let b = if danger {
                    stile::pericolo(go, ui)
                } else {
                    stile::principale(go, ui)
                };
                if ui.add_enabled(ok, b).clicked() {
                    choice = Some(true);
                }
                if ui.button(tr!("Annulla", "Cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    choice = Some(false);
                }
            });
        });
        match (choice, ask) {
            (None, a) => self.ask = Some(a),
            (Some(false), _) => {}
            (_, Ask::Link { ch, other }) => {
                if let Some(mut c) = self.want.clone() {
                    c.link(ch, other, true);
                    self.commit(c, true);
                }
            }
            (_, Ask::Load(n)) => self.load(n),
            (_, Ask::Store { slot, name }) => {
                self.busy = true;
                self.note = None;
                self.send(Cmd::Store(slot, name.trim().into()));
            }
        }
    }
}
