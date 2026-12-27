//! Profilo su file: la configurazione del grafo che l'engine applica a un'uscita.
//!
//! Formato JSON di ACT, versione 1:
//!
//! ```text
//! { "act": "profilo", "versione": 1, "nome": "…", "nota": "…", "fs": 48000,
//!   "ritardo_frazionario": true, "blocco_fir": 1024,
//!   "matrice": [[1, 0, …], …],                       // uscite × ingressi
//!   "bassi": null | { "sub": 2, "incroci": [80, null, …], "livello_sub_db": 10, "passabasso_lfe": 120 },
//!   "uscite": [ { "nome": "FL", "livello_db": -1.5, "inverti": false, "muto": false,
//!                 "ritardo_ms": 0.12, "filtri": [ { "tipo": "peaking", "f": 100, "q": 4, "g": -8, "on": true } ],
//!                 "fir": null | "<float32 little endian in base64>" } ] }
//! ```
//! I nomi dei tipi di filtro sono quelli di RoomCurve (`peaking`, `lowshelf`, `highshelf`,
//! `lowpass`, `highpass`, `notch`); il Q è sempre lineare.

use crate::graph::{BassConfig, ChannelConfig, GraphConfig};
use act_core::filters::{Filter, Kind};
use act_core::measure::{b64_to_f32, f32_to_b64};
use act_core::{t, tr};
use serde_json::{Value, json};

/// Un profilo: configurazione del grafo con i nomi delle uscite (posizioni PipeWire).
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    /// Testo libero: da dove viene (data, misure, curva obiettivo).
    pub note: String,
    /// Nome di ogni uscita (FL, FR, …), uno per `config.channels`.
    pub outputs: Vec<String>,
    pub config: GraphConfig,
}

impl Profile {
    pub fn to_json(&self) -> String {
        let c = &self.config;
        let outs: Vec<Value> = c
            .channels
            .iter()
            .enumerate()
            .map(|(k, ch)| {
                json!({
                    "nome": self.outputs.get(k).cloned().unwrap_or_default(),
                    "livello_db": ch.gain_db,
                    "inverti": ch.invert,
                    "muto": ch.mute,
                    "ritardo_ms": ch.delay_ms,
                    "filtri": ch.filters.iter().map(|f| json!({
                        "tipo": f.kind.roomcurve_name(), "f": f.f, "q": f.q, "g": f.g, "on": f.on,
                    })).collect::<Vec<_>>(),
                    "fir": ch.fir.as_deref().map(f32_to_b64),
                })
            })
            .collect();
        let bass = c.bass.as_ref().map(|b| {
            json!({
                "sub": b.sub, "incroci": b.xover, "livello_sub_db": b.sub_gain_db, "passabasso_lfe": b.lfe_lpf,
            })
        });
        serde_json::to_string_pretty(&json!({
            "act": "profilo",
            "versione": 1,
            "nome": self.name,
            "nota": self.note,
            "fs": c.fs,
            "ritardo_frazionario": c.fractional_delay,
            "blocco_fir": c.fir_block,
            "matrice": c.matrix,
            "bassi": bass,
            "uscite": outs,
        }))
        .expect("JSON valido")
    }

