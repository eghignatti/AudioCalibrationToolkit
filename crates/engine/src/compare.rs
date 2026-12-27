//! Profili per i confronti d'ascolto: `act-engine import-ee` (equalizzatore di un preset di
//! EasyEffects come profilo di ACT) e `act-engine level` (stesso volume percepito per più profili,
//! profilo senza correzione allo stesso volume).

use crate::args::Args;
use act_core::lingua::Testo;
use act_core::{t, tr};
use act_dsp::Profile;
use act_session::files::{load_profile, read_text, write_atomic};
use act_session::listen::{ee_profile, match_levels, mean_by_output, profile_level, profile_top, shifted};
use act_session::{bypass_profile, load_points};
use std::path::Path;

const HELP_EE: Testo = Testo("act-engine import-ee PRESET.json --like PROFILO --profile USCITA.json
  Legge l'equalizzatore di un preset di EasyEffects (~/.local/share/easyeffects/output/NOME.json;
  col Flatpak ~/.var/app/com.github.wwmm.easyeffects/data/easyeffects/output/) e scrive un profilo di ACT con le stesse uscite di PROFILO (sinistra = prima uscita, destra = le altre),
  senza ritardi né livelli per canale. Gli altri effetti del preset non sono riprodotti (avviso).", "act-engine import-ee PRESET.json --like PROFILE --profile OUTPUT.json
  Reads the equalizer of an EasyEffects preset (~/.local/share/easyeffects/output/NAME.json;
  with Flatpak ~/.var/app/com.github.wwmm.easyeffects/data/easyeffects/output/) and writes an ACT
  profile with the same outputs as PROFILE (left = first output, right = the others),
  without delays or per-channel levels. Other effects of the preset are not reproduced (warning).");

const HELP_LEVEL: Testo = Testo(
    "act-engine level --points CARTELLA --ref PROFILO [--set PROFILO …] [--bypass USCITA.json]
  Porta i profili (il riferimento e quelli di --set, riscritti) allo stesso volume percepito (rumore
  rosa con ponderazione A, sulla media dei punti misurati), il più alto possibile con tutti i picchi
  di livello + EQ sotto 0 dB: così l'engine non toglie margini diversi per profilo e il confronto è
  alla pari. --bypass scrive anche un profilo senza correzione allo stesso volume.",
    "act-engine level --points FOLDER --ref PROFILE [--set PROFILE …] [--bypass OUTPUT.json]
  Brings the profiles (the reference and those of --set, rewritten) to the same perceived volume (pink
  noise with A-weighting, on the average of the measured points), as loud as possible with all the
  level + EQ peaks below 0 dB: this way the engine does not take a different headroom from each profile
  and the comparison is fair. --bypass also writes a profile without correction at the same volume.",
);

pub fn import_ee(args: Vec<String>) -> Result<(), String> {
    let (mut preset, mut like, mut out) = (None, None, None);
    let mut it = Args::new(args);
    while let Some(a) = it.key() {
        match a.as_str() {
            "--like" => like = Some(it.val()?),
            "--profile" => out = Some(it.val()?),
            "-h" | "--help" => {
                println!("{HELP_EE}");
                return Ok(());
            }
            x if !x.starts_with("--") && preset.is_none() => preset = Some(x.to_string()),
            _ => return it.unknown(HELP_EE.s()),
        }
    }
    let (Some(preset), Some(like), Some(out)) = (preset, like, out) else {
        return Err(HELP_EE.s().into());
    };
    let t = read_text(Path::new(&preset))?;
    let like = load_profile(Path::new(&like))?;
    let name = Path::new(&preset)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let (prof, warnings) =
        ee_profile(&t, &name, &like.outputs, like.config.fs).map_err(|e| format!("{preset}: {e}"))?;
    write_atomic(Path::new(&out), prof.to_json() + "\n")?;
    let ch = &prof.config.channels;
    println!(
        "{}",
        t!(
            "{}: {} filtri a sinistra, {} a destra, guadagno {:+.1} dB → {out}",
            "{}: {} filters on the left, {} on the right, gain {:+.1} dB → {out}",
            prof.name,
            ch.first().map_or(0, |c| c.filters.len()),
            ch.last().map_or(0, |c| c.filters.len()),
            ch.first().map_or(0.0, |c| c.gain_db)
        )
    );
    for w in &warnings {
        println!("{}", t!("avviso: {w}", "warning: {w}"));
    }
    Ok(())
}

pub fn level(args: Vec<String>) -> Result<(), String> {
    let (mut points, mut reference, mut set, mut bypass) = (None, None, Vec::new(), None);
    let mut it = Args::new(args);
    while let Some(a) = it.key() {
        match a.as_str() {
            "--points" => points = Some(it.val()?),
            "--ref" => reference = Some(it.val()?),
            "--set" => set.push(it.val()?),
            "--bypass" => bypass = Some(it.val()?),
            "-h" | "--help" => {
                println!("{HELP_LEVEL}");
                return Ok(());
            }
            _ => return it.unknown(HELP_LEVEL.s()),
        }
    }
    let (Some(points), Some(reference)) = (points, reference) else {
        return Err(HELP_LEVEL.s().into());
    };
    let means = mean_by_output(&load_points(Path::new(&points))?.list);
    let r = load_profile(Path::new(&reference))?;
    // profili da allineare: riferimento, --set, senza correzione
    let mut list: Vec<(String, Profile)> = vec![(reference.clone(), r.clone())];
    for f in &set {
        list.push((f.clone(), load_profile(Path::new(f))?));
    }
    if let Some(f) = &bypass {
        list.push((f.clone(), bypass_profile(&r, 0.0)));
    }
    let refs: Vec<&Profile> = list.iter().map(|(_, p)| p).collect();
    let d = match_levels(&refs, &means).ok_or(tr!(
        "un profilo non ha uscite fra quelle misurate",
        "a profile has none of the measured outputs"
    ))?;
    for ((f, p), d) in list.iter().zip(d) {
        let q = shifted(p, d);
        write_atomic(Path::new(f), q.to_json() + "\n")?;
        println!(
            "{}",
            t!(
                "«{}»: livelli {d:+.2} dB, livello A {:.2} dB, picco {:+.1} dB → {f}",
                "«{}»: levels {d:+.2} dB, A level {:.2} dB, peak {:+.1} dB → {f}",
                q.name,
                profile_level(&q, &means).unwrap_or(f64::NAN),
                profile_top(&q)
            )
        );
    }
    Ok(())
}
