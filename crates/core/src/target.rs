//! Curve obiettivo (`TARGETS`, `targetPts`, `target` di calmath.js; `autoTarget` di calui.js).
//!
//! Una curva è una lista di punti (frequenza, dB) interpolati in ottave, costante oltre gli
//! estremi. I punti si possono modificare: in RoomCurve si trascinano sul grafico, e una curva
//! personalizzata ha la precedenza sulla predefinita.

use crate::cal::interp_log;
use crate::grid::grid;
use crate::js_round;
use crate::lingua::Testo;
use crate::smooth::{band_mean, smooth};

/// Curva predefinita.
#[derive(Clone, Copy, Debug)]
pub struct Preset {
    /// Identificativo (lo stesso di RoomCurve, per leggerne le impostazioni).
    pub id: &'static str,
    /// Nome mostrato.
    pub name: Testo,
    /// Punti (Hz, dB), in ordine di frequenza.
    pub pts: &'static [(f64, f64)],
}

/// Curve predefinite di RoomCurve, nello stesso ordine.
pub const PRESETS: &[Preset] = &[
    // "automatica": i punti si calcolano dalle misure (vedi [`auto_target`]); qui solo il punto di partenza
    Preset {
        id: "auto",
        name: Testo(
            "Automatica (segue gli alti delle tue casse)",
            "Automatic (follows the highs of your speakers)",
        ),
        pts: &[
            (20.0, 3.0),
            (60.0, 3.0),
            (120.0, 1.8),
            (250.0, 0.5),
            (500.0, 0.0),
            (5000.0, 0.0),
            (10000.0, -1.0),
            (20000.0, -2.0),
        ],
    },
    Preset {
        id: "music",
        name: Testo(
            "Musica (bassi +3 dB, alti quasi piatti)",
            "Music (bass +3 dB, highs almost flat)",
        ),
        pts: &[
            (20.0, 3.0),
            (60.0, 3.0),
            (120.0, 1.8),
            (250.0, 0.5),
            (500.0, 0.0),
            (5000.0, 0.0),
            (10000.0, -1.0),
            (20000.0, -2.0),
        ],
    },
    // curve "da casa" delle ricerche sull'ascolto in ambiente: bassi più pieni e alti in leggera discesa
    Preset {
        id: "harman",
        name: Testo(
            "Da ascolto in casa (bassi +6 dB, alti in discesa)",
            "Home listening (bass +6 dB, falling highs)",
        ),
        pts: &[
            (20.0, 6.0),
            (40.0, 5.8),
            (70.0, 4.8),
            (120.0, 2.8),
            (200.0, 1.2),
            (400.0, 0.4),
            (1000.0, 0.0),
            (3000.0, -1.0),
            (10000.0, -3.0),
            (20000.0, -5.0),
        ],
    },
    Preset {
        id: "tilt",
        name: Testo(
            "In discesa costante (-1 dB per ottava)",
            "Constant slope (-1 dB per octave)",
        ),
        pts: &[
            (20.0, 5.0),
            (100.0, 2.7),
            (1000.0, 0.0),
            (10000.0, -3.3),
            (20000.0, -4.3),
        ],
    },
    Preset {
        id: "flat",
        name: Testo("Piatta", "Flat"),
        pts: &[(20.0, 0.0), (200.0, 0.0), (2000.0, 0.0), (20000.0, 0.0)],
    },
    // curve da cinema: in casa di solito suonano spente sugli alti.
    // Curva X SMPTE ST 202 / ISO 2969: piatta fino a 2 kHz, poi -3 dB/ottava (-7 dB a 10 kHz, -9 dB a 16 kHz)
    Preset {
        id: "x",
        name: Testo(
            "Curva X SMPTE ST 202 (riferimento delle sale cinema)",
            "X curve SMPTE ST 202 (cinema reference)",
        ),
        pts: &[
            (20.0, 0.0),
            (200.0, 0.0),
            (2000.0, 0.0),
            (10000.0, -7.0),
            (16000.0, -9.0),
            (20000.0, -10.0),
        ],
    },
    Preset {
        id: "xs",
        name: Testo(
            "Curva X per sale piccole (ST 202, -1,5 dB/ott.)",
            "X curve for small rooms (ST 202, -1.5 dB/oct)",
        ),
        pts: &[
            (20.0, 0.0),
            (200.0, 0.0),
            (2000.0, 0.0),
            (10000.0, -3.5),
            (20000.0, -5.0),
        ],
    },
    Preset {
        id: "xh",
        name: Testo("Curva X con bassi da casa (+5 dB)", "X curve with home bass (+5 dB)"),
        pts: &[
            (20.0, 5.0),
            (60.0, 4.0),
            (150.0, 1.0),
            (300.0, 0.0),
            (2000.0, 0.0),
            (10000.0, -7.0),
            (16000.0, -9.0),
            (20000.0, -10.0),
        ],
    },
    // come la X per sale piccole sopra i 300 Hz, con un rialzo dei bassi raccolto sotto i 100 Hz
    // (niente "rimbombo" tra 150 e 300 Hz)
    Preset {
        id: "home",
        name: Testo(
            "Home theater (bassi pieni, alti come la sala piccola)",
            "Home theater (full bass, highs like the small room)",
        ),
        pts: &[
            (20.0, 4.0),
            (50.0, 4.0),
            (80.0, 3.0),
            (120.0, 1.5),
            (200.0, 0.3),
            (300.0, 0.0),
            (2000.0, 0.0),
            (10000.0, -3.0),
            (20000.0, -4.5),
        ],
    },
];

