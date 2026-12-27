//! Misura con lo sweep: `act-engine measure`.
//!
//! Un nodo filtro con un'uscita per canale da misurare e un ingresso per il microfono. Nello
//! stesso ciclo del grafo si scrive lo sweep e si registra il microfono: riproduzione e
//! registrazione partono dallo stesso campione, quindi gli arrivi dei canali sono confrontabili
//! (comprendono la latenza della scheda, uguale per tutti). I tempi sono quelli di
//! [`act_core::measure::Plan`] (come RoomCurve: uno sweep di 3 s per canale, 1,6 s di coda).
//!
//! ```text
//! act-engine measure [--out NODO] [--channels FL,FR] [--in NODO] [--in-port PORTA]
//!                    [--level -20] [--cal FILE] [--save CARTELLA]
//! ```

use crate::args;
use crate::pw::{self, Cycle, End, FilterNode, PortSpec, Process, Route};
use crate::volume::{self, Volume};
use act_core::lingua::Testo;
use act_core::measure::{MeasWarning, Method, Plan, PointFile, PointMeas, analyze};
use act_core::noise::{NoisePlan, NoiseWarning, analyze_noise, brown_noise};
use act_core::{ChannelMeas, MicCal, grid};
use act_core::{t, tr};
use act_session::files::{load_cal, write_atomic};
use pipewire as pwr;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

/// Livello più alto ammesso per lo sweep (dBFS), come RoomCurve.
const MAX_LEVEL: f64 = -3.0;
/// Collegamenti stabili per tanto prima di partire (s).
const ARM: f64 = 0.3;
/// Attesa massima dei nodi e dei collegamenti (s).
const WAIT: f64 = 5.0;

const WAITING: u8 = 0;
const RUNNING: u8 = 1;
const DONE: u8 = 2;
const FAILED_RATE: u8 = 3;
const FAILED_LINK: u8 = 4;

/// Stato condiviso fra il thread audio e il controllo.
#[derive(Default)]
pub struct Shared {
    state: AtomicU8,
    /// Campioni già suonati/registrati.
    pos: AtomicUsize,
    rate: AtomicU32,
    /// Salti dell'orologio del grafo durante la misura (cicli persi).
    glitches: AtomicU32,
}

/// Suona gli sweep e registra il microfono (thread audio).
pub struct Player {
    /// Segnale di ogni canale (sweep uguali, o rumori diversi).
    signals: Vec<Vec<f32>>,
    starts: Vec<usize>,
    gains: Vec<f32>,
    rec: Vec<f32>,
    /// Suonato su tutte le uscite dopo la registrazione (avviso: punto finito).
    cue: Vec<f32>,
    fs: u32,
    pos: usize,
    stable: usize,
    arm: usize,
    next_clock: Option<u64>,
    shared: Arc<Shared>,
}

impl Player {
    #[cfg(test)]
    pub fn new(plan: &Plan, gains_db: &[f64]) -> (Player, Arc<Shared>) {
        Player::with_cue(plan, gains_db, Vec::new())
    }

    #[cfg(test)]
    pub fn with_cue(plan: &Plan, gains_db: &[f64], cue: Vec<f32>) -> (Player, Arc<Shared>) {
        Player::program(&Program::sweep(plan), gains_db, cue)
    }

    pub fn program(pg: &Program, gains_db: &[f64], cue: Vec<f32>) -> (Player, Arc<Shared>) {
        let shared = Arc::new(Shared::default());
        let p = Player {
            signals: pg.signals.clone(),
            starts: pg.starts.clone(),
            gains: gains_db.iter().map(|g| 10f64.powf(g / 20.0) as f32).collect(),
            rec: vec![0.0; pg.len],
            cue,
            fs: pg.fs as u32,
            pos: 0,
            stable: 0,
            arm: (ARM * pg.fs) as usize,
            next_clock: None,
            shared: shared.clone(),
        };
        (p, shared)
    }

    pub fn recording(self) -> Vec<f32> {
        self.rec
    }
}

impl Process for Player {
    fn process(&mut self, c: &Cycle, ins: &[Option<&[f32]>], outs: &mut [&mut [f32]]) {
        for o in outs.iter_mut() {
            o.fill(0.0);
        }
        let all_out = if outs.len() >= 64 {
            u64::MAX
        } else {
            (1u64 << outs.len()) - 1
        };
        let linked = ins.first().is_some_and(|i| i.is_some()) && c.outs_linked & all_out == all_out;
        let sh = &self.shared;
        sh.rate.store(c.rate, Ordering::Relaxed);
        match sh.state.load(Ordering::Relaxed) {
            WAITING => {
                if !linked {
                    self.stable = 0;
                    return;
                }
                if c.rate != self.fs {
                    sh.state.store(FAILED_RATE, Ordering::Relaxed);
                    return;
                }
                self.stable += c.n;
                if self.stable < self.arm {
                    return;
                }
                sh.state.store(RUNNING, Ordering::Relaxed);
            }
            RUNNING => {}
            _ => return,
        }
        if c.rate != self.fs {
            sh.state.store(FAILED_RATE, Ordering::Relaxed);
            return;
        }
        if !linked {
            sh.state.store(FAILED_LINK, Ordering::Relaxed);
            return;
        }
        if self.next_clock.is_some_and(|nc| nc != c.position) {
            sh.glitches.fetch_add(1, Ordering::Relaxed);
        }
        self.next_clock = Some(c.position + c.n as u64);
        let rl = self.rec.len();
        if self.pos >= rl {
            // dopo la registrazione: l'avviso acustico
            let n = c.n.min(rl + self.cue.len() - self.pos);
            let cue = &self.cue[self.pos - rl..self.pos - rl + n];
            for o in outs.iter_mut() {
                o[..n].copy_from_slice(cue);
            }
            self.pos += n;
            if self.pos >= rl + self.cue.len() {
                sh.state.store(DONE, Ordering::Relaxed);
            }
            return;
        }
        let n = c.n.min(rl - self.pos);
        let pos = self.pos;
        for (k, o) in outs.iter_mut().enumerate() {
            let (s, g, sig) = (self.starts[k], self.gains[k], &self.signals[k]);
            let len = sig.len();
            if pos + n <= s || pos >= s + len {
                continue;
            }
            for (i, v) in o[..n].iter_mut().enumerate() {
                let t = pos + i;
                if t >= s && t < s + len {
                    *v = sig[t - s] * g;
                }
            }
        }
        if let Some(Some(inp)) = ins.first() {
            self.rec[pos..pos + n].copy_from_slice(&inp[..n]);
        }
        self.pos += n;
        sh.pos.store(self.pos, Ordering::Relaxed);
        if self.pos >= rl && self.cue.is_empty() {
            sh.state.store(DONE, Ordering::Relaxed);
        }
    }
}

