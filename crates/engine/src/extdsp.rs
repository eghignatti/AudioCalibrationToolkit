//! DSP esterno (per ora the t.racks DSP 4x4 Mini / Mini Pro via USB): `act-engine dsp`.

use crate::args::Args;
use act_core::lingua::Testo;
use act_core::{t, tr};
use act_extdsp::proto::{LEVEL_CLIP, MAX_DELAY, OUT, freq_raw, gain_raw, level_db};
use act_extdsp::{Slope, Xover};
use std::time::{Duration, Instant};

const HELP: Testo = Testo(
    "act-engine dsp [--json FILE] [--levels SECONDI]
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
  --restore rimette tutto come nello stato salvato con --json: ingressi, uscite, PEQ, matrice,
  collegamenti e nomi dei canali; poi confronta tutta la configurazione.",
    "act-engine dsp [--json FILE] [--levels SECONDS]
               [--out N [--delay-ms MS | --delay-samples N] [--gain DB] [--lpf HZ:SLOPE|off]
                        [--hpf HZ:SLOPE|off] [--polarity normal|inverted] [--allow-louder]
                        [--mute on|off]]
               [--backup SLOT NAME [--overwrite]] [--restore FILE]
  Reads the active configuration of the external DSP (the t.racks DSP 4x4 Mini / Mini Pro, USB).
  --json saves the state that was read (before any write); --levels shows the levels.
  --out N with the options that follow changes output N (1–4; for two linked outputs set the first
  one, the DSP updates the other), then reads it back and checks. Slopes: BW-6 BL-6 BW-12 BL-12 LR-12
  BW-18 BL-18 BW-24 BL-24 LR-24. A higher gain on an output that is playing needs --allow-louder.
  --mute on|off mutes or restores the output and the linked ones (the DSP cannot report it).
  --backup saves the active configuration to user preset SLOT (1–30) with NAME (at most 14
  characters); a preset already in use only with --overwrite. The factory preset is never touched.
  --restore puts everything back as in the state saved with --json: inputs, outputs, PEQ, matrix,
  links and channel names; then compares the whole configuration.",
);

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
    let (hz, sl) = s.split_once(':').ok_or(tr!(
        "filtro: HZ:PENDENZA (es. 80:LR-24) oppure off",
        "filter: HZ:SLOPE (e.g. 80:LR-24) or off"
    ))?;
    let hz: f64 = hz.parse().map_err(|_| t!("frequenza «{hz}»", "frequency «{hz}»"))?;
    if !(19.7..=20160.0).contains(&hz) {
        return Err(t!(
            "frequenza {hz} Hz fuori da 19,7–20160",
            "frequency {hz} Hz outside 19.7–20160"
        ));
    }
    let sl = Slope::from_short(sl)
        .filter(|s| *s != Slope::Bypass)
        .ok_or(t!("pendenza «{sl}»", "slope «{sl}»"))?;
    Ok(Some((hz, sl)))
}

/// `no` → falso, `yes` → vero.
fn choice(no: &'static str, yes: &'static str) -> impl Fn(&str) -> Option<bool> {
    move |s| (s == yes).then_some(true).or((s == no).then_some(false))
}

