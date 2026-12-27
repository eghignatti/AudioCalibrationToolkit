//! ACT – engine.
//!
//! Senza altri comandi crea un sink virtuale "ACT – <uscita>" davanti a un'uscita di PipeWire e ci
//! fa passare la catena DSP di `act-dsp`: un profilo di ACT (`--profile`) o filtri in formato
//! Equalizer APO / REW (`--peq`), riletti quando cambiano, alla frequenza del grafo di PipeWire
//! (qualunque sia, anche se cambia). Le applicazioni da correggere vanno mandate al sink «ACT – …»:
//! lo fa il servizio (`serve`) o l'utente. Comandi e opzioni: [`USAGE`], `act-engine --help`.

mod analyze;
mod args;
mod calibrate;
mod compare;
mod devices;
mod extdsp;
mod measure;
mod profile;
mod pw;
mod rt;
mod serve;
mod subfit;
mod volume;

use act_core::lingua::Testo;
use act_core::{t, tr};
use act_dsp::limiter::Limiter;
use act_dsp::{Core, Graph, GraphConfig, LimiterConfig, headroom_db};
use act_session::{files, names};
use rt::Msg;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

/// Blocco interno più lungo del grafo (i cicli più lunghi si spezzano).
const MAX_BLOCK: usize = 1024;
/// Frequenze del grafo accettate (Hz).
const RATES: std::ops::RangeInclusive<f64> = 8000.0..=768000.0;
/// Frequenza di riferimento per i filtri scritti a mano (`--peq`).
const PEQ_FS: f64 = 48000.0;
/// Ogni quanto si controllano file e frequenza (finché la catena nuova non è pronta, con una
/// frequenza nuova l'uscita tace).
const TICK: Duration = Duration::from_millis(50);