/// Cosa suonare: un segnale per canale, l'inizio di ciascuno, la durata totale.
pub struct Program {
    pub signals: Vec<Vec<f32>>,
    pub starts: Vec<usize>,
    pub len: usize,
    pub fs: f64,
    /// "sweep" o "rumore" (per i messaggi).
    pub what: &'static str,
}

impl Program {
    pub fn sweep(plan: &Plan) -> Program {
        let sw = plan.sweep();
        Program {
            signals: vec![sw; plan.channels],
            starts: (0..plan.channels).map(|i| plan.start(i)).collect(),
            len: plan.len(),
            fs: plan.fs,
            what: "sweep",
        }
    }

    /// Rumore marrone, un canale alla volta (picco 1; il livello lo danno i guadagni).
    pub fn noise(plan: &NoisePlan) -> Program {
        Program {
            signals: (0..plan.channels)
                .map(|i| brown_noise(plan.fs, plan.noise_len(), 1 + i as u64 + now_secs()))
                .collect(),
            starts: (0..plan.channels).map(|i| plan.start(i)).collect(),
            len: plan.len(),
            fs: plan.fs,
            what: tr!("rumore", "noise"),
        }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Avviso acustico: `beeps` note brevi a 1 kHz (120 ms con inviluppo di Hann, 100 ms di pausa)
/// a −26 dBFS, più tenue dello sweep.
pub fn cue(fs: f64, beeps: usize) -> Vec<f32> {
    let (on, off) = ((0.12 * fs) as usize, (0.10 * fs) as usize);
    let a = 10f64.powf(-26.0 / 20.0);
    let mut v = Vec::with_capacity(beeps * (on + off));
    for _ in 0..beeps {
        v.extend((0..on).map(|i| {
            let w = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / on as f64).cos();
            (a * w * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / fs).sin()) as f32
        }));
        v.extend(std::iter::repeat_n(0.0, off));
    }
    v
}

struct Args {
    out: String,
    channels: Vec<String>,
    input: String,
    in_port: Option<String>,
    level: f64,
    cal: Option<String>,
    save: Option<String>,
    points: usize,
    start: usize,
    /// Solo il punto `start` (per rifarne uno).
    only: bool,
    pause: f64,
    method: Method,
    /// Rumore marrone col microfono in movimento: secondi per canale (al posto degli sweep).
    noise: Option<f64>,
}

