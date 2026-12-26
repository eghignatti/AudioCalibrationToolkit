//! Gemello di **Drizza** (<https://github.com/reaperiani/drizza>, `Source/Common/DrizzaCommon.cpp`):
//! lo stesso calcolo della correzione, fatto sulle misure di ACT.
//!
//! Porting dal codice C++ di Drizza, Copyright (c) 2026 reaperiani, licenza MIT (testo in
//! `LICENSES/drizza-MIT.txt`); usato in ACT con l'accordo dell'autore.
//!
//! Come lavora Drizza: rumore marrone nelle casse, microfono mosso piano nella zona d'ascolto,
//! 16 bande fisse in scala logaritmica da 25 Hz a 18 kHz. Per ogni banda il livello è la media in
//! potenza di 15 frequenze ("sonde") spaziate in scala logaritmica fra i bordi della banda, diviso
//! per quello del segnale mandato (riferimento). Correzione = media delle bande − banda, entro
//! ±24 dB, con una campana RBJ per banda (Q fisso dalla spaziatura, 2,26). Guadagno automatico =
//! −(aumento massimo dell'EQ) − 1 dB. La "quantità" (Amount, 0–150 %, 100 % predefinito) scala
//! correzione e guadagno con una curva non lineare: al 100 % mostrato si applica circa il 30 %.
//!
//! Qui al posto del rumore ci sono le risposte misurate con lo sweep: in una sonda il rapporto
//! misura/riferimento di Drizza vale in media |H(f)|² della posizione (mediata sul percorso del
//! microfono); la somma sulle sonde pesa ogni sonda con lo spettro del rumore marrone. Quindi:
//! potenza media dei punti alla frequenza della sonda, media delle sonde pesata con lo spettro
//! del rumore. Differenze rimaste: la risposta di ACT è finestrata (300 ms, più lunga nei bassi)
//! mentre il rumore misura lo stato stazionario; i punti sono fissi invece di un percorso
//! continuo; Drizza stima ogni sonda da un solo segmento di rumore (variazione casuale fra una
//! misura e l'altra), qui c'è il valore atteso.

use crate::filters::{Biquad, Filter, Kind, Q_BUTTERWORTH};

/// Bande per canale.
pub const BANDS: usize = 16;
/// Zona della correzione (Hz).
pub const LOW_HZ: f64 = 25.0;
pub const HIGH_HZ: f64 = 18000.0;
/// Correzione massima per banda (dB, ±).
pub const MAX_CORRECTION_DB: f64 = 24.0;
/// Margine del guadagno automatico (dB).
pub const AUTO_GAIN_SAFETY_DB: f64 = 1.0;
/// Frequenze provate in ogni banda.
pub const PROBES: usize = 15;
/// Quantità predefinita (% mostrato).
pub const DEFAULT_AMOUNT: f64 = 100.0;
/// Quantità massima (% mostrato).
pub const MAX_AMOUNT: f64 = 150.0;

/// Limite alto effettivo dell'analisi (`effectiveHighHz`).
pub fn effective_high(fs: f64) -> f64 {
    (fs * 0.45).clamp(LOW_HZ * 2.0, HIGH_HZ)
}

/// Centri delle bande (`fixedBandFrequencies`).
pub fn band_freqs() -> [f64; BANDS] {
    let ratio = (HIGH_HZ / LOW_HZ).powf(1.0 / (BANDS - 1) as f64);
    std::array::from_fn(|i| LOW_HZ * ratio.powi(i as i32))
}

/// Q delle campane, uguale per tutte (`adaptiveQs`): √r/(r−1), r = rapporto fra bande vicine.
pub fn band_q() -> f64 {
    let ratio = (HIGH_HZ / LOW_HZ).powf(1.0 / (BANDS - 1) as f64);
    (ratio.sqrt() / (ratio - 1.0)).clamp(0.25, 6.0)
}

/// Quantità mostrata (%) → fattore sulla correzione (`amountDisplayToCorrectionScale`):
/// 150·(p/150)^3,9438 / 100. 100 % → 0,303; 150 % → 1,5.
pub fn amount_scale(display_percent: f64) -> f64 {
    let n = (display_percent / MAX_AMOUNT).clamp(0.0, 1.0);
    MAX_AMOUNT * n.powf(3.9438) / 100.0
}

