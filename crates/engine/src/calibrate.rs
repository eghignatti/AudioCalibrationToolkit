//! Calcolo della correzione dai punti misurati: `act-engine calibrate`.
//!
//! Legge i `punto.json` di una misura a più punti (`act-engine measure --points N --save
//! CARTELLA`), fa il calcolo di `act_core::compute` (le regole di RoomCurve: livelli, ritardi,
//! EQ verso la curva obiettivo) e scrive il profilo per l'engine (`--profile`) e, se richiesto,
//! i file di esportazione (Equalizer APO, REW, CamillaDSP, …).
//!
//! ```text
//! act-engine calibrate --points CARTELLA [--target flat] [--profile FILE] [--export CARTELLA]
//!                      [--name NOME] [--link-lr | --link-above HZ] [--intensity soft|normal|strong]
//! ```

use crate::args;
use act_core::compute::EqMethod;
use act_core::grid;
use act_core::lingua::Testo;
use act_core::peq::Intensity;
use act_core::target::PRESETS;
use act_core::{t, tr};
use act_session::{Options, VERIFY_RANGE, calibrate, files, load_points, profile, rms_dev, verify, write_export};
use std::path::Path;

struct Args {
    points: String,
    o: Options,
    profile: Option<String>,
    export: Option<String>,
    name: Option<String>,
    table: bool,
    verify: bool,
}