/// Curva di partenza di ACT: piatta (ascolto da mix/mastering).
/// RoomCurve partiva da "music".
pub const DEFAULT_ID: &str = "flat";

/// Curva predefinita con questo identificativo; se non esiste, quella di partenza
/// ([`DEFAULT_ID`]; RoomCurve in quel caso usava "music").
pub fn preset(id: &str) -> &'static Preset {
    PRESETS.iter().find(|p| p.id == id).unwrap_or_else(|| default_preset())
}

/// Curva di partenza ([`DEFAULT_ID`]).
pub fn default_preset() -> &'static Preset {
    PRESETS
        .iter()
        .find(|p| p.id == DEFAULT_ID)
        .expect("DEFAULT_ID è fra le curve predefinite")
}

/// Curva obiettivo: punti (Hz, dB) qualsiasi, tenuti in ordine di frequenza.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    pts: Vec<(f64, f64)>,
}

impl Target {
    /// Da punti in qualsiasi ordine (si ordinano; a parità di frequenza resta l'ordine dato).
    pub fn new(mut pts: Vec<(f64, f64)>) -> Target {
        pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        Target { pts }
    }

    /// Da una curva predefinita (identificativo sconosciuto: quella di partenza, piatta).
    pub fn preset(id: &str) -> Target {
        Target::new(preset(id).pts.to_vec())
    }

    /// Come `target(id, custom, f)` di RoomCurve: i punti personalizzati, se ci sono,
    /// hanno la precedenza sulla curva predefinita.
    pub fn resolve(id: &str, custom: Option<&[(f64, f64)]>) -> Target {
        match custom {
            Some(c) if !c.is_empty() => Target::new(c.to_vec()),
            _ => Target::preset(id),
        }
    }

    /// Punti in ordine di frequenza.
    pub fn pts(&self) -> &[(f64, f64)] {
        &self.pts
    }

    /// Valore in dB alla frequenza `f` (0 se la curva non ha punti).
    pub fn at(&self, f: f64) -> f64 {
        interp_log(&self.pts, f)
    }

    /// Valori sulla griglia.
    pub fn on_grid(&self) -> Vec<f64> {
        grid().iter().map(|&f| self.at(f)).collect()
    }
}

