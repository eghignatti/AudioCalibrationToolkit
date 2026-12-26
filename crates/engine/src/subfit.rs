//! Regolazione del sub con DSP proprio («impianto ibrido»): `act-engine sub-fit`.
//!
//! Legge due giri di misura negli stessi punti (solo casse, solo sub), lo stato del DSP durante il
//! giro del sub e cerca ritardo, guadagno, polarità e passa-basso del sub (`act_core::subfit`).

use crate::args;
use act_core::grid;
use act_core::subfit::{
    Eval, SubCaps, SubFitOpts, SubState, SubWarning, XoFamily, XoFilter, input_from_points, sub_fit,
};
use act_extdsp::proto::{gain_db, gain_raw};
use act_extdsp::{Output, Slope, State};
use act_session::files::read_text;
use act_session::load_points;
use std::path::Path;

const HELP: &str = "act-engine sub-fit --mains CARTELLA (--sub | --both) CARTELLA [--caps generic|tracks|knobs]
                  [--measured FILE --out N] [--current FILE] [--lpf-range LO-HI] [--range LO-HI]
                  [--max-delay MS]
  Cerca le regolazioni del sub (ritardo, guadagno, polarità, passa-basso) che rendono la somma con le
  casse più piatta e più facile da correggere, da due giri di misura negli stessi punti:
  --mains     punti con le sole casse (sub spento)
  --sub       punti con il solo sub (casse spente, stesso volume della scheda)
  --both      oppure: punti con tutto acceso, misurati in ogni punto subito prima o dopo quelli con le
              sole casse senza muovere il microfono (sub muto dal DSP): il sub è la differenza
  --caps      cosa permette il DSP: generic (valori continui, predefinito), tracks (the t.racks
              DSP 4x4 Mini / Mini Pro), knobs (sub con manopole: taglio LR-24 e guadagno)
  --measured  stato del DSP durante il giro del sub (file di `act-engine dsp --json`), uscita N
              (predefinita 1); senza, si presume il DSP neutro (niente passa-basso, ritardo 0,
              guadagno 0 dB, polarità normale)
  --current   stato del DSP da confrontare (es. quello regolato a orecchio), stessa uscita
  --lpf-range tagli da provare (Hz, predefinito 30-160)
  --range     zona valutata (Hz, predefinita 25-300)
  --max-delay ritardo massimo del sub da provare (ms, predefinito 20)";

fn family(s: Slope) -> Option<(XoFamily, u8)> {
    use XoFamily::*;
    Some(match s {
        Slope::Bypass => return None,
        Slope::Bw6 => (Butterworth, 1),
        Slope::Bl6 => (Bessel, 1),
        Slope::Bw12 => (Butterworth, 2),
        Slope::Bl12 => (Bessel, 2),
        Slope::Lr12 => (LinkwitzRiley, 2),
        Slope::Bw18 => (Butterworth, 3),
        Slope::Bl18 => (Bessel, 3),
        Slope::Bw24 => (Butterworth, 4),
        Slope::Bl24 => (Bessel, 4),
        Slope::Lr24 => (LinkwitzRiley, 4),
    })
}

/// Pendenza del t.racks per un filtro.
fn slope_of(x: &XoFilter) -> Option<Slope> {
    Slope::ALL
        .iter()
        .copied()
        .find(|s| family(*s) == Some((x.family, x.order)))
}

/// Stato del sub da un'uscita del DSP.
fn state_of(o: &Output) -> SubState {
    let xo = |x: &act_extdsp::Xover| family(x.slope).and_then(|(f, n)| XoFilter::new(f, n, x.hz()));
    SubState {
        gain_db: gain_db(o.gain_raw),
        delay_ms: o.delay_samples as f64 / 48.0,
        invert: o.invert,
        lpf: xo(&o.lpf),
        hpf: xo(&o.hpf),
    }
}

fn read_state(file: &str, out: usize) -> Result<(SubState, String), String> {
    let t = read_text(Path::new(file))?;
    let v: serde_json::Value = serde_json::from_str(&t).map_err(|e| format!("{file}: {e}"))?;
    let st = State::from_json(&v).map_err(|e| format!("{file}: {e}"))?;
    let o = st
        .config
        .outputs
        .get(out.wrapping_sub(1))
        .ok_or(format!("{file}: uscita {out} assente"))?;
    // un'uscita collegata segue la sua prima
    let o = o.linked_to.and_then(|m| st.config.outputs.get(m)).unwrap_or(o);
    Ok((state_of(o), format!("preset «{}», uscita {out}", st.config.name)))
}