const USAGE: Testo = Testo(
    "act-engine calibrate --points CARTELLA [--target ID] [--profile FILE] [--export CARTELLA]
                     [--name NOME] [--link-lr] [--intensity soft|normal|strong] [--range LO-HI] [--table]
                     [--eq act|roomcurve|drizza] [--amount PERCENTO] [--bands N] [--mic-cal] [--verify]

Calcola la correzione dai punti misurati (CARTELLA/p1/punto.json, p2, …; il punto 1 è il
posto d'ascolto e pesa il doppio).
  --target     curva obiettivo (predefinita flat; vedi sotto)
  --profile    scrive qui il profilo per l'engine (act-engine --profile FILE)
  --export     scrive qui i file per altri programmi (Equalizer APO, REW, CamillaDSP, …)
  --name       nome del profilo (predefinito: l'uscita misurata)
  --link-lr    stessi filtri per sinistra e destra
  --link-above stessi filtri per sinistra e destra sopra HZ, propri sotto (predefinito 300;
               0 = canali separati; solo con --eq act)
  --bands N    campane per canale al massimo (predefinito 16; con --link-above le comuni contano)
  --intensity  quanto correggere: soft, normal (predefinita), strong
  --range      zona da correggere in Hz, es. 30-20000 o 30- (predefinita 35-17000; un lato vuoto o
               «auto»: trovata dalle misure)
  --table      per canale, per terzi d'ottava: misura, obiettivo e risposta prevista
  --eq         metodo dell'EQ: act (predefinito), roomcurve (per i confronti) o drizza
               (gemello di Drizza: 16 bande fisse, niente livelli né ritardi; con --link-lr
               un profilo per tutte le casse)
  --amount     con --eq drizza: quantità della correzione in % (0–150, predefinito 100)
  --mic-cal    le misure hanno la calibrazione del microfono (permette aumenti sopra 8 kHz)
  --verify     verifica \"lascia fuori uno\": per ogni punto, correzione calcolata senza quel
               punto e scarto dalla curva in quel punto (30 Hz–16 kHz, 1/6 di ottava)",
    "act-engine calibrate --points FOLDER [--target ID] [--profile FILE] [--export FOLDER]
                     [--name NAME] [--link-lr] [--intensity soft|normal|strong] [--range LO-HI] [--table]
                     [--eq act|roomcurve|drizza] [--amount PERCENT] [--bands N] [--mic-cal] [--verify]

Calculates the correction from the measured points (FOLDER/p1/punto.json, p2, …; point 1 is the
listening position and counts double).
  --target     target curve (default flat; see below)
  --profile    writes the profile for the engine here (act-engine --profile FILE)
  --export     writes the files for other programs here (Equalizer APO, REW, CamillaDSP, …)
  --name       profile name (default: the measured output)
  --link-lr    same filters for left and right
  --link-above same filters for left and right above HZ, separate below (default 300;
               0 = separate channels; only with --eq act)
  --bands N    bells per channel at most (default 16; with --link-above the shared ones count)
  --intensity  how much to correct: soft, normal (default), strong
  --range      range to correct in Hz, e.g. 30-20000 or 30- (default 35-17000; an empty side or
               «auto»: found from the measurements)
  --table      per channel, in third octaves: measurement, target and predicted response
  --eq         EQ method: act (default), roomcurve (for comparisons) or drizza
               (Drizza twin: 16 fixed bands, no levels or delays; with --link-lr
               one profile for all speakers)
  --amount     with --eq drizza: amount of correction in % (0–150, default 100)
  --mic-cal    the measurements include the microphone calibration (allows boosts above 8 kHz)
  --verify     leave-one-out check: for each point, correction calculated without that
               point and deviation from the curve at that point (30 Hz–16 kHz, 1/6 octave)",
);

fn parse(v: Vec<String>) -> Result<Args, String> {
    let mut a = Args {
        points: String::new(),
        o: Options::default(),
        profile: None,
        export: None,
        name: None,
        table: false,
        verify: false,
    };
    let mut it = args::Args::new(v);
    while let Some(k) = it.key() {
        match k.as_str() {
            "--points" => a.points = it.val()?,
            "--target" => a.o.target = it.val()?,
            "--profile" => a.profile = Some(it.val()?),
            "--export" => a.export = Some(it.val()?),
            "--name" => a.name = Some(it.val()?),
            "--link-lr" => a.o.link_lr = true,
            "--link-above" => a.o.link_above = Some(it.num::<f64>()?).filter(|x| *x > 0.0),
            "--table" => a.table = true,
            "--amount" => a.o.drizza_amount = it.num()?,
            "--mic-cal" => a.o.mic_cal = true,
            "--verify" => a.verify = true,
            "--eq" => {
                a.o.eq = it.one_of(
                    EqMethod::parse,
                    tr!("act, roomcurve o drizza", "act, roomcurve or drizza"),
                )?
            }
            "--range" => a.o.range = args::range(&it.val()?)?,
            "--bands" => a.o.max_filters = it.num_in(1..=40)?,
            "--intensity" => {
                a.o.intensity = it.one_of(Intensity::parse, tr!("soft, normal o strong", "soft, normal or strong"))?
            }
            "-h" | "--help" => {
                println!("{}", t!("{USAGE}\n\nCurve obiettivo:", "{USAGE}\n\nTarget curves:"));
                println!(
                    "{}",
                    t!(
                        "  {:11} dalla risposta misurata delle casse",
                        "  {:11} from the measured response of the speakers",
                        "auto"
                    )
                );
                for p in PRESETS {
                    println!("  {:11} {}", p.id, p.name.s());
                }
                for d in act_session::DIRECT_CURVES {
                    println!(
                        "{}",
                        t!(
                            "  {:11} {} (sopra 200–500 Hz vale per il suono diretto della cassa)",
                            "  {:11} {} (above 200–500 Hz it applies to the direct sound of the speaker)",
                            d.0,
                            d.1.s()
                        )
                    );
                }
                std::process::exit(0);
            }
            _ => return it.unknown(USAGE.s()),
        }
    }
    if a.points.is_empty() {
        return Err(t!("manca --points\n\n{USAGE}", "missing --points\n\n{USAGE}"));
    }
    a.o.check().map_err(|e| t!("{e} (vedi --help)", "{e} (see --help)"))?;
    Ok(a)
}

pub fn main(v: Vec<String>) -> Result<(), String> {
    let a = parse(v)?;
    let o = &a.o;
    let pts = load_points(Path::new(&a.points))?;
    let out = calibrate(&pts, o)?;
    let cal = &out.cal;
    if a.verify {
        match verify(&out) {
            None => eprintln!(
                "{}",
                t!(
                    "verifica: servono almeno 3 punti",
                    "check: at least 3 points are needed"
                )
            ),
            Some(rows) => {
                eprintln!(
                    "{}",
                    t!(
                        "verifica lascia fuori uno ({} punti, {:.0} Hz–{:.0} kHz, 1/6 di ottava, media dei punti):",
                        "leave-one-out check ({} points, {:.0} Hz–{:.0} kHz, 1/6 octave, average of the points):",
                        out.n_points,
                        VERIFY_RANGE.0,
                        VERIFY_RANGE.1 / 1000.0
                    )
                );
                for r in rows {
                    eprintln!(
                        "{}",
                        t!(
                            "  {}: scarto {:.2} → {:.2} dB (bassi 30–200 Hz {:.2} → {:.2})",
                            "  {}: deviation {:.2} → {:.2} dB (bass 30–200 Hz {:.2} → {:.2})",
                            out.name_of(r.ch),
                            r.before,
                            r.after,
                            r.before_lo,
                            r.after_lo
                        )
                    );
                }
            }
        }
    }
    eprintln!(
        "{}",
        t!(
            "correzione: {} punti, impianto {}, curva obiettivo {}, uscita {}",
            "correction: {} points, system {}, target curve {}, output {}",
            out.n_points,
            out.layout.name(),
            o.target,
            out.out
        )
    );
    for r in &cal.channels {
        let before = rms_dev(&r.smoothed, &r.target, r.range);
        let after = rms_dev(&r.predicted, &r.target, r.range);
        eprintln!(
            "{}",
            t!(
                "{}: livello {:+.1} dB, ritardo {:.2} ms{}, {} campane, zona {:.0}–{:.0} Hz, scarto dalla curva {:.1} → {:.1} dB",
                "{}: level {:+.1} dB, delay {:.2} ms{}, {} bells, range {:.0}–{:.0} Hz, deviation from the curve {:.1} → {:.1} dB",
                out.name_of(r.ch),
                r.trim_db,
                r.delay_ms,
                r.dist_cm.map_or(String::new(), |d| format!(" ({d:+.0} cm)")),
                r.filters.len(),
                r.range.0,
                r.range.1,
                before,
                after
            )
        );
        for f in &r.filters {
            eprintln!("    {:>7.1} Hz  Q {:5.2}  {:+5.1} dB", f.f, f.q, f.g);
        }
        if a.table {
            eprintln!(
                "    {:>7} {:>8} {:>8} {:>8}",
                "Hz",
                tr!("misura", "meas."),
                tr!("obiett.", "target"),
                tr!("prevista", "predict.")
            );
            let g = grid();
            let mut fc = 20.0f64;
            while fc < 20001.0 {
                let band = |v: &[f64]| {
                    let (lo, hi) = (fc / 2f64.powf(1.0 / 6.0), fc * 2f64.powf(1.0 / 6.0));
                    let x: Vec<f64> = g
                        .iter()
                        .zip(v)
                        .filter(|(f, _)| (lo..hi).contains(*f))
                        .map(|(_, v)| *v)
                        .collect();
                    x.iter().sum::<f64>() / x.len().max(1) as f64
                };
                eprintln!(
                    "    {fc:>7.0} {:>+8.1} {:>+8.1} {:>+8.1}",
                    band(&r.smoothed),
                    band(&r.target),
                    band(&r.predicted)
                );
                fc *= 2f64.powf(1.0 / 3.0);
            }
        }
    }
    for n in &out.notes {
        eprintln!("{}", t!("attenzione: {n}", "warning: {n}"));
    }
    let (_, h) = act_session::graph(&out);
    eprintln!(
        "{}",
        t!(
            "margine contro la saturazione: {h:.1} dB (tolto dal volume generale)",
            "headroom against clipping: {h:.1} dB (taken from the overall volume)"
        )
    );
    if let Some(path) = &a.profile {
        let name = a.name.clone().unwrap_or_else(|| out.out.clone());
        let note = t!(
            "da {} punti in {} (misure di {}), {}",
            "from {} points in {} (measurements of {}), {}",
            out.n_points,
            a.points,
            out.out,
            o.describe()
        );
        files::write_atomic(Path::new(path), profile(&out, &name, &note).to_json())?;
        eprintln!("{}", t!("profilo scritto in {path}", "profile written to {path}"));
    }
    if let Some(dir) = &a.export {
        write_export(&out, Path::new(dir), &o.target)?;
        eprintln!("{}", t!("file di esportazione in {dir}", "export files in {dir}"));
    }
    Ok(())
}