/// Curva automatica (`autoTarget` di calui.js): bassi come "music", alti che seguono la
/// discesa naturale delle casse misurate (media in potenza di tutte le curve `rows`, smussata a
/// 1/3 di ottava, riferita a 500–2000 Hz), così la correzione non combatte il carattere delle
/// casse. Negli alti la curva non sale mai, non va sopra 0 dB e resta fra "music" − 4 dB e
/// "music" + 1 dB. Valori arrotondati al decimo di dB. Senza misure: il punto di partenza di "auto".
pub fn auto_target(rows: &[&[f64]]) -> Target {
    if rows.is_empty() {
        return Target::preset("auto");
    }
    let mus = Target::preset("music");
    let n = rows.len() as f64;
    let avg: Vec<f64> = (0..grid().len())
        .map(|i| 10.0 * (rows.iter().map(|m| 10f64.powf(m[i] / 10.0)).sum::<f64>() / n).log10())
        .collect();
    let sm = smooth(&avg, 3.0);
    let r = band_mean(&sm, 500.0, 2000.0);
    let mut pts = vec![
        (20.0, 3.0),
        (60.0, 3.0),
        (120.0, 1.8),
        (250.0, 0.5),
        (500.0, 0.0),
        (1000.0, 0.0),
    ];
    let mut prev = 0.0;
    for f in [2000.0, 4000.0, 8000.0, 12000.0, 16000.0, 20000.0] {
        let v = band_mean(&sm, f / 1.25, (f * 1.25f64).min(20000.0)) - r;
        let m = mus.at(f);
        let v = (m - 4.0).max(v.min(m + 1.0).min(0.0).min(prev));
        prev = v;
        pts.push((f, js_round(v * 10.0) / 10.0));
    }
    Target::new(pts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predefinite() {
        assert_eq!(PRESETS.len(), 9);
        for p in PRESETS {
            assert!(
                p.pts.windows(2).all(|w| w[0].0 < w[1].0),
                "{}: punti non in ordine",
                p.id
            );
        }
        assert_eq!(preset("nessuna").id, "flat");
        assert_eq!(default_preset().id, DEFAULT_ID);
        let x = Target::preset("x");
        assert_eq!(x.at(1000.0), 0.0);
        assert_eq!(x.at(10000.0), -7.0);
        // -3 dB/ottava fra 2 e 10 kHz (in RoomCurve: 7 dB su log2(5) = 2,32 ottave)
        assert!((x.at(4000.0) - (-7.0 / 5f64.log2())).abs() < 1e-12);
        assert_eq!(
            Target::preset("flat")
                .on_grid()
                .iter()
                .copied()
                .fold(0f64, |a, v| a.max(v.abs())),
            0.0
        );
    }

    #[test]
    fn personalizzata_ha_la_precedenza() {
        let c = [(1000.0, 2.0), (100.0, -1.0)];
        let t = Target::resolve("x", Some(&c));
        assert_eq!(t.pts(), &[(100.0, -1.0), (1000.0, 2.0)]);
        assert_eq!(Target::resolve("x", Some(&[])), Target::preset("x"));
        assert_eq!(Target::resolve("x", None), Target::preset("x"));
    }

    #[test]
    fn automatica() {
        let g = grid();
        // casse piatte: negli alti la curva resta a 0 finché "music" + 1 dB lo permette,
        // poi segue "music" + 1 (a 20 kHz: -2 + 1)
        let flat = vec![0.0; g.len()];
        let t = auto_target(&[&flat]);
        assert_eq!(t.at(4000.0), 0.0);
        assert_eq!(t.at(20000.0), -1.0);
        // casse che scendono molto in alto: la curva segue, ma non oltre "music" - 4 dB
        let steep: Vec<f64> = g
            .iter()
            .map(|&f| if f > 2000.0 { -6.0 * (f / 2000.0).log2() } else { 0.0 })
            .collect();
        let t = auto_target(&[&steep]);
        assert_eq!(t.at(20000.0), -6.0); // music -2, meno 4
        // mai a salire negli alti
        let p: Vec<f64> = [2000.0, 4000.0, 8000.0, 12000.0, 16000.0, 20000.0]
            .iter()
            .map(|&f| t.at(f))
            .collect();
        assert!(p.windows(2).all(|w| w[1] <= w[0]));
        assert_eq!(auto_target(&[]), Target::preset("auto"));
    }
}