/// Spettro atteso del rumore marrone di Drizza (dB, `expectedBrownNoiseDb`): −6 dB/ottava
/// riferito alla media geometrica della zona, con il passa-alto a 25 Hz e il passa-basso al limite
/// alto (2° ordine, Q di Butterworth, come `makeHighPass`/`makeLowPass` di JUCE).
pub fn brown_db(f: f64, fs: f64) -> f64 {
    let up = effective_high(fs);
    let reference = (LOW_HZ * up).sqrt();
    let hp = Biquad::design(Kind::HighPass, LOW_HZ, Q_BUTTERWORTH, 0.0, fs)
        .h(f, fs)
        .norm();
    let lp = Biquad::design(Kind::LowPass, up, Q_BUTTERWORTH, 0.0, fs)
        .h(f, fs)
        .norm();
    -20.0 * (f / reference).log10() + 20.0 * (hp * lp + 1e-9).log10()
}

/// Bordi (Hz) delle bande valide: fra le medie geometriche dei centri vicini, la prima da 25 Hz,
/// l'ultima fino al limite alto. `None` per le bande sopra il limite (`fillBandsFromSamples`).
pub fn band_edges(fs: f64) -> [Option<(f64, f64)>; BANDS] {
    let c = band_freqs();
    let top = effective_high(fs);
    std::array::from_fn(|i| {
        if c[i] >= top {
            return None;
        }
        let lo = if i == 0 { LOW_HZ } else { (c[i - 1] * c[i]).sqrt() };
        let hi = if i == BANDS - 1 { top } else { (c[i] * c[i + 1]).sqrt() };
        let (lo, hi) = (lo.clamp(LOW_HZ, top), hi.clamp(LOW_HZ, top));
        (hi > lo).then_some((lo, hi))
    })
}

/// Frequenze delle sonde di una banda.
pub fn probes(lo: f64, hi: f64) -> [f64; PROBES] {
    std::array::from_fn(|i| lo * (hi / lo).powf(i as f64 / (PROBES - 1) as f64))
}

/// Livello di ogni banda (dB) dalla potenza |H(f)|² (lineare) nelle sonde, ciascuna pesata con
/// lo spettro del rumore marrone: Σ S·P / Σ S, come il rapporto fra le bande di misura e
/// riferimento di Drizza (in media).
pub fn band_levels(power: impl Fn(f64) -> f64, fs: f64) -> [Option<f64>; BANDS] {
    band_edges(fs).map(|e| {
        let (lo, hi) = e?;
        let (mut num, mut den) = (0.0, 0.0);
        for f in probes(lo, hi) {
            let s = 10f64.powf(brown_db(f, fs) / 10.0);
            num += s * power(f);
            den += s;
        }
        Some(10.0 * (num / den).log10())
    })
}

/// Correzione di ogni banda (dB, prima della quantità): media delle bande valide − banda, entro
/// ±24 dB; 0 per le bande non valide.
pub fn corrections(levels: &[Option<f64>; BANDS]) -> [f64; BANDS] {
    let valid: Vec<f64> = levels.iter().flatten().copied().collect();
    if valid.is_empty() {
        return [0.0; BANDS];
    }
    let mean = valid.iter().sum::<f64>() / valid.len() as f64;
    levels.map(|l| l.map_or(0.0, |l| (mean - l).clamp(-MAX_CORRECTION_DB, MAX_CORRECTION_DB)))
}

/// Campane (RBJ) con i guadagni già scalati.
pub fn filters(gains: &[f64; BANDS], scale: f64, fs: f64) -> Vec<Filter> {
    let q = band_q();
    let top = effective_high(fs);
    band_freqs()
        .iter()
        .zip(gains)
        .map(|(&f, &g)| Filter {
            on: true,
            kind: Kind::PeakingRbj,
            f: f.min(top),
            q,
            g: g * scale,
        })
        .collect()
}

