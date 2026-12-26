//! DSP esterno (per ora the t.racks DSP 4x4 Mini / Mini Pro via USB): `act-engine dsp`.

use crate::args::Args;
use act_extdsp::proto::{LEVEL_CLIP, MAX_DELAY, freq_raw, gain_raw, level_db};
use act_extdsp::{Slope, Xover};
use std::time::{Duration, Instant};

const HELP: &str = "act-engine dsp [--json FILE] [--levels SECONDI]
               [--out N [--delay-ms MS | --delay-samples N] [--gain DB] [--lpf HZ:PENDENZA|off]
                        [--hpf HZ:PENDENZA|off] [--polarity normale|invertita] [--allow-louder]
                        [--mute on|off]]
               [--backup SLOT NOME [--overwrite]] [--restore FILE]
  Legge la configurazione attiva del DSP esterno (the t.racks DSP 4x4 Mini / Mini Pro, USB).
  --json salva lo stato letto (prima di ogni scrittura); --levels mostra i livelli.
  --out N con le opzioni che seguono cambia l'uscita N (1–4; per due uscite collegate si regola la
  prima, il DSP aggiorna l'altra), poi rilegge e controlla. Pendenze: BW-6 BL-6 BW-12 BL-12 LR-12
  BW-18 BL-18 BW-24 BL-24 LR-24. Un guadagno più alto su un'uscita che suona vuole --allow-louder.
  --mute on|off silenzia o riattiva l'uscita e quelle collegate (il DSP non lo fa rileggere).
  --backup salva la configurazione attiva nel preset utente SLOT (1–30) col NOME (al massimo 14
  caratteri); un preset già usato solo con --overwrite. Il preset di fabbrica non si tocca mai.
  --restore rimette ritardo, guadagno, filtri e polarità di tutte le uscite come nello stato salvato
  con --json (PEQ, matrice e nomi non si toccano), poi confronta tutta la configurazione.";

#[derive(Default)]
struct Changes {
    delay: Option<u16>,
    gain: Option<f64>,
    lpf: Option<Option<(f64, Slope)>>,
    hpf: Option<Option<(f64, Slope)>>,
    invert: Option<bool>,
}

fn filter(s: &str) -> Result<Option<(f64, Slope)>, String> {
    if s == "off" {
        return Ok(None);
    }
    let (hz, sl) = s
        .split_once(':')
        .ok_or("filtro: HZ:PENDENZA (es. 80:LR-24) oppure off")?;
    let hz: f64 = hz.parse().map_err(|_| format!("frequenza «{hz}»"))?;
    if !(19.7..=20160.0).contains(&hz) {
        return Err(format!("frequenza {hz} Hz fuori da 19,7–20160"));
    }
    let sl = Slope::from_short(sl)
        .filter(|s| *s != Slope::Bypass)
        .ok_or(format!("pendenza «{sl}»"))?;
    Ok(Some((hz, sl)))
}

/// `no` → falso, `yes` → vero.
fn choice(no: &'static str, yes: &'static str) -> impl Fn(&str) -> Option<bool> {
    move |s| (s == yes).then_some(true).or((s == no).then_some(false))
}