const USAGE: Testo = Testo(
    "act-engine measure [--out NODO] [--channels FL,FR] [--in NODO] [--in-port PORTA] \
                     [--level DBFS] [--cal FILE] [--save CARTELLA] [--points N] [--start K] [--pause S] \
                     [--metodo act|roomcurve] [--noise SECONDI]

Suona uno sweep per canale sull'uscita (prima FL, poi FR, …) e registra il microfono.
Con più punti: alla fine di ogni punto due note brevi (sposta il microfono), poi la pausa,
poi il punto dopo; alla fine tre note.
  --out       nodo di uscita (predefinito: l'uscita predefinita del sistema)
  --channels  canali da misurare, nell'ordine (predefiniti FL,FR, o i primi due)
  --in        nodo del microfono (predefinito: l'ingresso predefinito del sistema)
  --in-port   porta del microfono, per nome o canale (predefinita: la prima di cattura)
  --level     livello di picco dello sweep in dBFS (predefinito -20, al massimo -3)
  --cal       file di calibrazione del microfono (facoltativo)
  --save      salva registrazione, risposte all'impulso e risposte in frequenza qui
              (con più punti: una sottocartella p1, p2, … per punto, con punto.json)
  --points    punti da misurare (predefinito 1)
  --start     punto da cui partire, per riprendere o rifare (predefinito 1)
  --only      rifà solo il punto K (con --points N per sapere quanti sono)
  --pause     secondi fra un punto e l'altro per spostare il microfono (predefinito 25)
  --metodo    analisi: act (predefinito: bassi più precisi, rumore per frequenza) o roomcurve
              (come RoomCurve, per i confronti)
  --noise S   al posto degli sweep: rumore marrone per S secondi su ogni canale, uno alla volta,
              mentre si muove piano il microfono nella zona d'ascolto (come Drizza). Una sola
              misura, media sul percorso; --level è il picco del rumore. Con --save: punto.json
              e rec.wav nella cartella (niente risposte all'impulso)",
    "act-engine measure [--out NODE] [--channels FL,FR] [--in NODE] [--in-port PORT] \
                     [--level DBFS] [--cal FILE] [--save FOLDER] [--points N] [--start K] [--pause S] \
                     [--method act|roomcurve] [--noise SECONDS]

Plays one sweep per channel on the output (first FL, then FR, …) and records the microphone.
With several points: two short notes at the end of each point (move the microphone), then the pause,
then the next point; three notes at the end.
  --out       output node (default: the system default output)
  --channels  channels to measure, in order (default FL,FR, or the first two)
  --in        microphone node (default: the system default input)
  --in-port   microphone port, by name or channel (default: the first capture port)
  --level     peak level of the sweep in dBFS (default -20, at most -3)
  --cal       microphone calibration file (optional)
  --save      saves recording, impulse responses and frequency responses here
              (with several points: a subfolder p1, p2, … per point, with punto.json)
  --points    points to measure (default 1)
  --start     point to start from, to resume or redo (default 1)
  --only      redoes only point K (with --points N to know how many there are)
  --pause     seconds between one point and the next to move the microphone (default 25)
  --method    analysis: act (default: more accurate bass, noise by frequency) or roomcurve
              (like RoomCurve, for comparisons)
  --noise S   instead of sweeps: brown noise for S seconds on each channel, one at a time,
              while you slowly move the microphone around the listening area (like Drizza). A single
              measurement, averaged along the path; --level is the peak of the noise. With --save:
              punto.json and rec.wav in the folder (no impulse responses)",
);

/// Metodo di analisi degli sweep (valore di `--metodo`).
pub(crate) fn sweep_method(it: &mut args::Args) -> Result<Method, String> {
    it.one_of(
        |s| Method::parse(s).filter(|m| *m != Method::Noise),
        tr!("act o roomcurve", "act or roomcurve"),
    )
}

fn parse(v: Vec<String>) -> Result<Args, String> {
    let mut a = Args {
        out: String::new(),
        channels: Vec::new(),
        input: String::new(),
        in_port: None,
        level: -20.0,
        cal: None,
        save: None,
        points: 1,
        start: 1,
        only: false,
        pause: 25.0,
        method: Method::Act,
        noise: None,
    };
    let mut it = args::Args::new(v);
    while let Some(k) = it.key() {
        match k.as_str() {
            "--out" => a.out = it.val()?,
            "--channels" => a.channels = it.list()?,
            "--in" => a.input = it.val()?,
            "--in-port" => a.in_port = Some(it.val()?),
            "--level" => a.level = it.num()?,
            "--cal" => a.cal = Some(it.val()?),
            "--save" => a.save = Some(it.val()?),
            "--points" => a.points = it.num()?,
            "--start" => a.start = it.num()?,
            "--only" => {
                a.start = it.num()?;
                a.only = true;
            }
            "--pause" => a.pause = it.num_in(0.0..=600.0)?,
            "--method" | "--metodo" => a.method = sweep_method(&mut it)?,
            "--noise" => a.noise = Some(it.num_in(3.0..=120.0)?),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return it.unknown(USAGE.s()),
        }
    }
    if !a.level.is_finite() || a.level > MAX_LEVEL {
        return Err(t!(
            "livello troppo alto: al massimo {MAX_LEVEL} dBFS",
            "level too high: at most {MAX_LEVEL} dBFS"
        ));
    }
    if a.points == 0 || a.start == 0 || a.start > a.points {
        return Err(tr!(
            "punti non validi: serve 1 ≤ --start ≤ --points",
            "invalid points: 1 ≤ --start ≤ --points is needed"
        )
        .into());
    }
    if a.points > 1 && a.save.is_none() {
        return Err(tr!("con più punti serve --save", "several points need --save").into());
    }
    Ok(a)
}

pub fn main(v: Vec<String>) -> Result<(), String> {
    let mut a = parse(v)?;
    let sess = Session::new()?;
    let _signals = sess.signals();
    sess.resolve(&mut a)?;
    let a = a;
    let cal = a.cal.as_ref().map(|p| load_cal(Path::new(p))).transpose()?;
    let fs = sess.rate(&a)?;
    if let Some(secs) = a.noise {
        return noise_main(&sess, &a, fs, secs, cal.as_ref());
    }
    let plan = Plan::new(fs, a.channels.len());
    let gains = vec![a.level; a.channels.len()];
    eprintln!(
        "{}",
        t!(
            "misura: {} su {}, microfono {}, sweep a {:.1} dBFS, {:.1} s, {fs} Hz",
            "measurement: {} on {}, microphone {}, sweep at {:.1} dBFS, {:.1} s, {fs} Hz",
            a.channels.join(", "),
            a.out,
            a.input,
            a.level,
            plan.duration()
        )
    );
    let multi = a.points > 1 || a.start > 1;
    let end = if a.only { a.start } else { a.points };
    let mut first_vol: Option<Volume> = None;
    for k in a.start..=end {
        if multi {
            eprintln!("{}", t!("— punto {k} di {}", "— point {k} of {}", a.points));
        }
        let last = k == end;
        let c = if multi {
            cue(fs, if last { 3 } else { 2 })
        } else {
            Vec::new()
        };
        let (rec, glitches, vols) = sess.measure(&a, &Program::sweep(&plan), &gains, c)?;
        let m = analyze(&rec, &plan, &gains, cal.as_ref(), a.method);
        report(&a.channels, &m, glitches);
        for (node, v) in &vols {
            match v {
                Some(v) => {
                    eprintln!("{}", t!("volume di {node}: {}", "volume of {node}: {}", v.describe()));
                    if v.mute {
                        eprintln!("{}", t!("attenzione: {node} è muto", "warning: {node} is muted"));
                    }
                }
                None => eprintln!(
                    "{}",
                    t!(
                        "volume di {node}: non letto (il nodo non ha un volume)",
                        "volume of {node}: not read (the node has no volume)"
                    )
                ),
            }
        }
        let vol = volume::combine(&vols);
        if let Some(v) = &vol {
            match &first_vol {
                None => first_vol = Some(v.clone()),
                Some(f) if !f.same(v) => eprintln!(
                    "{}",
                    t!(
                        "attenzione: volume diverso dal primo punto di questa sessione ({} invece di {}): calibrate lo compensa",
                        "warning: volume different from the first point of this session ({} instead of {}): calibrate compensates for it",
                        v.describe(),
                        f.describe()
                    )
                ),
                _ => {}
            }
        }
        if let Some(dir) = &a.save {
            let d = if multi { format!("{dir}/p{k}") } else { dir.clone() };
            let pf = PointFile {
                t0: m.t0,
                peak_dbfs: m.peak_dbfs,
                noise_dbfs: m.noise_dbfs,
                ..point(&a, plan.fs, glitches, vol.as_ref(), m.channels.clone())
            };
            save(&d, &rec, &pf)?;
            eprintln!("{}", t!("salvato in {d}", "saved to {d}"));
        }
        if !last {
            eprintln!(
                "{}",
                t!("sposta il microfono: {:.0} s", "move the microphone: {:.0} s", a.pause)
            );
            sess.pause(a.pause)?;
        }
    }
    Ok(())
}

/// Misura col rumore marrone e il microfono in movimento.
fn noise_main(sess: &Session, a: &Args, fs: f64, secs: f64, cal: Option<&MicCal>) -> Result<(), String> {
    let plan = NoisePlan::new(fs, a.channels.len(), secs);
    let pg = Program::noise(&plan);
    let gains = vec![a.level; a.channels.len()];
    eprintln!(
        "{}",
        t!(
            "misura col rumore marrone: {} su {}, microfono {}, picco {:.1} dBFS, {secs:.0} s per canale ({:.0} s in tutto), {fs} Hz",
            "brown noise measurement: {} on {}, microphone {}, peak {:.1} dBFS, {secs:.0} s per channel ({:.0} s in all), {fs} Hz",
            a.channels.join(", "),
            a.out,
            a.input,
            a.level,
            plan.duration()
        )
    );
    eprintln!(
        "{}",
        t!(
            "durante il rumore muovi piano il microfono nella zona d'ascolto, all'altezza delle orecchie",
            "during the noise slowly move the microphone around the listening area, at ear height"
        )
    );
    let (rec, glitches, vols) = sess.measure(a, &pg, &gains, cue(fs, 3))?;
    let g = 10f64.powf(a.level / 20.0) as f32;
    let played: Vec<Vec<f32>> = pg.signals.iter().map(|x| x.iter().map(|v| v * g).collect()).collect();
    let m = analyze_noise(&rec, &plan, &played, cal);
    eprintln!(
        "{}",
        t!(
            "registrazione: picco {:.1} dBFS, rumore di fondo {:.1} dBFS",
            "recording: peak {:.1} dBFS, background noise {:.1} dBFS",
            m.peak_dbfs,
            m.noise_dbfs
        )
    );
    for (ch, c) in a.channels.iter().zip(&m.channels) {
        if c.arrival.is_none() {
            eprintln!("{}", t!("{ch}: nessun segnale", "{ch}: no signal"));
        } else {
            eprintln!(
                "{}",
                t!(
                    "{ch}: segnale/rumore {:.0} dB (50 Hz–16 kHz)",
                    "{ch}: signal/noise {:.0} dB (50 Hz–16 kHz)",
                    c.snr
                )
            );
        }
    }
    if glitches > 0 {
        eprintln!(
            "{}",
            t!(
                "attenzione: {glitches} salti del grafo durante la misura (cicli persi): meglio rifarla",
                "warning: {glitches} graph skips during the measurement (lost cycles): better to redo it"
            )
        );
    }
    for w in &m.warnings {
        eprintln!(
            "{}",
            t!(
                "attenzione: {}",
                "warning: {}",
                match w {
                    NoiseWarning::Clipped { samples } => t!(
                        "microfono saturato ({samples} campioni sopra 0,98): abbassa il livello",
                        "microphone clipped ({samples} samples above 0.98): lower the level"
                    ),
                    NoiseWarning::WeakSignal { index, snr } => t!(
                        "{}: segnale debole ({snr:.0} dB): alza il livello o il volume delle casse",
                        "{}: weak signal ({snr:.0} dB): raise the level or the speaker volume",
                        a.channels[*index]
                    ),
                    NoiseWarning::NoSignal { index } => t!(
                        "{}: nessun suono della cassa nella registrazione (spenta? microfono giusto?)",
                        "{}: no sound from the speaker in the recording (switched off? right microphone?)",
                        a.channels[*index]
                    ),
                }
            )
        );
    }
    for (node, v) in &vols {
        if let Some(v) = v {
            eprintln!("{}", t!("volume di {node}: {}", "volume of {node}: {}", v.describe()));
        }
    }
    let vol = volume::combine(&vols);
    if let Some(dir) = &a.save {
        let pf = PointFile {
            peak_dbfs: m.peak_dbfs,
            noise_dbfs: m.noise_dbfs,
            method: Method::Noise,
            ..point(a, fs, glitches, vol.as_ref(), m.channels.clone())
        };
        save(dir, &rec, &pf)?;
        eprintln!("{}", t!("salvato in {dir}", "saved to {dir}"));
    }
    Ok(())
}

/// Legge la frequenza del grafo quando tutto è collegato da qualche ciclo; suona silenzio.
struct RateProbe(Arc<AtomicU32>, usize);

impl Process for RateProbe {
    fn process(&mut self, c: &Cycle, ins: &[Option<&[f32]>], outs: &mut [&mut [f32]]) {
        for o in outs.iter_mut() {
            o.fill(0.0);
        }
        let linked = ins.first().is_some_and(|i| i.is_some()) && c.outs_linked.count_ones() as usize == outs.len();
        self.1 = if linked { self.1 + c.n } else { 0 };
        // 50 ms: il grafo ha già scelto la frequenza dei nodi collegati
        if self.1 as f64 > 0.05 * c.rate as f64 {
            self.0.store(c.rate, Ordering::Relaxed);
        }
    }
}

/// Perché i collegamenti non si sono fatti.
fn not_linked(l: &pw::SharedLinker) -> String {
    let miss = l.borrow().missing_nodes();
    if miss.is_empty() {
        tr!(
            "collegamenti non riusciti (porte non trovate?)",
            "links failed (ports not found?)"
        )
        .into()
    } else {
        t!("nodi non trovati: {}", "nodes not found: {}", miss.join(", "))
    }
}

/// Collegamento a PipeWire per tutta la misura (uno o più punti).
struct Session {
    cl: pw::Client,
    interrupted: Rc<Cell<bool>>,
}

impl Session {
    fn new() -> Result<Session, String> {
        pw::block_signals();
        Ok(Session {
            cl: pw::Client::connect()?,
            interrupted: Rc::new(Cell::new(false)),
        })
    }

    /// Ctrl+C e SIGTERM interrompono la misura (finché i valori restituiti vivono).
    fn signals(&self) -> [pwr::loop_::SignalSource<'_>; 2] {
        let (ml, i) = (self.cl.mainloop.clone(), self.interrupted.clone());
        self.cl.on_quit(move || {
            i.set(true);
            ml.quit()
        })
    }

    fn check(&self) -> Result<(), String> {
        if self.interrupted.get() {
            Err(tr!("misura interrotta", "measurement stopped").into())
        } else {
            Ok(())
        }
    }

    /// Aspetta `secs` secondi facendo girare il ciclo (Ctrl+C interrompe).
    fn pause(&self, secs: f64) -> Result<(), String> {
        let ml = self.cl.mainloop.clone();
        let t = self.cl.mainloop.loop_().add_timer(move |_| ml.quit());
        t.update_timer(Some(Duration::from_secs_f64(secs.max(0.001))), None)
            .into_result()
            .ok();
        self.cl.run()?;
        self.check()
    }

    /// Uscita, canali e microfono non indicati: i predefiniti del sistema.
    fn resolve(&self, a: &mut Args) -> Result<(), String> {
        if a.out.is_empty() || a.input.is_empty() || a.channels.is_empty() {
            let seen = crate::devices::list(&self.cl)?;
            if a.out.is_empty() {
                a.out = seen.default_sink().ok_or(tr!(
                    "nessuna uscita trovata: indica --out",
                    "no output found: use --out"
                ))?;
            }
            if a.input.is_empty() {
                a.input = seen.default_source().ok_or(tr!(
                    "nessun microfono trovato: indica --in",
                    "no microphone found: use --in"
                ))?;
            }
            if a.channels.is_empty() {
                a.channels = seen.stereo_channels(&a.out);
            }
        }
        if a.channels.is_empty() || a.channels.len() > crate::rt::MAX_PORTS {
            return Err(t!(
                "canali di {} non trovati: indica --channels",
                "channels of {} not found: use --channels",
                a.out
            ));
        }
        Ok(())
    }

    /// Nodo della misura (un ingresso per il microfono, un'uscita per canale) con i collegamenti.
    fn node<P: Process>(
        &self,
        a: &Args,
        registry: &pwr::registry::RegistryRc,
        proc: P,
    ) -> Result<(FilterNode<P>, pw::SharedLinker, pwr::registry::Listener), String> {
        let name = "act_measure";
        let ins = [PortSpec::new("in_mic", "MONO")];
        let outs: Vec<PortSpec> = a
            .channels
            .iter()
            .map(|c| PortSpec::new(format!("out_{c}"), c))
            .collect();
        let filter = FilterNode::new(
            &self.cl.core,
            name,
            tr!("ACT – misura", "ACT – measurement"),
            &ins,
            &outs,
            proc,
        )?;
        let mut routes = vec![Route::new(
            End::new(&a.input, a.in_port.clone().unwrap_or_else(|| "*".into())),
            End::new(name, "in_mic"),
        )];
        for c in &a.channels {
            routes.push(Route::new(End::new(name, format!("out_{c}")), End::new(&a.out, c)));
        }
        let linker: pw::SharedLinker = Rc::new(RefCell::new(pw::Linker::new(name, routes).quiet()));
        let reg = pw::watch(registry, &self.cl.core, &linker);
        Ok((filter, linker, reg))
    }

    /// Frequenza del grafo con i collegamenti della misura fatti (silenzio, nessun suono).
    fn rate(&self, a: &Args) -> Result<f64, String> {
        let registry = self.cl.registry()?;
        let rate = Arc::new(AtomicU32::new(0));
        let (_filter, linker, _reg) = self.node(a, &registry, RateProbe(rate.clone(), 0))?;
        let t0 = Instant::now();
        let ml = self.cl.mainloop.clone();
        let timer = self.cl.mainloop.loop_().add_timer({
            let rate = rate.clone();
            move |_| {
                if rate.load(Ordering::Relaxed) != 0 || t0.elapsed().as_secs_f64() > WAIT {
                    ml.quit();
                }
            }
        });
        let every = Some(Duration::from_millis(20));
        timer.update_timer(every, every).into_result().ok();
        self.cl.run()?;
        self.check()?;
        match rate.load(Ordering::Relaxed) {
            0 => Err(not_linked(&linker)),
            r => Ok(r as f64),
        }
    }

    /// Suona e registra un punto; restituisce la registrazione, i cicli persi e il volume dei
    /// nodi di uscita seguiti (errore se è cambiato durante gli sweep).
    fn measure(
        &self,
        a: &Args,
        pg: &Program,
        gains: &[f64],
        cue: Vec<f32>,
    ) -> Result<(Vec<f32>, u32, volume::NodeVolumes), String> {
        let mainloop = &self.cl.mainloop;
        // registro nuovo a ogni punto: un ascoltatore aggiunto dopo non riceve gli oggetti già
        // annunciati, e il Linker deve vederli tutti
        let registry = &self.cl.registry()?;
        let (player, shared) = Player::program(pg, gains, cue);
        let (filter, linker, _reg) = self.node(a, registry, player)?;
        // volume dell'uscita e, se è un sink di ACT, anche quello dell'uscita vera dopo
        let watched: Vec<_> = volume::chain(&a.out)
            .into_iter()
            .map(|n| {
                let (l, v) = volume::watch(registry, &n);
                (n, l, v)
            })
            .collect();
        let vol: Vec<volume::SharedVolume> = watched.iter().map(|w| w.2.clone()).collect();
        // quanti valori del volume si erano visti quando sono partiti gli sweep
        let vol_start: Rc<RefCell<Option<Vec<usize>>>> = Rc::new(RefCell::new(None));

        let t0 = Instant::now();
        let error: Rc<Cell<Option<String>>> = Rc::new(Cell::new(None));
        let last = Cell::new(usize::MAX);
        let starts = pg.starts.clone();
        let what = pg.what;
        let timer = mainloop.loop_().add_timer({
            let (ml, sh, err, linker) = (mainloop.clone(), shared.clone(), error.clone(), linker.clone());
            let (vol, vol_start) = (vol.clone(), vol_start.clone());
            let (channels, fs) = (a.channels.clone(), pg.fs as u32);
            move |_| match sh.state.load(Ordering::Relaxed) {
                WAITING => {
                    if t0.elapsed().as_secs_f64() > WAIT {
                        err.set(Some(not_linked(&linker)));
                        ml.quit();
                    }
                }
                RUNNING => {
                    if vol_start.borrow().is_none() {
                        *vol_start.borrow_mut() = Some(vol.iter().map(|v| v.borrow().history.len()).collect());
                    }
                    let p = sh.pos.load(Ordering::Relaxed);
                    let k = starts.iter().rposition(|&s| p >= s).unwrap_or(usize::MAX);
                    if k != last.get() && k < channels.len() {
                        eprintln!(
                            "{}",
                            t!(
                                "{what} {} di {}: {}",
                                "{what} {} of {}: {}",
                                k + 1,
                                channels.len(),
                                channels[k]
                            )
                        );
                        last.set(k);
                    }
                }
                DONE => ml.quit(),
                FAILED_RATE => {
                    err.set(Some(t!(
                        "il grafo è passato da {fs} a {} Hz: rifai la misura",
                        "the graph went from {fs} to {} Hz: redo the measurement",
                        sh.rate.load(Ordering::Relaxed)
                    )));
                    ml.quit();
                }
                _ => {
                    err.set(Some(
                        tr!(
                            "collegamento perso durante la misura",
                            "link lost during the measurement"
                        )
                        .into(),
                    ));
                    ml.quit();
                }
            }
        });
        timer
            .update_timer(Some(Duration::from_millis(50)), Some(Duration::from_millis(50)))
            .into_result()
            .ok();
        let ran = self.cl.run();
        drop(timer);
        let player = filter.finish();
        self.check()?;
        ran?;
        if let Some(e) = error.take() {
            return Err(e);
        }
        let starts = vol_start.borrow().clone().unwrap_or_else(|| vec![0; watched.len()]);
        let mut vols = Vec::new();
        for ((name, _, v), s) in watched.iter().zip(starts) {
            let h = &v.borrow().history;
            // valore in vigore alla partenza (o il primo arrivato, se è arrivato dopo)
            let base = s.saturating_sub(1);
            if h.len() > base + 1 {
                return Err(t!(
                    "il volume di {name} è cambiato durante la misura ({} → {}): rifai il punto",
                    "the volume of {name} changed during the measurement ({} → {}): redo the point",
                    h[base].describe(),
                    h[h.len() - 1].describe()
                ));
            }
            vols.push((name.clone(), h.get(base).cloned()));
        }
        Ok((player.recording(), shared.glitches.load(Ordering::Relaxed), vols))
    }
}

/// Resoconto di un punto misurato (`channels`: nomi dei canali nell'ordine degli sweep).
pub(crate) fn report(channels: &[String], m: &PointMeas, glitches: u32) {
    let noise = if m.noise_dbfs < -200.0 {
        tr!("silenzio digitale", "digital silence").to_string()
    } else {
        format!("{:.1} dBFS", m.noise_dbfs)
    };
    eprintln!(
        "{}",
        t!(
            "registrazione: picco {:.1} dBFS, rumore di fondo {noise}",
            "recording: peak {:.1} dBFS, background noise {noise}",
            m.peak_dbfs
        )
    );
    let g = grid();
    for (k, c) in m.channels.iter().enumerate() {
        let ch = &channels[k];
        let Some(arr) = c.arrival else {
            eprintln!("{}", t!("{ch}: nessun segnale", "{ch}: no signal"));
            continue;
        };
        let band = |lo: f64, hi: f64| {
            let v: Vec<f64> = g
                .iter()
                .zip(&c.mag)
                .filter(|(f, _)| (lo..=hi).contains(*f))
                .map(|(_, m)| *m)
                .collect();
            v.iter().sum::<f64>() / v.len().max(1) as f64
        };
        eprintln!(
            "{}",
            t!(
                "{ch}: arrivo {:.2} ms, segnale/rumore {:.0} dB, livello 500–2000 Hz {:.1} dB",
                "{ch}: arrival {:.2} ms, signal/noise {:.0} dB, level 500–2000 Hz {:.1} dB",
                arr * 1000.0,
                c.snr,
                band(500.0, 2000.0)
            )
        );
        if let Some(l) = snr_line(c, m.raw[k].lf_window) {
            eprintln!("  {l}");
        }
    }
    let valid: Vec<(usize, f64)> = m
        .channels
        .iter()
        .enumerate()
        .filter_map(|(k, c)| c.arrival.map(|x| (k, x)))
        .collect();
    if let Some(&(k0, a0)) = valid.first() {
        for &(k, ak) in &valid[1..] {
            let d = (ak - a0) * 1000.0;
            eprintln!(
                "{}",
                t!(
                    "  {} rispetto a {}: {d:+.2} ms ({:+.1} cm)",
                    "  {} relative to {}: {d:+.2} ms ({:+.1} cm)",
                    channels[k],
                    channels[k0],
                    d * 34.3
                )
            );
        }
    }
    if glitches > 0 {
        eprintln!(
            "{}",
            t!(
                "attenzione: {glitches} salti del grafo durante la misura (cicli persi): meglio rifarla",
                "warning: {glitches} graph skips during the measurement (lost cycles): better to redo it"
            )
        );
    }
    for w in &m.warnings {
        eprintln!(
            "{}",
            t!(
                "attenzione: {}",
                "warning: {}",
                match w {
                    MeasWarning::Clipped { samples } => t!(
                        "microfono saturato ({samples} campioni sopra 0,98): abbassa il livello",
                        "microphone clipped ({samples} samples above 0.98): lower the level"
                    ),
                    MeasWarning::WeakSignal { index, snr } => t!(
                        "{}: segnale debole ({snr:.0} dB): alza il livello o avvicina il microfono",
                        "{}: weak signal ({snr:.0} dB): raise the level or move the microphone closer",
                        channels[*index]
                    ),
                    MeasWarning::NoSignal { index } => t!(
                        "{}: nessun suono della cassa nella registrazione (spenta? microfono giusto?)",
                        "{}: no sound from the speaker in the recording (switched off? right microphone?)",
                        channels[*index]
                    ),
                }
            )
        );
    }
}

fn wav(path: &Path, fs: f64, x: &[f32]) -> Result<(), String> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: fs as u32,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let e = |e: hound::Error| format!("{}: {e}", path.display());
    let mut w = hound::WavWriter::create(path, spec).map_err(e)?;
    for &v in x {
        w.write_sample(v).map_err(e)?;
    }
    w.finalize().map_err(e)
}

/// Rapporto segnale/rumore per frequenza (risposta smussata a 1/3 di ottava contro il rumore)
/// e finestra usata nei bassi; `None` senza curva del rumore (metodo di RoomCurve).
fn snr_line(c: &ChannelMeas, lf_window: f64) -> Option<String> {
    if c.noise.is_empty() {
        return None;
    }
    let g = grid();
    let sm = act_core::smooth::smooth(&c.mag, 3.0);
    let snr: Vec<f64> = sm.iter().zip(&c.noise).map(|(m, n)| m - n).collect();
    let min_in = |lo: f64, hi: f64| {
        g.iter()
            .zip(&snr)
            .filter(|(f, _)| (lo..hi).contains(*f))
            .min_by(|a, b| a.1.total_cmp(b.1))
            .map(|(f, v)| format!("{v:.0} dB a {f:.0} Hz"))
            .unwrap_or_default()
    };
    // zone sotto 20 dB fra 20 Hz e 20 kHz
    let mut low = Vec::new();
    let mut run: Option<(f64, f64)> = None;
    for (&f, &v) in g.iter().zip(&snr) {
        if v < 20.0 {
            run = Some(run.map_or((f, f), |(a, _)| (a, f)));
        } else if let Some(r) = run.take() {
            low.push(r);
        }
    }
    low.extend(run);
    let low = if low.is_empty() {
        String::new()
    } else {
        let z: Vec<String> = low.iter().map(|(a, b)| format!("{a:.0}–{b:.0} Hz")).collect();
        t!("; sotto 20 dB: {}", "; below 20 dB: {}", z.join(", "))
    };
    Some(t!(
        "finestra nei bassi {:.2} s; S/R minimo 30–200 Hz {}, 200 Hz–16 kHz {}{low}",
        "bass window {:.2} s; minimum SNR 30–200 Hz {}, 200 Hz–16 kHz {}{low}",
        lf_window,
        min_in(30.0, 200.0),
        min_in(200.0, 16000.0)
    ))
}

/// Punto misurato con i dati della sessione; restano da mettere quelli dell'analisi.
fn point(a: &Args, fs: f64, glitches: u32, vol: Option<&Volume>, channels: Vec<ChannelMeas>) -> PointFile {
    PointFile {
        fs,
        out: a.out.clone(),
        input: a.input.clone(),
        level_db: a.level,
        time: now_secs(),
        t0: 0,
        peak_dbfs: 0.0,
        noise_dbfs: 0.0,
        glitches,
        channels: a.channels.iter().cloned().zip(channels).collect(),
        volume_db: vol.map(Volume::db_list).unwrap_or_default(),
        mute: vol.map(|v| v.mute),
        method: a.method,
    }
}

/// Salva la registrazione (`rec.wav`) e il punto ([`write_point`]).
fn save(dir: &str, rec: &[f32], pf: &PointFile) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{dir}: {e}"))?;
    wav(&Path::new(dir).join("rec.wav"), pf.fs, rec)?;
    write_point(dir, pf)
}

/// Scrive un punto nella cartella `dir`: `punto.json` (per il calcolo) e per canale la risposta
/// all'impulso (`ir_<canale>.wav`, 400 ms da 20 ms prima dell'arrivo, alla scala del sistema) e la
/// risposta in frequenza (`<canale>.txt`, frequenza / dB / fase in gradi, leggibile da REW e da ACT).
pub(crate) fn write_point(dir: &str, pf: &PointFile) -> Result<(), String> {
    let d = Path::new(dir);
    std::fs::create_dir_all(d).map_err(|e| format!("{dir}: {e}"))?;
    write_atomic(&d.join("punto.json"), pf.to_json())?;
    for (ch, c) in &pf.channels {
        if let Some(ir) = &c.ir {
            wav(&d.join(format!("ir_{ch}.wav")), pf.fs, ir)?;
        }
        let t = response_text(&pf.out, ch, pf.level_db, c);
        std::fs::write(d.join(format!("{ch}.txt")), t).map_err(|e| format!("{dir}: {e}"))?;
    }
    Ok(())
}

/// Risposta in frequenza come testo: frequenza, dB, fase in gradi (formato di esportazione di
/// REW, righe di commento con `*`).
fn response_text(out: &str, ch: &str, level: f64, c: &ChannelMeas) -> String {
    let mut t = String::new();
    t.push_str(tr!(
        "* Misura di ACT – Audio Calibration Toolkit\n",
        "* Measured with ACT – Audio Calibration Toolkit\n"
    ));
    t.push_str(&t!(
        "* Uscita {out} canale {ch}, sweep a {level:.1} dBFS; arrivo {} ms; segnale/rumore {:.1} dB\n",
        "* Output {out} channel {ch}, sweep at {level:.1} dBFS; arrival {} ms; signal/noise {:.1} dB\n",
        c.arrival.map_or("—".into(), |x| format!("{:.3}", x * 1000.0)),
        c.snr
    ));
    t.push_str(tr!(
        "* La fase è riferita all'inizio della finestra comune ai canali.\n",
        "* The phase refers to the start of the window shared by the channels.\n"
    ));
    t.push_str("* Freq(Hz) SPL(dB) Phase(degrees)\n");
    for (j, f) in grid().iter().enumerate() {
        let ph = c.im[j].atan2(c.re[j]).to_degrees();
        t.push_str(&format!("{f:.3} {:.3} {ph:.2}\n", c.mag[j]));
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Il testo salvato si rilegge con l'import di ACT (e quindi con quello di REW, stesso formato).
    #[test]
    fn testo_della_risposta_si_rilegge() {
        let g = grid();
        let c = act_core::ChannelMeas {
            mag: g.iter().map(|f| (f / 1000.0).log2()).collect(),
            re: g.iter().map(|f| (f / 300.0).cos()).collect(),
            im: g.iter().map(|f| -(f / 300.0).sin()).collect(),
            arrival: Some(0.0123),
            snr: 50.0,
            ir: None,
            noise: Vec::new(),
        };
        let t = response_text("casse", "FL", -20.0, &c);
        let imp = act_core::import(t.as_bytes(), "FL.txt").expect("letto");
        let r = imp[0].response.as_ref().expect("risposta");
        assert_eq!(r.pts.len(), g.len());
        for (j, p) in r.pts.iter().enumerate() {
            assert!((p.f - g[j]).abs() < 1e-3 && (p.db - c.mag[j]).abs() < 1e-3);
            let ph = c.im[j].atan2(c.re[j]).to_degrees();
            assert!((p.phase_deg.unwrap() - ph).abs() < 0.01);
        }
    }

    /// Il giocatore da solo, con cicli finti: aspetta i collegamenti, suona gli sweep nei punti
    /// giusti, registra l'ingresso alla stessa posizione e segnala cicli persi e porte staccate.
    #[test]
    fn suona_e_registra_allineati() {
        let mut plan = Plan::new(48000.0, 2);
        plan.sweep_t = 0.1;
        plan.gap = 0.05;
        plan.lead = 0.02;
        let (mut p, sh) = Player::new(&plan, &[-6.0, -20.0]);
        let n = 256;
        let mut o0 = vec![0f32; n];
        let mut o1 = vec![0f32; n];
        let mut clock = 0u64;
        let mut played = [Vec::new(), Vec::new()];
        // ingresso = l'uscita del ciclo prima (latenza di un ciclo) + un segno riconoscibile
        let mut back = vec![0f32; n];
        let mut cycles = 0;
        while sh.state.load(Ordering::Relaxed) <= RUNNING && cycles < 10000 {
            let inp: Vec<f32> = back.clone();
            let linked = cycles >= 3;
            let c = Cycle {
                rate: 48000,
                n,
                position: clock,
                outs_linked: if linked { 3 } else { 0 },
            };
            let ins = [if linked { Some(&inp[..]) } else { None }];
            p.process(&c, &ins, &mut [&mut o0, &mut o1]);
            if sh.state.load(Ordering::Relaxed) >= RUNNING {
                played[0].extend_from_slice(&o0);
                played[1].extend_from_slice(&o1);
            }
            back.iter_mut()
                .zip(o0.iter().zip(&o1))
                .for_each(|(b, (a, c))| *b = a + c);
            clock += n as u64;
            cycles += 1;
        }
        assert_eq!(sh.state.load(Ordering::Relaxed), DONE);
        assert_eq!(sh.glitches.load(Ordering::Relaxed), 0);
        let sw = plan.sweep();
        let g0 = 10f32.powf(-6.0 / 20.0);
        let s1 = plan.start(1);
        for (i, &v) in sw.iter().enumerate() {
            assert_eq!(played[0][plan.start(0) + i], v * g0);
            assert_eq!(played[1][s1 + i], v * 10f32.powf(-1.0));
        }
        assert!(played[0][..plan.start(0)].iter().all(|v| *v == 0.0));
        assert!(played[1][..s1].iter().all(|v| *v == 0.0));
        // la registrazione è l'uscita ritardata di un ciclo
        let rec = p.recording();
        assert_eq!(rec.len(), plan.len());
        for i in n..rec.len() - n {
            assert_eq!(rec[i], played[0][i - n] + played[1][i - n], "campione {i}");
        }
    }

    /// Dopo la registrazione l'avviso acustico su tutte le uscite, poi fine.
    #[test]
    fn avviso_dopo_la_registrazione() {
        let mut plan = Plan::new(48000.0, 2);
        plan.sweep_t = 0.05;
        plan.gap = 0.01;
        plan.lead = 0.01;
        let c = cue(48000.0, 2);
        assert_eq!(c.len(), 2 * (5760 + 4800));
        let pk = c.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((20.0 * pk.log10() + 26.0).abs() < 0.1);
        let (mut p, sh) = Player::with_cue(&plan, &[-20.0, -20.0], c.clone());
        let x = vec![0.25f32; 128];
        let (mut o0, mut o1) = (vec![0f32; 128], vec![0f32; 128]);
        let (mut out, mut out1) = (Vec::new(), Vec::new());
        let mut pos = 0u64;
        while sh.state.load(Ordering::Relaxed) <= RUNNING {
            let cy = Cycle {
                rate: 48000,
                n: 128,
                position: pos,
                outs_linked: 3,
            };
            p.process(&cy, &[Some(&x[..])], &mut [&mut o0, &mut o1]);
            if sh.state.load(Ordering::Relaxed) >= RUNNING {
                out.extend_from_slice(&o0);
                out1.extend_from_slice(&o1);
            }
            pos += 128;
        }
        assert_eq!(sh.state.load(Ordering::Relaxed), DONE);
        let rl = plan.len();
        // l'avviso parte col ciclo dopo la fine della registrazione
        let cs = rl.div_ceil(128) * 128;
        assert!(out[rl..cs].iter().all(|v| *v == 0.0));
        assert_eq!(&out[cs..cs + c.len()], &c[..]);
        assert_eq!(&out1[cs..cs + c.len()], &c[..]);
        let rec = p.recording();
        assert_eq!(rec.len(), rl);
        assert!(rec.iter().all(|v| *v == 0.25));
    }

    #[test]
    fn cicli_persi_e_porte_staccate() {
        let mut plan = Plan::new(48000.0, 1);
        plan.sweep_t = 0.1;
        plan.gap = 0.05;
        let (mut p, sh) = Player::new(&plan, &[-20.0]);
        let x = vec![0f32; 1024];
        let mut o = vec![0f32; 1024];
        let mut cyc = |p: &mut Player, pos: u64, linked: bool| {
            let c = Cycle {
                rate: 48000,
                n: 1024,
                position: pos,
                outs_linked: if linked { 1 } else { 0 },
            };
            p.process(&c, &[linked.then_some(&x[..])], &mut [&mut o]);
        };
        for k in 0..16 {
            cyc(&mut p, k * 1024, true);
        }
        assert_eq!(sh.state.load(Ordering::Relaxed), RUNNING);
        cyc(&mut p, 40 * 1024, true);
        assert_eq!(sh.glitches.load(Ordering::Relaxed), 1);
        cyc(&mut p, 41 * 1024, false);
        assert_eq!(sh.state.load(Ordering::Relaxed), FAILED_LINK);
        // frequenza sbagliata: si ferma prima di suonare
        let (mut p, sh) = Player::new(&plan, &[-20.0]);
        let c = Cycle {
            rate: 44100,
            n: 1024,
            position: 0,
            outs_linked: 1,
        };
        p.process(&c, &[Some(&x[..])], &mut [&mut o]);
        assert_eq!(sh.state.load(Ordering::Relaxed), FAILED_RATE);
    }
}
