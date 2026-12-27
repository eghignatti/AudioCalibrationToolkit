//! Lettura dei preset di EasyEffects (file JSON in `~/.local/share/easyeffects/output/`): per ora
//! solo l'equalizzatore, per poterlo confrontare con le correzioni di ACT e, più avanti, portare in
//! ACT gli altri effetti.
//!
//! L'equalizzatore di EasyEffects è quello di LSP: bande con tipo, modo (forma del filtro), frequenza,
//! guadagno, Q, pendenza, muto e solo; guadagno d'ingresso e d'uscita; canali uniti o separati. Le
//! campane si leggono come campane del cookbook (trasformata bilineare, come il modo «RLC (BT)»): la
//! forma esatta di LSP non è verificata con una misura.

use crate::filters::{Filter, Kind};
use crate::{t, tr};
use serde_json::Value;

/// Equalizzatore letto da un preset.
#[derive(Clone, Debug, PartialEq)]
pub struct EeEq {
    /// Filtri del canale sinistro e destro (uguali se i canali non sono separati).
    pub left: Vec<Filter>,
    pub right: Vec<Filter>,
    /// Guadagno d'ingresso + d'uscita (dB).
    pub gain_db: f64,
    /// Cose del preset che ACT non riproduce (in italiano).
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EePreset {
    /// Effetti nell'ordine del preset (es. `equalizer#1`, `compressor#0`).
    pub plugins: Vec<String>,
    /// Il primo equalizzatore, se c'è.
    pub eq: Option<EeEq>,
    pub warnings: Vec<String>,
}

fn band(b: &Value, k: usize, warn: &mut Vec<String>) -> Option<Filter> {
    let f = b["frequency"].as_f64()?;
    let g = b["gain"].as_f64().unwrap_or(0.0);
    let q = b["q"].as_f64().unwrap_or(std::f64::consts::FRAC_1_SQRT_2);
    let ty = b["type"].as_str().unwrap_or("Off");
    let mode = b["mode"].as_str().unwrap_or("");
    let slope = b["slope"].as_str().unwrap_or("x1");
    let kind = match ty {
        "Off" => return None,
        "Bell" => Kind::PeakingRbj,
        "Lo-shelf" => Kind::LowShelf,
        "Hi-shelf" => Kind::HighShelf,
        "Lo-pass" => Kind::LowPass,
        "Hi-pass" => Kind::HighPass,
        "Notch" => Kind::Notch,
        x => {
            warn.push(t!(
                "banda {k}: tipo «{x}» non riprodotto, saltata",
                "band {k}: type «{x}» not reproduced, skipped"
            ));
            return None;
        }
    };
    if !mode.is_empty() && !mode.contains("(BT)") {
        warn.push(t!(
            "banda {k}: modo «{mode}», letto come trasformata bilineare",
            "band {k}: mode «{mode}», read as bilinear transform"
        ));
    }
    if slope != "x1" {
        warn.push(t!(
            "banda {k}: pendenza {slope}, letta come x1",
            "band {k}: slope {slope}, read as x1"
        ));
    }
    if matches!(kind, Kind::LowShelf | Kind::HighShelf) {
        warn.push(t!(
            "banda {k}: scaffale letto con pendenza S = 1 (il Q {q:.2} non conta)",
            "band {k}: shelf read with slope S = 1 (Q {q:.2} is ignored)"
        ));
    }
    Some(Filter {
        on: true,
        kind,
        f,
        q,
        g,
    })
}

fn bands(side: &Value, n: usize, warn: &mut Vec<String>) -> Vec<Filter> {
    let all: Vec<(usize, &Value)> = (0..n)
        .filter_map(|k| side.get(format!("band{k}")).map(|b| (k, b)))
        .collect();
    let solo = all.iter().any(|(_, b)| b["solo"].as_bool() == Some(true));
    all.into_iter()
        .filter(|(_, b)| b["mute"].as_bool() != Some(true) && (!solo || b["solo"].as_bool() == Some(true)))
        .filter_map(|(k, b)| band(b, k, warn))
        // una campana o uno scaffale a 0 dB non fa nulla
        .filter(|f| !(matches!(f.kind, Kind::PeakingRbj | Kind::LowShelf | Kind::HighShelf) && f.g == 0.0))
        .collect()
}

/// Legge un preset di EasyEffects (uscita o ingresso).
pub fn parse_preset(text: &str) -> Result<EePreset, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| t!("JSON non valido: {e}", "invalid JSON: {e}"))?;
    let root = v.get("output").or_else(|| v.get("input")).ok_or(tr!(
        "non è un preset di EasyEffects (manca «output»)",
        "not an EasyEffects preset («output» is missing)"
    ))?;
    let plugins: Vec<String> = root["plugins_order"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let mut warnings = Vec::new();
    let mut eq = None;
    for p in &plugins {
        if !p.starts_with("equalizer") || eq.is_some() {
            // un effetto spento nel preset non conta
            if root[p.as_str()]["bypass"].as_bool() != Some(true) {
                warnings.push(t!("effetto «{p}» non riprodotto", "effect «{p}» not reproduced"));
            }
            continue;
        }
        let e = &root[p.as_str()];
        if e["bypass"].as_bool() == Some(true) {
            warnings.push(t!("«{p}» è escluso nel preset", "«{p}» is bypassed in the preset"));
            continue;
        }
        let mut w = Vec::new();
        let n = e["num-bands"].as_u64().unwrap_or(32) as usize;
        let left = bands(&e["left"], n, &mut w);
        let right = if e["split-channels"].as_bool() == Some(true) {
            bands(&e["right"], n, &mut w)
        } else {
            left.clone()
        };
        if e["balance"].as_f64().is_some_and(|b| b != 0.0) {
            w.push(tr!("bilanciamento non riprodotto", "balance not reproduced").into());
        }
        if e["pitch-left"].as_f64().is_some_and(|b| b != 0.0) || e["pitch-right"].as_f64().is_some_and(|b| b != 0.0) {
            w.push(
                tr!(
                    "spostamento delle frequenze (pitch) non riprodotto",
                    "frequency shift (pitch) not reproduced"
                )
                .into(),
            );
        }
        let gain_db = e["input-gain"].as_f64().unwrap_or(0.0) + e["output-gain"].as_f64().unwrap_or(0.0);
        w.dedup();
        eq = Some(EeEq {
            left,
            right,
            gain_db,
            warnings: w,
        });
    }
    Ok(EePreset { plugins, eq, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legge_un_equalizzatore() {
        let t = r#"{ "output": { "plugins_order": ["equalizer#1", "compressor#0"],
          "compressor#0": {},
          "equalizer#1": { "bypass": false, "input-gain": -3.0, "output-gain": -2.0, "mode": "IIR",
            "num-bands": 4, "split-channels": false, "balance": 0.0,
            "left": {
              "band0": {"frequency": 52.0, "gain": 1.5, "mode": "RLC (BT)", "mute": false, "q": 7.0, "slope": "x1", "solo": false, "type": "Bell"},
              "band1": {"frequency": 100.0, "gain": 0.0, "mode": "RLC (BT)", "mute": false, "q": 1.0, "slope": "x1", "solo": false, "type": "Bell"},
              "band2": {"frequency": 200.0, "gain": -3.0, "mode": "RLC (BT)", "mute": true, "q": 1.0, "slope": "x1", "solo": false, "type": "Bell"},
              "band3": {"frequency": 30.0, "gain": 0.0, "mode": "RLC (BT)", "mute": false, "q": 0.7, "slope": "x1", "solo": false, "type": "Hi-pass"}
            },
            "right": {} } } }"#;
        let p = parse_preset(t).unwrap();
        assert_eq!(p.plugins.len(), 2);
        assert_eq!(p.warnings, vec!["effetto «compressor#0» non riprodotto".to_string()]);
        let e = p.eq.unwrap();
        assert_eq!(e.gain_db, -5.0);
        assert_eq!(e.left, e.right);
        assert_eq!(e.left.len(), 2);
        assert_eq!(
            (e.left[0].kind, e.left[0].f, e.left[0].q, e.left[0].g),
            (Kind::PeakingRbj, 52.0, 7.0, 1.5)
        );
        assert_eq!(e.left[1].kind, Kind::HighPass);
        assert!(e.warnings.is_empty(), "{:?}", e.warnings);
    }
}
