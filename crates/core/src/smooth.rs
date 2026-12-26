//! Smussamento a frazioni di ottava, medie fra punti di misura e costanti della gamma alta
//! (`smooth`, `smoothFrac`, `smoothHF`, `average`, `averageW`, `mainBoostAt`, `bandMean`,
//! `spread` e `HF` di calmath.js).
//!
//! Tutte le curve sono in dB sulla griglia di [`crate::grid`]; medie e smussamenti sono
//! fatti in potenza (10^(dB/10)), salvo [`band_mean`] che fa la media dei dB.

use crate::grid::grid;
use crate::js_round;

/// Costanti della gamma alta (`HF` di calmath.js). Sopra gli 8 kHz la lunghezza d'onda è
/// sotto i 4 cm: spostando il microfono di pochi centimetri picchi e buchi cambiano del
/// tutto, quindi in alto si smussa di più, il punto principale pesa di più e si corregge poco.
pub mod hf {
    /// Lo smussamento comincia ad allargarsi da qui (Hz)...
    pub const S0: f64 = 4000.0;
    /// ...è 1/3 di ottava qui...
    pub const S1: f64 = 8000.0;
    /// ...e 1/2 ottava da qui in su.
    pub const S2: f64 = 12000.0;
    /// Il peso in più del punto principale comincia da qui...
    pub const W0: f64 = 5000.0;
    /// ...ed è pieno da qui.
    pub const W1: f64 = 10000.0;
    /// Peso massimo del punto principale.
    pub const MAIN_BOOST: f64 = 4.0;
    /// Sopra questa frequenza l'aumento massimo è `BOOST_MAX` dB.
    pub const BOOST_F: f64 = 6000.0;
    pub const BOOST_MAX: f64 = 3.0;
    /// Sopra questa frequenza il taglio massimo è `CUT_MAX` dB.
    pub const CUT_F: f64 = 8000.0;
    pub const CUT_MAX: f64 = 6.0;
    /// Sopra questa frequenza il Q dei filtri è al massimo `Q_MAX`.
    pub const Q_F: f64 = 5000.0;
    pub const Q_MAX: f64 = 2.0;
}

/// Rampa logaritmica: 0 sotto `a`, 1 sopra `b`, lineare in ottave fra i due.
pub fn ramp(f: f64, a: f64, b: f64) -> f64 {
    if f <= a {
        0.0
    } else if f >= b {
        1.0
    } else {
        (f / a).log2() / (b / a).log2()
    }
}

/// Media in potenza dei punti `i-w..=i+w` (tagliata ai bordi).
#[inline]
pub(crate) fn power_mean(mag: &[f64], i: usize, w: usize) -> f64 {
    let (lo, hi) = (i.saturating_sub(w), (i + w).min(mag.len() - 1));
    let s: f64 = mag[lo..=hi].iter().map(|&v| 10f64.powf(v / 10.0)).sum();
    10.0 * (s / (hi - lo + 1) as f64).log10()
}

/// Mezza larghezza in punti della griglia di uno smussamento a 1/`frac` di ottava.
#[inline]
pub(crate) fn half_width(frac: f64) -> usize {
    js_round(48.0 / frac / 2.0).max(1.0) as usize
}

/// Smussamento a 1/`frac` di ottava (media in potenza su una finestra rettangolare).
pub fn smooth(mag: &[f64], frac: f64) -> Vec<f64> {
    let w = half_width(frac);
    (0..mag.len()).map(|i| power_mean(mag, i, w)).collect()
}

/// Frazione d'ottava dello smussamento alla frequenza `f`: `base` fino a 4 kHz, 1/3 a
/// 8 kHz, 1/2 da 12 kHz in su; mai più stretta di `base`.
pub fn smooth_frac(f: f64, base: f64) -> f64 {
    if f <= hf::S0 {
        return base;
    }
    let fr = if f < hf::S1 {
        base + (3.0 - base) * ramp(f, hf::S0, hf::S1)
    } else {
        3.0 + (2.0 - 3.0) * ramp(f, hf::S1, hf::S2)
    };
    base.min(fr)
}

/// Smussamento che si allarga in alto (vedi [`smooth_frac`]). `mag` deve stare sulla griglia.
pub fn smooth_hf(mag: &[f64], base: f64) -> Vec<f64> {
    let g = grid();
    (0..mag.len())
        .map(|i| power_mean(mag, i, half_width(smooth_frac(g[i], base))))
        .collect()
}

/// Quanto pesa in più il punto principale: 1× fino a 5 kHz, sale fino a 4× a 10 kHz.
pub fn main_boost_at(f: f64) -> f64 {
    1.0 + (hf::MAIN_BOOST - 1.0) * ramp(f, hf::W0, hf::W1)
}

/// Media in potenza di più punti; il primo pesa `first_weight`, gli altri 1.
/// Lista vuota: curva vuota.
pub fn average(list: &[&[f64]], first_weight: f64) -> Vec<f64> {
    if list.is_empty() {
        return Vec::new();
    }
    (0..grid().len())
        .map(|i| {
            let (mut s, mut w) = (0.0, 0.0);
            for (k, m) in list.iter().enumerate() {
                let q = if k == 0 { first_weight } else { 1.0 };
                s += q * 10f64.powf(m[i] / 10.0);
                w += q;
            }
            10.0 * (s / w).log10()
        })
        .collect()
}

