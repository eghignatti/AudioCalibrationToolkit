//! Profili per l'ascolto: preset di EasyEffects come profilo di ACT, e lo stesso volume percepito per
//! più profili (confronti alla pari).

use crate::a_level;
use act_core::PointFile;
use act_core::easyeffects::parse_preset;
use act_core::{grid, peq_response};
use act_core::{t, tr};
use act_dsp::{GraphConfig, Profile};

/// Profilo dall'equalizzatore di un preset di EasyEffects, per le uscite date (la prima prende il
/// canale sinistro del preset, le altre il destro), con gli avvisi su quello che non si riproduce.
pub fn ee_profile(text: &str, name: &str, outputs: &[String], fs: f64) -> Result<(Profile, Vec<String>), String> {
    let p = parse_preset(text)?;
    let eq = p.eq.ok_or(tr!(
        "nel preset non c'è un equalizzatore attivo",
        "the preset has no active equalizer"
    ))?;
    let mut cfg = GraphConfig::passthrough(fs, outputs.len());
    for (k, c) in cfg.channels.iter_mut().enumerate() {
        c.filters = if k == 0 { eq.left.clone() } else { eq.right.clone() };
        c.gain_db = eq.gain_db;
    }
    let mut warnings = p.warnings;
    warnings.extend(eq.warnings);
    Ok((
        Profile {
            name: format!("EasyEffects {name}"),
            note: t!(
                "equalizzatore del preset «{name}» di EasyEffects (letto da ACT)",
                "equalizer of the EasyEffects preset «{name}» (read by ACT)"
            ),
            outputs: outputs.to_vec(),
            config: cfg,
        },
        warnings,
    ))
}

/// Media dei punti per uscita (in potenza, il primo punto pesa il doppio), in dB sulla griglia.
pub fn mean_by_output(points: &[(usize, PointFile)]) -> Vec<(String, Vec<f64>)> {
    let n = grid().len();
    let mut out: Vec<(String, Vec<f64>, f64)> = Vec::new();
    for (i, (_, p)) in points.iter().enumerate() {
        let w = if i == 0 { 2.0 } else { 1.0 };
        for (name, c) in &p.channels {
            if c.arrival.is_none() || c.mag.len() != n {
                continue;
            }
            let k = match out.iter().position(|(x, _, _)| x == name) {
                Some(k) => k,
                None => {
                    out.push((name.clone(), vec![0.0; n], 0.0));
                    out.len() - 1
                }
            };
            for (s, m) in out[k].1.iter_mut().zip(&c.mag) {
                *s += w * 10f64.powf(m / 10.0);
            }
            out[k].2 += w;
        }
    }
    out.into_iter()
        .map(|(n, s, w)| (n, s.iter().map(|x| 10.0 * (x / w).log10()).collect()))
        .collect()
}

/// Livello percepito di un profilo sulla media misurata (rumore rosa con ponderazione A, media in
/// potenza delle uscite misurate); None se nessuna uscita del profilo è stata misurata.
pub fn profile_level(prof: &Profile, means: &[(String, Vec<f64>)]) -> Option<f64> {
    let g = grid();
    let mut v = Vec::new();
    for (k, name) in prof.outputs.iter().enumerate() {
        let (Some((_, m)), Some(c)) = (means.iter().find(|(n, _)| n == name), prof.config.channels.get(k)) else {
            continue;
        };
        if c.mute {
            continue;
        }
        let eq = peq_response(&c.filters, g, prof.config.fs);
        let r: Vec<f64> = m.iter().zip(&eq).map(|(m, e)| m + e + c.gain_db).collect();
        v.push(a_level(&r));
    }
    (!v.is_empty()).then(|| 10.0 * (v.iter().map(|x| 10f64.powf(x / 10.0)).sum::<f64>() / v.len() as f64).log10())
}