    pub fn from_json(text: &str) -> Result<Profile, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        if v["act"] != "profilo" {
            return Err(tr!("non è un profilo di ACT", "not an ACT profile").into());
        }
        if v["versione"].as_u64() != Some(1) {
            return Err(t!("versione {} non conosciuta", "unknown version {}", v["versione"]));
        }
        let num = |x: &Value, k: &str| x[k].as_f64().ok_or(t!("manca {k}", "missing {k}"));
        let mut outputs = Vec::new();
        let mut channels = Vec::new();
        for o in v["uscite"]
            .as_array()
            .ok_or(tr!("mancano le uscite", "outputs missing"))?
        {
            outputs.push(o["nome"].as_str().unwrap_or("").to_string());
            let mut filters = Vec::new();
            for f in o["filtri"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
                let t = f["tipo"].as_str().unwrap_or("");
                filters.push(Filter {
                    on: f["on"].as_bool().unwrap_or(true),
                    kind: Kind::from_roomcurve(t)
                        .ok_or(t!("tipo di filtro sconosciuto: {t}", "unknown filter type: {t}"))?,
                    f: num(f, "f")?,
                    q: num(f, "q")?,
                    g: f["g"].as_f64().unwrap_or(0.0),
                });
            }
            let fir = match o["fir"].as_str() {
                Some(s) => Some(b64_to_f32(s).ok_or(tr!("fir non valido", "invalid fir"))?),
                None => None,
            };
            channels.push(ChannelConfig {
                gain_db: o["livello_db"].as_f64().unwrap_or(0.0),
                invert: o["inverti"].as_bool().unwrap_or(false),
                mute: o["muto"].as_bool().unwrap_or(false),
                delay_ms: o["ritardo_ms"].as_f64().unwrap_or(0.0),
                filters,
                fir,
            });
        }
        let matrix: Vec<Vec<f64>> = v["matrice"]
            .as_array()
            .ok_or(tr!("manca la matrice", "matrix missing"))?
            .iter()
            .map(|r| {
                r.as_array()
                    .map(|r| r.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect())
                    .ok_or(tr!("riga della matrice non valida", "invalid matrix row"))
            })
            .collect::<Result<_, _>>()?;
        if matrix.len() != channels.len() {
            return Err(t!(
                "la matrice ha {} righe, le uscite sono {}",
                "the matrix has {} rows, the outputs are {}",
                matrix.len(),
                channels.len()
            ));
        }
        let bass = match &v["bassi"] {
            Value::Null => None,
            b => Some(BassConfig {
                sub: b["sub"].as_u64().ok_or(tr!("manca il sub", "sub missing"))? as usize,
                xover: b["incroci"]
                    .as_array()
                    .ok_or(tr!("mancano gli incroci", "crossovers missing"))?
                    .iter()
                    .map(|x| x.as_f64())
                    .collect(),
                sub_gain_db: num(b, "livello_sub_db")?,
                lfe_lpf: num(b, "passabasso_lfe")?,
            }),
        };
        if let Some(b) = &bass {
            if b.sub >= channels.len() || b.xover.len() != channels.len() {
                return Err(tr!(
                    "gestione dei bassi non coerente con le uscite",
                    "bass management does not match the outputs"
                )
                .into());
            }
        }
        Ok(Profile {
            name: v["nome"].as_str().unwrap_or("").into(),
            note: v["nota"].as_str().unwrap_or("").into(),
            outputs,
            config: GraphConfig {
                fs: num(&v, "fs")?,
                matrix,
                bass,
                channels,
                fractional_delay: v["ritardo_frazionario"].as_bool().unwrap_or(true),
                fir_block: v["blocco_fir"].as_u64().unwrap_or(1024) as usize,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profilo_su_file_e_ritorno() {
        let mut cfg = GraphConfig::passthrough(48000.0, 3);
        cfg.channels[0].gain_db = -1.5;
        cfg.channels[0].delay_ms = 0.37;
        cfg.channels[0].filters = vec![
            Filter::peak(100.0, 4.0, -8.0),
            Filter {
                on: false,
                ..Filter::peak(3000.0, 1.0, 2.5)
            },
            Filter {
                kind: Kind::HighShelf,
                ..Filter::peak(10000.0, 0.707, -2.0)
            },
        ];
        cfg.channels[1].invert = true;
        cfg.channels[2].fir = Some(vec![1.0, 0.25, -0.125]);
        cfg.bass = Some(BassConfig {
            sub: 2,
            xover: vec![Some(80.0), None, None],
            sub_gain_db: 10.0,
            lfe_lpf: 120.0,
        });
        let p = Profile {
            name: "casse".into(),
            note: "prova".into(),
            outputs: vec!["FL".into(), "FR".into(), "LFE".into()],
            config: cfg,
        };
        let back = Profile::from_json(&p.to_json()).unwrap();
        assert_eq!(back, p);
        assert!(Profile::from_json("{\"act\":\"punto\"}").is_err());
    }
}