/// Media in potenza con pesi (`weights[k]`, 1 se manca); il punto di indice `main` nella
/// lista pesa in più nella gamma alta (vedi [`main_boost_at`]). Lista vuota: curva vuota.
pub fn average_w(list: &[&[f64]], weights: &[f64], main: usize) -> Vec<f64> {
    if list.is_empty() {
        return Vec::new();
    }
    grid()
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            let mb = main_boost_at(f);
            let (mut s, mut t) = (0.0, 0.0);
            for (k, m) in list.iter().enumerate() {
                let q = weights.get(k).copied().unwrap_or(1.0) * if k == main { mb } else { 1.0 };
                s += q * 10f64.powf(m[i] / 10.0);
                t += q;
            }
            10.0 * (s / t).log10()
        })
        .collect()
}

/// Media dei dB (non in potenza) fra `f1` e `f2` compresi; 0 se non ci sono punti.
pub fn band_mean(mag: &[f64], f1: f64, f2: f64) -> f64 {
    let (mut s, mut n) = (0.0, 0usize);
    for (i, &f) in grid().iter().enumerate() {
        if f >= f1 && f <= f2 {
            s += mag[i];
            n += 1;
        }
    }
    if n > 0 { s / n as f64 } else { 0.0 }
}

/// Dispersione fra le posizioni: minimo e massimo punto per punto delle curve smussate
/// a 1/`frac` di ottava (RoomCurve usa 1/6).
pub fn spread(list: &[&[f64]], frac: f64) -> (Vec<f64>, Vec<f64>) {
    let sm: Vec<Vec<f64>> = list.iter().map(|m| smooth(m, frac)).collect();
    let n = grid().len();
    let lo = (0..n)
        .map(|i| sm.iter().map(|m| m[i]).fold(f64::INFINITY, f64::min))
        .collect();
    let hi = (0..n)
        .map(|i| sm.iter().map(|m| m[i]).fold(f64::NEG_INFINITY, f64::max))
        .collect();
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(v: f64) -> Vec<f64> {
        vec![v; grid().len()]
    }

    #[test]
    fn smussare_una_retta_non_la_cambia() {
        let m = flat(-3.0);
        for frac in [1.0, 3.0, 6.0, 48.0] {
            assert!(smooth(&m, frac).iter().all(|v| (v + 3.0).abs() < 1e-12));
        }
        assert!(smooth_hf(&m, 6.0).iter().all(|v| (v + 3.0).abs() < 1e-12));
    }

    #[test]
    fn smussamento_in_potenza() {
        // un picco isolato di +10 dB su 0 dB, smussato a 1/3 di ottava (8+1+8 = 17 punti):
        // 10·log10((16 + 10)/17) = 1,845 dB
        let mut m = flat(0.0);
        m[200] = 10.0;
        let s = smooth(&m, 3.0);
        assert!((s[200] - 10.0 * (26.0f64 / 17.0).log10()).abs() < 1e-12);
        assert!((s[192] - s[200]).abs() < 1e-12 && s[191] == 0.0);
    }

    #[test]
    fn frazione_in_alto() {
        assert_eq!(smooth_frac(1000.0, 6.0), 6.0);
        assert!((smooth_frac(8000.0, 6.0) - 3.0).abs() < 1e-12);
        assert!((smooth_frac(16000.0, 6.0) - 2.0).abs() < 1e-12);
        assert_eq!(smooth_frac(16000.0, 1.0), 1.0); // mai più stretta della base
        assert!((smooth_frac(5656.854, 6.0) - 4.5).abs() < 1e-4); // metà rampa in ottave
    }

    #[test]
    fn medie() {
        let (a, b) = (flat(0.0), flat(10.0));
        // pesi 2 e 1: 10·log10((2 + 10)/3)
        let m = average(&[&a, &b], 2.0);
        assert!((m[0] - 10.0 * 4f64.log10()).abs() < 1e-12);
        // con averageW il principale (b) pesa 4 volte da 10 kHz in su
        let m = average_w(&[&a, &b], &[1.0, 1.0], 1);
        let g = grid();
        let i_lo = g.iter().position(|&f| f > 1000.0).unwrap();
        let i_hi = g.iter().position(|&f| f > 12000.0).unwrap();
        assert!((m[i_lo] - 10.0 * 5.5f64.log10()).abs() < 1e-12);
        assert!((m[i_hi] - 10.0 * (41.0f64 / 5.0).log10()).abs() < 1e-12);
        assert!(average(&[], 2.0).is_empty());
    }

    #[test]
    fn media_di_banda_e_dispersione() {
        let m: Vec<f64> = grid().iter().map(|f| f.log2()).collect();
        // fra 500 e 2000 Hz i punti sono simmetrici in ottave attorno a 1 kHz
        assert!((band_mean(&m, 500.0, 2000.0) - 1000f64.log2()).abs() < 0.03);
        assert_eq!(band_mean(&m, 30000.0, 40000.0), 0.0);
        let (a, b) = (flat(1.0), flat(-2.0));
        let (lo, hi) = spread(&[&a, &b], 6.0);
        assert!(lo.iter().all(|v| (v + 2.0).abs() < 1e-12) && hi.iter().all(|v| (v - 1.0).abs() < 1e-12));
    }
}