/// Polarità, nelle due lingue: vero = invertita.
fn polarity(s: &str) -> Option<bool> {
    choice("normale", "invertita")(s).or(choice("normal", "inverted")(s))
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
            "--polarity" => ch.invert = Some(it.one_of(polarity, tr!("normale o invertita", "normal or inverted"))?),
            "--allow-louder" => allow_louder = true,
            "--mute" => mute = Some(it.one_of(choice("off", "on"), tr!("on o off", "on or off"))?),
            "--backup" => backup = Some((it.num_in(1..=30)?, it.val()?)),
            "--overwrite" => overwrite = true,
            "--restore" => restore = Some(it.val()?),
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            _ => return it.unknown(HELP.s()),
        }
    }
    let any = ch.delay.is_some() || ch.gain.is_some() || ch.lpf.is_some() || ch.hpf.is_some() || ch.invert.is_some();
    if (any || mute.is_some()) && out.is_none() {
        return Err(tr!("le regolazioni vogliono --out N", "settings need --out N").into());
    }
    let mut d = act_extdsp::open().map_err(|e| e.to_string())?;
    let st = d.state().map_err(|e| e.to_string())?;
    print!("{}", act_extdsp::describe(&st));
    if let Some(f) = json {
        let txt = serde_json::to_string_pretty(&st.to_json()).map_err(|e| e.to_string())?;
        std::fs::write(&f, txt + "\n").map_err(|e| format!("{f}: {e}"))?;
        println!("{}", t!("stato salvato in {f}", "state saved to {f}"));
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
            "{}",
            t!(
                "uscita {} scritta e riletta: ritardo {} campioni, guadagno {:+.1} dB, passa-alto {} {:.1} Hz, passa-basso {} {:.1} Hz, polarità {}",
                "output {} written and read back: delay {} samples, gain {:+.1} dB, high-pass {} {:.1} Hz, low-pass {} {:.1} Hz, polarity {}",
                k + 1,
                a.delay_samples,
                a.gain_db(),
                a.hpf.slope.short(),
                a.hpf.hz(),
                a.lpf.slope.short(),
                a.lpf.hz(),
                if a.invert {
                    tr!("invertita", "inverted")
                } else {
                    tr!("normale", "normal")
                }
            )
        );
        for f in a.followers(k) {
            println!(
                "{}",
                t!(
                    "  uguale sull'uscita collegata {}",
                    "  same on the linked output {}",
                    f + 1
                )
            );
        }
    }
    if let (Some(k), Some(on)) = (out, mute) {
        // il muto non si rilegge: si manda all'uscita e a quelle collegate
        let mut outs = vec![k];
        outs.extend(st.config.outputs[k].followers(k));
        for o in outs {
            d.write(&act_extdsp::Write::Mute { ch: OUT + o as u8, on })
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                t!(
                    "uscita {} {}",
                    "output {} {}",
                    o + 1,
                    if on {
                        tr!("muta", "muted")
                    } else {
                        tr!("attiva", "active")
                    }
                )
            );
        }
    }
    if let Some(f) = restore {
        let txt = std::fs::read_to_string(&f).map_err(|e| format!("{f}: {e}"))?;
        let v: serde_json::Value = serde_json::from_str(&txt).map_err(|e| format!("{f}: {e}"))?;
        let saved = act_extdsp::State::from_json(&v)?;
        // si torna a uno stato già in uso: anche un guadagno più alto è ammesso
        let (now, _) = d.config().map_err(|e| e.to_string())?;
        d.apply(&now, &saved.config).map_err(|e| e.to_string())?;
        d.verify(&saved.config).map_err(|e| e.to_string())?;
        let (_, img) = d.config().map_err(|e| e.to_string())?;
        let diff: Vec<String> = img
            .iter()
            .zip(&saved.image)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| format!("{i}: {b:02x}→{a:02x}"))
            .collect();
        if diff.is_empty() {
            println!(
                "{}",
                t!(
                    "configurazione ripristinata da {f}: identica byte per byte",
                    "configuration restored from {f}: identical byte for byte"
                )
            );
        } else {
            println!(
                "{}",
                t!(
                    "configurazione ripristinata da {f}; byte diversi dallo stato salvato: {}",
                    "configuration restored from {f}; bytes different from the saved state: {}",
                    diff.join(", ")
                )
            );
        }
    }
    if let Some((slot, name)) = backup {
        d.store_preset(slot, &name, overwrite).map_err(|e| e.to_string())?;
        println!(
            "{}",
            t!(
                "configurazione attiva salvata in U{slot:02} «{name}» (ora è il preset attivo)",
                "active configuration saved to U{slot:02} «{name}» (now it is the active preset)"
            )
        );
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
        println!(
            "{}",
            t!(
                "ingressi A–D {} | uscite 1–4 {}",
                "inputs A–D {} | outputs 1–4 {}",
                ins.join(" "),
                outs.join(" ")
            )
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    Ok(())
}