const USAGE: Testo = Testo(
    "act-engine [--target NODO] [--channels FL,FR] [--profile FILE | --peq FILE] [--gain DB]
           [--headroom auto|DB] [--no-limiter] [--ceiling DBTP]

Crea l'uscita «ACT – NODO» davanti a NODO e ci fa passare la correzione; Ctrl+C chiude e toglie
tutto. Il file della correzione è riletto quando cambia (dissolvenza, senza scatti).
  --target     uscita di PipeWire (predefinita: quella del sistema)
  --channels   canali (predefiniti: quelli del profilo, altrimenti quelli dell'uscita)
  --profile    profilo di ACT (act-engine calibrate)
  --peq        filtri di Equalizer APO / REW, uguali su tutti i canali
  --gain       guadagno in più (dB)
  --headroom   margine contro la saturazione (dB; auto: dai filtri)
  --no-limiter senza limitatore
  --ceiling    soglia del limitatore (dBTP, predefinita -1)

Altri comandi (ognuno con --help):
  serve      servizio: un engine per ogni uscita con un profilo attivo
  devices    uscite, ingressi e flussi audio
  measure    misura con lo sweep o col rumore
  calibrate  correzione dai punti misurati
  analyze    rianalizza misure già fatte
  import-ee  equalizzatore di un preset di EasyEffects come profilo
  level      stesso volume percepito per più profili
  sub-fit    regolazioni di un sub con DSP proprio
  dsp        DSP esterno del sub (USB)",
    "act-engine [--target NODE] [--channels FL,FR] [--profile FILE | --peq FILE] [--gain DB]
           [--headroom auto|DB] [--no-limiter] [--ceiling DBTP]

Creates the output «ACT – NODE» in front of NODE and runs the correction on it; Ctrl+C closes and
removes everything. The correction file is read again when it changes (crossfade, no clicks).
  --target     PipeWire output (default: the system one)
  --channels   channels (default: those of the profile, otherwise those of the output)
  --profile    ACT profile (act-engine calibrate)
  --peq        Equalizer APO / REW filters, the same on every channel
  --gain       extra gain (dB)
  --headroom   headroom against clipping (dB; auto: from the filters)
  --no-limiter no limiter
  --ceiling    limiter threshold (dBTP, default -1)

Other commands (each with --help):
  serve      service: one engine for every output with an active profile
  devices    audio outputs, inputs and streams
  measure    measurement with a sweep or with noise
  calibrate  correction from the measured points
  analyze    analyzes existing measurements again
  import-ee  equalizer of an EasyEffects preset as a profile
  level      same perceived volume for several profiles
  sub-fit    settings for a sub with its own DSP
  dsp        external DSP of the sub (USB)",
);

struct Args {
    target: String,
    channels: Vec<String>,
    peq: Option<String>,
    profile: Option<String>,
    gain_db: f64,
    headroom: Option<f64>,
    limiter: Option<LimiterConfig>,
}

fn parse_args(v: Vec<String>) -> Result<Args, String> {
    let mut a = Args {
        target: String::new(),
        channels: Vec::new(),
        peq: None,
        profile: None,
        gain_db: 0.0,
        headroom: None,
        limiter: Some(LimiterConfig::default()),
    };
    let mut it = args::Args::new(v);
    while let Some(k) = it.key() {
        match k.as_str() {
            "--target" => a.target = it.val()?,
            "--channels" => a.channels = it.list()?,
            "--peq" => a.peq = Some(it.val()?),
            "--profile" => a.profile = Some(it.val()?),
            "--gain" => a.gain_db = it.num()?,
            "--headroom" => {
                let f = |s: &str| {
                    if s == "auto" {
                        Some(None)
                    } else {
                        s.parse().ok().map(Some)
                    }
                };
                a.headroom = it.one_of(f, tr!("auto o un numero (dB)", "auto or a number (dB)"))?;
            }
            "--no-limiter" => a.limiter = None,
            "--ceiling" => {
                let c = it.num()?;
                if let Some(l) = &mut a.limiter {
                    l.ceiling_db = c;
                }
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return it.unknown(USAGE.s()),
        }
    }
    if a.peq.is_some() && a.profile.is_some() {
        return Err(tr!(
            "--peq e --profile insieme: scegline uno",
            "--peq and --profile together: choose one"
        )
        .into());
    }
    Ok(a)
}

/// File del profilo da seguire (per ricaricarlo quando cambia).
fn watched(a: &Args) -> &Option<String> {
    if a.profile.is_some() { &a.profile } else { &a.peq }
}

/// Uscita e canali non indicati: l'uscita predefinita del sistema (il dispositivo vero, se è
/// un'uscita di ACT); i canali del profilo o quelli dell'uscita.
fn resolve(mut a: Args, cl: &pw::Client) -> Result<Args, String> {
    if a.target.is_empty() || a.channels.is_empty() {
        let seen = devices::list(cl)?;
        if a.target.is_empty() {
            a.target = seen.default_sink().ok_or(tr!(
                "nessuna uscita trovata: indica --target",
                "no output found: use --target"
            ))?;
            eprintln!(
                "{}",
                t!(
                    "uscita predefinita del sistema: {}",
                    "system default output: {}",
                    a.target
                )
            );
        }
        if a.channels.is_empty() {
            a.channels = match &a.profile {
                Some(p) => files::load_profile(Path::new(p))?.outputs,
                None => seen.playback_channels(&a.target),
            };
        }
    }
    if a.channels.is_empty() || a.channels.len() > rt::MAX_PORTS {
        return Err(t!(
            "canali di {} non trovati: indica --channels",
            "channels of {} not found: use --channels",
            a.target
        ));
    }
    Ok(a)
}

/// Catena pronta alla frequenza `fs`, margine (dB) e latenza (campioni, limitatore compreso).
fn prepare(a: &Args, design: &GraphConfig, fs: f64) -> (Box<Core>, f64, u32) {
    let cfg = design.at_rate(fs);
    let core = Box::new(Core::new(&cfg, MAX_BLOCK));
    let lim = a.limiter.map_or(0, |l| Limiter::new(&l, fs, 1).latency());
    let latency = (core.latency() + lim) as u32;
    let headroom = a.headroom.unwrap_or_else(|| headroom_db(&cfg));
    (core, headroom, latency)
}

/// Configurazione dal file, alla frequenza per cui è stata calcolata.
fn load(a: &Args) -> Result<GraphConfig, String> {
    if let Some(p) = &a.profile {
        let mut prof = files::load_profile(Path::new(p))?;
        if prof.outputs != a.channels {
            return Err(t!(
                "{p}: profilo per le uscite {}, l'engine ha {}",
                "{p}: profile for outputs {}, the engine has {}",
                prof.outputs.join(","),
                a.channels.join(",")
            ));
        }
        for c in &mut prof.config.channels {
            c.gain_db += a.gain_db;
        }
        return Ok(prof.config);
    }
    let text = match &a.peq {
        Some(p) => files::read_text(Path::new(p))?,
        None => String::new(),
    };
    Ok(profile::from_text(&text, PEQ_FS, a.channels.len(), a.gain_db))
}

/// Filtri e livello per canale, per i messaggi.
fn describe(cfg: &GraphConfig) -> String {
    cfg.channels
        .iter()
        .map(|c| {
            t!(
                "{} filtri {:+.1} dB",
                "{} filters {:+.1} dB",
                c.filters.len(),
                c.gain_db
            )
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn mtime(p: &Option<String>) -> Option<SystemTime> {
    p.as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
}

fn main() {
    act_core::lingua::init();
    type Command = fn(Vec<String>) -> Result<(), String>;
    let sub: Option<Command> = match std::env::args().nth(1).as_deref() {
        Some("measure") => Some(measure::main),
        Some("calibrate") => Some(calibrate::main),
        Some("analyze") => Some(analyze::main),
        Some("devices") => Some(devices::main),
        Some("dsp") => Some(extdsp::main),
        Some("sub-fit") => Some(subfit::main),
        Some("import-ee") => Some(compare::import_ee),
        Some("level") => Some(compare::level),
        Some("serve") => Some(serve::main),
        _ => None,
    };
    if let Some(f) = sub {
        if let Err(e) = f(std::env::args().skip(2).collect()) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let args = match parse_args(std::env::args().skip(1).collect()) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = run(args) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(args: Args) -> Result<(), String> {
    pw::block_signals();
    let cl = pw::Client::connect()?;
    let (mainloop, core) = (&cl.mainloop, &cl.core);

    let args = resolve(args, &cl)?;
    let ch = &args.channels;
    let mut design = load(&args)?;
    // la frequenza del grafo si legge al primo ciclo; intanto si parte da quella del profilo
    let mut fs = design.fs;
    let (first, headroom, first_latency) = prepare(&args, &design, fs);
    let graph = Graph::new(fs, ch.len(), MAX_BLOCK, args.limiter);
    let (rt, mut ctl) = rt::Rt::new(graph, ch.len());
    eprintln!(
        "{}",
        t!(
            "profilo: {}, margine −{headroom:.1} dB, latenza {:.2} ms, limitatore {}",
            "profile: {}, headroom −{headroom:.1} dB, latency {:.2} ms, limiter {}",
            describe(&design),
            first_latency as f64 / fs * 1000.0,
            args.limiter
                .map_or(tr!("spento", "off").into(), |l| format!("{:.1} dBTP", l.ceiling_db)),
        )
    );
    ctl.shared.set_volume_db(-headroom);
    ctl.to_rt
        .push(Msg::Core(first))
        .map_err(|_| tr!("coda piena", "queue full"))?;

    let (sink_name, filter_name) = (names::sink_of(&args.target), names::filter_of(&args.target));
    let description = format!("ACT – {}", args.target);
    let _sink = pw::create_sink(core, &sink_name, &description, &args.channels)?;
    let ins: Vec<pw::PortSpec> = args
        .channels
        .iter()
        .map(|c| pw::PortSpec::new(format!("in_{c}"), c))
        .collect();
    let outs: Vec<pw::PortSpec> = args
        .channels
        .iter()
        .map(|c| pw::PortSpec::new(format!("out_{c}"), c))
        .collect();
    let filter = Rc::new(pw::FilterNode::new(
        core,
        &filter_name,
        &format!("{description} (DSP)"),
        &ins,
        &outs,
        rt,
    )?);
    let declare = {
        let filter = filter.clone();
        move |lat: u32| {
            if let Err(e) = filter.set_process_latency(lat) {
                eprintln!("{}", t!("latenza non dichiarata: {e}", "latency not reported: {e}"));
            }
        }
    };
    declare(first_latency);

    let mut routes = Vec::new();
    for c in &args.channels {
        routes.push(pw::Route::new(
            pw::End::new(&sink_name, c),
            pw::End::new(&filter_name, format!("in_{c}")),
        ));
        routes.push(pw::Route::new(
            pw::End::new(&filter_name, format!("out_{c}")),
            pw::End::new(&args.target, c),
        ));
    }
    let linker: pw::SharedLinker = Rc::new(RefCell::new(pw::Linker::new(
        &format!("{sink_name} → {filter_name} → {}", args.target),
        routes,
    )));
    // registro creato solo ora: gli oggetti già annunciati non si ripetono a chi ascolta dopo
    let registry = cl.registry()?;
    let _reg = pw::watch(&registry, core, &linker);

    // controllo periodico: configurazioni da liberare, file cambiato, frequenza cambiata, limitatore
    let mut file_time = mtime(watched(&args));
    let mut ticks = 0u32;
    let timer = mainloop.loop_().add_timer({
        let shared = ctl.shared.clone();
        let declare = declare.clone();
        let tick = move || {
            while ctl.from_rt.pop().is_ok() {}
            let mut changed = false;
            let m = mtime(watched(&args));
            if m != file_time {
                file_time = m;
                match load(&args) {
                    Ok(cfg) => {
                        design = cfg;
                        changed = true;
                        eprintln!(
                            "{}",
                            t!("profilo ricaricato: {}", "profile reloaded: {}", describe(&design))
                        );
                    }
                    Err(e) => eprintln!("{e}"),
                }
            }
            let rate = shared.rate.load(Ordering::Relaxed) as f64;
            let new_rate = rate != fs && RATES.contains(&rate);
            if changed || new_rate {
                let to = if new_rate { rate } else { fs };
                let (core, h, lat) = prepare(&args, &design, to);
                let msg = if new_rate {
                    let mut g = Graph::new(to, args.channels.len(), MAX_BLOCK, args.limiter);
                    g.install(core);
                    Msg::Graph(Box::new(g))
                } else {
                    Msg::Core(core)
                };
                shared.set_volume_db(-h);
                if ctl.to_rt.push(msg).is_ok() {
                    fs = to;
                    declare(lat);
                    if new_rate {
                        eprintln!(
                            "{}",
                            t!(
                                "frequenza del grafo {to} Hz: filtri ridisegnati",
                                "graph sample rate {to} Hz: filters redesigned"
                            )
                        );
                    }
                } else {
                    // coda piena (non succede in pratica): si riprova al giro dopo
                    file_time = None;
                }
            }
            ticks += 1;
            if ticks % (1000 / TICK.as_millis() as u32) == 0 {
                let r = shared.take_limiter_db();
                if r < -0.1 {
                    eprintln!("{}", t!("limitatore: {r:.1} dB", "limiter: {r:.1} dB"));
                }
            }
        };
        let tick = RefCell::new(tick);
        move |_| (tick.borrow_mut())()
    });
    timer.update_timer(Some(TICK), Some(TICK)).into_result().ok();

    let quit = {
        let ml = mainloop.clone();
        move || ml.quit()
    };
    let _signals = cl.on_quit(quit);

    eprintln!(
        "{}",
        t!(
            "sink \"{description}\" pronto; Ctrl+C per chiudere",
            "sink \"{description}\" ready; Ctrl+C to close"
        )
    );
    let r = cl.run();
    // il filtro (anche la copia nel timer) va chiuso prima del core di PipeWire
    drop(timer);
    drop(declare);
    drop(filter);
    drop(_sink);
    eprintln!("{}", t!("chiuso", "closed"));
    r
}