/// Zona `LO-HI` con tutti e due i limiti.
fn range(s: &str) -> Result<(f64, f64), String> {
    match args::range(s)? {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(format!("zona «{s}»: LO-HI")),
    }
}

pub fn describe(s: &SubState) -> String {
    format!(
        "passa-basso {}, ritardo {:.2} ms ({} campioni a 48 kHz), guadagno {:+.1} dB, polarità {}{}",
        s.lpf.map_or("escluso".into(), |l| l.name()),
        s.delay_ms,
        (s.delay_ms * 48.0).round(),
        s.gain_db,
        if s.invert { "invertita" } else { "normale" },
        s.hpf
            .map_or(String::new(), |h| format!(", passa-alto {} (non cambia)", h.name()))
    )
}

fn row(label: &str, e: &Eval) {
    println!(
        "  {label:<28} prima dell'EQ {:>5.2} dB   dopo l'EQ di ACT {:>5.2} dB (mono {:>5.2})   EQ {:>5.2} dB   cancellazione {:>4.1} dB",
        e.before_db, e.after_db, e.mono_after_db, e.eq_db, e.cancel_db
    );
}

pub fn main(args: Vec<String>) -> Result<(), String> {
    let (mut mains, mut sub, mut caps) = (None, None, SubCaps::generic());
    let (mut measured, mut current, mut out) = (None::<String>, None::<String>, 1usize);
    let mut o = SubFitOpts::default();
    let mut both = false;
    let mut it = args::Args::new(args);
    while let Some(k) = it.key() {
        match k.as_str() {
            "--mains" => mains = Some(it.val()?),
            "--sub" => sub = Some(it.val()?),
            "--both" => {
                sub = Some(it.val()?);
                both = true;
            }
            "--caps" => {
                let f = |s: &str| match s {
                    "tracks" => Some(SubCaps::tracks_4x4()),
                    "generic" => Some(SubCaps::generic()),
                    "knobs" => Some(SubCaps::knobs()),
                    _ => None,
                };
                caps = it.one_of(f, "generic, tracks o knobs")?;
            }
            "--measured" => measured = Some(it.val()?),
            "--current" => current = Some(it.val()?),
            "--out" => out = it.num_in(1..=4)?,
            "--lpf-range" => o.lpf_range = range(&it.val()?)?,
            "--range" => (o.f_lo, o.f_hi) = range(&it.val()?)?,
            "--max-delay" => o.delay_max_ms = it.num_in(0.0..=680.0)?,
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            _ => return it.unknown(HELP),
        }
    }
    let (Some(mains), Some(sub)) = (mains, sub) else {
        return Err(HELP.into());
    };
    let a = load_points(Path::new(&mains))?;
    let mut b = load_points(Path::new(&sub))?;
    for n in a.notes.iter().chain(&b.notes) {
        println!("nota: {n}");
    }
    // il giro del sub riportato al volume d'uscita del giro delle casse
    if let Some(reference) = a.list.iter().map(|(_, p)| &p.volume_db).find(|v| !v.is_empty()) {
        for (k, p) in b.list.iter_mut() {
            let d = p.compensate_volume(reference);
            if !d.is_empty() {
                println!("nota: punto {k} del sub misurato a un volume d'uscita diverso, compensato");
            }
        }
    }
    let fs = a.list[0].1.fs;
    o.fs = fs;
    let (meas, meas_txt) = match &measured {
        Some(f) => read_state(f, out)?,
        None => (
            SubState {
                gain_db: 0.0,
                delay_ms: 0.0,
                invert: false,
                lpf: None,
                hpf: None,
            },
            "presunto neutro".into(),
        ),
    };
    let cur = match &current {
        Some(f) => Some(read_state(f, out)?),
        None => None,
    };
    let input = input_from_points(&a.list, &b.list, both, meas, cur.as_ref().map(|c| c.0))?;
    println!("DSP: {}", caps.name);
    println!("stato durante il giro del sub ({meas_txt}): {}", describe(&meas));
    if let Some((c, t)) = &cur {
        println!("stato da confrontare ({t}): {}", describe(c));
    }
    let t = std::time::Instant::now();
    let r = sub_fit(&input, &caps, &o)?;
    println!(
        "{} punti, zona {:.0}–{:.0} Hz, calcolo in {:.1} s",
        r.n_points,
        o.f_lo,
        o.f_hi,
        t.elapsed().as_secs_f64()
    );
    let lv: Vec<String> = r.levels.iter().map(|(c, l)| format!("{c} {l:.1} dB")).collect();
    println!("livello delle casse (500–2000 Hz): {}", lv.join(", "));
    println!("\nscarto efficace dalla piatta al livello delle casse (media dei punti, 1/12 di ottava):");
    row("solo casse", &r.mains_only);
    row("sub come nel giro di misura", &r.measured);
    if let Some(c) = &r.current {
        row("sub come prima", c);
    }
    row("proposta", &r.best);
    let bs = r.best.state.ok_or("nessuna proposta")?;
    println!("\nproposta: {}", describe(&bs));
    if caps.name.contains("t.racks") {
        let l = bs.lpf.as_ref().and_then(|l| slope_of(l).map(|s| (l, s)));
        let lpf = l.map_or("off".into(), |(l, s)| format!("{:.1}:{}", l.fc, s.short()));
        println!(
            "  sul DSP: act-engine dsp --out {out} --delay-samples {} --gain {:.1} --lpf {lpf} --polarity {}{}",
            (bs.delay_ms * 48.0).round(),
            gain_db(gain_raw(bs.gain_db)),
            if bs.invert { "invertita" } else { "normale" },
            if bs.gain_db > meas.gain_db {
                " --allow-louder"
            } else {
                ""
            }
        );
    }
    if !r.alternatives.is_empty() {
        println!("\nalternative:");
        for e in r.alternatives.iter().take(4) {
            if let Some(s) = &e.state {
                println!("  {:.2} / {:.2} dB: {}", e.before_db, e.after_db, describe(s));
            }
        }
    }
    for w in &r.warnings {
        match w {
            SubWarning::SubLate { ms, now, better } => println!(
                "\nattenzione: il sub arriva tardi. Anticipandolo di circa {ms:.1} ms (cioè ritardando le casse, \
                 che il DSP del sub non può fare) la somma migliorerebbe (costo {now:.2} → {better:.2}). \
                 Avvicinare il sub al punto d'ascolto aiuta: 1 ms ≈ 34 cm."
            ),
            SubWarning::MeasuredFiltered { hz } => println!(
                "\nattenzione: previsione poco affidabile sopra {hz:.0} Hz: nel giro del sub il DSP tagliava lì \
                 molto più della proposta. Rimisurare il sub con il passa-basso escluso."
            ),
            SubWarning::Louder { db } => println!(
                "\nattenzione: la proposta alza il sub di {db:.1} dB rispetto alla misura: controllare il margine del finale"
            ),
        }
    }
    // tabella per terzi d'ottava
    let g = grid();
    let thirds: Vec<f64> = (0..)
        .map(|i| 25.0 * 2f64.powf(i as f64 / 3.0))
        .take_while(|f| *f <= o.f_hi * 1.01)
        .filter(|f| *f >= o.f_lo * 0.99)
        .collect();
    let at = |v: &[f64], f: f64| {
        let i = g.iter().position(|&x| x >= f).unwrap_or(g.len() - 1);
        v[i]
    };
    println!("\nmedia dei punti rispetto al livello delle casse (dB), per terzi d'ottava:");
    for (k, (name, _)) in r.best.curves.iter().enumerate() {
        print!("  {name:<4} Hz     ");
        thirds.iter().for_each(|f| print!("{f:>6.0}"));
        println!();
        for (label, e) in [
            ("solo casse", &r.mains_only),
            ("misura", &r.measured),
            ("proposta", &r.best),
        ] {
            print!("  {label:<14}");
            if let Some((_, v)) = e.curves.get(k) {
                thirds.iter().for_each(|&f| print!("{:>6.1}", at(v, f)));
            }
            println!();
        }
    }
    Ok(())
}