pub fn main(args: Vec<String>) -> Result<(), String> {
    let mut json = None;
    let mut levels = 0.0;
    let mut out: Option<usize> = None;
    let mut ch = Changes::default();
    let mut allow_louder = false;
    let mut backup: Option<(u8, String)> = None;
    let mut overwrite = false;
    let mut restore: Option<String> = None;
    let mut mute: Option<bool> = None;
    let mut it = Args::new(args);
    while let Some(k) = it.key() {
        match k.as_str() {
            "--json" => json = Some(it.val()?),
            "--levels" => levels = it.num_in(0.0..=600.0)?,
            "--out" => out = Some(it.num_in(1..=4)? - 1),
            "--delay-ms" => ch.delay = Some((it.num_in(0.0..=MAX_DELAY as f64 / 48.0)? * 48.0).round() as u16),
            "--delay-samples" => ch.delay = Some(it.num_in(0..=MAX_DELAY)?),
            "--gain" => ch.gain = Some(it.num_in(-60.0..=12.0)?),
            "--lpf" => ch.lpf = Some(filter(&it.val()?)?),
            "--hpf" => ch.hpf = Some(filter(&it.val()?)?),
            "--polarity" => ch.invert = Some(it.one_of(choice("normale", "invertita"), "normale o invertita")?),
            "--allow-louder" => allow_louder = true,
            "--mute" => mute = Some(it.one_of(choice("off", "on"), "on o off")?),
            "--backup" => backup = Some((it.num_in(1..=30)?, it.val()?)),
            "--overwrite" => overwrite = true,
            "--restore" => restore = Some(it.val()?),
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            _ => return it.unknown(HELP),
        }
    }
    let any = ch.delay.is_some() || ch.gain.is_some() || ch.lpf.is_some() || ch.hpf.is_some() || ch.invert.is_some();
    if (any || mute.is_some()) && out.is_none() {
        return Err("le regolazioni vogliono --out N".into());
    }
    let mut d = act_extdsp::open().map_err(|e| e.to_string())?;
    let st = d.state().map_err(|e| e.to_string())?;
    print!("{}", act_extdsp::describe(&st));
    if let Some(f) = json {
        let txt = serde_json::to_string_pretty(&st.to_json()).map_err(|e| e.to_string())?;
        std::fs::write(&f, txt + "\n").map_err(|e| format!("{f}: {e}"))?;
        println!("stato salvato in {f}");
    }
    if let (Some(k), true) = (out, any) {
        let o = &st.config.outputs[k];
        let mut w = o.settings();
        if let Some(s) = ch.delay {
            w.delay_samples = s;
        }
        if let Some(g) = ch.gain {
            w.gain_raw = gain_raw(g);
        }
        let xo = |old: Xover, new: Option<(f64, Slope)>| match new {
            None => Xover {
                freq_raw: old.freq_raw,
                slope: Slope::Bypass,
            },
            Some((hz, s)) => Xover {
                freq_raw: freq_raw(hz),
                slope: s,
            },
        };
        if let Some(f) = ch.lpf {
            w.lpf = xo(w.lpf, f);
        }
        if let Some(f) = ch.hpf {
            w.hpf = xo(w.hpf, f);
        }
        if let Some(i) = ch.invert {
            w.invert = i;
        }
        let after = d.set_output(k, &w, allow_louder).map_err(|e| e.to_string())?;
        let a = &after.outputs[k];
        println!(
            "uscita {} scritta e riletta: ritardo {} campioni, guadagno {:+.1} dB, passa-alto {} {:.1} Hz, passa-basso {} {:.1} Hz, polarità {}",
            k + 1,
            a.delay_samples,
            a.gain_db(),
            a.hpf.slope.short(),
            a.hpf.hz(),
            a.lpf.slope.short(),
            a.lpf.hz(),
            if a.invert { "invertita" } else { "normale" }
        );
        for f in a.followers(k) {
            println!("  uguale sull'uscita collegata {}", f + 1);
        }
    }
    if let (Some(k), Some(on)) = (out, mute) {
        // il muto non si rilegge: si manda all'uscita e a quelle collegate
        let mut outs = vec![k];
        outs.extend(st.config.outputs[k].followers(k));
        for o in outs {
            d.write(&act_extdsp::Write::Mute { out: o as u8, on })
                .map_err(|e| e.to_string())?;
            println!("uscita {} {}", o + 1, if on { "muta" } else { "attiva" });
        }
    }
    if let Some(f) = restore {
        let txt = std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?;
        let v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| format!("{f}: {e}"))?;
        let saved = act_extdsp::State::from_json(&v)?;
        for (k, o) in saved.config.outputs.iter().enumerate() {
            if o.linked_to.is_none() {
                // si torna a uno stato già in uso: anche un guadagno più alto è ammesso
                d.set_output(k, &o.settings(), true).map_err(|e| e.to_string())?;
            }
        }
        let (_, img) = d.config().map_err(|e| e.to_string())?;
        let diff: Vec<String> = img
            .iter()
            .zip(&saved.image)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| format!("{i}: {b:02x}→{a:02x}"))
            .collect();
        if diff.is_empty() {
            println!("uscite ripristinate da {f}: configurazione identica byte per byte");
        } else {
            println!(
                "uscite ripristinate da {f}; byte diversi dallo stato salvato: {}",
                diff.join(", ")
            );
        }
    }
    if let Some((slot, name)) = backup {
        d.store_preset(slot, &name, overwrite).map_err(|e| e.to_string())?;
        println!("configurazione attiva salvata in U{slot:02} «{name}» (ora è il preset attivo)");
    }
    let t0 = Instant::now();
    while t0.elapsed().as_secs_f64() < levels {
        let l = d.levels().map_err(|e| e.to_string())?;
        let f = |v: u32| {
            if v == 0 {
                "  —  ".to_string()
            } else {
                format!("{:+5.1}{}", level_db(v), if v >= LEVEL_CLIP { "!" } else { " " })
            }
        };
        let ins: Vec<String> = l.inputs.iter().map(|&v| f(v)).collect();
        let outs: Vec<String> = l.outputs.iter().map(|&v| f(v)).collect();
        println!("ingressi A–D {} | uscite 1–4 {}", ins.join(" "), outs.join(" "));
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}
