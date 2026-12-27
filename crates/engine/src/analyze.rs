//! `act-engine analyze`: rianalizza registrazioni già fatte con un altro metodo, senza
//! rimisurare.
//!
//! ```text
//! act-engine analyze --points CARTELLA --save CARTELLA2 [--metodo act|roomcurve] [--cal FILE]
//! ```
//!
//! Legge `rec.wav` e `punto.json` di ogni punto (`CARTELLA/p1`, `p2`, … oppure `CARTELLA`
//! stessa), rifà l'analisi e scrive i punti nuovi in `CARTELLA2` con la stessa struttura. Canali,
//! livello, volumi e ora vengono dal `punto.json` di partenza; i file di partenza non si toccano.

use crate::args::Args;
use crate::measure::{report, sweep_method, write_point};
use act_core::lingua::Testo;
use act_core::measure::{Method, Plan, PointFile, analyze_t0};
use act_core::t;
use act_session::files::{load_cal, load_point_file};
use act_session::point_numbers;
use std::path::{Path, PathBuf};

const USAGE: Testo = Testo(
    "act-engine analyze --points CARTELLA --save CARTELLA2 [--metodo act|roomcurve] [--cal FILE]
                   [--t0-from CARTELLA3]

Rianalizza le registrazioni di una misura già fatta (CARTELLA/pK/rec.wav + punto.json, oppure
CARTELLA/rec.wav) e scrive i punti in CARTELLA2, con la stessa struttura.
  --metodo  act (predefinito) o roomcurve
  --cal     file di calibrazione del microfono (non è salvato nella misura)
  --t0-from la finestra di ogni punto parte al più tardi dove parte quella dello stesso punto in
            CARTELLA3 (per il giro del solo sub: si usa l'inizio delle casse)",
    "act-engine analyze --points FOLDER --save FOLDER2 [--method act|roomcurve] [--cal FILE]
                   [--t0-from FOLDER3]

Analyzes the recordings of an existing measurement again (FOLDER/pK/rec.wav + punto.json, or
FOLDER/rec.wav) and writes the points to FOLDER2, with the same structure.
  --method  act (default) or roomcurve
  --cal     microphone calibration file (it is not saved in the measurement)
  --t0-from the window of each point starts no later than that of the same point in
            FOLDER3 (for the sub-only pass: the start of the speakers is used)",
);

struct Opts {
    points: String,
    save: String,
    method: Method,
    cal: Option<String>,
    t0_from: Option<String>,
}

fn parse(v: Vec<String>) -> Result<Opts, String> {
    let (mut points, mut save, mut method, mut cal, mut t0_from) = (None, None, Method::Act, None, None);
    let mut it = Args::new(v);
    while let Some(k) = it.key() {
        match k.as_str() {
            "--points" => points = Some(it.val()?),
            "--save" => save = Some(it.val()?),
            "--method" | "--metodo" => method = sweep_method(&mut it)?,
            "--cal" => cal = Some(it.val()?),
            "--t0-from" => t0_from = Some(it.val()?),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return it.unknown(USAGE.s()),
        }
    }
    Ok(Opts {
        points: points.ok_or(t!("manca --points\n\n{USAGE}", "missing --points\n\n{USAGE}"))?,
        save: save.ok_or(t!("manca --save\n\n{USAGE}", "missing --save\n\n{USAGE}"))?,
        method,
        cal,
        t0_from,
    })
}

/// Cartelle dei punti: `pK` in ordine, oppure la cartella stessa se ha `punto.json`.
fn point_dirs(dir: &str) -> Result<Vec<(String, PathBuf)>, String> {
    let dir = Path::new(dir);
    let mut v: Vec<(String, PathBuf)> = point_numbers(dir)
        .into_iter()
        .map(|k| (format!("p{k}"), dir.join(format!("p{k}"))))
        .collect();
    if v.is_empty() && dir.join("punto.json").exists() {
        v.push((String::new(), dir.into()));
    }
    if v.is_empty() {
        return Err(t!(
            "{}: nessun punto (punto.json)",
            "{}: no points (punto.json)",
            dir.display()
        ));
    }
    Ok(v)
}

fn read_wav(path: &Path) -> Result<Vec<f32>, String> {
    let e = |e: hound::Error| format!("{}: {e}", path.display());
    let mut r = hound::WavReader::open(path).map_err(e)?;
    let spec = r.spec();
    if spec.channels != 1 || spec.sample_format != hound::SampleFormat::Float {
        return Err(t!(
            "{}: serve un WAV mono float 32",
            "{}: a mono 32-bit float WAV is needed",
            path.display()
        ));
    }
    r.samples::<f32>().collect::<Result<Vec<_>, _>>().map_err(e)
}

pub fn main(v: Vec<String>) -> Result<(), String> {
    let a = parse(v)?;
    let cal = a.cal.as_ref().map(|p| load_cal(Path::new(p))).transpose()?;
    for (name, dir) in point_dirs(&a.points)? {
        let old = load_point_file(&dir.join("punto.json"))?;
        if old.method == Method::Noise {
            return Err(t!(
                "{}: misura col rumore, non con lo sweep: non si rianalizza",
                "{}: measured with noise, not with a sweep: it cannot be analyzed again",
                dir.display()
            ));
        }
        let rec = read_wav(&dir.join("rec.wav"))?;
        let names: Vec<String> = old.channels.iter().map(|(n, _)| n.clone()).collect();
        let plan = Plan::new(old.fs, names.len());
        if rec.len() < plan.len() {
            return Err(t!(
                "{}: registrazione più corta del piano",
                "{}: recording shorter than the plan",
                dir.display()
            ));
        }
        let gains = vec![old.level_db; names.len()];
        eprintln!(
            "{}",
            t!("— {} (metodo {})", "— {} (method {})", dir.display(), a.method.name())
        );
        let t0_max = match &a.t0_from {
            Some(d) => {
                let f = Path::new(d).join(&name).join("punto.json");
                let p = load_point_file(&f)?;
                if p.fs != old.fs || p.channels.len() != names.len() {
                    return Err(t!(
                        "{}: misura con un piano diverso",
                        "{}: measured with a different plan",
                        f.display()
                    ));
                }
                Some(p.t0)
            }
            None => None,
        };
        let m = analyze_t0(&rec, &plan, &gains, cal.as_ref(), a.method, t0_max);
        if let Some(m0) = t0_max {
            eprintln!(
                "{}",
                t!(
                    "  inizio della finestra: {} (al più {m0})",
                    "  window start: {} (at most {m0})",
                    m.t0
                )
            );
        }
        report(&names, &m, old.glitches);
        let pf = PointFile {
            t0: m.t0,
            peak_dbfs: m.peak_dbfs,
            noise_dbfs: m.noise_dbfs,
            channels: names.into_iter().zip(m.channels).collect(),
            method: a.method,
            ..old
        };
        let out = if name.is_empty() {
            a.save.clone()
        } else {
            format!("{}/{name}", a.save)
        };
        write_point(&out, &pf)?;
        // la registrazione originale va con i punti: si può rianalizzare ancora e finisce nei progetti
        let (src, dst) = (dir.join("rec.wav"), Path::new(&out).join("rec.wav"));
        if src != dst {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
        }
    }
    eprintln!("{}", t!("scritto in {}", "written to {}", a.save));
    Ok(())
}