/// Punto più alto (dB) di livello + EQ delle uscite non mute.
pub fn profile_top(prof: &Profile) -> f64 {
    let g = grid();
    prof.config
        .channels
        .iter()
        .filter(|c| !c.mute)
        .map(|c| {
            let eq = peq_response(&c.filters, g, prof.config.fs);
            eq.iter().fold(f64::NEG_INFINITY, |m, e| m.max(e + c.gain_db))
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Ritocchi di livello (dB, uno per profilo) perché tutti suonino forti uguali sulla media misurata,
/// al livello più alto a cui tutti hanno i picchi di livello + EQ sotto 0 dB: allora l'engine non
/// toglie a nessuno il suo margine automatico, che li renderebbe di nuovo diversi. None se un profilo
/// non ha uscite misurate.
pub fn match_levels(profiles: &[&Profile], means: &[(String, Vec<f64>)]) -> Option<Vec<f64>> {
    let lv: Vec<(f64, f64)> = profiles
        .iter()
        .map(|p| Some((profile_level(p, means)?, profile_top(p))))
        .collect::<Option<_>>()?;
    let target = lv.iter().map(|(l, t)| l - t.max(0.0)).fold(f64::INFINITY, f64::min);
    Some(lv.iter().map(|(l, _)| target - l).collect())
}

/// Profilo con tutti i livelli spostati di `d` dB.
pub fn shifted(p: &Profile, d: f64) -> Profile {
    let mut q = p.clone();
    for c in q.config.channels.iter_mut() {
        c.gain_db += d;
    }
    q
}

#[cfg(test)]
mod tests {
    use super::*;
    use act_core::filters::{Filter, Kind};

    fn prof(gain: f64, bell: Option<(f64, f64)>) -> Profile {
        let mut cfg = GraphConfig::passthrough(48000.0, 2);
        for c in cfg.channels.iter_mut() {
            c.gain_db = gain;
            if let Some((f, g)) = bell {
                c.filters.push(Filter {
                    on: true,
                    kind: Kind::Peaking,
                    f,
                    q: 1.0,
                    g,
                });
            }
        }
        Profile {
            name: String::new(),
            note: String::new(),
            outputs: vec!["FL".into(), "FR".into()],
            config: cfg,
        }
    }

    #[test]
    fn stesso_volume_senza_margini() {
        let n = grid().len();
        let means = vec![("FL".to_string(), vec![-20.0; n]), ("FR".to_string(), vec![-20.0; n])];
        let a = prof(0.0, Some((1000.0, 6.0))); // picco +6, più forte
        let b = prof(-3.0, None);
        let c = prof(0.0, Some((100.0, -10.0)));
        let d = match_levels(&[&a, &b, &c], &means).unwrap();
        let after: Vec<Profile> = [&a, &b, &c].iter().zip(&d).map(|(p, d)| shifted(p, *d)).collect();
        let l: Vec<f64> = after.iter().map(|p| profile_level(p, &means).unwrap()).collect();
        assert!((l[0] - l[1]).abs() < 1e-9 && (l[1] - l[2]).abs() < 1e-9, "{l:?}");
        assert!(after.iter().all(|p| profile_top(p) <= 1e-9));
        assert!((profile_top(&after[0])).abs() < 1e-9, "il più vincolato arriva a 0 dB");
        // nessuna uscita misurata
        assert!(match_levels(&[&a], &[]).is_none());
    }

    #[test]
    fn preset_di_easyeffects() {
        let t = r#"{"output":{"plugins_order":["equalizer#0"],"equalizer#0":{"input-gain":-1.0,"output-gain":0.0,
            "num-bands":1,"split-channels":false,"left":{"band0":{"frequency":100.0,"gain":-3.0,"q":2.0,"type":"Bell",
            "mode":"RLC (BT)","slope":"x1","mute":false,"solo":false}},"right":{}}}}"#;
        let (p, w) = ee_profile(t, "Prova", &["FL".into(), "FR".into()], 48000.0).unwrap();
        assert!(w.is_empty());
        assert_eq!(p.config.channels.len(), 2);
        assert_eq!(p.config.channels[1].filters.len(), 1);
        assert_eq!(p.config.channels[0].gain_db, -1.0);
        assert_eq!(p.name, "EasyEffects Prova");
    }
}
