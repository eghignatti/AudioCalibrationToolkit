//! Profili per i confronti d'ascolto: `act-engine import-ee` (equalizzatore di un preset di
//! EasyEffects come profilo di ACT) e `act-engine level` (stesso volume percepito per più profili,
//! profilo senza correzione allo stesso volume).

use crate::args::Args;
use act_dsp::Profile;
use act_session::files::{load_profile, read_text, write_atomic};
use act_session::listen::{ee_profile, match_levels, mean_by_output, profile_level, profile_top, shifted};
use act_session::{bypass_profile, load_points};
use std::path::Path;

const HELP_EE: &str = "act-engine import-ee PRESET.json --like PROFILO --profile USCITA.json
  Legge l'equalizzatore di un preset di EasyEffects (~/.local/share/easyeffects/output/NOME.json;
  col Flatpak ~/.var/app/com.github.wwmm.easyeffects/data/easyeffects/output/) e scrive un profilo di ACT con le stesse uscite di PROFILO (sinistra = prima uscita, destra = le altre),
  senza ritardi né livelli per canale. Gli altri effetti del preset non sono riprodotti (avviso).";

const HELP_LEVEL: &str = "act-engine level --points CARTELLA --ref PROFILO [--set PROFILO …] [--bypass USCITA.json]
  Porta i profili (il riferimento e quelli di --set, riscritti) allo stesso volume percepito (rumore
  rosa con ponderazione A, sulla media dei punti misurati), il più alto possibile con tutti i picchi
  di livello + EQ sotto 0 dB: così l'engine non toglie margini diversi per profilo e il confronto è
  alla pari. --bypass scrive anche un profilo senza correzione allo stesso volume.";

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
            _ => return it.unknown(HELP_EE),
        }
    }
    let (Some(preset), Some(like), Some(out)) = (preset, like, out) else {
        return Err(HELP_EE.into());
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
        "{}: {} filtri a sinistra, {} a destra, guadagno {:+.1} dB → {out}",
        prof.name,
        ch.first().map_or(0, |c| c.filters.len()),
        ch.last().map_or(0, |c| c.filters.len()),
        ch.first().map_or(0.0, |c| c.gain_db)
    );
    for w in &warnings {
        println!("avviso: {w}");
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
            _ => return it.unknown(HELP_LEVEL),
        }
    }
    let (Some(points), Some(reference)) = (points, reference) else {
        return Err(HELP_LEVEL.into());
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
    let d = match_levels(&refs, &means).ok_or("un profilo non ha uscite fra quelle misurate")?;
    for ((f, p), d) in list.iter().zip(d) {
        let q = shifted(p, d);
        write_atomic(Path::new(f), q.to_json() + "\n")?;
        println!(
            "«{}»: livelli {d:+.2} dB, livello A {:.2} dB, picco {:+.1} dB → {f}",
            q.name,
            profile_level(&q, &means).unwrap_or(f64::NAN),
            profile_top(&q)
        );
    }
    Ok(())
}
