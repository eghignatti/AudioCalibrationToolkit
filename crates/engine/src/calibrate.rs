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
use act_core::peq::Intensity;
use act_core::target::PRESETS;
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

const USAGE: &str = "act-engine calibrate --points CARTELLA [--target ID] [--profile FILE] [--export CARTELLA]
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
               punto e scarto dalla curva in quel punto (30 Hz–16 kHz, 1/6 di ottava)";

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
            "--eq" => a.o.eq = it.one_of(EqMethod::parse, "act, roomcurve o drizza")?,
            "--range" => a.o.range = args::range(&it.val()?)?,
            "--bands" => a.o.max_filters = it.num_in(1..=40)?,
            "--intensity" => a.o.intensity = it.one_of(Intensity::parse, "soft, normal o strong")?,
            "-h" | "--help" => {
                println!("{USAGE}\n\nCurve obiettivo:");
                println!("  {:11} dalla risposta misurata delle casse", "auto");
                for p in PRESETS {
                    println!("  {:11} {}", p.id, p.name);
                }
                for d in act_session::DIRECT_CURVES {
                    println!(
                        "  {:11} {} (sopra 200–500 Hz vale per il suono diretto della cassa)",
                        d.0, d.1
                    );
                }
                std::process::exit(0);
            }
            _ => return it.unknown(USAGE),
        }
    }
    if a.points.is_empty() {
        return Err(format!("manca --points\n\n{USAGE}"));
    }
    a.o.check().map_err(|e| format!("{e} (vedi --help)"))?;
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
            None => eprintln!("verifica: servono almeno 3 punti"),
            Some(rows) => {
                eprintln!(
                    "verifica lascia fuori uno ({} punti, {:.0} Hz–{:.0} kHz, 1/6 di ottava, media dei punti):",
                    out.n_points,
                    VERIFY_RANGE.0,
                    VERIFY_RANGE.1 / 1000.0
                );
                for r in rows {
                    eprintln!(
                        "  {}: scarto {:.2} → {:.2} dB (bassi 30–200 Hz {:.2} → {:.2})",
                        out.name_of(r.ch),
                        r.before,
                        r.after,
                        r.before_lo,
                        r.after_lo
                    );
                }
            }
        }
    }
    eprintln!(
        "correzione: {} punti, impianto {}, curva obiettivo {}, uscita {}",
        out.n_points,
        out.layout.name(),
        o.target,
        out.out
    );
    for r in &cal.channels {
        let before = rms_dev(&r.smoothed, &r.target, r.range);
        let after = rms_dev(&r.predicted, &r.target, r.range);
        eprintln!(
            "{}: livello {:+.1} dB, ritardo {:.2} ms{}, {} campane, zona {:.0}–{:.0} Hz, scarto dalla curva {:.1} → {:.1} dB",
            out.name_of(r.ch),
            r.trim_db,
            r.delay_ms,
            r.dist_cm.map_or(String::new(), |d| format!(" ({d:+.0} cm)")),
            r.filters.len(),
            r.range.0,
            r.range.1,
            before,
            after
        );
        for f in &r.filters {
            eprintln!("    {:>7.1} Hz  Q {:5.2}  {:+5.1} dB", f.f, f.q, f.g);
        }
        if a.table {
            eprintln!("    {:>7} {:>8} {:>8} {:>8}", "Hz", "misura", "obiett.", "prevista");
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
        eprintln!("attenzione: {n}");
    }
    let (_, h) = act_session::graph(&out);
    eprintln!("margine contro la saturazione: {h:.1} dB (tolto dal volume generale)");
    if let Some(path) = &a.profile {
        let name = a.name.clone().unwrap_or_else(|| out.out.clone());
        let note = format!(
            "da {} punti in {} (misure di {}), {}",
            out.n_points,
            a.points,
            out.out,
            o.describe()
        );
        files::write_atomic(Path::new(path), profile(&out, &name, &note).to_json())?;
        eprintln!("profilo scritto in {path}");
    }
    if let Some(dir) = &a.export {
        write_export(&out, Path::new(dir), &o.target)?;
        eprintln!("file di esportazione in {dir}");
    }
    Ok(())
}