/// Aumento massimo (dB, ≥ 0) dell'EQ fra 25 Hz e il limite alto, su 2048 frequenze
/// (`calculatePeakBoostDb`).
pub fn peak_boost_db(gains: &[f64; BANDS], fs: f64) -> f64 {
    let cs: Vec<Biquad> = filters(gains, 1.0, fs).iter().map(|f| f.biquad(fs)).collect();
    let top = effective_high(fs);
    let mut max = 0.0f64;
    for i in 0..2048 {
        let f = LOW_HZ * (top / LOW_HZ).powf(i as f64 / 2047.0);
        let m: f64 = cs.iter().map(|c| c.h(f, fs).norm()).product();
        max = max.max(20.0 * m.log10());
    }
    max
}

/// Guadagno automatico (dB, prima della quantità): −aumento massimo − 1 dB, fra −24 e 0
/// (`updateAutoGain`).
pub fn auto_gain_db(gains: &[f64; BANDS], fs: f64) -> f64 {
    (-peak_boost_db(gains, fs) - AUTO_GAIN_SAFETY_DB).clamp(-MAX_CORRECTION_DB, 0.0)
}

/// Correzione di un canale.
#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    /// Livello delle bande (dB; `None` sopra il limite alto).
    pub levels: [Option<f64>; BANDS],
    /// Correzione delle bande prima della quantità (dB).
    pub gains: [f64; BANDS],
    /// Guadagno automatico del canale prima della quantità (dB).
    pub auto_gain_db: f64,
}

impl Channel {
    pub fn new(power: impl Fn(f64) -> f64, fs: f64) -> Channel {
        let levels = band_levels(power, fs);
        let gains = corrections(&levels);
        Channel {
            levels,
            gains,
            auto_gain_db: auto_gain_db(&gains, fs),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filters::peq_response;

    #[test]
    fn bande_e_quantita() {
        let f = band_freqs();
        assert!((f[0] - 25.0).abs() < 1e-9 && (f[15] - 18000.0).abs() < 1e-6);
        assert!((band_q() - 2.2617).abs() < 1e-3, "{}", band_q());
        assert!((amount_scale(100.0) - 0.3032).abs() < 1e-3, "{}", amount_scale(100.0));
        assert!((amount_scale(150.0) - 1.5).abs() < 1e-12);
        assert_eq!(amount_scale(0.0), 0.0);
        // a 48 kHz tutte le bande valide, l'ultima fino a 18 kHz
        let e = band_edges(48000.0);
        assert!(e.iter().all(|x| x.is_some()));
        assert_eq!(e[15].unwrap().1, 18000.0);
        // a 32 kHz il limite è 14,4 kHz: l'ultima banda (18 kHz) cade
        assert!(band_edges(32000.0)[15].is_none());
    }

    #[test]
    fn risposta_piatta_nessuna_correzione() {
        let c = Channel::new(|_| 3.7, 48000.0);
        assert!(c.gains.iter().all(|g| g.abs() < 1e-9));
        assert!((c.auto_gain_db + 1.0).abs() < 1e-9);
    }

    #[test]
    fn corregge_un_picco_largo() {
        // stanza con un picco di +8 dB a 100 Hz e un buco di −6 dB a 3 kHz, larghi
        let fs = 48000.0;
        let room = [Filter::peak(100.0, 0.8, 8.0), Filter::peak(3000.0, 0.7, -6.0)];
        let power = |f: f64| 10f64.powf(peq_response(&room, &[f], fs)[0] / 10.0);
        let c = Channel::new(power, fs);
        let fc = band_freqs();
        let at = |hz: f64| {
            (0..BANDS)
                .min_by(|&a, &b| (fc[a] - hz).abs().total_cmp(&(fc[b] - hz).abs()))
                .unwrap()
        };
        assert!(c.gains[at(100.0)] < -5.0, "{:?}", c.gains);
        assert!(c.gains[at(3000.0)] > 3.0, "{:?}", c.gains);
        // con la correzione intera (150 %) la risposta si avvicina alla piatta nelle bande
        let eq = filters(&c.gains, 1.0, fs);
        let after = Channel::new(|f| power(f) * 10f64.powf(peq_response(&eq, &[f], fs)[0] / 10.0), fs);
        let spread = |l: &[Option<f64>; BANDS]| {
            let v: Vec<f64> = l.iter().flatten().copied().collect();
            v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min)
        };
        assert!(spread(&after.levels) < spread(&c.levels) / 2.0);
        assert!(c.auto_gain_db < -1.0);
    }
}
